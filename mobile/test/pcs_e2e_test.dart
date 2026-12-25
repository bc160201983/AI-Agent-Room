// Pairs with several of the PC app's real phone servers at once. Start each with a fake app behind it, and set
// PHONE_E2E_PCS to "address=code" for each, separated by commas; without it this test is skipped.
import 'dart:io';

import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/notify.dart';
import 'package:agent_room_remote/screens/new_sheets.dart';
import 'package:agent_room_remote/state.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';

Future<void> until(bool Function() done, String what) async {
  for (var i = 0; i < 400; i++) {
    if (done()) return;
    await Future<void>.delayed(const Duration(milliseconds: 25));
  }
  fail('Waited too long for $what');
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final given = Platform.environment['PHONE_E2E_PCS'];
  test(
    'follows every PC at once, and each command and message reaches its own PC',
    () async {
      HttpOverrides.global = null;
      FlutterSecureStorage.setMockInitialValues({});
      Notifier.instance = Notifier();
      final app = AppState();
      await app.load();
      final names = <String>[];
      for (final (i, row) in given!.split(',').indexed) {
        final [address, code] = row.split('=');
        final pc = await app.paired(await pair(address, code, 'Test phone'), as: 'Test phone');
        await app.rename(pc, 'PC ${i + 1}');
        names.add('PC ${i + 1}');
      }
      await until(() => app.pcs.every((pc) => pc.link == Link.connected && pc.roomsLoaded), 'every line');
      expect(app.pcs.map((pc) => pc.name), names);
      for (final pc in app.pcs) {
        expect(pc.rooms.map((r) => r.name), containsAll(['Login page', 'Release 2.0']));
      }

      // The same room is on every PC; work starts on the first and last only.
      final first = app.pcs.first, last = app.pcs.last;
      await first.remote!.send('r1', 'Run the tests');
      await last.remote!.send('r1', 'Run the tests');
      await until(() => app.approvals.length == 2, 'both commands');
      expect(app.approvals.map((a) => a.$1.name), [first.name, last.name]);
      await until(() => app.working.length == 2, 'both rooms at work');
      expect(app.pcs[1].agents, 0);

      await last.answer(last.approvals.values.single, true);
      await until(() => last.busy.isEmpty, 'the last PC to finish');
      expect(first.approvals, hasLength(1), reason: 'the command on the other PC still waits');
      expect((await last.remote!.room('r1')).messages.last.content, 'Tests pass.');
      await first.remote!.stop('r1');
      await until(() => app.working.isEmpty, 'the first PC to stop');
      expect((await first.remote!.room('r1')).messages.last.content, isNot('Tests pass.'));

      // A question beside the work, on one PC only. The answer comes with the room.
      final remote = first.remote!;
      var told = 0;
      final hearing = first.events.listen((event) {
        if (event.type == 'room' && event.roomId == 'w1') told++;
      });
      await remote.aside('w1', 'Skip the installers');
      var release = await remote.room('w1');
      expect((release.side!.answering, release.side!.messages.single.passed), (true, 'read'));
      await expectLater(remote.aside('w1', 'And now?'), throwsA(isA<ApiError>().having((e) => e.message, 'message', 'Wait for the current answer first.')));
      for (var i = 0; i < 100 && release.side!.answering; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 50));
        release = await remote.room('w1');
      }
      expect(release.side!.messages.map((m) => m.content), ['Skip the installers', 'One task is left.']);
      expect(told, greaterThan(0));
      await hearing.cancel();
      expect((await last.remote!.room('w1')).side!.messages, isEmpty);

      // The board, the overview and one change of it.
      expect(release.tasks.map((t) => t.status), ['done', 'todo']);
      expect((release.goal, release.overview!.files), ('Ship version 2.0', 1));
      final change = release.overview!.changes.single;
      expect((change.path, change.state, change.added, change.removed, change.diff), ('CHANGELOG.md', 'applied', 1, 0, ''));
      expect((await remote.change('w1', change.id)).diff, contains('+## 2.0'));
      await expectLater(remote.change('w1', 'none'), throwsA(isA<ApiError>()));

      // The PC asks its agents about their plans, and says when it knows.
      await first.askLimits();
      await until(() => first.limits?.list.isNotEmpty ?? false, 'the plans');
      expect((first.limits!.list.single.percent, last.limits), (62, null));

      // A room deleted on one PC is gone there, and the same room stays on the others.
      expect((await remote.room('r1')).canDelete, isTrue);
      await remote.send('r1', 'Run the tests');
      await until(() => first.approvals.isNotEmpty, 'the command');
      await remote.delete('r1', archive: false);
      await until(() => first.rooms.every((r) => r.id != 'r1') && first.approvals.isEmpty, 'the room to go');
      await expectLater(remote.room('r1'), throwsA(isA<ApiError>().having((e) => e.status, 'status', 404)));
      expect(last.rooms.map((r) => r.id), contains('r1'));

      // Work started from the phone, on the second PC only. Asking again, as after a lost answer, gives the same room.
      final second = app.pcs[1];
      final there = second.remote!;
      final choices = await there.choices();
      expect(choices.agents.map((a) => a.agent), contains(choices.lead));
      expect((choices.levels.length, choices.most), (4, 4));
      expect((await there.folders('')).folders, isNotEmpty);
      final here = Directory.current.path;
      final project = await there.folders(here);
      expect(project.path, here);
      expect(project.folders.map((f) => f.name), containsAll(['lib', 'test']));
      expect((await there.folder(here)).committed, isTrue);
      await expectLater(there.folders('$here-none'), throwsA(isA<ApiError>().having((e) => e.status, 'status', 400)));
      final lead = Pick.usual(choices.agents.firstWhere((a) => a.agent == choices.lead)).toJson();
      final wanted = {
        'request': newId(),
        'workstream': true,
        'text': 'Fix the cart',
        'folder': here,
        'orchestrator': lead,
        'agents': [lead],
      };
      final made = await there.make(wanted);
      expect((made.name, made.problem), ('Fix the cart', null));
      expect((await there.make(wanted)).id, made.id);
      await until(() => second.rooms.any((r) => r.id == made.id && r.workstream), 'the new workstream');
      expect((await there.room(made.id)).messages.first.content, 'Fix the cart');
      final quiet = await there.make({'request': newId(), 'workstream': false, 'text': '', 'mode': 'lead', 'lead': choices.lead});
      await until(() => second.rooms.any((r) => r.id == quiet.id && !r.busy), 'the new room');
      expect((await there.room(quiet.id)).messages, isEmpty);
      await expectLater(
        there.make({...wanted, 'request': newId(), 'text': ''}),
        throwsA(isA<ApiError>().having((e) => e.message, 'message', 'Describe the goal first.')),
      );
      expect(second.rooms.length, last.rooms.length + 2);
      expect(first.rooms.map((r) => r.name), isNot(contains('Fix the cart')));

      // Removing a PC here removes this phone there.
      final gone = last.connection;
      await app.remove(last);
      await until(() => app.pcs.length == names.length - 1, 'the PC to go');
      final old = Remote(gone);
      var refused = false;
      for (var i = 0; i < 40 && !refused; i++) {
        await Future<void>.delayed(const Duration(milliseconds: 50));
        refused = await old.rooms().then((_) => false, onError: (Object err) => err is ApiError && err.unpaired);
      }
      expect(refused, isTrue);
      expect(app.pcs.every((pc) => pc.link == Link.connected), isTrue);
      old.close();
      app.dispose();
    },
    skip: given == null ? 'Set PHONE_E2E_PCS to run against the PC app.' : null,
    timeout: const Timeout(Duration(seconds: 60)),
  );
}
