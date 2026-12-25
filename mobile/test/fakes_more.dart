// The same made-up shop, with everything a newer PC app sends: the side chat, details of each task, changes and use.
import 'package:agent_room_remote/state.dart';

import 'fakes.dart';

int _ago(int minutes) => DateTime.now().subtract(Duration(minutes: minutes)).millisecondsSinceEpoch;
int _ahead(int minutes) => DateTime.now().add(Duration(minutes: minutes)).millisecondsSinceEpoch;

final sideChat = {
  'agent': 'claude',
  'answering': false,
  'messages': [
    {'id': 's1', 'role': 'user', 'content': 'Is anything stuck or risky?', 'timestamp': _ago(6)},
    {
      'id': 's2',
      'role': 'assistant',
      'timestamp': _ago(6),
      'content': 'One thing. **Task 6** is blocked: the payment test needs a key that isn\'t on this PC.\n\nThe rest is safe. The new totals match 40 old orders, and nothing outside the cart changed.',
    },
    {'id': 's3', 'role': 'user', 'content': 'Skip task 6 and let Gemini write the notes.', 'timestamp': _ago(2), 'passed': 'read'},
    {'id': 's4', 'role': 'assistant', 'timestamp': _ago(1), 'content': 'Passed on. Task 6 is dropped at the next step, and Gemini gets task 7.'},
  ],
};

final fullTasks = [
  {
    'number': 1,
    'title': 'Add up prices in the cart',
    'status': 'done',
    'agent': 'claude',
    'result': 'The total now adds price × quantity instead of counting items. Three new tests cover it.',
    'gate': 'Approved by ChatGPT',
    'tookMs': 522000,
    'tokens': 184200,
    'usd': 0,
    'details': 'Find why three mugs cost 3 instead of 27. Fix `src/cart.ts` and cover it with tests.',
    'proof': [
      {'kind': 'command', 'text': 'npm test passed, 48 tests'},
      {'kind': 'review', 'text': 'ChatGPT read the change and approved it'},
      {'kind': 'read', 'text': 'Compared with 40 old orders'},
    ],
  },
  {
    'number': 2,
    'title': 'Remove the unused legacy file',
    'status': 'done',
    'agent': 'chatgpt',
    'result': 'Deleted src/legacy.ts. Nothing imported it.',
    'gate': 'Check passed',
    'tookMs': 96000,
    'tokens': 41000,
  },
  {
    'number': 3,
    'title': 'Show prices in the shop\'s currency',
    'status': 'doing',
    'agent': 'chatgpt',
    'details': 'Read the currency from the shop\'s settings.',
  },
  {'number': 4, 'title': 'Test an empty cart and a coupon', 'status': 'doing', 'agent': 'gemini', 'details': 'Both should end at zero, never below.'},
  {
    'number': 5,
    'title': 'Check the totals against last month\'s orders',
    'status': 'doing',
    'agent': 'claude',
    'details': 'Use the export in data/orders.csv.',
  },
  {'number': 6, 'title': 'Try a real payment', 'status': 'blocked', 'agent': 'claude', 'result': 'The payment test needs a key that isn\'t on this PC.'},
  {
    'number': 7,
    'title': 'Update the checkout notes',
    'status': 'todo',
    'after': [3, 4],
    'details': 'Say how totals and currencies work now.',
  },
  {
    'number': 8,
    'title': 'Run the full checkout test',
    'status': 'todo',
    'after': [7],
  },
];

const cartDiff = '''--- a/src/cart.ts
+++ b/src/cart.ts
@@ -12,9 +12,11 @@
 export function cartTotal(items: CartItem[]) {
-  // One for each item
-  return items.length;
+  return items.reduce(
+    (sum, item) => sum + item.price * item.quantity,
+    0,
+  );
 }
 
 export function isEmpty(items: CartItem[]) {
@@ -31,6 +33,8 @@
 export function withCoupon(total: number, coupon?: Coupon) {
   if (!coupon) return total;
-  return total - coupon.amount;
+  // A coupon never makes the total negative
+  return Math.max(0, total - coupon.amount);
 }
''';

