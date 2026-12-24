import 'dart:async';

import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/main.dart';
import 'package:agent_room_remote/models.dart';
import 'package:agent_room_remote/screens/dock.dart';
import 'package:agent_room_remote/screens/home.dart';
import 'package:agent_room_remote/screens/pair.dart';
import 'package:agent_room_remote/screens/pc.dart';
import 'package:agent_room_remote/screens/room.dart';
import 'package:agent_room_remote/screens/settings.dart';
import 'package:agent_room_remote/state.dart';
import 'package:agent_room_remote/ui.dart';
import 'package:agent_room_remote/widgets.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fakes.dart';

Widget wrap(Widget child) => MaterialApp(theme: appTheme(), home: child);

// Rings never stop turning, so nothing here waits for the screen to be still.
Future<void> settle(WidgetTester tester) async {
  for (var i = 0; i < 12; i++) {
    await tester.pump(const Duration(milliseconds: 60));
  }
}

// The app as it starts, with made-up PCs.
Future<AppState> open(WidgetTester tester, {Size size = const Size(412, 892), double text = 1}) async {
  tester.view
    ..physicalSize = size * 3
    ..devicePixelRatio = 3;
  tester.platformDispatcher.textScaleFactorTestValue = text;
  addTearDown(tester.view.reset);
  addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
  FlutterSecureStorage.setMockInitialValues({});
  final app = shop();
  await tester.pumpWidget(AgentRoomApp(app: app));
  await settle(tester);
  return app;
}

List<String> asked(Pc pc) => (pc.remote! as FakeRemote).asked;

