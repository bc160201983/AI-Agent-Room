import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/main.dart';
import 'package:agent_room_remote/models.dart';
import 'package:agent_room_remote/screens/pair.dart';
import 'package:agent_room_remote/screens/room.dart';
import 'package:agent_room_remote/screens/rooms.dart';
import 'package:agent_room_remote/state.dart';
import 'package:agent_room_remote/ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

Widget wrap(Widget child) => MaterialApp(theme: appTheme(), home: child);

void main() {
  testWidgets('the pairing screen explains what to do on the PC', (tester) async {
    final app = AppState()..loaded = true;
    await tester.pumpWidget(wrap(PairScreen(app: app)));
    expect(find.text('PC address'), findsOneWidget);
    expect(find.text('Pairing code'), findsOneWidget);
    expect(find.textContaining('Let phones and other PCs connect'), findsOneWidget);
    await tester.scrollUntilVisible(find.text('Pair'), 200, scrollable: find.byType(Scrollable).first);
    await tester.tap(find.text('Pair'));
    await tester.pump();
    expect(find.text('Enter the address shown on the PC.'), findsOneWidget);
  });

  testWidgets('the room list shows each agent, approvals and task progress', (tester) async {
    final app = AppState()
      ..loaded = true
      ..connection = Connection(host: 'pc:47821', key: 'k', pc: 'Workstation')
      ..link = Link.connected
      ..roomsLoaded = true
      ..rooms = [
        RoomSummary.fromJson({
          'id': 'w', 'name': 'Release 2.0', 'workstream': true, 'busy': true, 'asking': 1, 'updatedAt': DateTime.now().millisecondsSinceEpoch,
          'clock': DateTime.now().millisecondsSinceEpoch,
          'work': [{'agent': 'claude', 'text': 'Reading src/app.ts', 'since': DateTime.now().millisecondsSinceEpoch - 75000}, {'agent': 'chatgpt', 'text': 'Working on TASK-2'}],
          'tasks': {'done': 1, 'total': 3}, 'preview': '',
        }),
        RoomSummary.fromJson({'id': 'r', 'name': 'Login page', 'workstream': false, 'busy': false, 'asking': 0, 'updatedAt': 0, 'work': [], 'preview': 'Fixed it.'}),
      ];
    app.approvals['c'] = CommandRequest(id: 'c', roomId: 'w', agent: 'gemini', command: 'npm test', cwd: 'C:/project');
    await tester.pumpWidget(wrap(RoomsScreen(app: app)));
    expect(find.text('Connected to Workstation'), findsOneWidget);
    expect(find.text('Release 2.0'), findsOneWidget);
    expect(find.text('Reading src/app.ts'), findsOneWidget);
    expect(find.text('Working on TASK-2'), findsOneWidget);
    expect(find.textContaining(RegExp(r'^1m 1[5-6]s$')), findsOneWidget);
    expect(find.text('1 of 3 tasks'), findsOneWidget);
    expect(find.text('1 command waiting for approval'), findsOneWidget);
    expect(find.text('Gemini wants to run a command in Room'), findsOneWidget);
    expect(find.text('npm test'), findsOneWidget);
    expect(find.text('Fixed it.'), findsOneWidget);
  });

  testWidgets('the app opens on the pairing screen when no PC is paired', (tester) async {
    final app = AppState()..loaded = true;
    await tester.pumpWidget(AgentRoomApp(app: app));
    expect(find.byType(PairScreen), findsOneWidget);
  });

  test('reads a room from the PC', () {
    final room = RoomDetail.fromJson({
      'id': 'w', 'name': 'Release', 'workstream': true, 'busy': false, 'asking': 0, 'updatedAt': 1, 'work': [], 'preview': '',
      'live': {}, 'goal': 'Ship it', 'earlier': 3, 'canContinue': true, 'commands': [],
      'taskList': [{'number': 2, 'title': 'Build', 'status': 'todo', 'stoppedPartway': true}],
      'messages': [{'id': 'm', 'role': 'assistant', 'agent': 'claude', 'task': 'TASK-2 Build', 'content': 'Half done', 'timestamp': 5,
        'steps': [{'agent': 'claude', 'kind': 'command', 'target': 'npm run build', 'state': 'running'}], 'notes': ['Hurry']}],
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
      'id': 'w', 'name': 'Release', 'workstream': false, 'busy': true, 'asking': 0, 'updatedAt': 1, 'preview': '', 'clock': pc,
      'work': [{'agent': 'claude', 'text': 'Running npm test', 'since': pc - 65000}], 'started': pc - 200000,
      'live': {}, 'earlier': 0, 'canContinue': false, 'commands': [], 'messages': [],
    });
    expect(DateTime.now().difference(room.work.single.since!).inSeconds, inInclusiveRange(65, 66));
    expect(DateTime.now().difference(room.started!).inSeconds, inInclusiveRange(200, 201));
    // An older PC that sends no times still shows the line, without a timer.
    expect(Work.fromJson({'agent': 'claude', 'text': 'Thinking'}).since, isNull);
  });

  testWidgets('the plan shows done, in progress and waiting steps, and folds to the current step', (tester) async {
    final room = RoomDetail.fromJson({
      'id': 'r', 'name': 'Cart', 'workstream': false, 'busy': true, 'asking': 0, 'updatedAt': 1, 'preview': '', 'work': [],
      'live': {}, 'earlier': 0, 'canContinue': false, 'commands': [], 'messages': [],
      'plans': [{'agent': 'claude', 'steps': [
        {'text': 'Read the cart code', 'status': 'completed'},
        {'text': 'Sum the item prices', 'status': 'in_progress', 'active': 'Summing the item prices'},
        {'text': 'Check an empty cart', 'status': 'pending'},
        {'text': 'Old idea', 'status': 'cancelled'},
      ], 'more': 2}],
    });
    final plan = room.plans.single;
    expect([plan.done, plan.total, plan.current?.active], [1, 3, 'Summing the item prices']);
    await tester.pumpWidget(wrap(Scaffold(body: Column(children: [PlanCard(plan: plan)]))));
    expect(find.text('Plan'), findsOneWidget);
    expect(find.text('1/3'), findsOneWidget);
    expect(find.text('2 more steps not shown'), findsOneWidget);
    expect(find.bySemanticsLabel('Read the cart code, Done'), findsOneWidget);
    expect(find.bySemanticsLabel('Sum the item prices, In progress'), findsOneWidget);
    expect(find.bySemanticsLabel('Check an empty cart, To do'), findsOneWidget);
    expect(find.bySemanticsLabel('Old idea, Cancelled'), findsOneWidget);
    expect(find.byType(CircularProgressIndicator), findsOneWidget);

    await tester.tap(find.text('Plan'));
    await tester.pump();
    expect(find.text('Read the cart code'), findsNothing);
    expect(find.text('Summing the item prices'), findsOneWidget);
    // A room with no plan, or an idle one, shows none.
    expect(RoomDetail.fromJson({'id': 'r', 'name': 'x', 'busy': false, 'updatedAt': 1, 'work': [], 'messages': []}).plans, isEmpty);
  });

  testWidgets('the live line says what is happening now, for how long, and opens to every agent', (tester) async {
    final now = DateTime.now();
    await tester.pumpWidget(wrap(Scaffold(
      body: LiveLine(
        work: [
          Work('gemini', 'Waiting for your approval', now.subtract(const Duration(seconds: 5))),
          Work('claude', 'Running npm test', now.subtract(const Duration(minutes: 3, seconds: 10))),
        ],
        live: {'claude': 'All 12 tests passed'},
        started: now.subtract(const Duration(minutes: 4)),
        status: 'Claude (Builder) · step 4/30',
      ),
    )));
    expect(find.text('Waiting for your approval'), findsOneWidget);
    expect(find.textContaining(RegExp(r'^[5-6]s$')), findsOneWidget);
    expect(find.text('+1 agent'), findsOneWidget);
    expect(find.text('Running npm test'), findsNothing);

    await tester.tap(find.text('Waiting for your approval'));
    await tester.pump();
    expect(find.text('Running npm test'), findsOneWidget);
    expect(find.textContaining(RegExp(r'^3m 1[0-1]s$')), findsOneWidget);
    expect(find.text('Claude: All 12 tests passed'), findsOneWidget);
    expect(find.textContaining('Working for 4m'), findsOneWidget);

    expect(find.bySemanticsLabel(RegExp(r'^Waiting for your approval, [5-6]s, 1 more$')), findsOneWidget);
    await tester.tap(find.text('Waiting for your approval').first);
    await tester.pump();
    expect(find.text('Running npm test'), findsNothing);
  });
}
