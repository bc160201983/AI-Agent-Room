// GitHub on the phone: projects of several PCs, issues, sorting, pull requests, releases and the part beside a room. All of
// it is made up, and nothing reaches GitHub.
import 'dart:async';

import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/form.dart';
import 'package:agent_room_remote/github.dart';
import 'package:agent_room_remote/models.dart';
import 'package:agent_room_remote/notify.dart';
import 'package:agent_room_remote/screens/github.dart';
import 'package:agent_room_remote/screens/github_issue.dart';
import 'package:agent_room_remote/screens/github_parts.dart';
import 'package:agent_room_remote/screens/github_pull.dart';
import 'package:agent_room_remote/screens/github_release.dart';
import 'package:agent_room_remote/screens/github_sort.dart';
import 'package:agent_room_remote/screens/home.dart';
import 'package:agent_room_remote/screens/new.dart';
import 'package:agent_room_remote/screens/room.dart';
import 'package:agent_room_remote/state.dart';
import 'package:agent_room_remote/ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fakes.dart';
import 'fakes_github.dart';
import 'fakes_more.dart';

class _Alerts extends Notifier {
  final List<String> shown = [];
  @override
  Future<int?> show(String title, String body, {required String pcId, required String roomId, bool urgent = false}) async {
    shown.add('$pcId | $roomId | $title | $body');
    return 1;
  }
}

Future<void> settle(WidgetTester tester) async {
  for (var i = 0; i < 12; i++) {
    await tester.pump(const Duration(milliseconds: 60));
  }
}