final changes = [
  {
    'id': 'd1',
    'path': 'src/format.ts',
    'state': 'pending',
    'agent': 'chatgpt',
    'added': 18,
    'removed': 6,
    'about': 'Shows prices in the shop\'s currency instead of always dollars.',
  },
  {
    'id': 'd2',
    'path': 'src/cart.ts',
    'state': 'applied',
    'agent': 'claude',
    'added': 6,
    'removed': 3,
    'about': 'Adds up price × quantity, and keeps a coupon from making the total negative.',
  },
  {'id': 'd3', 'path': 'test/cart.test.ts', 'state': 'applied', 'agent': 'claude', 'added': 41, 'removed': 0},
  {'id': 'd4', 'path': 'src/legacy.ts', 'state': 'applied', 'agent': 'chatgpt', 'added': 0, 'removed': 87},
  {'id': 'd5', 'path': 'docs/checkout.md', 'state': 'rejected', 'agent': 'gemini', 'added': 12, 'removed': 2},
];

final overview = {
  'workedMs': 41 * 60000,
  'files': 3,
  'members': [
    {
      'agent': 'claude',
      'role': 'Orchestrator',
      'model': 'claude-opus-5-6, extra high effort\nTasks with claude-sonnet-5-6',
      'tasks': 1,
      'workedMs': 23 * 60000,
      'tokens': 812000,
    },
    {'agent': 'chatgpt', 'role': '', 'model': 'gpt-5.7, high effort', 'tasks': 1, 'workedMs': 11 * 60000, 'tokens': 436000},
    {'agent': 'gemini', 'role': '', 'model': 'gemini-3.6-pro', 'tasks': 0, 'workedMs': 7 * 60000, 'tokens': 205000},
  ],
  'changes': changes,
  'usage': {'fresh': 214000, 'cached': 1177000, 'output': 62000, 'usd': 0, 'worth': 4.12},
  'memory': [
    {
      'title': 'Key decisions',
      'items': ['Prices are kept in the smallest unit and rounded once, when shown.', 'The currency comes from the shop\'s settings, never from the browser.'],
    },
    {
      'title': 'Failed attempts',
      'items': ['Rounding each line gives totals that are off by a cent.'],
    },
    {
      'title': 'Blockers',
      'items': ['The payment test needs a key that isn\'t on this PC.'],
    },
  ],
  'setup': [
    {'name': 'Folder', 'value': r'C:\Projects\shop'},
    {'name': 'Branch', 'value': 'checkout-cleanup'},
    {'name': 'At the same time', 'value': '3 agents'},
    {'name': 'Check for each task', 'value': 'npm test'},
    {'name': 'Commands', 'value': 'Medium autonomy'},
  ],
};

Map<String, dynamic> fullDetail({Map<String, dynamic>? side, bool asking = false}) => {
  ...checkoutDetail(asking: asking),
  'tasks': {'done': 2, 'total': 8},
  'taskList': fullTasks,
  'side': side ?? sideChat,
  'overview': overview,
  'canDelete': true,
};

final plans = {
  'checking': false,
  'clock': DateTime.now().millisecondsSinceEpoch,
  'limits': [
    {'agent': 'claude', 'name': '5 hours', 'percent': 62, 'resets': _ahead(80)},
    {'agent': 'claude', 'name': 'Week', 'percent': 84, 'resetText': 'Dec 28, 3pm (Asia/Karachi)'},
    {'agent': 'chatgpt', 'name': '5 hours', 'percent': 17, 'resets': _ahead(205)},
    {'agent': 'chatgpt', 'name': 'Week', 'percent': 38, 'resets': _ahead(5 * 24 * 60)},
  ],
};

Map<String, dynamic> _model(String id, List<String> efforts, {String? name, String? own}) => {'id': id, 'name': name ?? id, 'efforts': efforts, 'own': ?own};
const _all = ['default', 'low', 'medium', 'high', 'xhigh', 'max'];