void main() {
  testWidgets('the app opens on the pairing screen when no PC is paired', (tester) async {
    await tester.pumpWidget(AgentRoomApp(app: AppState()..loaded = true));
    expect(find.byType(PairScreen), findsOneWidget);
    expect(find.text('PC address'), findsOneWidget);
    expect(find.textContaining('Let phones and other PCs connect', findRichText: true), findsOneWidget);
    await tester.scrollUntilVisible(find.text('Pair'), 200, scrollable: find.byType(Scrollable).first);
    expect(find.text('Name for this phone'), findsOneWidget);
    await tester.tap(find.text('Pair'));
    await tester.pump();
    expect(find.text('Enter the address shown on the PC.'), findsOneWidget);
  });

  testWidgets('home shows every PC, what waits for you and work from all of them', (tester) async {
    final app = await open(tester);
    expect(find.text('Gemini needs your OK'), findsOneWidget);
    expect(find.text('4 agents at work on Studio PC and Office PC'), findsOneWidget);
    expect(find.byType(PcScreen), findsNWidgets(3));
    expect(find.bySemanticsLabel('Studio PC, 1 needs you'), findsOneWidget);
    expect(find.bySemanticsLabel('Office PC, 1 working'), findsOneWidget);
    expect(find.bySemanticsLabel('Laptop, Offline'), findsOneWidget);
    expect(find.text('Checkout cleanup on Studio PC'), findsOneWidget);
    expect(find.byType(WorkingCard), findsNWidgets(2));

    await tester.tap(find.text('Run command'));
    await settle(tester);
    expect(asked(app.pcs[0]), ['run c1']);
    expect(asked(app.pcs[1]), isEmpty);
    expect(find.text('4 agents at work'), findsOneWidget);

    await tester.drag(find.byType(ListView).first, const Offset(0, -900));
    await settle(tester);
    expect(find.text('Order emails'), findsOneWidget);
    expect(find.text('3 of 8 tasks done'), findsOneWidget);
    await tester.drag(find.byType(ListView).first, const Offset(0, -900));
    await settle(tester);
    expect(find.text('This PC can\'t be reached now.'), findsOneWidget);
  });

  testWidgets('a PC opens with all its rooms, and can be renamed and removed', (tester) async {
    final app = await open(tester);
    await tester.tap(find.bySemanticsLabel('Studio PC, 1 needs you'));
    await settle(tester);
    expect(find.byType(PcPage), findsOneWidget);
    expect(find.text('6 rooms'), findsOneWidget);
    await tester.scrollUntilVisible(
      find.text('New icons'),
      200,
      scrollable: find.descendant(of: find.byType(PcPage), matching: find.byType(Scrollable)).first,
    );

    await tester.tap(find.byTooltip('More'));
    await settle(tester);
    await tester.tap(find.text('Rename'));
    await settle(tester);
    await tester.enterText(find.byType(TextField), 'Big machine');
    await tester.tap(find.widgetWithText(FilledButton, 'Rename'));
    await settle(tester);
    expect(app.pcs.first.name, 'Big machine');

    await tester.tap(find.byTooltip('More'));
    await settle(tester);
    await tester.tap(find.text('Remove from this phone'));
    await settle(tester);
    expect(find.text('Remove Big machine?'), findsOneWidget);
    await tester.tap(find.text('Remove'));
    await settle(tester);
    expect(find.byType(PcPage), findsNothing);
    expect(app.pcs.map((pc) => pc.name), ['Office PC', 'Laptop']);
    expect(find.text('1 agent at work'), findsOneWidget);
    // The goodbye to the PC gives up after three seconds.
    await tester.pump(const Duration(seconds: 4));
  });

  testWidgets('a room shows its PC, formatted replies and tasks, and answers go to that PC', (tester) async {
    final app = await open(tester);
    await tester.ensureVisible(find.text('Invoice export'));
    await settle(tester);
    await tester.tap(find.text('Invoice export'));
    await settle(tester);
    expect(find.text('This room no longer exists.'), findsOneWidget);
    await tester.pageBack();
    await settle(tester);
    await tester.ensureVisible(find.text('Checkout cleanup'));
    await settle(tester);

    await tester.tap(find.text('Checkout cleanup'));
    await settle(tester);
    expect(find.text('Studio PC, 3 agents at work'), findsOneWidget);
    expect(find.textContaining('**', findRichText: true), findsNothing);
    expect(app.watching(app.pcs.first, 'checkout'), isTrue);
    expect(app.watching(app.pcs[1], 'checkout'), isFalse);

    await tester.tap(find.text('Tasks, 2 of 5 done'));
    await settle(tester);
    expect(find.text('In progress'), findsOneWidget);
    expect(find.text('Update the checkout notes'), findsOneWidget);

    await tester.tap(find.text('Decline'));
    await settle(tester);
    expect(asked(app.pcs.first), ['decline c1']);
  });

  testWidgets('the button stops the agents when nothing is written, and sends what is', (tester) async {
    final app = await open(tester);
    await tester.tap(find.byType(WorkingCard).first);
    await settle(tester);
    await tester.tap(find.byTooltip('Stop the work'));
    await settle(tester);
    expect(find.text('Stop the work?'), findsOneWidget);
    await tester.tap(find.text('Keep working'));
    await settle(tester);
    expect(asked(app.pcs.first), isEmpty);
    await tester.tap(find.byTooltip('Stop the work'));
    await settle(tester);
    await tester.tap(find.widgetWithText(FilledButton, 'Stop'));
    await settle(tester);
    expect(asked(app.pcs.first), ['stop checkout']);

    await tester.enterText(find.byType(TextField), 'Use port 3000');
    await tester.pump();
    await tester.tap(find.byTooltip('Send now'));
    await settle(tester);
    expect(asked(app.pcs.first).last, 'note checkout Use port 3000');
    expect(tester.widget<TextField>(find.byType(TextField)).controller!.text, isEmpty);
    await tester.pump(const Duration(seconds: 5));
  });

  testWidgets('a message not sent yet is still there when you come back', (tester) async {
    await open(tester);
    await tester.tap(find.byType(WorkingCard).first);
    await settle(tester);
    await tester.enterText(find.byType(TextField), 'Half a thought');
    await tester.pageBack();
    await settle(tester);
    await tester.tap(find.byType(WorkingCard).first);
    await settle(tester);
    expect(tester.widget<TextField>(find.byType(TextField)).controller!.text, 'Half a thought');
  });

  testWidgets('reading further up holds still while agents write', (tester) async {
    final app = await open(tester);
    final remote = app.pcs.first.remote! as FakeRemote;
    Map<String, dynamic> long(int n) => {
      ...room('long', 'Long room'),
      'live': <String, String>{},
      'earlier': 0,
      'canContinue': true,
      'commands': <Object>[],
      'plans': <Object>[],
      'messages': [
        for (var i = 0; i < n; i++)
          {
            'id': 'm$i',
            'role': i.isEven ? 'user' : 'assistant',
            'agent': 'claude',
            'content': 'Message $i\n\nwith a second line',
            'timestamp': 1,
            'steps': <Object>[],
          },
      ],
    };
    remote.details = {'long': long(30)};
    openRoom(app, 'Studio PC', 'long');
    await settle(tester);
    expect(find.textContaining('Message 29', findRichText: true), findsOneWidget);
    await tester.drag(find.byType(ListView).last, const Offset(0, 900));
    await settle(tester);
    expect(find.text('Latest'), findsOneWidget);
    final before = tester.getTopLeft(find.textContaining('Message 20', findRichText: true));

    remote.details = {'long': long(33)};
    await app.pcs.first.refreshRooms();
    app.pcs.first.link = Link.offline;
    app.refreshScreens();
    app.pcs.first.link = Link.connected;
    app.refreshScreens();
    await settle(tester);
    expect(find.text('New messages'), findsOneWidget);
    expect(tester.getTopLeft(find.textContaining('Message 20', findRichText: true)), before);
    await tester.tap(find.text('New messages'));
    await settle(tester);
    expect(find.textContaining('Message 32', findRichText: true), findsOneWidget);
    expect(find.text('Latest'), findsNothing);
  });

  testWidgets('an open room keeps up while events keep coming, one request at a time', (tester) async {
    final app = await open(tester);
    final pc = app.pcs.first;
    final remote = pc.remote! as FakeRemote;
    final line = remote.line = StreamController<RemoteEvent>.broadcast();
    Map<String, dynamic> saying(String text) => {
      ...room('talk', 'Talk'),
      'earlier': 0,
      'messages': [
        {'id': 'm', 'role': 'assistant', 'agent': 'claude', 'content': text, 'timestamp': 1, 'steps': <Object>[]},
      ],
    };
    remote.details = {'talk': saying('First')};
    pc.reconnectNow();
    line.add(RemoteEvent('connected', const {}));
    await settle(tester);
    openRoom(app, 'Studio PC', 'talk');
    await settle(tester);
    expect(find.textContaining('First', findRichText: true), findsOneWidget);

    remote
      ..roomTakes = const Duration(milliseconds: 500)
      ..details = {'talk': saying('Second')}
      ..loads = 0;
    for (var i = 0; i < 20; i++) {
      line.add(RemoteEvent('room', const {'roomId': 'talk', 'reason': 'message_updated'}));
      await tester.pump(const Duration(milliseconds: 100));
    }
    expect(find.textContaining('Second', findRichText: true), findsOneWidget);
    expect(remote.mostAtOnce, 1);
    expect(remote.loads, inInclusiveRange(2, 4));
    await tester.pump(const Duration(seconds: 2));
  });

  testWidgets('a room closes when its PC is removed, and an alert opens the right one', (tester) async {
    final app = await open(tester);
    openRoom(app, 'Office PC', 'gone');
    openRoom(app, 'No such PC', 'checkout');
    await settle(tester);
    expect(find.byType(RoomScreen), findsOneWidget);
    openRoom(app, 'Studio PC', 'checkout');
    await settle(tester);
    expect(find.byType(RoomScreen), findsOneWidget);
    expect(find.text('Studio PC, 3 agents at work'), findsOneWidget);
    await app.remove(app.pcs.first, why: 'Studio PC removed this phone.');
    await settle(tester);
    expect(find.byType(RoomScreen), findsNothing);
    expect(find.text('Studio PC removed this phone.'), findsOneWidget);
    await tester.tap(find.text('Close'));
    await settle(tester);
    expect(find.text('Studio PC removed this phone.'), findsNothing);
  });

  testWidgets('settings list the PCs and add another', (tester) async {
    await open(tester);
    await tester.tap(find.byTooltip('Settings'));
    await settle(tester);
    expect(find.byType(SettingsScreen), findsOneWidget);
    expect(find.descendant(of: find.byType(SettingsScreen), matching: find.byType(PcScreen)), findsNWidgets(3));
    await tester.tap(find.text('Add a PC').last);
    await settle(tester);
    expect(find.text('Its rooms join the others on this phone.'), findsOneWidget);
    expect(find.text('Name for this phone'), findsNothing);
  });

  testWidgets('the pairing code reads as the PC shows it', (tester) async {
    await tester.pumpWidget(wrap(PairScreen(app: AppState()..loaded = true)));
    final field = find.widgetWithText(TextField, 'Pairing code');
    await tester.enterText(field, 'abcdefgh9');
    expect(tester.widget<TextField>(field).controller!.text, 'ABCD-EFGH');
    TextEditingValue type(String text, int at) => const CodeFormatter().formatEditUpdate(
      TextEditingValue.empty,
      TextEditingValue(
        text: text,
        selection: TextSelection.collapsed(offset: at),
      ),
    );
    expect((type('ABCD-', 5).text, type('ABCD-', 5).selection.end), ('ABCD', 4));
    expect((type('ABCDE', 5).text, type('ABCDE', 5).selection.end), ('ABCD-E', 6));
    expect((type('ABX-CDEF', 3).text, type('ABX-CDEF', 3).selection.end), ('ABXC-DEF', 3));
  });

  // Small phones, large text and an open keyboard: anything that doesn't fit fails the test by itself.
  for (final (size, text, keyboard) in const [
    (Size(320, 568), 1.0, 0.0),
    (Size(360, 640), 1.0, 290.0),
    (Size(360, 740), 1.3, 0.0),
    (Size(320, 640), 2.0, 0.0),
    (Size(360, 740), 2.0, 300.0),
    (Size(840, 480), 1.0, 0.0),
    (Size(800, 360), 1.0, 200.0),
    (Size(800, 1280), 1.0, 0.0),
  ]) {
    final name = '${size.width.round()} by ${size.height.round()} with text at $text${keyboard > 0 ? ' and the keyboard open' : ''}';
    testWidgets('every screen fits $name', (tester) async {
      final app = await open(tester, size: size, text: text);
      tester.view.viewInsets = FakeViewPadding(bottom: keyboard * 3);
      final studio = app.pcs.first;
      final remote = studio.remote! as FakeRemote;
      Future<void> fits(Widget page, {Finder? tap}) async {
        await tester.pumpWidget(wrap(page));
        await settle(tester);
        if (tap != null) {
          await tester.ensureVisible(tap);
          await tester.tap(tap);
          await settle(tester);
        }
        final list = find.byType(Scrollable);
        if (list.evaluate().isNotEmpty) await tester.drag(list.last, const Offset(0, -400), warnIfMissed: false);
        await settle(tester);
        final err = tester.takeException();
        expect(err is FlutterError ? err.toStringDeep() : err, isNull, reason: '$page');
        await tester.pumpWidget(const SizedBox());
      }

      Widget checkout() => RoomScreen(app: app, pc: studio, roomId: 'checkout', name: 'Checkout cleanup');
      await fits(HomeScreen(app: app));
      for (final pc in app.pcs) {
        await fits(PcPage(app: app, pc: pc));
      }
      await fits(SettingsScreen(app: app));
      await fits(PairScreen(app: app));
      await fits(PairScreen(app: AppState()..loaded = true));
      await fits(RoomScreen(app: app, pc: studio, roomId: 'review', name: 'Cart review'));
      await fits(RoomScreen(app: app, pc: app.pcs.last, roomId: 'none', name: 'A room with quite a long name that needs cutting'));
      await fits(checkout());

      // With a command waiting, the buttons and the message box are both in view.
      await tester.pumpWidget(wrap(checkout()));
      await settle(tester);
      final bottom = size.height - keyboard;
      if (bottom > 300) {
        expect(tester.getRect(find.text('Run command')).top, greaterThan(0));
        expect(tester.getRect(find.text('Run command')).bottom, lessThan(tester.getRect(find.byType(TextField)).top));
      }
      expect(tester.getRect(find.byType(TextField)).bottom, lessThanOrEqualTo(bottom));
      app.drafts['checkout'] = 'A long message. ' * 40;
      await tester.enterText(find.byType(TextField), 'A long message. ' * 40);
      await settle(tester);
      expect(tester.takeException(), isNull);
      await tester.pumpWidget(const SizedBox());

      studio.approvals.clear();
      remote.details = {'checkout': checkoutDetail(asking: false)};
      await fits(checkout(), tap: find.text('Checking the cart totals').last);
      remote.details = {
        'checkout': {...checkoutDetail(asking: false), 'busy': false, 'work': <Object>[], 'plans': <Object>[], 'canContinue': true},
      };
      await fits(checkout());
    });
  }

  test('reads a room from the PC', () {
    final room = RoomDetail.fromJson({
      'id': 'w',
      'name': 'Release',
      'workstream': true,
      'busy': false,
      'asking': 0,
      'updatedAt': 1,
      'work': [],
      'preview': '',
      'live': {},
      'goal': 'Ship it',
      'earlier': 3,
      'canContinue': true,
      'commands': [],
      'taskList': [
        {'number': 2, 'title': 'Build', 'status': 'todo', 'stoppedPartway': true},
      ],
      'messages': [
        {
          'id': 'm',
          'role': 'assistant',
          'agent': 'claude',
          'task': 'TASK-2 Build',
          'content': 'Half done',
          'timestamp': 5,
          'steps': [
            {'agent': 'claude', 'kind': 'command', 'target': 'npm run build', 'state': 'running'},
          ],
          'notes': ['Hurry'],
        },
      ],
    });
    expect(room.tasks.single.stoppedPartway, isTrue);
    expect(room.messages.single.task, 'TASK-2 Build');
    expect(room.messages.single.notes, ['Hurry']);
    expect(stepText(room.messages.single.steps.single.kind, 'running', 'npm run build'), 'Running npm run build');
    expect(room.earlier, 3);
  });

  test('counts step times by the PC clock, even when the phone clock is off', () {
    final now = DateTime.now().millisecondsSinceEpoch;
    // This PC's clock runs ten minutes behind the phone.
    final pc = now - 600000;
    final room = RoomDetail.fromJson({
      'id': 'w',
      'name': 'Release',
      'workstream': false,
      'busy': true,
      'asking': 0,
      'updatedAt': 1,
      'preview': '',
      'clock': pc,
      'work': [
        {'agent': 'claude', 'text': 'Running npm test', 'since': pc - 65000},
      ],
      'started': pc - 200000,
      'live': {},
      'earlier': 0,
      'canContinue': false,
      'commands': [],
      'messages': [],
    });
    expect(DateTime.now().difference(room.work.single.since!).inSeconds, inInclusiveRange(65, 66));
    expect(DateTime.now().difference(room.started!).inSeconds, inInclusiveRange(200, 201));
    // An older PC that sends no times still shows the line, without a timer.
    expect(Work.fromJson({'agent': 'claude', 'text': 'Thinking'}).since, isNull);
  });

  testWidgets('the live line says what happens now, and opens to every agent and plan', (tester) async {
    final semantics = tester.ensureSemantics();
    final now = DateTime.now();
    final plan = Plan.fromJson({
      'agent': 'claude',
      'steps': [
        {'text': 'Read the cart code', 'status': 'completed'},
        {'text': 'Sum the item prices', 'status': 'in_progress', 'active': 'Summing the item prices'},
        {'text': 'Check an empty cart', 'status': 'pending'},
        {'text': 'Old idea', 'status': 'cancelled'},
      ],
      'more': 2,
    });
    expect([plan.done, plan.total, plan.current?.active], [1, 3, 'Summing the item prices']);
    var stopped = 0;
    await tester.pumpWidget(
      wrap(
        Scaffold(
          body: SingleChildScrollView(
            child: LiveLine(
              work: [
                Work('claude', 'Running npm test', now.subtract(const Duration(minutes: 3, seconds: 10))),
                Work('gemini', 'Waiting for your approval', now.subtract(const Duration(seconds: 5))),
              ],
              plans: [plan],
              started: now.subtract(const Duration(minutes: 4)),
              onStop: () => stopped++,
            ),
          ),
        ),
      ),
    );
    expect(find.text('Running npm test'), findsOneWidget);
    expect(find.textContaining(RegExp(r'^3m 1[0-1]s$')), findsOneWidget);
    expect(find.text('Step 2 of 3: Summing the item prices'), findsOneWidget);
    expect(find.text('Check an empty cart'), findsNothing);
    expect(find.bySemanticsLabel(RegExp(r'^Claude: Running npm test, 3m 1[0-1]s, 1 more, Step 2 of 3: Summing the item prices$')), findsOneWidget);

    await tester.tap(find.text('Running npm test'));
    await tester.pump();
    expect(find.text('2 agents at work'), findsOneWidget);
    expect(find.textContaining('For 4m'), findsOneWidget);
    expect(find.textContaining('Waiting for your approval', findRichText: true), findsOneWidget);
    expect(find.bySemanticsLabel('Read the cart code, Done'), findsOneWidget);
    expect(find.bySemanticsLabel('Sum the item prices, In progress'), findsOneWidget);
    expect(find.bySemanticsLabel('Check an empty cart, To do'), findsOneWidget);
    expect(find.bySemanticsLabel('Old idea, Cancelled'), findsOneWidget);
    expect(find.text('2 more steps not shown'), findsOneWidget);
    await tester.ensureVisible(find.text('Stop the work', skipOffstage: false));
    await tester.pump();
    await tester.tap(find.text('Stop the work'));
    expect(stopped, 1);
    semantics.dispose();
  });

  test('says how long something took', () {
    expect(elapsed(const Duration(milliseconds: 400)), '<1s');
    expect(elapsed(const Duration(seconds: 59)), '59s');
    expect(elapsed(const Duration(minutes: 59, seconds: 1)), '59m 1s');
    expect(elapsed(const Duration(hours: 5, minutes: 7)), '5h 7m');
    expect(since(DateTime(2026), DateTime(2027)), '<1s');
  });

  test('a PC keeps its own name until you give it another', () {
    final c = Connection.fromJson({'host': 'h:1', 'key': 'k', 'pc': 'DESKTOP-1'})!;
    expect(c.id, isNotEmpty);
    expect(c.label, 'DESKTOP-1');
    expect(c.renamed('Studio').label, 'Studio');
    expect(Connection.fromJson(c.renamed('Studio').toJson())!.label, 'Studio');
    expect(Connection.fromJson({'host': 'h:1'}), isNull);
  });
}
