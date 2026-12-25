// Connecting a room to GitHub and making a new project there from the phone. All of it is made up, and nothing reaches GitHub.
import 'dart:async';

import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/desk.dart';
import 'package:agent_room_remote/form.dart';
import 'package:agent_room_remote/github.dart';
import 'package:agent_room_remote/models.dart';
import 'package:agent_room_remote/screens/github.dart';
import 'package:agent_room_remote/screens/github_connect.dart';
import 'package:agent_room_remote/screens/room.dart';
import 'package:agent_room_remote/state.dart';
import 'package:agent_room_remote/ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fakes_github.dart';
import 'fakes_more.dart';

Future<void> settle(WidgetTester tester) async {
  for (var i = 0; i < 12; i++) {
    await tester.pump(const Duration(milliseconds: 60));
  }
}

void main() {
  Future<void> show(WidgetTester tester, Widget page, {Size size = const Size(412, 1900), double text = 1}) async {
    tester.view
      ..physicalSize = size * 3
      ..devicePixelRatio = 3;
    tester.platformDispatcher.textScaleFactorTestValue = text;
    addTearDown(tester.view.reset);
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
    await tester.pumpWidget(
      MaterialApp(
        theme: appTheme(),
        home: const Scaffold(body: Text('The page before')),
      ),
    );
    unawaited(tester.state<NavigatorState>(find.byType(Navigator)).push(MaterialPageRoute<void>(builder: (_) => page)));
    await settle(tester);
  }

  Future<void> tap(WidgetTester tester, Finder what) async {
    await tester.ensureVisible(what);
    await tester.pump();
    await tester.tap(what);
    await settle(tester);
  }

  Finder on(Type page, String words) => find.descendant(of: find.byType(page), matching: find.text(words));
  Finder button(String words) => find.ancestor(of: find.text(words), matching: find.byType(FilledButton));
  List<Map<String, dynamic>> asked(FakeHub hub, String path) => [
    for (final (to, body) in hub.remote.sent)
      if (to == path) body,
  ];

  (AppState, FakeHub) start() {
    final app = project();
    final hub = FakeHub(app.pcs.first);
    withRooms(hub);
    return (app, hub);
  }

  Future<void> overview(WidgetTester tester, AppState app, String id, String name) async {
    await show(tester, RoomScreen(app: app, pc: app.pcs.first, roomId: id, name: name));
    await tap(tester, find.text('Overview'));
  }

  test('writes a name the way GitHub and the PC do', () {
    expect([' My shop ', 'Läden & Co', '--a--b--', 'x.git', '..', '', 'ok_1.2-b', 'a' * 120].map(repoName), [
      'My-shop',
      'L-den-Co',
      'a-b',
      'x',
      '',
      '',
      'ok_1.2-b',
      'a' * 100,
    ]);
  });

  testWidgets('a room is connected to a project from the list, and let go again', (tester) async {
    final (app, hub) = start();
    await overview(tester, app, 'talk', 'Launcher questions');
    expect(find.text('Not connected'), findsOneWidget);
    await tap(tester, find.text('Connect to a project'));
    // The projects that are here come first, then the user's other ones.
    expect(on(ProjectSheet, 'GoW-Ascension-Recomp'), findsOneWidget);
    expect(on(ProjectSheet, 'AI-Agent-Room'), findsOneWidget);
    expect(on(ProjectSheet, 'Create a new repository'), findsNothing);
    await tester.enterText(find.descendant(of: find.byType(ProjectSheet), matching: find.byType(TextField)), 'gow');
    await tester.pump();
    expect(on(ProjectSheet, 'AI-Agent-Room'), findsNothing);
    await tap(tester, on(ProjectSheet, 'GoW-Ascension-Recomp'));
    expect(asked(hub, '/rooms/talk/github/connect').single, {'repo': repo});
    expect(asked(hub, '/github/follow'), isEmpty);
    expect(find.byType(ProjectSheet), findsNothing);
    expect(find.text('41 open issues'), findsOneWidget);
    expect(find.text('Not connected'), findsNothing);

    await tap(tester, find.text('Disconnect this room'));
    expect(asked(hub, '/rooms/talk/github/connect').last, {'repo': null});
    expect(find.text('Not connected'), findsOneWidget);
  });

  testWidgets('a room is connected to any project by its name, and hears why not', (tester) async {
    final (app, hub) = start();
    await overview(tester, app, 'talk', 'Launcher questions');
    await tap(tester, find.text('Connect to a project'));
    await tester.enterText(find.descendant(of: find.byType(ProjectSheet), matching: find.byType(TextField)), 'other/thing');
    await tester.pump();
    hub.remote.gitFails = ApiError('GitHub doesn’t know this project.', status: 409);
    await tap(tester, on(ProjectSheet, 'Connect to other/thing'));
    expect(on(ProjectSheet, 'GitHub doesn’t know this project.'), findsOneWidget);
    hub.remote.gitFails = null;
    await tap(tester, on(ProjectSheet, 'Connect to other/thing'));
    expect(asked(hub, '/rooms/talk/github/connect').last, {'repo': 'other/thing'});
    expect(find.byType(ProjectSheet), findsNothing);
  });

  testWidgets('an older PC app offers neither', (tester) async {
    final (app, hub) = start();
    hub.pc.creates = false;
    await overview(tester, app, 'talk', 'Launcher questions');
    expect(find.text('GitHub'), findsNothing);
    await show(tester, GitHubScreen(app: app));
    await tap(tester, find.text('Add a project'));
    expect(on(ProjectSheet, 'Create a new repository'), findsNothing);
  });

  testWidgets('a private project is made from the folder of a room', (tester) async {
    final (app, hub) = start();
    await overview(tester, app, 'shop', 'Shop website');
    await tap(tester, find.text('Create a new repository'));
    expect(on(CreateScreen, 'For Shop website, on Studio PC'), findsOneWidget);
    for (final words in [
      'maker/',
      '48 files, 1.2 MB',
      r'C:\Projects\shop, as the first version',
      '.env',
      'node_modules',
      'The app adds these to .gitignore.',
    ]) {
      expect(on(CreateScreen, words), findsOneWidget, reason: words);
    }
    expect(tester.widget<TextField>(find.byType(TextField).first).controller!.text, 'shop');
    await tester.enterText(find.byType(TextField).first, 'My shop');
    await tester.enterText(find.byType(TextField).last, 'Sells things');
    await tester.pump();
    expect(find.text('It becomes maker/My-shop.'), findsOneWidget);
    hub.remote.git['/rooms/shop/github/create'] = (dynamic body) {
      hub.remote.details['shop']!['github'] = 'maker/My-shop';
      return {'repo': 'maker/My-shop', 'problem': null};
    };
    await tap(tester, button('Create private repository'));
    // Nothing more is asked, because nobody else can see it.
    final sent = asked(hub, '/rooms/shop/github/create').single;
    expect({...sent}..remove('request'), {'name': 'My shop', 'about': 'Sells things', 'public': false});
    expect('${sent['request']}'.length, inInclusiveRange(8, 64));
    expect(find.byType(CreateScreen), findsNothing);
    expect(find.text('Made maker/My-shop on GitHub.'), findsOneWidget);
    expect(find.text('Open My-shop'), findsOneWidget);
    // The folder is a copy of it now, so there is nothing to let go.
    expect(find.text('Disconnect this room'), findsNothing);
  });

  testWidgets('a public one is asked about once more', (tester) async {
    final (app, hub) = start();
    await overview(tester, app, 'shop', 'Shop website');
    await tap(tester, find.text('Create a new repository'));
    await tap(tester, find.text('Public'));
    expect(find.textContaining('doesn\'t look for passwords inside other files'), findsOneWidget);
    await tap(tester, button('Create public repository'));
    expect(on(Sheet, 'Let everyone read it?'), findsOneWidget);
    expect(on(Sheet, 'As Git on Studio PC knows them'), findsOneWidget);
    await tap(tester, on(Sheet, 'Cancel'));
    expect(asked(hub, '/rooms/shop/github/create'), isEmpty);
    await tap(tester, button('Create public repository'));
    await tap(tester, on(Sheet, 'Create as public'));
    expect(asked(hub, '/rooms/shop/github/create').single['public'], isTrue);
    expect(find.byType(CreateScreen), findsNothing);
  });

  testWidgets('a refusal stays on the page, and a lost answer is asked for under the same name', (tester) async {
    final (app, hub) = start();
    await show(tester, CreateScreen(pc: app.pcs.first, room: RoomDetail.fromJson(quietDetail('shop', 'Shop website'))));
    const taken = 'You already have a repository named shop. Choose another name, or connect the room to that one.';
    hub.remote.gitFails = ApiError(taken, status: 409);
    await tap(tester, button('Create private repository'));
    expect(on(CreateScreen, taken), findsOneWidget);
    hub.remote.gitFails = ApiError('The PC did not answer.');
    await tap(tester, button('Create private repository'));
    await tap(tester, button('Create private repository'));
    List<String> names() => [for (final body in asked(hub, '/rooms/shop/github/create')) '${body['request']}'];
    expect(names()[1], isNot(names()[0]));
    expect(names()[2], names()[1]);
    // Another name is another request, and what was said about the first one goes away.
    await tester.enterText(find.byType(TextField).first, 'shop-2');
    await tester.pump();
    expect(find.text('The PC did not answer.'), findsNothing);
    hub.remote.gitFails = null;
    await tap(tester, button('Create private repository'));
    expect(names()[3], isNot(names()[2]));
    expect(find.text('The page before'), findsOneWidget);
  });

  testWidgets('while the PC sends a large folder the same request waits, and the page can be left', (tester) async {
    final (app, hub) = start();
    final done = Completer<dynamic>();
    var turn = 0;
    hub.remote.git['/rooms/shop/github/create'] = (dynamic body) => ++turn == 1 ? done.future : {'repo': 'maker/shop', 'problem': 'The internet went away.'};
    await show(tester, CreateScreen(pc: app.pcs.first, room: RoomDetail.fromJson(quietDetail('shop', 'Shop website'))));
    await tap(tester, button('Create private repository'));
    expect(find.text('Creating it'), findsOneWidget);
    expect(find.text('This can take a few minutes. Studio PC finishes it, even when you leave this page.'), findsOneWidget);
    expect(tester.widget<FilledButton>(button('Creating it')).onPressed, isNull);
    await tester.tap(find.byTooltip('Back').last);
    await settle(tester);
    expect(find.text('The page before'), findsOneWidget);
    done.complete({'repo': 'maker/shop', 'problem': 'The internet went away.'});
    await settle(tester);
    // It is told on the page that is open now.
    expect(find.text('maker/shop is on GitHub, but not everything worked. The internet went away.'), findsOneWidget);
    expect(tester.takeException(), isNull);
  });

  test('only an answer that took its time is waited for again', () async {
    final (app, hub) = start();
    var turns = 0;
    hub.remote.git['/x'] = (dynamic body) {
      turns++;
      throw ApiError('The PC did not answer.');
    };
    // It failed at once, so the line is gone.
    await expectLater(askPatiently(app.pcs.first, '/x', {}), throwsA(isA<ApiError>()));
    expect(turns, 1);
  });

  testWidgets('what the PC can\'t do now is said, and asked again', (tester) async {
    final (app, hub) = start();
    const busy = 'Agents are still working in this folder. Try again when they are done.';
    var free = false;
    hub.remote.git['/rooms/shop/github/first'] = (_) =>
        free ? {...firstOfShop(), 'commits': 12, 'waiting': 2, 'part': true, 'leftOut': <Object>[]} : throw ApiError(busy, status: 409);
    await show(tester, CreateScreen(pc: app.pcs.first, room: RoomDetail.fromJson(quietDetail('shop', 'Shop website'))));
    expect(find.text(busy), findsOneWidget);
    expect(find.byType(FilledButton), findsNothing);
    free = true;
    await tap(tester, find.text('Try again'));
    for (final words in [
      '12 commits on main',
      r'C:\Projects\shop',
      'This room\'s folder is only a part of the project. All of the project goes.',
      '2 changed files aren\'t committed yet, so they stay on Studio PC for now.',
    ]) {
      expect(find.text(words), findsOneWidget, reason: words);
    }
    expect(find.text('What stays on Studio PC'), findsNothing);
    await tap(tester, find.text('Public'));
    await tap(tester, button('Create public repository'));
    expect(on(Sheet, 'Names and email addresses'), findsOneWidget);
  });

  testWidgets('many files that stay are shown when asked for', (tester) async {
    final (app, hub) = start();
    hub.remote.git['/rooms/shop/github/first'] = {
      ...firstOfShop(),
      'leftOut': [
        for (var i = 1; i <= 20; i++) {'name': 'keys/$i.pem', 'why': 'private'},
      ],
      'more': 6,
    };
    await show(tester, CreateScreen(pc: app.pcs.first, room: RoomDetail.fromJson(quietDetail('shop', 'Shop website'))));
    expect(find.text('keys/5.pem'), findsOneWidget);
    expect(find.text('keys/6.pem'), findsNothing);
    await tap(tester, find.text('Show 15 more'));
    await tester.drag(find.byType(ListView), const Offset(0, -900));
    await settle(tester);
    expect(find.text('keys/20.pem'), findsOneWidget);
    expect(find.text('And 6 more.'), findsOneWidget);
  });

  testWidgets('a project without a room starts with a README and opens', (tester) async {
    final (app, hub) = start();
    await show(tester, GitHubScreen(app: app));
    await tap(tester, find.text('Add a project'));
    await tap(tester, on(ProjectSheet, 'Create a new repository'));
    expect(find.byType(ProjectSheet), findsNothing);
    expect(on(CreateScreen, 'A README'), findsOneWidget);
    expect(on(CreateScreen, 'Nothing goes there from Studio PC'), findsOneWidget);
    // It needs a name first.
    expect(tester.widget<FilledButton>(button('Create private repository')).onPressed, isNull);
    await tester.enterText(find.byType(TextField).first, 'plans');
    await tester.pump();
    await tap(tester, button('Create private repository'));
    expect(asked(hub, '/github/create').single['name'], 'plans');
    expect(find.byType(CreateScreen), findsNothing);
    expect(find.byType(ProjectScreen), findsOneWidget);
    expect(find.text('Made maker/plans on GitHub.'), findsOneWidget);
    await tester.tap(find.byTooltip('Back').last);
    await settle(tester);
    expect(on(GitHubScreen, 'plans'), findsOneWidget);
  });

  testWidgets('a project that is still empty gets the folder', (tester) async {
    final (app, hub) = start();
    var empty = true;
    hub.remote.details['shop']!['github'] = 'maker/shop';
    hub.remote.git['/rooms/shop/github'] = (_) => {
      'repo': 'maker/shop',
      'followed': true,
      'base': empty ? '' : 'main',
      'uncommitted': 0,
      'canMake': false,
      'empty': empty,
      'open': <Object>[],
    };
    hub.remote.git['/rooms/shop/github/send'] = (_) {
      empty = false;
      return <String, dynamic>{};
    };
    await overview(tester, app, 'shop', 'Shop website');
    expect(find.text('It is still empty'), findsOneWidget);
    await tap(tester, button('Send this folder to GitHub'));
    expect(find.text('maker/shop is still empty. This sends the project there, for everyone who can see it.'), findsOneWidget);
    expect(find.text('Who can see it'), findsNothing);
    expect(on(CreateScreen, '.env'), findsOneWidget);
    await tap(tester, button('Send'));
    expect(asked(hub, '/rooms/shop/github/send').single.keys, ['request']);
    expect(find.text('Sent to maker/shop.'), findsOneWidget);
    expect(find.text('Send this folder to GitHub'), findsNothing);
    expect(find.text('Its issues, pull requests and releases'), findsOneWidget);
  });

  for (final (size, text) in const [(Size(360, 740), 1.3), (Size(412, 892), 2.0), (Size(840, 480), 1.0)]) {
    testWidgets('it fits ${size.width.round()} by ${size.height.round()} with text at $text', (tester) async {
      final (app, hub) = start();
      final pc = app.pcs.first;
      final shop = RoomDetail.fromJson(quietDetail('shop', 'Shop website with quite a long name'));
      Future<void> fits(String what) async {
        expect(tester.takeException(), isNull, reason: what);
        await expectLater(tester, meetsGuideline(androidTapTargetGuideline), reason: what);
        await expectLater(tester, meetsGuideline(labeledTapTargetGuideline), reason: what);
      }

      final semantics = tester.ensureSemantics();
      hub.remote.git['/rooms/shop/github/first'] = {...firstOfShop(), 'me': 'a-name-as-long-as-GitHub-allows-it-to-be'};
      await show(
        tester,
        CreateScreen(pc: pc, room: shop),
        size: size,
        text: text,
      );
      await fits('a new repository');
      final list = find.byType(ListView);
      await tester.drag(list, const Offset(0, -500));
      await settle(tester);
      await fits('further down');
      hub.remote.gitFails = ApiError('You already have a repository named shop. Choose another name, or connect the room to that one.', status: 409);
      await tester.tap(find.byType(FilledButton));
      await settle(tester);
      await fits('a refusal');
      await show(
        tester,
        CreateScreen(pc: pc),
        size: size,
        text: text,
      );
      await fits('without a room');
      await show(
        tester,
        RoomScreen(app: app, pc: pc, roomId: 'talk', name: 'Launcher questions'),
        size: size,
        text: text,
      );
      if (find.text('Overview').evaluate().isNotEmpty) {
        await tester.tap(find.text('Overview'));
        await settle(tester);
        expect(tester.takeException(), isNull);
        await tap(tester, find.text('Connect to a project'));
        await fits('the projects');
      }
      semantics.dispose();
      await tester.pumpWidget(const SizedBox());
      app.dispose();
    });
  }
}
