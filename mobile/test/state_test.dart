// The phone follows several PCs at once. Each has its own line, and trouble with one leaves the others alone.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/notify.dart';
import 'package:agent_room_remote/state.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';

import 'fake_pc.dart';
import 'fakes.dart';

class _Alerts extends Notifier {
  final List<String> shown = [];
  final List<int> taken = [];
  bool on = true;
  @override
  Future<int?> show(String title, String body, {required String pcId, required String roomId, bool urgent = false}) async {
    shown.add('$title | $body');
    return shown.length;
  }

  @override
  Future<void> cancel(int id) async => taken.add(id);
  @override
  Future<bool> askPermission() async => on;
  @override
  Future<bool> allowed() async => on;
  @override
  Future<void> keepConnected(bool on) async {}
}

Future<void> until(bool Function() done, [String? what]) async {
  for (var i = 0; i < 400; i++) {
    if (done()) return;
    await Future<void>.delayed(const Duration(milliseconds: 20));
  }
  fail('Waited too long${what == null ? '' : ' for $what'}');
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const storage = FlutterSecureStorage();
  late _Alerts alerts;
  late FakePc studio, office;
  final apps = <AppState>[];

  AppState start() {
    final app = AppState();
    apps.add(app);
    return app;
  }

  // Pairs with both PCs and waits until both lines are open.
  Future<AppState> both() async {
    final app = start();
    await app.load();
    await app.paired(await pair(studio.host, 'ABCDEFGH', 'Phone'), as: 'Phone');
    await app.paired(await pair(office.host, 'ABCDEFGH', 'Phone'), as: 'Phone');
    await until(() => app.pcs.every((pc) => pc.link == Link.connected && pc.roomsLoaded), 'both PCs');
    return app;
  }

  Map<String, dynamic> command(String id, String roomId, String line) => {
    'id': id,
    'roomId': roomId,
    'providerId': 'claude',
    'command': line,
    'cwd': 'C:/work',
  };

  setUp(() async {
    // Real requests to this computer, which Flutter's tests block by default.
    HttpOverrides.global = null;
    FlutterSecureStorage.setMockInitialValues({});
    Notifier.instance = alerts = _Alerts();
    studio = FakePc('Studio PC')..rooms = [room('a', 'Shop')];
    office = FakePc('Office PC')..rooms = [room('b', 'Invoices'), room('c', 'Emails')];
    await studio.start();
    await office.start();
  });

  tearDown(() async {
    for (final app in apps) {
      app.dispose();
    }
    apps.clear();
    await studio.stop();
    await office.stop();
  });

  test('keeps the pairing from before the app followed several PCs', () async {
    studio.keys.add('old-key');
    FlutterSecureStorage.setMockInitialValues({
      'connection': jsonEncode({'host': studio.host, 'key': 'old-key', 'pc': 'Studio PC'}),
      'keepConnected': 'yes',
    });
    final app = start();
    await app.load();
    expect(app.pcs.single.name, 'Studio PC');
    expect(app.keepConnected, isTrue);
    await until(() => app.pcs.single.roomsLoaded);
    expect(app.pcs.single.rooms.single.name, 'Shop');
    expect(await storage.read(key: 'connection'), isNull);

    // The next start finds the same PC, under the same id.
    final again = start();
    await again.load();
    expect(again.pcs.single.id, app.pcs.single.id);
    expect(again.pcs.single.connection.key, 'old-key');
  });

  test('lists the rooms of every PC, and sends each answer to its own PC', () async {
    studio.rooms = [
      room('a', 'Shop', busy: true, work: [doing('claude', 'Reading'), doing('gemini', 'Testing')]),
    ];
    studio.commands = [command('one', 'a', 'npm test')];
    office.commands = [command('two', 'b', 'npm run build')];
    final app = await both();
    await until(() => app.approvals.length == 2, 'both commands');
    expect(app.pcs.map((pc) => pc.name), ['Studio PC', 'Office PC']);
    expect(app.pcs.map((pc) => pc.rooms.length), [1, 2]);
    expect(app.agents, 2);
    expect(app.working.map((w) => w.$2.name), ['Shop']);

    final (pc, request) = app.approvals.firstWhere((a) => a.$2.id == 'two');
    await pc.answer(request, true);
    expect(office.asked.last, '/commands/two {"approved":true}');
    expect(studio.asked.where((line) => line.startsWith('/commands')), isEmpty);
    expect(app.approvals.single.$2.id, 'one');
  });

  test('says which PC an alert is about, and takes it down once the command is answered there', () async {
    final app = await both();
    office.commands = [command('two', 'b', 'npm run build')];
    await office.say('command', {'request': office.commands.single});
    await until(() => alerts.shown.isNotEmpty);
    expect(alerts.shown.single, 'Claude wants to run a command | npm run build\nInvoices on Office PC');
    office.commands = [];
    await office.say('command_done', {'roomId': 'b', 'requestId': 'two'});
    await until(() => alerts.taken.isNotEmpty);
    expect(app.approvals, isEmpty);

    // No alert for a room that is on screen.
    app.entered(app.pcs.first, 'a');
    await studio.say('run', {'roomId': 'a', 'state': 'started'});
    await studio.say('run', {'roomId': 'a', 'state': 'finished'});
    await office.say('run', {'roomId': 'c', 'state': 'finished'});
    await until(() => alerts.shown.length == 2);
    expect(alerts.shown.last, 'Emails on Office PC | The agents finished.');
  });

  test('one PC going off leaves the other alone, and it comes back by itself', () async {
    final app = await both();
    final [first, second] = app.pcs;
    await office.stop();
    await until(() => second.state == Link.offline, 'the PC to go offline');
    expect(first.link, Link.connected);
    expect(second.rooms, hasLength(2), reason: 'its last known rooms stay on screen');
    office.rooms.add(room('d', 'New room'));
    await office.start();
    await until(() => second.link == Link.connected && second.rooms.length == 3, 'the PC to come back');
    expect(second.problem, isNull);
    expect(studio.lines, 1, reason: 'the other line was never opened again');
  });

  test('says what happened on a PC while the line was down', () async {
    office.rooms = [
      room('b', 'Invoices', busy: true, work: [doing('claude', 'Reading')]),
    ];
    final app = await both();
    app.didChangeAppLifecycleState(AppLifecycleState.paused);
    await office.stop();
    await until(() => app.pcs.last.state == Link.offline);
    office
      ..rooms = [room('b', 'Invoices'), room('c', 'Emails')]
      ..commands = [command('late', 'c', 'npm publish')];
    await office.start();
    await until(() => alerts.shown.length == 2, 'both alerts');
    expect(
      alerts.shown,
      containsAll(['Invoices on Office PC | The agents are no longer working.', 'Claude wants to run a command | npm publish\nEmails on Office PC']),
    );
    await app.pcs.last.refreshRooms();
    expect(alerts.shown, hasLength(2), reason: 'nothing is said twice');
  });

  test('a command that is asked for while the list is on its way stays, and is told once', () async {
    final app = await both();
    final pc = app.pcs.last;
    await pc.refreshRooms();
    office.listTakes = const Duration(milliseconds: 300);
    // This list was made before the command was there.
    final list = pc.refreshRooms();
    await Future<void>.delayed(const Duration(milliseconds: 100));
    await office.say('command', {'roomId': 'b', 'request': command('two', 'b', 'npm run build')});
    await until(() => pc.approvals.isNotEmpty, 'the command');
    await list;
    expect(pc.approvals.keys, ['two']);
    expect((alerts.shown.length, alerts.taken.length), (1, 0));
  });

  test('what was written is there again after Android ended the app, without words for a PC that is gone', () async {
    final app = await both();
    final id = app.pcs.first.id;
    app.drafts
      ..['$id/a'] = 'Half a thought'
      ..['new'] = 'A new goal'
      ..['new me/shop#7'] = 'Solve it'
      ..['other/a'] = 'Nobody reads this';
    app.didChangeAppLifecycleState(AppLifecycleState.paused);
    await until(() => !app.drafts.changed);
    final next = start();
    await next.load();
    expect(next.drafts, {'$id/a': 'Half a thought', 'new': 'A new goal', 'new me/shop#7': 'Solve it'});
    expect(next.drafts.changed, isFalse);
    // A message that goes out in the background isn't there again either.
    app.drafts.sent('$id/a', 'Half a thought');
    await until(() => !app.drafts.changed);
    final last = start();
    await last.load();
    expect(last.drafts.keys, isNot(contains('$id/a')));
  });

  test('says whether Android shows the alerts, also after it was changed there', () async {
    final app = await both();
    expect(app.alerts, isTrue);
    alerts.on = false;
    app.didChangeAppLifecycleState(AppLifecycleState.paused);
    app.didChangeAppLifecycleState(AppLifecycleState.resumed);
    await until(() => !app.alerts);
    alerts.on = true;
    await app.askForAlerts();
    expect(app.alerts, isTrue);
  });

  test('asks a PC for its rooms one request at a time, also while events keep coming', () async {
    final app = await both();
    final pc = app.pcs.last;
    // Lists asked for while connecting are done.
    await pc.refreshRooms();
    office
      ..listTakes = const Duration(milliseconds: 200)
      ..lists = 0
      ..mostAtOnce = 0;
    final first = pc.refreshRooms();
    office.rooms.add(room('d', 'New room'));
    // This one is asked for later, so its answer knows the new room.
    await Future.wait([first, for (var i = 0; i < 5; i++) pc.refreshRooms()]);
    expect(pc.rooms, hasLength(3));
    expect((office.lists, office.mostAtOnce), (2, 1));

    office.rooms.add(room('e', 'Another room'));
    for (var i = 0; i < 25 && pc.rooms.length < 4; i++) {
      await office.say('room', {'roomId': 'b', 'reason': 'message_updated'});
      await Future<void>.delayed(const Duration(milliseconds: 100));
    }
    expect(pc.rooms, hasLength(4), reason: 'the list is asked for while events still come');
    expect(office.mostAtOnce, 1);
  });

  test('hears about the plans of a PC\'s agents once its page asked, and does without on an older PC', () async {
    studio.plans = {'limits': <Object>[], 'checking': true, 'clock': 0};
    final app = await both();
    final [first, second] = app.pcs;
    await studio.say('limits', {});
    await Future<void>.delayed(const Duration(milliseconds: 60));
    expect((studio.plansAsked, first.limits), (0, null));

    await first.askLimits();
    expect((first.limits!.checking, first.limits!.list.length), (true, 0));
    studio.plans = {
      'checking': false,
      // This PC's clock is an hour ahead.
      'clock': DateTime.now().millisecondsSinceEpoch + 3600000,
      'limits': [
        {'agent': 'claude', 'name': '5 hours', 'percent': 62, 'resets': DateTime.now().millisecondsSinceEpoch + 2 * 3600000},
        {'agent': 'chatgpt', 'name': 'Week', 'percent': 9, 'resetText': 'Monday'},
      ],
    };
    final lists = studio.lists;
    await studio.say('limits', {});
    await until(() => first.limits!.list.length == 2, 'the plans');
    expect(first.limits!.list.first.resets!.difference(DateTime.now()).inMinutes, inInclusiveRange(58, 60));
    expect((first.limits!.list.last.resets, first.limits!.list.last.resetText), (null, 'Monday'));
    expect(studio.lists, lists, reason: 'the rooms did not change');

    await second.askLimits();
    expect((office.plansAsked, second.limits), (1, null));
  });

  test('a request that was lost with the line holds nothing up', () async {
    final app = await both();
    final pc = app.pcs.last;
    await pc.refreshRooms();
    office.listTakes = null;
    final lists = office.lists;
    unawaited(pc.refreshRooms());
    await until(() => office.lists > lists);
    office
      ..listTakes = Duration.zero
      ..rooms.add(room('d', 'New room'));
    pc.reconnectNow();
    await until(() => pc.rooms.length == 3, 'the rooms, without waiting for the lost request');
  });

  test('a PC that removes this phone goes, and the others stay', () async {
    final app = await both();
    await studio.say('removed', {});
    await until(() => app.pcs.length == 1);
    expect(app.pcs.single.name, 'Office PC');
    expect(app.pcs.single.link, Link.connected);
    expect(app.notice, contains('Studio PC removed this phone'));
    await until(() => apps.isNotEmpty);
    expect(jsonDecode((await storage.read(key: 'pcs'))!) as List, hasLength(1));
  });

  test('a PC that no longer knows this phone goes too', () async {
    final app = await both();
    await office.stop();
    office.knowsPhone = false;
    await office.start();
    await until(() => app.pcs.length == 1, 'the PC to be dropped');
    expect(app.notice, contains('Office PC no longer knows this phone'));
  });

  test('removing a PC here tells it, and pairing again keeps the name given on this phone', () async {
    final app = await both();
    await app.rename(app.pcs.first, 'Big machine');
    final before = app.pcs.first;
    app.drafts['${before.id}/a'] = 'Half a thought';
    final again = await app.paired(await pair(studio.host, 'ABCDEFGH', 'Phone'), as: 'Phone');
    expect(app.pcs, hasLength(2));
    expect(app.pcs.first, same(again));
    expect(again, isNot(same(before)));
    expect(again.name, 'Big machine');
    // Drafts and earlier alerts name the PC by its id.
    expect(again.id, before.id);
    expect(app.drafts['${again.id}/a'], 'Half a thought');
    await until(() => again.link == Link.connected);
    await until(() => studio.keys.length == 1, 'the old pairing to leave the PC');
    expect(studio.keys.single, again.connection.key);
    expect(app.pcs, hasLength(2));

    final next = start();
    await next.load();
    expect(next.pcs.map((pc) => pc.name), ['Big machine', 'Office PC']);

    await app.remove(app.pcs.last);
    expect(app.pcs.single.name, 'Big machine');
    expect(app.notice, isNull);
    await until(() => office.asked.any((line) => line.startsWith('/unpair')));
  });

  test('starts with the pairing screen when the saved list can\'t be read, and leaves the list alone', () async {
    FlutterSecureStorage.setMockInitialValues({'pcs': '[{"host":'});
    final app = start();
    await app.load();
    expect(app.loaded, isTrue);
    expect(app.pcs, isEmpty);
    expect(await storage.read(key: 'pcs'), '[{"host":');
  });

  test('alerts from before the app was closed are not replaced, and neither is the notification of the connection', () {
    final before = firstAlert(DateTime(2026, 12, 25, 9));
    expect(before, greaterThan(7));
    expect(firstAlert(DateTime(2026, 12, 25, 9, 5)), before + 300);
    // Android takes no larger number.
    for (final year in [2026, 2038, 2060]) {
      expect(firstAlert(DateTime(year)), inInclusiveRange(1000, 0x7fffffff - 1000000));
    }
  });

  test('an alert names a room on a PC, and an old alert opens nothing', () {
    expect(readPlace(place('pc1', 'room1')), ('pc1', 'room1'));
    expect(readPlace('3f2b0c1e-room'), isNull);
    expect(readPlace('{"pc":1}'), isNull);
    expect(readPlace(null), isNull);
  });
}
