// A made-up project on GitHub, as a PC tells about it, and a PC that does what the app asks.
import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/github.dart' show ProjectLine;
import 'package:agent_room_remote/state.dart';

import 'fakes.dart';
import 'fakes_more.dart';

const repo = 'maker/GoW-Ascension-Recomp';

int _ago({int d = 0, int h = 0}) => DateTime.now().subtract(Duration(days: d, hours: h)).millisecondsSinceEpoch;

const labels = [
  {'name': 'bug', 'color': 'd73a4a'},
  {'name': 'enhancement', 'color': 'a2eeef'},
  {'name': 'duplicate', 'color': 'cfd3d7'},
  {'name': 'question', 'color': 'd876e3'},
];

Map<String, dynamic> _issue(int number, String title, String by, {int d = 0, int h = 0, int comments = 0, List<int> tags = const []}) => {
  'number': number,
  'title': title,
  'by': by,
  'at': _ago(d: d, h: h),
  'open': true,
  'labels': [for (final tag in tags) labels[tag]],
  'comments': comments,
  'last': _ago(d: d, h: h),
  'lastBy': by,
};

List<Map<String, dynamic>> _issues() => [
  _issue(74, 'Sudden audio cutout issue', 'otto-k', h: 4),
  _issue(73, 'FPS problem', 'lena', h: 13, comments: 1),
  _issue(72, 'can you add fsr4 plz ?', 'sami', d: 2),
  _issue(71, 'Compatibility with the Asian version', 'kai-1028', d: 3),
  _issue(70, 'Kratos shines', 'mina', d: 4, comments: 1),
  _issue(69, 'DS4 and DualSense no vibration on BT', 'tarik', d: 4, comments: 1),
  _issue(68, 'Portable mode is possible?', 'arno', d: 5, comments: 1),
  _issue(67, '0.5.1 version', 'leo-m', d: 5),
  _issue(65, 'Harbor of Kirra FPS drops', 'nadia-b', d: 7),
  _issue(64, 'Grab issue', 'nadia-b', d: 9),
  _issue(63, 'Kratos dies during cutscene', 'nadia-b', d: 10, tags: [0]),
];

const pullOf63 = {
  'number': 75,
  'title': 'Keep Kratos alive in the mirror cutscene',
  'by': 'maker',
  'at': 1766600000000,
  'open': true,
  'merged': false,
  'draft': false,
  'branch': 'fix/63-kratos-dies',
  'base': 'main',
  'checks': 'passed',
  'comments': 0,
  'last': 1766600000000,
  'lastBy': 'maker',
};

const head = '0123456789abcdef0123456789abcdef01234567';

Map<String, dynamic> release(
  String tag,
  String name,
  int daysAgo, {
  int downloads = 0,
  bool pre = false,
  bool latest = false,
  bool draft = false,
  List<Map<String, dynamic>> files = const [],
  String body = '',
}) => {
  'tag': tag,
  'name': name,
  'at': _ago(d: daysAgo),
  'draft': draft,
  'pre': pre,
  'latest': latest,
  'downloads': downloads,
  'files': files,
  'url': 'https://github.com/$repo/releases/tag/$tag',
  'body': body,
};

// What an agent suggested for 41 issues.
Map<String, dynamic> sorting() => {
  'by': 'claude',
  'at': _ago(h: 1),
  'read': 41,
  'rows': <Map<String, dynamic>>[
    {
      'number': 74,
      'title': 'Sudden audio cutout issue',
      'label': 'bug',
      'why': 'Looks like #57 and #60.',
      'reply': 'Thanks. Which audio device do you use?',
      'on': true,
    },
    {'number': 72, 'title': 'can you add fsr4 plz ?', 'label': 'enhancement', 'why': 'Asks for FSR 4.', 'on': true},
    {
      'number': 71,
      'title': 'Compatibility with the Asian version',
      'label': 'duplicate',
      'of': 12,
      'why': 'Same as #12.',
      'reply': 'This is known, please follow #12.',
      'on': true,
    },
    {'number': 69, 'title': 'DS4 and DualSense no vibration on BT', 'label': 'bug', 'why': 'No vibration over Bluetooth.', 'on': true},
    {
      'number': 67,
      'title': '0.5.1 version',
      'label': 'question',
      'why': 'Says too little. The reply asks for details.',
      'reply': 'What happens when you start it?',
      'on': false,
    },
    {'number': 65, 'title': 'Harbor of Kirra FPS drops', 'label': 'bug', 'why': 'Slow in the Harbor of Kirra.', 'on': true},
  ],
};

