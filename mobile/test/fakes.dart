// Made-up PCs and rooms, so the screens can be tested and drawn without a PC.
import 'dart:async';

import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/models.dart';
import 'package:agent_room_remote/state.dart';

int get _now => DateTime.now().millisecondsSinceEpoch;
int _ago({int d = 0, int h = 0, int m = 0, int s = 0}) => _now - Duration(days: d, hours: h, minutes: m, seconds: s).inMilliseconds;

// Answers like a PC, from what the test put in it.
class FakeRemote extends Remote {
  FakeRemote(super.connection, this.list, [this.details = const {}]);
  List<RoomSummary> list;
  Map<String, Map<String, dynamic>> details;
  final List<String> asked = [];
  // What the PC says by itself, when the test plays that part too.
  StreamController<RemoteEvent>? line;
  Duration roomTakes = Duration.zero;
  int loads = 0;
  // An older PC app has none.
  Map<String, dynamic>? plans;
  // How messages were named, how long one takes, and why it is turned down.
  final List<String?> names = [];
  Future<void>? sendTakes;
  ApiError? sendFails;
  // How long going on with the work takes.
  Future<void>? carryOnTakes;
  // Why a question beside the chat is turned down.
  ApiError? asideFails;
  ApiError? deleteFails;
  Map<String, Map<String, dynamic>> changes = {};
  // What a new room can use. An older PC app has none.
  Map<String, dynamic>? offers;
  Map<String, Map<String, dynamic>> places = {};
  Map<String, Map<String, dynamic>> gits = {};
  final List<Map<String, dynamic>> wanted = [];
  ApiError? makeFails;
  String? startFails;
  int _loading = 0;
  int mostAtOnce = 0;
  @override
  Stream<RemoteEvent> events() => line?.stream ?? super.events();
  @override
  Future<List<RoomSummary>> rooms() async => list;
  @override
  Future<RoomDetail> room(String id) async {
    loads++;
    final detail = details[id];
    if (roomTakes > Duration.zero) {
      if (++_loading > mostAtOnce) mostAtOnce = _loading;
      await Future<void>.delayed(roomTakes);
      _loading--;
    }
    return RoomDetail.fromJson(detail ?? (throw ApiError('This room no longer exists.', status: 404)));
  }

  @override
  Future<void> send(String roomId, String text, {bool now = false, String? request}) async {
    asked.add('${now ? 'note' : 'send'} $roomId $text');
    names.add(request);
    await sendTakes;
    if (sendFails case final err?) throw err;
  }

  @override
  Future<void> aside(String roomId, String text, {String? request}) async {
    asked.add('aside $roomId $text');
    names.add(request);
    if (asideFails case final err?) throw err;
  }

  @override
  Future<Change> change(String roomId, String id) async =>
      Change.fromJson(changes[id] ?? (throw ApiError('This change is no longer in the room.', status: 404)));
  @override
  Future<Limits> limits() async {
    asked.add('limits');
    return Limits.fromJson(plans ?? (throw ApiError('Not found.', status: 404)));
  }

  @override
  Future<void> stop(String roomId) async => asked.add('stop $roomId');
  @override
  Future<void> delete(String roomId, {required bool archive}) async {
    asked.add('${archive ? 'archive' : 'delete'} $roomId');
    if (deleteFails case final err?) throw err;
    list = list.where((room) => room.id != roomId).toList();
  }

  @override
  Future<NewChoices> choices() async => NewChoices.fromJson(offers ?? (throw ApiError('Not found.', status: 404)));
  @override
  Future<FolderList> folders(String path) async =>
      FolderList.fromJson(places[path] ?? (throw ApiError('This PC doesn’t let the app look into that folder.', status: 400)));
  @override
  Future<FolderInfo> folder(String path) async => FolderInfo.fromJson(gits[path] ?? (throw ApiError('This folder is no longer on the PC.', status: 400)));
  @override
  Future<Made> make(Map<String, dynamic> wanted) async {
    this.wanted.add(wanted);
    if (makeFails case final err?) throw err;
    final made = madeRoom(workstream: wanted['workstream'] == true);
    details = {
      ...details,
      'made': {...made, 'messages': <Object>[]},
    };
    list = [RoomSummary.fromJson(made), ...list];
    return Made.fromJson({'id': 'made', 'name': 'Made here', 'problem': startFails});
  }

