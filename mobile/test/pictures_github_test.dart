// Draws the pages about GitHub with a made-up project. Set PHONE_PICTURES to a folder to run it.
import 'dart:io';
import 'dart:ui' as ui;

import 'package:agent_room_remote/models.dart';
import 'package:agent_room_remote/screens/github.dart';
import 'package:agent_room_remote/screens/github_connect.dart';
import 'package:agent_room_remote/screens/github_issue.dart';
import 'package:agent_room_remote/screens/github_pull.dart';
import 'package:agent_room_remote/screens/github_release.dart';
import 'package:agent_room_remote/screens/github_sort.dart';
import 'package:agent_room_remote/screens/home.dart';
import 'package:agent_room_remote/screens/room.dart';
import 'package:agent_room_remote/state.dart';
import 'package:agent_room_remote/ui.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fakes_github.dart';
import 'fakes_more.dart';

Future<void> _font(String family, String file) async {
  if (!File(file).existsSync()) return;
  final bytes = File(file).readAsBytesSync();
  await (FontLoader(family)..addFont(Future.value(ByteData.sublistView(bytes)))).load();
}

void main() {
  final folder = Platform.environment['PHONE_PICTURES'];
  final skip = folder == null;

  setUpAll(() async {
    if (skip) return;
    final flutter = Platform.environment['FLUTTER_ROOT'] ?? '';
    await _font('Inter', 'fonts/InterVariable.ttf');
    await _font('MaterialIcons', '$flutter/bin/cache/artifacts/material_fonts/materialicons-regular.otf');
    await _font('monospace', Platform.environment['PHONE_CODE_FONT'] ?? r'C:\Windows\Fonts\CascadiaMono.ttf');
  });

  Future<void> settle(WidgetTester tester) async {
    for (var i = 0; i < 12; i++) {
      await tester.pump(const Duration(milliseconds: 60));
    }
  }

  // One page, and what is tapped before it is drawn.
  Future<void> draw(WidgetTester tester, String name, AppState app, Widget page, {Future<void> Function()? then}) async {
    tester.view
      ..physicalSize = const Size(412, 892) * 2.5
      ..devicePixelRatio = 2.5
      ..padding = const FakeViewPadding(top: 34 * 2.5, bottom: 20 * 2.5)
      ..viewPadding = const FakeViewPadding(top: 34 * 2.5, bottom: 20 * 2.5);
    addTearDown(tester.view.reset);
    final key = GlobalKey();
    await tester.pumpWidget(
      RepaintBoundary(
        key: key,
        child: MaterialApp(debugShowCheckedModeBanner: false, theme: appTheme(), home: const Scaffold()),
      ),
    );
    tester.state<NavigatorState>(find.byType(Navigator)).push(MaterialPageRoute<void>(builder: (_) => page));
    await settle(tester);
    if (then != null) {
      await then();
      await settle(tester);
    }
    await tester.runAsync(() async {
      final image = await (key.currentContext!.findRenderObject()! as RenderRepaintBoundary).toImage(pixelRatio: 2.5);
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      File('$folder/$name.png').writeAsBytesSync(bytes!.buffer.asUint8List());
    });
    await tester.pumpWidget(const SizedBox());
  }

  testWidgets('home, issues, one issue and its sorting', (tester) async {
    var app = project();
    FakeHub(app.pcs.first);
    await draw(tester, 'gh-home', app, HomeScreen(app: app));
    await draw(tester, 'gh-project', app, ProjectScreen(desk: app.pcs.first.desk(repo)));

    app = project();
    FakeHub(app.pcs.first).replies = {
      '63': {'text': 'Thanks for the clear report. Which FPS cap do you play with, and does it still happen in 0.5.1?', 'by': 'claude'},
    };
    await draw(tester, 'gh-issue', app, IssueScreen(desk: app.pcs.first.desk(repo), number: 63));

    app = project();
    FakeHub(app.pcs.first).sort = sorting();
    await draw(tester, 'gh-sort', app, SortScreen(desk: app.pcs.first.desk(repo)));
    await draw(tester, 'gh-sort-apply', app, SortScreen(desk: app.pcs.first.desk(repo)), then: () => tester.tap(find.textContaining('Apply the')));
  }, skip: skip);

  testWidgets('pull request and releases', (tester) async {
    var app = project();
    FakeHub(app.pcs.first).rooms = [kratosRoom];
    final desk = app.pcs.first.desk(repo);
    await draw(tester, 'gh-pull', app, PullScreen(desk: desk, number: 75));
    await draw(tester, 'gh-pull-merge', app, PullScreen(desk: desk, number: 75), then: () => tester.tap(find.text('Merge into main')));

    app = project();
    FakeHub(app.pcs.first).next = nextRelease();
    await draw(tester, 'gh-releases', app, ProjectScreen(desk: app.pcs.first.desk(repo), part: 2));
    await draw(
      tester,
      'gh-publish',
      app,
      ProjectScreen(desk: app.pcs.first.desk(repo), part: 2),
      then: () => tester.tap(find.text('v0.5.2 is ready to publish')),
    );
    await draw(tester, 'gh-release-form', app, ReleaseForm(desk: app.pcs.first.desk(repo)));
  }, skip: skip);

  testWidgets('what GitHub has to do with a room', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first)..rooms = [kratosRoom];
    hub.remote
      ..details = {
        'kratos': {...fullDetail(), 'id': 'kratos', 'name': 'Kratos dies during cutscene', 'github': repo},
      }
      ..git['/rooms/kratos/github'] = {
        'repo': repo,
        'followed': true,
        'issue': hub.issue63,
        'branch': 'fix/63-kratos-dies',
        'base': 'main',
        'uncommitted': 0,
        'pull': hub.pull75,
        'canMake': false,
        'open': [
          {'number': 74, 'title': 'Sudden audio cutout issue'},
          {'number': 63, 'title': 'Kratos dies during cutscene'},
        ],
      };
    await draw(
      tester,
      'gh-room',
      app,
      RoomScreen(app: app, pc: app.pcs.first, roomId: 'kratos', name: 'Kratos dies during cutscene'),
      then: () => tester.tap(find.text('Overview')),
    );
    await draw(tester, 'gh-list', app, GitHubScreen(app: app));
  }, skip: skip);

  testWidgets('a room is connected, and new repositories', (tester) async {
    // The shadows of a test are black outlines.
    debugDisableShadows = false;
    Future<void> tap(Finder what) async {
      await tester.ensureVisible(what);
      await tester.tap(what);
      await settle(tester);
    }

    late AppState app;
    Widget room(String id, String name) {
      app = project();
      withRooms(FakeHub(app.pcs.first));
      return RoomScreen(app: app, pc: app.pcs.first, roomId: id, name: name);
    }

    Widget create({bool alone = false}) {
      app = project();
      withRooms(FakeHub(app.pcs.first));
      return CreateScreen(pc: app.pcs.first, room: alone ? null : RoomDetail.fromJson(quietDetail('shop', 'Shop website')));
    }

    Future<void> connect() async {
      await tap(find.text('Overview'));
      await tap(find.text('Connect to a project'));
    }

    var page = room('talk', 'Launcher questions');
    await draw(tester, 'gh-connect-room', app, page, then: () => tap(find.text('Overview')));
    page = room('talk', 'Launcher questions');
    await draw(tester, 'gh-connect', app, page, then: connect);
    page = room('talk', 'Launcher questions');
    await draw(
      tester,
      'gh-connected',
      app,
      page,
      then: () async {
        await connect();
        await tap(find.descendant(of: find.byType(ProjectSheet), matching: find.text('GoW-Ascension-Recomp')));
      },
    );
    page = create();
    await draw(tester, 'gh-create', app, page);
    page = create();
    await draw(tester, 'gh-create-public', app, page, then: () => tap(find.text('Public')));
    page = create();
    await draw(
      tester,
      'gh-create-sure',
      app,
      page,
      then: () async {
        await tap(find.text('Public'));
        await tap(find.text('Create public repository'));
      },
    );
    page = room('shop', 'Shop website');
    await draw(
      tester,
      'gh-created',
      app,
      page,
      then: () async {
        await tap(find.text('Overview'));
        await tap(find.text('Create a new repository'));
        await tap(find.text('Create private repository'));
      },
    );
    page = create(alone: true);
    await draw(tester, 'gh-create-alone', app, page);
    app = project();
    withRooms(FakeHub(app.pcs.first));
    await draw(tester, 'gh-add-new', app, GitHubScreen(app: app), then: () => tap(find.text('Add a project')));
    debugDisableShadows = true;
  }, skip: skip);

  testWidgets('the forms, the sheets and what goes on', (tester) async {
    Future<void> tap(Finder what) async {
      await tester.tap(what);
      await settle(tester);
    }

    final app = project();
    final hub = FakeHub(app.pcs.first)..rooms = [kratosRoom];
    final desk = app.pcs.first.desk(repo);
    FakeHub(app.pcs[1], name: 'maker/AI-Agent-Room');
    await draw(tester, 'gh-add', app, GitHubScreen(app: app), then: () => tap(find.text('Add a project')));
    await draw(tester, 'gh-labels', app, IssueScreen(desk: desk, number: 63), then: () => tap(find.text('Label')));
    await draw(
      tester,
      'gh-close',
      app,
      IssueScreen(desk: desk, number: 63),
      then: () async {
        await tap(find.byTooltip('More'));
        await tap(find.text('Close'));
      },
    );
    await draw(tester, 'gh-comment', app, PullScreen(desk: desk, number: 75), then: () => tap(find.text('Write a comment')));
    await draw(tester, 'gh-files', app, PullScreen(desk: desk, number: 75), then: () => tap(find.text('3 changed files')));
    await draw(
      tester,
      'gh-patch',
      app,
      PullScreen(desk: desk, number: 75),
      then: () async {
        await tap(find.text('3 changed files'));
        await tap(find.text('cutscene.cpp'));
      },
    );
    await draw(tester, 'gh-new-issue', app, IssueForm(desk: desk));
    await draw(tester, 'gh-new-pull', app, PullForm(desk: desk));
    await draw(tester, 'gh-ask-sort', app, ProjectScreen(desk: desk), then: () => tap(find.text('Sort with an agent')));
    await draw(tester, 'gh-find', app, ProjectScreen(desk: desk), then: () => tap(find.byTooltip('Search')));

    hub
      ..jobs = ['sort', 'reply-63', 'release']
      ..next = nextRelease();
    hub.issue63 = {
      ...hub.issue63,
      'said': [
        {
          'by': 'maker',
          'at': DateTime.now().millisecondsSinceEpoch - 86400000,
          'body': 'Thanks. Which **FPS cap** do you use? See https://github.com/$repo/issues/12',
        },
        {'by': 'nadia-b', 'at': DateTime.now().millisecondsSinceEpoch - 3600000, 'body': '60, and it is the same with 30.'},
      ],
      'earlier': 4,
    };
    await draw(tester, 'gh-sorting', app, ProjectScreen(desk: desk));
    await draw(tester, 'gh-writing', app, IssueScreen(desk: desk, number: 63));
    await draw(tester, 'gh-uploading', app, ProjectScreen(desk: desk, part: 2));

    hub
      ..jobs = []
      ..sort = sorting();
    hub.pull75 = {
      ...hub.pull75,
      'fit': 'conflicts',
      'parts': [
        {'name': 'Tests', 'state': 'failed'},
        {'name': 'Build for Windows', 'state': 'running'},
        {'name': 'Format', 'state': 'passed'},
        {'name': 'Spelling', 'state': 'passed'},
      ],
      'reviews': [
        {'by': 'careful-reader', 'at': 1766600000000, 'state': 'changes_requested', 'body': 'Please test it at 30 FPS.'},
      ],
    };
    await draw(tester, 'gh-sorted', app, ProjectScreen(desk: desk));
    await draw(tester, 'gh-pull-bad', app, PullScreen(desk: desk, number: 75));
    await draw(tester, 'gh-pulls', app, ProjectScreen(desk: desk, part: 1));
    await draw(tester, 'gh-ask-changes', app, PullScreen(desk: desk, number: 75), then: () => tap(find.text('Ask changes')));
  }, skip: skip);
}