Map<String, dynamic> nextRelease() => {
  'tag': 'v0.5.2',
  'title': 'v0.5.2: The mirror cutscene and Bluetooth vibration',
  'from': 'main',
  'notes': '- Kratos lives through the mirror cutscene\n- DualSense vibrates over Bluetooth',
  'by': 'claude',
  'since': 'the 2 merged pull requests since v0.5.1',
  'files': [r'C:\build\GoW-Ascension-Windows.zip', r'C:\build\GoW-Ascension-Linux.zip', r'C:\build\GoW-Launcher.exe'],
  'pre': true,
};

// One PC's side of the project. It keeps what the app sends and changes the page as the PC would.
class FakeHub {
  FakeHub(this.pc, {this.name = repo}) {
    pc.github = true;
    remote.git = {
      ...remote.git,
      '/github': (_) => {
        'there': true,
        'projects': [if (followed) line()],
      },
      '/github/choices': [
        {'repo': 'maker/AI-Agent-Room', 'about': 'Agents that work together', 'private': true},
        {'repo': 'maker/dotfiles', 'about': '', 'private': false},
      ],
      '/github/follow': (dynamic body) {
        followed = true;
        return {'repo': name};
      },
      '/github/$name': (_) => followed ? page() : throw ApiError('This project isn’t in the app any more.', status: 409),
      '/github/$name/act': act,
      '/github/$name/find': (dynamic body) => [
        {..._issue(12, 'Asian version crashes', 'kai-1028', d: 60), 'open': false, 'reason': 'not_planned'},
      ],
      '/github/$name/issues/63': (_) => issue63,
      '/github/$name/issues/63/brief': {
        'repo': name,
        'number': 63,
        'name': 'Kratos dies during cutscene',
        'goal': 'Solve issue #63 of $name: Kratos dies during cutscene',
        'branch': 'fix/63-kratos-dies-during-cutscene',
        'folder': r'C:\Projects\shop',
      },
      '/github/$name/pulls/75': (_) => pull75,
      '/github/$name/pulls/75/changes': [
        {
          'path': 'src/patches/cutscene.cpp',
          'status': 'modified',
          'added': 2,
          'removed': 1,
          'patch': '@@ -10,3 +10,4 @@ void check()\n   auto kratos = player();\n-  if (kratos.y < floor) die();\n+  if (!scene.placed(kratos)) return;\n+  if (kratos.y < floor) die();\n }',
          'cut': true,
        },
        {'path': 'art/mirror.png', 'status': 'added', 'added': 0, 'removed': 0, 'patch': '', 'cut': false},
      ],
      '/github/$name/pulls/75/wanted': (dynamic body) => {
        'text': 'Pull request #75 (Keep Kratos alive in the mirror cutscene) needs changes before it can be merged:\n\n${body['text']}',
      },
    };
    pc.projects = [ProjectLine.fromJson(line())];
  }

  final Pc pc;
  final String name;
  bool followed = true;
  FakeRemote get remote => pc.remote! as FakeRemote;
  // What the app asked to be done.
  List<Map<String, dynamic>> get acts => [
    for (final (path, body) in remote.sent)
      if (path.endsWith('/act')) body['act'] as Map<String, dynamic>,
  ];
  List<Map<String, dynamic>> did(String what) => [
    for (final act in acts)
      if (act['do'] == what) act,
  ];

  int news = 2;
  bool mayWrite = true;
  List<Map<String, dynamic>> issues = _issues();
  List<Map<String, dynamic>> pulls = [pullOf63];
  int issueCount = 41;
  Map<String, dynamic> replies = {};
  Map<String, dynamic>? sort;
  Map<String, dynamic>? next;
  List<int?> sizes = const [646000000, 520000, 480000];
  List<String> jobs = [];
  Map<String, String> failed = {};
  List<Map<String, dynamic>> rooms = [];
  List<String> writers = ['claude', 'chatgpt'];
  List<Map<String, dynamic>> releases = [
    release('v0.5.1', 'v0.5.1: launcher fix for PLAY and the shader build', 6, downloads: 3725, pre: true),
    release('v0.5.0', 'v0.5.0 - multi-core boost, shader prebuild', 7, downloads: 758, pre: true),
    release('v0.2.2', 'v0.2.2 Xbox and keyboard button icons', 14, downloads: 8132, latest: true),
    release('v0.2.1', 'Intel crash fix, private matches', 22, downloads: 7168),
    release('v0.2.0', 'v0.2.0: big performance update, 120 FPS', 33, downloads: 13025),
    release('v0.1.35', 'v0.1.35: real save dates, MP freeze fix', 37),
  ];