  // What GitHub says, by the path. An older PC app has none of it.
  Map<String, dynamic> git = {};
  // What was sent to GitHub, and why it is turned down.
  final List<(String, Map<String, dynamic>)> sent = [];
  ApiError? gitFails;
  @override
  Future<dynamic> github(String path, [Map<String, dynamic>? body]) async {
    if (body != null) sent.add((path, body));
    if (body != null && gitFails != null) throw gitFails!;
    if (!git.containsKey(path)) return body != null && path.endsWith('/act') ? <String, dynamic>{} : throw ApiError('Not found.', status: 404);
    final answer = git[path];
    return answer is Function ? answer(body) : answer;
  }

  @override
  Future<void> carryOn(String roomId) async {
    asked.add('continue $roomId');
    await carryOnTakes;
  }

  @override
  Future<void> answer(String requestId, bool approved) async => asked.add('${approved ? 'run' : 'decline'} $requestId');
}

Map<String, dynamic> madeRoom({required bool workstream}) => room('made', 'Made here', workstream: workstream);

Pc fakePc(
  AppState app,
  String name, {
  Link link = Link.connected,
  List<Map<String, dynamic>> rooms = const [],
  Map<String, Map<String, dynamic>> details = const {},
  String? problem,
}) {
  final connection = Connection(id: name, host: '100.101.5.${name.codeUnitAt(0) % 60 + 7}:47821', key: 'k', pc: name);
  final list = rooms.map(RoomSummary.fromJson).toList();
  final pc = Pc(app, connection)
    ..link = link
    ..problem = problem
    ..rooms = list
    ..roomsLoaded = link == Link.connected
    ..remote = FakeRemote(connection, list, details);
  app.pcs = [...app.pcs, pc..addListener(app.refreshScreens)];
  return pc;
}

Map<String, dynamic> room(
  String id,
  String name, {
  bool busy = false,
  bool workstream = false,
  List<Map<String, dynamic>> work = const [],
  int asking = 0,
  (int, int)? tasks,
  String preview = '',
  int? at,
}) => {
  'id': id,
  'name': name,
  'workstream': workstream,
  'busy': busy,
  'work': work,
  'asking': asking,
  if (tasks != null) 'tasks': {'done': tasks.$1, 'total': tasks.$2},
  'preview': preview,
  'updatedAt': at ?? _now,
  'clock': _now,
};

Map<String, dynamic> doing(String agent, String text, {int m = 0, int s = 5}) => {'agent': agent, 'text': text, 'since': _ago(m: m, s: s)};

final checkout = room(
  'checkout',
  'Checkout cleanup',
  busy: true,
  workstream: true,
  asking: 1,
  tasks: (2, 5),
  work: [
    doing('claude', 'Checking the cart totals', m: 1, s: 12),
    doing('chatgpt', 'Preparing edit src/format.ts', s: 24),
    doing('gemini', 'Waiting for your approval', s: 9),
  ],
);

const seedCommand = {'id': 'c1', 'roomId': 'checkout', 'providerId': 'gemini', 'command': 'npm run seed:coupons', 'cwd': r'C:\Projects\shop'};