// What the Studio PC offers for a new room.
final offers = {
  'agents': [
    {
      'agent': 'claude',
      'effort': 'high',
      'models': [_model('claude-opus-5-6', _all), _model('claude-sonnet-5-6', _all), _model('claude-fable-5-2', _all)],
    },
    {
      'agent': 'chatgpt',
      'effort': 'high',
      'models': [
        _model('gpt-6.3-astra', ['default', 'low', 'medium', 'high', 'xhigh']),
        _model('default', _all),
      ],
    },
    {
      'agent': 'gemini',
      'effort': 'default',
      'models': [
        _model('gemini-4-neon-high', ['low', 'medium', 'high', 'xhigh'], name: 'gemini-4-neon', own: 'high'),
        _model('default', ['default']),
      ],
    },
  ],
  'lead': 'claude',
  'judge': 'gemini',
  'pipeline': ['claude', 'chatgpt', 'gemini'],
  'projects': [r'C:\Projects\shop', r'C:\Projects\website', r'D:\Work\invoice-export', r'C:\Projects\search'],
  'levels': [
    {'id': 'low', 'title': 'Low autonomy', 'about': 'Edits files. Asks before every command and before deleting a file.'},
    {'id': 'medium', 'title': 'Medium autonomy', 'about': 'Also deletes files and runs your tests and builds. Asks before any other command.'},
    {
      'id': 'high',
      'title': 'High autonomy',
      'about': 'Also runs most other commands. Asks before ones that look like they delete, publish or reach outside the project.',
    },
    {
      'id': 'full',
      'title': 'Full access',
      'about': 'Runs every command without asking, even ones that delete, publish or reach outside the project. Use it only for a project you can restore.',
    },
  ],
  'most': 4,
};

const gits = {
  r'C:\Projects\shop': {'repo': true, 'commits': true, 'branch': 'main', 'github': false},
  r'C:\Projects\website': {'repo': true, 'commits': true, 'branch': 'main', 'github': true},
  r'C:\Projects\search': {'repo': false, 'commits': false, 'github': false},
  r'C:\Projects\notes': {'repo': true, 'commits': false, 'branch': 'main', 'github': false},
};

Map<String, dynamic> _folder(String path, [String? name]) => {'name': name ?? path.split(r'\').last, 'path': path};
final places = {
  '': {
    'path': '',
    'folders': [_folder(r'C:\Users\sam', 'Home'), _folder(r'C:\Users\sam\Documents', 'Documents'), _folder(r'C:\', r'C:\'), _folder(r'D:\', r'D:\')],
  },
  r'C:\': {
    'path': r'C:\',
    'folders': [_folder(r'C:\Projects'), _folder(r'C:\Users')],
  },
  r'C:\Projects': {
    'path': r'C:\Projects',
    'parent': r'C:\',
    'folders': [
      for (final name in [
        'api',
        'blog',
        'design-system',
        'invoice-export',
        'landing',
        'notes',
        'playground',
        'reports',
        'scripts',
        'search',
        'shop',
        'website',
      ])
        _folder('C:\\Projects\\$name'),
    ],
    'more': 3,
  },
  r'C:\Projects\notes': {'path': r'C:\Projects\notes', 'parent': r'C:\Projects', 'folders': <Object>[]},
};

// The shop with PCs that can start work from the phone.
FakeRemote withNew(Pc pc) => (pc.remote! as FakeRemote)
  ..offers = offers
  ..places = places
  ..gits = gits
  ..plans = {
    'limits': [
      {'agent': 'chatgpt', 'name': 'Week', 'percent': 93},
      {'agent': 'chatgpt', 'name': '5 hours', 'percent': 81},
      {'agent': 'claude', 'name': 'Week', 'percent': 64},
    ],
  };

// A room where nobody works right now.
Map<String, dynamic> quietDetail(String id, String name, {bool talk = false}) => {
  ...room(id, name, at: DateTime.now().subtract(const Duration(hours: 5)).millisecondsSinceEpoch),
  'messages': <Object>[],
  'commands': <Object>[],
  'plans': <Object>[],
  'live': <String, Object>{},
  'canDelete': true,
  'side': sideChat,
  'overview': {
    'workedMs': (talk ? 12 : 27) * 60000,
    'files': talk ? 0 : 6,
    'members': [
      {'agent': 'claude', 'role': 'Leads', 'model': 'claude-opus-5-6, high effort', 'tasks': 0, 'workedMs': 8 * 60000, 'tokens': talk ? 61000 : 344000},
      {'agent': 'chatgpt', 'role': '', 'model': 'gpt-6.3-astra, high effort', 'tasks': 0, 'workedMs': 4 * 60000, 'tokens': talk ? 25000 : 128000},
    ],
    'changes': <Object>[],
    'usage': {'fresh': talk ? 20000 : 90000, 'cached': talk ? 60000 : 360000, 'output': talk ? 6000 : 22000, 'usd': 0, 'worth': 0.4},
    'memory': <Object>[],
  },
};