  late Map<String, dynamic> issue63 = {
    ...issues.firstWhere((issue) => issue['number'] == 63),
    'url': 'https://github.com/$name/issues/63',
    'body':
        'Kratos dies every time in the scene with the mirror, shortly before the last fight. The picture shakes a little as he walks to '
        'the mirror, and then the game is over. Starting again doesn\'t help, and neither does loading the chapter from the '
        'menu. I play with the newest update of the game. It began with version 0.2.1 and is still there '
        'in 0.2.2.',
    'said': <Map<String, dynamic>>[],
    'earlier': 0,
  };

  late Map<String, dynamic> pull75 = {
    ...pullOf63,
    'url': 'https://github.com/$name/pull/75',
    'body':
        'The scene moved Kratos below the floor for one frame above 60 FPS, and the fall check ended the game. The check now waits '
        'until the scene has placed him.',
    'head': head,
    'fit': 'clean',
    'added': 44,
    'removed': 7,
    'count': 3,
    'files': <Map<String, dynamic>>[],
    'parts': [
      {'name': 'Build for Windows', 'state': 'passed'},
    ],
    'reviews': [
      {'by': 'careful-reader', 'at': 1766600000000, 'state': 'approved', 'body': ''},
    ],
    'fixes': [
      {'number': 63, 'title': 'Kratos dies during cutscene'},
    ],
    'said': <Map<String, dynamic>>[],
    'earlier': 0,
  };

  Map<String, dynamic> line() => {'repo': name, 'name': name.split('/').last, 'issues': issueCount, 'pulls': pulls.length, 'news': news, 'loading': false};

  Map<String, dynamic> page() => {
    ...line(),
    'overview': {
      'me': 'maker',
      'about': 'A recompilation',
      'url': 'https://github.com/$name',
      'private': false,
      'mayWrite': mayWrite,
      'branch': 'main',
      'branches': ['main', 'fix/63-kratos-dies', 'vulkan'],
      'stars': 900,
      'forks': 40,
      'ways': ['squash', 'merge'],
      'labels': labels,
      'issues': issues,
      'issueCount': issueCount,
      'pulls': pulls,
      'pullCount': pulls.length,
      'releases': releases,
      'at': _ago(h: 1),
    },
    'replies': replies,
    'sort': ?sort,
    'release': ?next,
    'sizes': next == null ? const <int>[] : sizes,
    'jobs': jobs,
    'failed': failed,
    'rooms': rooms,
    'writers': writers,
  };

  Map<String, dynamic> act(dynamic body) {
    final act = Map<String, dynamic>.from((body as Map)['act'] as Map);
    final number = act['number'];
    switch (act['do']) {
      case 'seen':
        news = 0;
      case 'unfollow':
        followed = false;
      case 'comment':
        replies.remove('$number');
        final said = number == 63 ? issue63 : pull75;
        (said['said'] as List).add(<String, dynamic>{'by': 'maker', 'at': _ago(), 'body': act['text']});
      case 'write':
        jobs = ['reply-$number'];
      case 'keepReply':
        replies['$number'] = {'text': act['text']};
      case 'dropReply':
        replies.remove('$number');
      case 'label':
        issue63 = {
          ...issue63,
          'labels': [
            for (final label in labels)
              if ((act['labels'] as List).contains(label['name'])) label,
          ],
        };
      case 'close':
        issue63 = {...issue63, 'open': false, 'reason': act['reason']};
      case 'reopen':
        issue63 = {...issue63, 'open': true};
      case 'sort':
        jobs = ['sort'];
      case 'tick':
        for (final row in sort!['rows'] as List) {
          if ((act['numbers'] as List).contains(row['number'])) row['on'] = act['on'];
        }
      case 'reword':
        for (final row in sort!['rows'] as List) {
          if (row['number'] == number) row['reply'] = act['text'];
        }
      case 'apply':
        jobs = ['apply'];
      case 'dropSort':
        sort = null;
      case 'merge':
        pull75 = {...pull75, 'open': false, 'merged': true};
      case 'closePull':
        pull75 = {...pull75, 'open': false};
      case 'keepRelease':
        final given = act['release'];
        next = given == null ? {...nextRelease(), 'notes': '', 'files': <String>[], 'by': null, 'since': null} : {...?next, ...given as Map<String, dynamic>};
      case 'dropRelease':
        next = null;
      case 'notes':
        jobs = ['notes'];
      case 'release':
        jobs = ['release'];
      case 'stop':
        jobs = [];
      case 'newIssue' || 'newPull':
        return {'number': act['do'] == 'newIssue' ? 63 : 75};
    }
    return {};
  }