Map<String, dynamic> checkoutDetail({bool asking = true}) => {
  ...checkout,
  'asking': asking ? 1 : 0,
  if (!asking)
    'work': [
      doing('claude', 'Checking the cart totals', m: 1, s: 12),
      doing('chatgpt', 'Preparing edit src/format.ts', s: 24),
      doing('gemini', 'Running npm test', s: 41),
    ],
  'status': 'Working',
  'started': _ago(m: 18),
  'live': {},
  'earlier': 12,
  'canContinue': false,
  'goal': 'Fix the cart total, remove the code nobody uses, and show prices in the shop\'s currency. Checkout must keep working.',
  'commands': [if (asking) seedCommand],
  'plans': [
    {
      'agent': 'claude',
      'steps': [
        {'text': 'Read the cart and price code', 'status': 'completed'},
        {'text': 'Compare the totals with real orders', 'status': 'in_progress', 'active': 'Comparing totals with real orders'},
        {'text': 'Check ChatGPT\'s currency change', 'status': 'pending'},
        {'text': 'Run the full checkout test', 'status': 'pending'},
      ],
    },
  ],
  'taskList': [
    {
      'number': 1,
      'title': 'Add up prices in the cart',
      'status': 'done',
      'agent': 'claude',
      'result': 'The total now adds prices instead of counting items. Three tests cover it.',
    },
    {'number': 2, 'title': 'Remove the unused legacy file', 'status': 'done', 'agent': 'chatgpt', 'result': 'Deleted src/legacy.ts. Nothing imported it.'},
    {'number': 3, 'title': 'Show prices in the shop\'s currency', 'status': 'doing', 'agent': 'chatgpt'},
    {'number': 4, 'title': 'Test an empty cart and a coupon', 'status': 'doing', 'agent': 'gemini'},
    {'number': 5, 'title': 'Update the checkout notes', 'status': 'todo'},
  ],
  'messages': [
    {'id': 'm1', 'role': 'user', 'content': 'Fix the cart total and show prices in the shop\'s currency.', 'timestamp': _ago(m: 18), 'steps': []},
    {
      'id': 'm2',
      'role': 'assistant',
      'agent': 'claude',
      'timestamp': _ago(m: 9),
      'content': 'Found it. The cart **counted items** instead of adding up prices, so three mugs cost 3 instead of 27.\n\n- `src/cart.ts` now adds price × quantity\n- Three new tests, all passing\n- `src/legacy.ts` was unused, so ChatGPT removed it\n\nTwo tasks are still running.',
      'steps': [
        {'agent': 'claude', 'kind': 'read', 'target': 'src/cart.ts', 'state': 'done'},
        {'agent': 'claude', 'kind': 'edit', 'target': 'src/cart.ts', 'state': 'done'},
        {'agent': 'claude', 'kind': 'command', 'target': 'npm test', 'state': 'done'},
      ],
    },
    {
      'id': 'm3',
      'role': 'assistant',
      'agent': 'chatgpt',
      'task': 'Task 3',
      'timestamp': _ago(s: 40),
      'content': '`formatPrice` always assumes dollars, so I\'m reading the currency from the shop\'s settings.',
      'steps': [
        {'agent': 'chatgpt', 'kind': 'read', 'target': 'src/settings.ts', 'state': 'done'},
        {'agent': 'chatgpt', 'kind': 'edit', 'target': 'src/format.ts', 'state': 'running'},
      ],
    },
  ],
};

final cartReview = {
  ...room('review', 'Cart review', preview: 'The rounding is right.', at: _ago(h: 3)),
  'live': {},
  'earlier': 0,
  'canContinue': true,
  'commands': [],
  'plans': [],
  'messages': [
    {'id': 'r1', 'role': 'user', 'content': 'Which currencies round differently?', 'timestamp': _ago(h: 3, m: 4), 'steps': []},
    {
      'id': 'r2',
      'role': 'assistant',
      'agent': 'gemini',
      'timestamp': _ago(h: 3),
      'steps': [],
      'content': '## Rounding\n\nMost currencies keep two decimals. These don\'t:\n\n| Currency | Decimals | 12.345 shows as |\n| --- | --- | --- |\n| Japanese yen | 0 | ¥12 |\n| Kuwaiti dinar | 3 | 12.345 |\n| Pakistani rupee | 2 | Rs 12.35 |\n\nLet the browser do it:\n\n```ts\nnew Intl.NumberFormat(locale, {\n  style: \'currency\',\n  currency,\n}).format(price);\n```\n\n1. Store prices in the smallest unit\n2. Round **once**, when showing them',
    },
  ],
};

// Three PCs: one busy and waiting for you, one busy, one off.
AppState shop() {
  final app = AppState()..loaded = true;
  final studio = fakePc(
    app,
    'Studio PC',
    rooms: [
      checkout,
      cartReview,
      room('copy', 'Landing page copy', preview: 'The shorter headline tested better with both agents.', at: _ago(h: 5)),
      room('search', 'Search rewrite', workstream: true, tasks: (6, 6), at: _ago(d: 1)),
      room('login', 'Login page', preview: 'The reset link works again.', at: _ago(d: 2)),
      room('icons', 'New icons', preview: 'Drew the six you asked for.', at: _ago(d: 4)),
    ],
    details: {'checkout': checkoutDetail(), 'review': cartReview},
  );
  studio.approvals['c1'] = CommandRequest.fromJson(seedCommand);
  fakePc(
    app,
    'Office PC',
    rooms: [
      room('invoices', 'Invoice export', busy: true, work: [doing('chatgpt', 'Running npm test', m: 3, s: 40)]),
      room('emails', 'Order emails', workstream: true, tasks: (3, 8), at: _ago(m: 25)),
      room('stock', 'Stock sync', preview: 'It now waits for the warehouse to answer.', at: _ago(h: 20)),
    ],
  );
  fakePc(app, 'Laptop', link: Link.offline, problem: 'The PC did not answer. Check that it is on, and that Tailscale is on, on this phone and on the PC.');
  return app;
}