void main() {
  Future<void> show(WidgetTester tester, AppState app, Widget page, {Size size = const Size(412, 1900), double text = 1}) async {
    tester.view
      ..physicalSize = size * 3
      ..devicePixelRatio = 3;
    tester.platformDispatcher.textScaleFactorTestValue = text;
    addTearDown(tester.view.reset);
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
    await tester.pumpWidget(
      MaterialApp(
        theme: appTheme(),
        home: ListenableBuilder(
          listenable: app,
          builder: (_, _) => HomeScreen(app: app),
        ),
      ),
    );
    await settle(tester);
    if (page is! HomeScreen) {
      unawaited(tester.state<NavigatorState>(find.byType(Navigator)).push(MaterialPageRoute<void>(builder: (_) => page)));
      await settle(tester);
    }
  }

  Future<void> tap(WidgetTester tester, Finder what) async {
    await tester.ensureVisible(what);
    await tester.pump();
    await tester.tap(what);
    await settle(tester);
  }

  Finder on(Type page, String words) => find.descendant(of: find.byType(page), matching: find.text(words));

  test('reads what a PC sends, and what an older one leaves out', () {
    final page = Project.fromJson({
      'repo': 'maker/thing',
      'news': 3,
      'replies': {
        '12': {'text': 'Thanks', 'by': 'claude'},
        'x': {'text': 'no number'},
      },
      'failed': {'sort': 'It didn’t work.'},
      'sizes': [5, null],
    });
    expect(page.name, 'thing');
    expect(page.overview, isNull);
    expect(page.issues, isNull);
    expect(page.mayWrite, isFalse);
    expect(page.replies.keys, [12]);
    expect(page.replies[12]!.by, 'claude');
    expect(page.failed['sort'], 'It didn’t work.');
    expect(page.sizes, [5, null]);

    // One field came with an underscore first.
    expect(Beside.fromJson({'repo': 'a/b', 'followed': true, 'canMake': true, 'uncommitted': 2}).canMake, isTrue);
    expect(Beside.fromJson({'repo': 'a/b'}).followed, isFalse);

    expect(Release.fromJson({'tag': 'v1.2.0', 'name': 'v1.2.0 - faster'}).about, 'faster');
    expect(Release.fromJson({'tag': 'v1.2.0', 'name': 'v1.2.01 notes'}).about, 'v1.2.01 notes');
    expect(Release.fromJson({'tag': 'v1.2.0', 'name': 'V1.2.0'}).about, '');

    expect(readGitPlace(gitPlace('a/b.c', number: 7, pull: true)), ('a/b.c', 7, true));
    expect(readGitPlace(gitPlace('a/b', number: 7)), ('a/b', 7, false));
    expect(readGitPlace(gitPlace('a/b')), ('a/b', null, false));
    expect(readGitPlace('b1946ac9-2492-4d23-8f0a-0c2f1f3f5a11'), isNull);
  });

  test('writes sizes, numbers and days for people', () {
    expect(fileSize(512), '512 bytes');
    expect(fileSize(2200), '2.1 KB');
    expect(fileSize(647000000), '617 MB');
    expect(fileSize(1700000000), '1.6 GB');
    expect(grouped(3725), '3,725');
    expect(grouped(1234567), '1,234,567');
    expect(grouped(12), '12');
    expect(day(DateTime(2019, 3, 4)), '4 Mar 2019');
    expect(labelColor('d73a4a'), const Color(0xFFD73A4A));
    expect(labelColor('nothing'), const Color(0xFF93939C));
  });

  testWidgets('the first page has each project once, through the first PC that can be reached', (tester) async {
    final app = project();
    final [studio, office, laptop] = app.pcs;
    await show(tester, app, HomeScreen(app: app));
    // No PC has GitHub.
    expect(find.text('GitHub'), findsNothing);

    FakeHub(office);
    final other = FakeHub(office, name: 'maker/AI-Agent-Room')
      ..issueCount = 0
      ..pulls = []
      ..news = 0;
    office.projects = [ProjectLine.fromJson(FakeHub(office).line()), ProjectLine.fromJson(other.line())];
    laptop.projects = [
      ProjectLine.fromJson({'repo': 'maker/only-here', 'issues': 1, 'pulls': 0, 'news': 0}),
    ];
    app.refreshScreens();
    await settle(tester);
    expect(find.text('GitHub'), findsOneWidget);
    expect(find.text('41 open issues, 1 pull request'), findsOneWidget);
    expect(find.text('2 new'), findsOneWidget);
    expect(find.text('No open issues'), findsOneWidget);
    expect(find.text('Laptop is offline'), findsOneWidget);
    expect(app.projects.first.$1, office);

    // The first PC has it too, written in another way.
    studio.projects = [
      ProjectLine.fromJson({'repo': repo.toLowerCase(), 'issues': 40, 'pulls': 0, 'news': 0}),
    ];
    app.refreshScreens();
    await settle(tester);
    expect(find.text('40 open issues'), findsOneWidget);
    expect(find.text('41 open issues, 1 pull request'), findsNothing);
    expect(app.projects.map((p) => p.$1.name), ['Studio PC', 'Office PC', 'Laptop']);

    // While the first PC is away, it comes through the other one.
    studio.link = Link.offline;
    app.refreshScreens();
    await settle(tester);
    expect(find.text('41 open issues, 1 pull request'), findsOneWidget);
  });

  testWidgets('a project is added from the list or by its name, and removed again', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first)..followed = false;
    app.pcs.first.projects = [];
    await show(tester, app, HomeScreen(app: app));
    await tap(tester, find.text('Add a project').first);
    expect(on(ProjectSheet, 'AI-Agent-Room'), findsOneWidget);
    expect(on(ProjectSheet, 'maker/dotfiles'), findsOneWidget);
    await tester.enterText(find.byType(TextField), 'dot');
    await settle(tester);
    expect(on(ProjectSheet, 'AI-Agent-Room'), findsNothing);
    await tester.enterText(find.byType(TextField), 'https://github.com/$repo');
    await settle(tester);

    hub.remote.gitFails = ApiError('GitHub doesn’t know this project.', status: 409);
    await tap(tester, on(ProjectSheet, 'Add https://github.com/$repo'));
    expect(on(ProjectSheet, 'GitHub doesn’t know this project.'), findsOneWidget);
    hub.remote.gitFails = null;
    await tap(tester, on(ProjectSheet, 'Add https://github.com/$repo'));
    expect(hub.remote.sent.last.$1, isNot('/github/follow'));
    expect(hub.remote.sent.where((s) => s.$1 == '/github/follow').last.$2, {'repo': 'https://github.com/$repo'});
    // Its page is open, and the PC knows that it was looked at.
    expect(on(ProjectScreen, 'Through Studio PC'), findsOneWidget);
    expect(on(ProjectScreen, 'Issues 41'), findsOneWidget);
    expect(hub.did('seen'), isNotEmpty);
    expect(app.projects.single.$2.news, 2);

    await tap(tester, find.byTooltip('More'));
    await tap(tester, find.text('Remove from the app'));
    expect(find.textContaining('Nothing on GitHub changes.'), findsOneWidget);
    await tap(tester, find.text('Remove'));
    expect(hub.did('unfollow'), hasLength(1));
    expect(find.byType(ProjectScreen), findsNothing);
    expect(app.projects, isEmpty);
  });

  testWidgets('an issue is answered, by hand or by an agent whose words are read first', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first);
    final desk = app.pcs.first.desk(repo);
    await show(tester, app, ProjectScreen(desk: desk));
    await tap(tester, find.text('Kratos dies during cutscene').last);
    expect(find.byType(IssueScreen), findsOneWidget);
    expect(find.textContaining('Kratos dies every time in the scene'), findsOneWidget);
    expect(on(IssueScreen, 'bug'), findsOneWidget);

    // The bar posts right away what the user wrote.
    await tester.enterText(find.byType(TextField), '  Thanks, I see it too. ');
    await tester.pump();
    await tap(tester, find.byTooltip('Post on GitHub'));
    expect(hub.did('comment').single, {'do': 'comment', 'number': 63, 'text': 'Thanks, I see it too.'});
    expect(on(IssueScreen, 'Thanks, I see it too.'), findsOneWidget);
    expect(tester.widget<TextField>(find.byType(TextField)).controller!.text, '');

    // What stands in the bar tells the agent what to say.
    await tester.enterText(find.byType(TextField), 'ask for the FPS cap');
    await tap(tester, find.byTooltip('Let an agent write the reply'));
    expect(hub.did('write').single, {'do': 'write', 'number': 63, 'hint': 'ask for the FPS cap'});
    expect(find.text('Claude is writing a reply'), findsOneWidget);
    await hub.moved(() {
      hub.jobs = [];
      hub.failed = {'reply-63': 'Claude’s plan is used up.'};
    });
    await settle(tester);
    expect(find.text('Claude’s plan is used up.'), findsOneWidget);
    await tap(tester, find.text('Try again'));
    expect(hub.did('write').last['hint'], 'ask for the FPS cap');

    await hub.moved(() {
      hub.jobs = [];
      hub.failed = {};
      hub.replies = {
        '63': {'text': 'Does it still happen in 0.5.1?', 'by': 'claude'},
      };
    });
    await settle(tester);
    expect(find.text('A reply for you'), findsOneWidget);
    expect(find.text('Not sent'), findsOneWidget);
    expect(hub.did('comment'), hasLength(1));

    await tap(tester, find.text('Edit'));
    await tester.enterText(find.byType(TextField).last, 'Does it still happen in 0.5.1? What is your FPS cap?');
    await tester.pump();
    // The PC doesn't answer, and what was changed isn't lost.
    hub.remote.gitFails = ApiError('The PC did not answer.');
    await tap(tester, find.text('Save'));
    hub.remote.gitFails = null;
    await tap(tester, find.text('Edit'));
    expect(tester.widget<TextField>(find.byType(TextField).last).controller!.text, 'Does it still happen in 0.5.1? What is your FPS cap?');
    await tap(tester, find.text('Save'));
    expect(hub.did('keepReply').last['text'], 'Does it still happen in 0.5.1? What is your FPS cap?');
    expect(app.drafts, isEmpty);
    await tap(tester, find.text('Post reply'));
    expect(hub.did('comment').last['text'], 'Does it still happen in 0.5.1? What is your FPS cap?');
    expect(find.text('Not sent'), findsNothing);
  });

  testWidgets('a lost answer is asked for again under the same name, and a refusal is a new try', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first);
    await show(tester, app, IssueScreen(desk: app.pcs.first.desk(repo), number: 63));
    List<String> names() => [
      for (final (path, body) in hub.remote.sent)
        if (path.endsWith('/act') && (body['act'] as Map)['do'] == 'comment') '${body['request']}',
    ];
    await tester.enterText(find.byType(TextField), 'Thanks');
    await tester.pump();
    // Nobody knows whether the PC did it.
    hub.remote.gitFails = ApiError('The PC did not answer.');
    await tap(tester, find.byTooltip('Post on GitHub'));
    expect(find.text('The PC did not answer.'), findsOneWidget);
    // What was written is still there.
    expect(find.text('Thanks'), findsOneWidget);
    await tap(tester, find.byTooltip('Post on GitHub'));
    expect(names(), hasLength(2));
    expect(names()[1], names()[0]);
    expect(names()[0].length, inInclusiveRange(8, 64));

    // The PC said no. It would only say no again to the same name.
    hub.remote.gitFails = ApiError('GitHub says no.', status: 409);
    await tap(tester, find.byTooltip('Post on GitHub'));
    hub.remote.gitFails = null;
    await tap(tester, find.byTooltip('Post on GitHub'));
    expect(names(), hasLength(4));
    expect(names()[2], names()[0]);
    expect(names()[3], isNot(names()[0]));

    // The same words again are another comment.
    await tester.enterText(find.byType(TextField), 'Thanks');
    await tester.pump();
    await tap(tester, find.byTooltip('Post on GitHub'));
    expect(names()[4], isNot(names()[3]));
  });

  testWidgets('an issue gets labels, is closed after a question, and opened again', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first);
    await show(tester, app, IssueScreen(desk: app.pcs.first.desk(repo), number: 63));
    await tap(tester, on(IssueScreen, 'Label'));
    await tap(tester, on(LabelSheet, 'question'));
    await tap(tester, on(LabelSheet, 'bug'));
    await tap(tester, on(LabelSheet, 'Save'));
    expect(hub.did('label').single, {
      'do': 'label',
      'labels': ['question'],
      'number': 63,
    });
    expect(on(IssueScreen, 'question'), findsOneWidget);
    expect(on(IssueScreen, 'bug'), findsNothing);

    await tap(tester, find.byTooltip('More'));
    await tap(tester, find.text('Close'));
    await tap(tester, find.text('Cancel'));
    expect(hub.did('close'), isEmpty);
    await tap(tester, find.byTooltip('More'));
    await tap(tester, find.text('Close'));
    await tap(tester, find.text('Not planned'));
    await tap(tester, find.text('Close issue'));
    expect(hub.did('close').single, {'do': 'close', 'reason': 'not_planned', 'number': 63});
    expect(on(IssueScreen, 'Closed, not planned'), findsOneWidget);
    expect(find.text('Give it to agents'), findsNothing);
    await tap(tester, find.byTooltip('More'));
    await tap(tester, find.text('Open again'));
    expect(hub.did('reopen'), hasLength(1));
    expect(on(IssueScreen, 'Open'), findsOneWidget);
  });

  testWidgets('links open outside the app when they are web pages, and the reply stays above the keyboard', (tester) async {
    final opened = <String>[];
    const links = MethodChannel('agent_room/links');
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(links, (call) async {
      opened.add('${call.method} ${call.arguments}');
      return true;
    });
    addTearDown(() => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(links, null));
    final app = project();
    final hub = FakeHub(app.pcs.first);
    await show(tester, app, IssueScreen(desk: app.pcs.first.desk(repo), number: 63), size: const Size(412, 892));
    expect(opened, isEmpty);
    await tap(tester, find.byTooltip('Open on GitHub'));
    expect(opened, ['open https://github.com/$repo/issues/63']);
    hub.issue63 = {...hub.issue63, 'url': 'intent://something'};
    await tester.pumpWidget(const SizedBox());
    await show(tester, app, IssueScreen(desk: app.pcs.first.desk(repo), number: 63), size: const Size(412, 892));
    await tap(tester, find.byTooltip('Open on GitHub'));
    expect(opened, hasLength(1));

    expect(tester.getRect(find.byTooltip('Post on GitHub')).bottom, greaterThan(800));
    tester.view.viewInsets = const FakeViewPadding(bottom: 300 * 3);
    await settle(tester);
    expect(tester.getRect(find.byTooltip('Post on GitHub')).bottom, inInclusiveRange(500, 592));
  });

  testWidgets('without the right to write there, only a comment is offered', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first)..mayWrite = false;
    hub.writers = [];
    await show(tester, app, ProjectScreen(desk: app.pcs.first.desk(repo)));
    expect(find.text('Sort with an agent'), findsNothing);
    expect(find.byTooltip('New issue'), findsOneWidget);
    await tap(tester, on(ProjectScreen, 'Releases'));
    expect(find.byTooltip('New release'), findsNothing);
    await tap(tester, on(ProjectScreen, 'Issues 41'));
    await tap(tester, find.text('Kratos dies during cutscene').last);
    expect(on(IssueScreen, 'Label'), findsNothing);
    await tap(tester, find.byTooltip('Let an agent write the reply'));
    expect(find.text('Connect Claude or ChatGPT on Studio PC first, in Settings.'), findsOneWidget);
    expect(hub.did('write'), isEmpty);
  });

  testWidgets('an issue goes to the agents in a new workstream, with its own folder and branch', (tester) async {
    final app = project();
    app.drafts['new'] = 'Something else I was writing';
    final remote = withNew(app.pcs.first);
    final hub = FakeHub(app.pcs.first);
    await show(tester, app, IssueScreen(desk: app.pcs.first.desk(repo), number: 63));
    await tap(tester, find.text('Give it to agents'));
    expect(on(NewPage, 'For issue 63 of GoW-Ascension-Recomp'), findsOneWidget);
    expect(find.text('Solve issue #63 of $repo: Kratos dies during cutscene'), findsOneWidget);
    expect(on(NewPage, 'fix/63-kratos-dies-during-cutscene, from main'), findsOneWidget);
    await tap(tester, on(NewPage, 'Start on Studio PC'));
    final wanted = remote.wanted.single;
    expect(wanted['github'], {'repo': repo, 'issue': 63});
    expect(wanted['folder'], r'C:\Projects\shop');
    expect(wanted['branch'], {'mode': 'local', 'name': 'fix/63-kratos-dies-during-cutscene'});
    expect(wanted['workstream'], isTrue);
    // The other words stay for the next workstream.
    expect(app.drafts['new'], 'Something else I was writing');
    expect(find.byType(RoomScreen), findsOneWidget);

    // From now on the issue leads to it.
    await tester.pageBack();
    await settle(tester);
    await hub.moved(() => hub.rooms = [kratosRoom]);
    await settle(tester);
    expect(find.text('Give it to agents'), findsNothing);
    await tap(tester, find.text('Open the workstream'));
    expect(find.byType(RoomScreen), findsOneWidget);
  });

  testWidgets('an agent sorts the issues, and only what is ticked goes to GitHub', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first);
    await show(tester, app, ProjectScreen(desk: app.pcs.first.desk(repo)));
    await tap(tester, find.text('Sort with an agent'));
    expect(find.text('Sort 41 issues?'), findsOneWidget);
    await tap(tester, on(Sheet, 'ChatGPT'));
    await tap(tester, on(Sheet, 'Sort'));
    expect(hub.did('sort').single, {'do': 'sort', 'agent': 'chatgpt'});
    expect(find.text('An agent is reading the issues'), findsOneWidget);
    await hub.moved(() {
      hub.jobs = [];
      hub.failed = {'sort': 'The agent answered with nothing.'};
    });
    await settle(tester);
    expect(find.text('The agent answered with nothing.'), findsOneWidget);
    await hub.moved(() {
      hub.failed = {};
      hub.sort = sorting();
    });
    await settle(tester);
    await tap(tester, find.text('Claude read 41 issues'));
    expect(on(SortScreen, 'Nothing has changed on GitHub yet'), findsOneWidget);
    expect(on(SortScreen, 'All 6'), findsOneWidget);
    expect(find.text('#71. Same as #12. Closes with a link to #12.'), findsOneWidget);
    expect(find.text('Apply the 5 ticked'), findsOneWidget);

    // One is ticked, another isn't any more, and a reply is written anew.
    await tap(tester, find.bySemanticsLabel('Apply #67'));
    await tap(tester, find.bySemanticsLabel('Apply #72'));
    expect(hub.did('tick'), [
      {
        'do': 'tick',
        'numbers': [67],
        'on': true,
      },
      {
        'do': 'tick',
        'numbers': [72],
        'on': false,
      },
    ]);
    await tap(tester, on(SortScreen, 'Replies 3'));
    expect(on(SortScreen, 'can you add fsr4 plz ?'), findsNothing);
    await tap(tester, on(SortScreen, 'Reply ready').first);
    await tester.enterText(find.byType(TextField), 'Which driver do you use?');
    await tester.pump();
    await tap(tester, find.text('Save'));
    expect(hub.did('reword').single, {'do': 'reword', 'number': 74, 'text': 'Which driver do you use?'});
    await tap(tester, on(SortScreen, 'Reply ready').last);
    await tap(tester, find.text('No reply'));
    expect(hub.did('reword').last, {'do': 'reword', 'number': 67, 'text': null});
    expect(on(SortScreen, 'Replies 2'), findsOneWidget);

    await tap(tester, find.text('Apply the 5 ticked'));
    expect(on(Sheet, '5 labels'), findsOneWidget);
    expect(on(Sheet, '2 replies'), findsOneWidget);
    expect(on(Sheet, '1 issue closed'), findsOneWidget);
    expect(find.text('Everyone can see it on GitHub. The other one stays as it is, and this list goes away.'), findsOneWidget);
    await tap(tester, on(Sheet, 'Cancel'));
    expect(hub.did('apply'), isEmpty);
    await tap(tester, find.text('Apply the 5 ticked'));
    await tap(tester, on(Sheet, 'Apply'));
    expect(hub.did('apply'), hasLength(1));
    expect(find.text('5 to go'), findsOneWidget);
    expect(find.text('Changing GitHub now'), findsOneWidget);
    await hub.moved(() => (hub.sort!['rows'] as List).removeRange(0, 2));
    await settle(tester);
    expect(find.text('4 to go'), findsOneWidget);
    await hub.moved(() {
      hub.sort = null;
      hub.jobs = [];
    });
    await settle(tester);
    expect(find.byType(SortScreen), findsNothing);
    expect(find.text('Done. GitHub has it all.'), findsOneWidget);
    expect(find.text('Sort with an agent'), findsOneWidget);
  });

  testWidgets('a pull request is merged as it was looked at', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first);
    await show(tester, app, ProjectScreen(desk: app.pcs.first.desk(repo), part: 1));
    await tap(tester, find.text('Keep Kratos alive in the mirror cutscene'));
    expect(on(PullScreen, 'Reviewed by careful-reader'), findsOneWidget);
    expect(on(PullScreen, 'Build for Windows passed'), findsOneWidget);
    expect(on(PullScreen, 'No conflicts with main'), findsOneWidget);
    // Nobody works on it here, so there is nobody to ask.
    expect(find.text('Ask changes'), findsNothing);

    await tap(tester, on(PullScreen, '3 changed files'));
    expect(on(FilesScreen, 'cutscene.cpp'), findsOneWidget);
    expect(find.text('1 more file on GitHub.'), findsOneWidget);
    await tap(tester, find.text('cutscene.cpp'));
    expect(find.text('  if (!scene.placed(kratos)) return;'), findsOneWidget);
    expect(find.text('See the rest on GitHub'), findsOneWidget);
    await tester.tap(find.byTooltip('Back').last);
    await settle(tester);
    await tester.tap(find.byTooltip('Back').last);
    await settle(tester);

    await tap(tester, find.text('Merge into main'));
    expect(find.text('Merge into main?'), findsOneWidget);
    expect(find.text('All its changes go in as one commit'), findsOneWidget);
    expect(find.text('Closes #63'), findsOneWidget);
    expect(hub.did('merge'), isEmpty);
    await tap(tester, on(Sheet, 'Merge'));
    expect(hub.did('merge').single, {'do': 'merge', 'number': 75, 'head': head, 'way': 'squash'});
    expect(on(PullScreen, 'Merged'), findsOneWidget);
    expect(find.text('Merge into main'), findsNothing);
  });

  testWidgets('a pull request with conflicts waits, and its agents are asked for changes', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first)..rooms = [kratosRoom];
    hub.pull75 = {
      ...hub.pull75,
      'fit': 'conflicts',
      'checks': 'failed',
      'parts': [
        {'name': 'Tests', 'state': 'failed'},
        {'name': 'Build', 'state': 'running'},
      ],
      'reviews': [
        {'by': 'careful-reader', 'at': 1, 'state': 'approved', 'body': ''},
        {'by': 'careful-reader', 'at': 2, 'state': 'changes_requested', 'body': 'Please test it at 30 FPS.'},
      ],
    };
    await show(tester, app, PullScreen(desk: app.pcs.first.desk(repo), number: 75));
    expect(find.text('Conflicts with main'), findsOneWidget);
    expect(find.text('Tests failed'), findsOneWidget);
    expect(find.text('Build is running'), findsOneWidget);
    // The last word counts, and it is in the conversation as well.
    expect(find.text('Asks for changes'), findsNWidgets(2));
    expect(find.text('Approved'), findsNothing);
    expect(find.text('Please test it at 30 FPS.'), findsOneWidget);
    expect(tester.widget<FilledButton>(find.ancestor(of: find.text('Merge into main'), matching: find.byType(FilledButton))).onPressed, isNull);

    await tap(tester, find.text('Ask changes'));
    await tester.enterText(find.byType(TextField), 'Try it at 30 FPS.');
    await tester.pump();
    await tap(tester, find.text('Send'));
    // The agents are at work there, so it goes to them as a note. Nothing is posted.
    expect(
      hub.remote.asked.last,
      'note kratos Pull request #75 (Keep Kratos alive in the mirror cutscene) needs changes before it can be merged:\n\nTry it at 30 FPS.',
    );
    expect(hub.did('comment'), isEmpty);

    await tap(tester, find.text('Write a comment'));
    await tester.enterText(find.byType(TextField), 'say that we look at it');
    await tap(tester, find.text('Let an agent write it'));
    expect(hub.did('write').single, {'do': 'write', 'number': 75, 'hint': 'say that we look at it'});
    expect(find.text('Claude is writing a reply'), findsOneWidget);
  });

  testWidgets('a new issue and a new pull request open when they are made', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first);
    await show(tester, app, ProjectScreen(desk: app.pcs.first.desk(repo)));
    await tap(tester, find.byTooltip('New issue'));
    await tester.enterText(find.byType(TextField).first, 'Sound is late');
    await tester.enterText(find.byType(TextField).last, 'By half a second.');
    await tester.pump();
    await tap(tester, on(IssueForm, 'Labels'));
    await tap(tester, on(LabelSheet, 'bug'));
    await tap(tester, on(LabelSheet, 'Done'));
    await tap(tester, find.text('Post on GitHub'));
    expect(hub.did('newIssue').single, {
      'do': 'newIssue',
      'title': 'Sound is late',
      'text': 'By half a second.',
      'labels': ['bug'],
    });
    expect(find.byType(IssueScreen), findsOneWidget);
    await tester.tap(find.byTooltip('Back').last);
    await settle(tester);

    await tap(tester, on(ProjectScreen, 'Pull requests 1'));
    await tap(tester, find.byTooltip('New pull request'));
    await tester.enterText(find.byType(TextField).first, 'Vulkan');
    await tester.pump();
    Finder make() => find.ancestor(of: find.text('Make pull request'), matching: find.byType(FilledButton));
    expect(tester.widget<FilledButton>(make()).onPressed, isNull);
    await tap(tester, find.text('Choose a branch'));
    await tap(tester, on(PickSheet, 'vulkan'));
    await tap(tester, make());
    expect(hub.did('newPull').single, {'do': 'newPull', 'title': 'Vulkan', 'text': '', 'branch': 'vulkan', 'base': 'main', 'draft': false});
    expect(find.byType(PullScreen), findsOneWidget);
  });

  testWidgets('search looks through the open ones here, and asks GitHub for closed ones', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first)..issueCount = 11;
    await show(tester, app, ProjectScreen(desk: app.pcs.first.desk(repo)));
    await tap(tester, find.byTooltip('Search'));
    await tester.enterText(find.byType(TextField), 'fps nadia');
    await settle(tester);
    expect(find.text('Harbor of Kirra FPS drops').hitTestable(), findsOneWidget);
    expect(find.text('FPS problem').hitTestable(), findsNothing);
    expect(hub.remote.sent.where((s) => s.$1.endsWith('/find')), isEmpty);
    await tap(tester, find.text('Closed'));
    expect(hub.remote.sent.last.$2, {'what': 'issues', 'words': 'fps nadia', 'which': 'closed'});
    expect(find.text('Asian version crashes'), findsOneWidget);
  });

  testWidgets('a release is finished on the phone and published by the PC after a question', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first);
    await show(tester, app, ProjectScreen(desk: app.pcs.first.desk(repo), part: 2));
    expect(find.text('v0.5.1  launcher fix for PLAY and the shader build'), findsOneWidget);
    expect(find.textContaining('3,725 downloads'), findsOneWidget);
    await tap(tester, find.byTooltip('New release'));
    expect(hub.did('keepRelease').single, {'do': 'keepRelease', 'release': null});
    expect(find.byType(ReleaseForm), findsOneWidget);
    await tester.enterText(find.byType(TextField).at(1), 'The mirror cutscene');
    await tap(tester, find.text('Let an agent write the notes'));
    // What was written goes to the PC first.
    expect(hub.acts.map((act) => act['do']).where((name) => name != 'seen'), ['keepRelease', 'keepRelease', 'notes']);
    expect((hub.did('keepRelease').last['release'] as Map)['title'], 'The mirror cutscene');
    expect(find.text('Claude is writing the notes'), findsOneWidget);
    await hub.moved(() {
      hub.jobs = [];
      hub.next = {
        ...hub.next!,
        'notes': '- Kratos lives',
        'by': 'claude',
        'files': [r'C:\build\a.zip', r'C:\build\b.zip'],
      };
      hub.sizes = [1048576, null];
    });
    await settle(tester);
    expect(find.text('- Kratos lives'), findsOneWidget);
    expect(find.text('The mirror cutscene'), findsOneWidget);
    expect(find.text('Notes by Claude'), findsOneWidget);
    expect(find.text('It is no longer in its folder'), findsOneWidget);
    await tap(tester, find.byTooltip('Take b.zip off'));
    await tester.pump(const Duration(seconds: 1));
    await settle(tester);
    expect((hub.did('keepRelease').last['release'] as Map)['files'], [r'C:\build\a.zip']);
    hub.sizes = [1048576];

    await tap(tester, find.text('Publish'));
    expect(find.text('Publish v0.5.2?'), findsOneWidget);
    expect(on(Sheet, 'The mirror cutscene'), findsOneWidget);
    expect(on(Sheet, 'Notes by Claude, checked by you'), findsOneWidget);
    expect(on(Sheet, 'Uploaded by Studio PC, not by this phone'), findsOneWidget);
    expect(on(Sheet, 'v0.2.2 stays the latest version'), findsOneWidget);
    await tap(tester, find.descendant(of: find.byType(Sheet), matching: find.byType(Switch)));
    expect(on(Sheet, 'It becomes the latest version'), findsOneWidget);
    expect(hub.did('release'), isEmpty);
    await tap(tester, on(Sheet, 'Publish'));
    expect((hub.did('keepRelease').last['release'] as Map)['pre'], isFalse);
    expect(hub.did('release').single, {'do': 'release', 'draft': false});
    expect(on(ReleaseForm, 'Studio PC is sending the files'), findsOneWidget);
    await hub.moved(() {
      hub.jobs = [];
      hub.next = null;
      hub.releases = [release('v0.5.2', 'v0.5.2: The mirror cutscene', 0, latest: true), ...hub.releases];
    });
    await settle(tester);
    expect(find.byType(ReleaseForm), findsNothing);
    expect(find.text('v0.5.2 is on GitHub.'), findsOneWidget);
    expect(find.text('v0.5.2  The mirror cutscene'), findsOneWidget);
  });

  testWidgets('a draft on GitHub is published after a question', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first);
    hub.releases = [
      release(
        'v0.6.0',
        'v0.6.0',
        0,
        draft: true,
        body: 'All new.',
        files: [
          {'name': 'game.zip', 'size': 2097152, 'downloads': 0},
        ],
      ),
      ...hub.releases,
    ];
    await show(tester, app, ProjectScreen(desk: app.pcs.first.desk(repo), part: 2));
    await tap(tester, on(ProjectScreen, 'v0.6.0'));
    expect(on(ReleaseScreen, 'All new.'), findsOneWidget);
    expect(on(ReleaseScreen, 'game.zip'), findsOneWidget);
    await tap(tester, on(ReleaseScreen, 'Publish'));
    expect(hub.did('publish'), isEmpty);
    await tap(tester, on(Sheet, 'Publish'));
    expect(hub.did('publish').single, {'do': 'publish', 'tag': 'v0.6.0'});
  });

  testWidgets('a room shows its issue and its branch, and makes the pull request', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first)..rooms = [kratosRoom];
    Map<String, dynamic> beside = {
      'repo': repo,
      'followed': true,
      'issue': hub.issue63,
      'branch': 'fix/63-kratos-dies',
      'base': 'main',
      'ways': ['rebase', 'merge'],
      'uncommitted': 2,
      'canMake': true,
    };
    hub.remote
      ..details = {
        'kratos': {...fullDetail(), 'id': 'kratos', 'busy': false, 'work': <Object>[], 'github': repo},
      }
      ..git.addAll({
        '/rooms/kratos/github': (_) => beside,
        '/rooms/kratos/github/pull': {
          'title': 'Kratos dies during cutscene',
          'text': 'The check waits now.\n\nFixes #63.',
          'branch': 'fix/63-kratos-dies',
          'base': 'main',
          'room': 'kratos',
          'draft': false,
        },
      });
    await show(tester, app, RoomScreen(app: app, pc: app.pcs.first, roomId: 'kratos', name: 'Kratos'));
    await tap(tester, find.text('Overview'));
    expect(on(RoomScreen, 'Issue 63 by nadia-b'), findsOneWidget);
    expect(on(RoomScreen, '2 files aren\'t committed yet'), findsOneWidget);
    await tap(tester, find.text('Make a pull request'));
    expect(find.textContaining('2 files aren\'t committed yet, so they are committed first.'), findsOneWidget);
    await tester.enterText(find.byType(TextField).first, 'Keep Kratos alive');
    await tester.pump();
    // The page can be left and opened again.
    await tester.tap(find.byTooltip('Back').last);
    await settle(tester);
    await tap(tester, find.text('Make a pull request'));
    expect(find.text('Keep Kratos alive'), findsOneWidget);
    beside = {...beside, 'pull': hub.pull75, 'canMake': false, 'uncommitted': 0};
    await tap(tester, find.text('Make pull request'));
    expect(hub.did('newPull').single, {
      'do': 'newPull',
      'title': 'Keep Kratos alive',
      'text': 'The check waits now.\n\nFixes #63.',
      'branch': 'fix/63-kratos-dies',
      'base': 'main',
      'room': 'kratos',
      'draft': false,
    });
    expect(find.byType(PullScreen), findsOneWidget);
    expect(app.drafts, isEmpty);
    await tester.tap(find.byTooltip('Back').last);
    await settle(tester);
    expect(on(RoomScreen, 'Pull request 75, checks passed, no conflicts'), findsOneWidget);
    await tap(tester, find.text('Merge into main'));
    await tap(tester, on(Sheet, 'Merge'));
    expect(hub.did('merge').single, {'do': 'merge', 'number': 75, 'head': head, 'way': 'rebase'});
  });

  testWidgets('a room offers to follow its project, and one without a project shows nothing', (tester) async {
    final app = project();
    final hub = FakeHub(app.pcs.first)..followed = false;
    final detail = {...fullDetail(), 'id': 'kratos', 'busy': false, 'work': <Object>[]};
    hub.remote
      ..details = {
        'kratos': {...detail, 'github': repo},
        'old': {...detail, 'id': 'old'},
      }
      ..git['/rooms/kratos/github'] = (_) => {
        'repo': repo,
        'followed': hub.followed,
        'base': 'main',
        'uncommitted': 0,
        'canMake': false,
        'open': [
          {'number': 63, 'title': 'Kratos dies'},
        ],
      };
    await show(tester, app, RoomScreen(app: app, pc: app.pcs.first, roomId: 'kratos', name: 'Kratos'));
    await tap(tester, find.text('Overview'));
    hub.remote.git['/rooms/kratos/github/issue'] = {'repo': repo, 'number': 63, 'name': 'Kratos dies', 'goal': 'Solve issue #63.', 'branch': 'fix/63'};
    await tap(tester, find.text('Follow this project'));
    expect(hub.remote.sent.firstWhere((sent) => sent.$1 == '/github/follow').$2, {'repo': repo});
    // An issue goes into the message, and nothing is sent.
    await tap(tester, find.text('Choose an issue'));
    await tap(tester, find.text('#63 Kratos dies'));
    expect(hub.remote.sent.last.$1, '/rooms/kratos/github/issue');
    expect(hub.remote.sent.last.$2, {'number': 63});
    expect(tester.widget<TextField>(find.byType(TextField).last).controller!.text, 'Solve issue #63.');
    await tap(tester, find.text('Overview'));
    expect(find.text('Open GoW-Ascension-Recomp'), findsOneWidget);
    await show(tester, app, RoomScreen(app: app, pc: app.pcs.first, roomId: 'old', name: 'Old'));
    await tap(tester, find.text('Overview').last);
    expect(find.text('GitHub').hitTestable(), findsNothing);
  });

  testWidgets('what the PC says on its line is shown, and news are told once', (tester) async {
    final alerts = _Alerts();
    final before = Notifier.instance;
    Notifier.instance = alerts;
    addTearDown(() => Notifier.instance = before);
    final app = project();
    final [studio, office, _] = app.pcs;
    final hub = FakeHub(studio);
    FakeHub(office);
    final lines = [
      for (final pc in [studio, office]) (pc.remote! as FakeRemote).line = StreamController<RemoteEvent>.broadcast(),
    ];
    for (final (i, pc) in [studio, office].indexed) {
      pc.reconnectNow();
      lines[i].add(RemoteEvent('connected', const {}));
    }
    await tester.pump();
    await show(tester, app, ProjectScreen(desk: studio.desk(repo)));
    hub
      ..issueCount = 42
      ..issues = [
        {...hub.issues.first, 'number': 76, 'title': 'A new one'},
        ...hub.issues,
      ];
    lines[0].add(RemoteEvent('github', {'type': 'github', 'repo': repo}));
    await tester.pump(const Duration(seconds: 1));
    await settle(tester);
    expect(on(ProjectScreen, 'A new one'), findsOneWidget);
    expect(app.projects.first.$2.issues, 42);

    final news = {'type': 'github_news', 'repo': repo, 'number': 76, 'pull': false, 'title': 'New issue in GoW-Ascension-Recomp', 'body': '#76 A new one'};
    // Both PCs have the project, and only the one it is shown through tells it.
    for (final line in lines) {
      line.add(RemoteEvent('github_news', news));
    }
    await tester.pump(const Duration(milliseconds: 50));
    expect(alerts.shown, ['Studio PC | github:$repo/issues/76 | New issue in GoW-Ascension-Recomp | #76 A new one']);

    // Nothing is told about the issue that is on screen.
    await tap(tester, find.text('Kratos dies during cutscene').last);
    lines[0].add(RemoteEvent('github_news', {...news, 'number': 63}));
    await tester.pump(const Duration(milliseconds: 50));
    expect(alerts.shown, hasLength(1));
    await tester.pumpWidget(const SizedBox());
    app.dispose();
  });

  for (final (size, text) in const [(Size(360, 740), 1.3), (Size(412, 892), 2.0), (Size(840, 480), 1.0)]) {
    testWidgets('every GitHub page fits ${size.width.round()} by ${size.height.round()} with text at $text', (tester) async {
      final app = project();
      withNew(app.pcs.first);
      final hub = FakeHub(app.pcs.first)
        ..rooms = [kratosRoom]
        ..sort = sorting()
        ..next = nextRelease()
        ..replies = {
          '63': {'text': 'Does it still happen?', 'by': 'claude'},
        };
      final desk = app.pcs.first.desk(repo);
      for (final page in [
        HomeScreen(app: app),
        GitHubScreen(app: app),
        ProjectScreen(desk: desk),
        ProjectScreen(desk: desk, part: 1),
        ProjectScreen(desk: desk, part: 2),
        IssueScreen(desk: desk, number: 63),
        SortScreen(desk: desk),
        PullScreen(desk: desk, number: 75),
        FilesScreen(desk: desk, pull: Pull.fromJson(hub.pull75)),
        ReleaseForm(desk: desk),
        IssueForm(desk: desk),
        PullForm(desk: desk),
      ]) {
        await show(tester, app, page, size: size, text: text);
        expect(tester.takeException(), isNull, reason: '${page.runtimeType}');
        await tester.pumpWidget(const SizedBox());
      }
      app.dispose();
    });
  }
}