  // The PC did something by itself, and tells it.
  Future<void> moved(void Function() change) {
    change();
    return pc.desk(name).load();
  }
}

// What a PC says about the folder of a room that has no place on GitHub yet.
Map<String, dynamic> firstOfShop() => {
  'me': 'maker',
  'name': 'shop',
  'folder': r'C:\Projects\shop',
  'part': false,
  'branch': 'main',
  'commits': 0,
  'files': 48,
  'bytes': 1258291,
  'waiting': 0,
  'leftOut': [
    {'name': '.env', 'why': 'private'},
    {'name': 'keys/payment.pem', 'why': 'private'},
    {'name': 'node_modules', 'why': 'packages'},
  ],
  'more': 0,
};

// Rooms that aren't on GitHub, on a PC that can connect them and make new projects. What was asked is in `sent`.
void withRooms(FakeHub hub) {
  hub.pc.creates = true;
  final remote = hub.remote;
  final all = {
    'talk': {...quietDetail('talk', 'Launcher questions', talk: true)},
    'shop': {...quietDetail('shop', 'Shop website')},
  };
  remote.details = {...remote.details, ...all};
  final Map<String, String> made = {};
  Map<String, dynamic> line(String repo) => {'repo': repo, 'name': repo.split('/').last, 'issues': 0, 'pulls': 0, 'news': 0, 'loading': false};
  void belongs(String room, String? repo) => all[room]!['github'] = repo;
  remote.git = {
    ...remote.git,
    '/github': (_) => {
      'there': true,
      'creates': true,
      'projects': [hub.line(), for (final repo in made.values.toSet()) line(repo)],
    },
    '/github/first': {'me': 'maker', 'name': '', 'branch': '', 'commits': 0, 'files': 0, 'bytes': 0, 'waiting': 0, 'leftOut': <Object>[], 'more': 0},
    '/github/create': (dynamic body) => {'repo': made['alone'] = 'maker/${body['name']}', 'problem': null},
    for (final room in all.keys) ...{
      '/rooms/$room/github': (_) => {
        'repo': all[room]!['github'],
        'followed': true,
        'byHand': room == 'talk',
        'base': 'main',
        'uncommitted': 0,
        'canMake': false,
        'open': [
          if (room == 'talk')
            for (var i = 0; i < 41; i++) {'number': 74 - i, 'title': 'Issue ${74 - i}'},
        ],
      },
      '/rooms/$room/github/connect': (dynamic body) {
        belongs(room, body['repo'] as String?);
        return {'repo': body['repo']};
      },
      '/rooms/$room/github/first': (_) => firstOfShop(),
      '/rooms/$room/github/create': (dynamic body) {
        belongs(room, made[room] = 'maker/${body['name']}');
        return {'repo': made[room], 'problem': null};
      },
    },
  };
}

// The same room as in the other pictures, which works on the issue.
AppState project() {
  final app = AppState()..loaded = true;
  fakePc(
    app,
    'Studio PC',
    rooms: [
      room(
        'kratos',
        'Kratos dies during cutscene',
        busy: true,
        workstream: true,
        tasks: (1, 3),
        work: [doing('claude', 'Reading ascension_patches.cpp', m: 1, s: 12), doing('chatgpt', 'Checking the fall timer', s: 24)],
      ),
      room('old', 'Launcher questions', preview: 'The launcher keeps the last folder now.', at: _ago(h: 5)),
    ],
  );
  fakePc(
    app,
    'Office PC',
    rooms: [room('stock', 'Shader ideas', preview: 'Build them while the menu is open.', at: _ago(h: 20))],
  );
  fakePc(app, 'Laptop', link: Link.offline, problem: 'The PC did not answer.');
  return app;
}

const kratosRoom = {'room': 'kratos', 'name': 'Kratos dies during cutscene', 'workstream': true, 'issue': 63};
