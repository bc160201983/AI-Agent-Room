// Starting a workstream or a room from the phone, with made-up PCs.
import 'package:agent_room_remote/api.dart';
import 'package:agent_room_remote/form.dart';
import 'package:agent_room_remote/models.dart';
import 'package:agent_room_remote/screens/home.dart';
import 'package:agent_room_remote/screens/new.dart';
import 'package:agent_room_remote/screens/new_sheets.dart';
import 'package:agent_room_remote/screens/room.dart';
import 'package:agent_room_remote/state.dart';
import 'package:agent_room_remote/ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fakes.dart';
import 'fakes_more.dart';

Future<void> settle(WidgetTester tester) async {
  for (var i = 0; i < 12; i++) {
    await tester.pump(const Duration(milliseconds: 60));
  }
}

void main() {
  // The app with the New page open, on a screen tall enough for all of it.
  Future<(AppState, FakeRemote)> open(WidgetTester tester, {Size size = const Size(412, 1900), double text = 1, void Function(AppState app)? first}) async {
    tester.view
      ..physicalSize = size * 3
      ..devicePixelRatio = 3;
    tester.platformDispatcher.textScaleFactorTestValue = text;
    addTearDown(tester.view.reset);
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
    final app = shop();
    final remote = withNew(app.pcs.first);
    first?.call(app);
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
    await tester.tap(find.text('New'));
    await settle(tester);
    expect(find.byType(NewPage), findsOneWidget);
    return (app, remote);
  }

  final page = find.byType(NewPage);
  Finder on(Type sheet, Finder what) => find.descendant(of: find.byType(sheet), matching: what);
  Finder text(String words) => find.descendant(of: page, matching: find.text(words));
  Future<void> tap(WidgetTester tester, Finder what) async {
    await tester.ensureVisible(what);
    await settle(tester);
    await tester.tap(what);
    await settle(tester);
  }

  Finder row(String title) => find.ancestor(of: text(title), matching: find.byType(FormRow));

  testWidgets('starts a workstream with what the pictures show', (tester) async {
    final (app, remote) = await open(tester);
    // The project of the latest room, the branch that is checked out, and Claude with its own model.
    expect(text('shop'), findsOneWidget);
    expect(text(r'C:\Projects\shop'), findsOneWidget);
    expect(text('Current branch'), findsOneWidget);
    expect(text('main'), findsOneWidget);
    expect(text('Opus 5.6, high effort'), findsNWidgets(2));
    expect(find.descendant(of: row('ChatGPT'), matching: find.text('93% of its week is used')), findsOneWidget);
    expect(text('Gemini 4 Neon, high effort'), findsOneWidget);

    await tester.enterText(find.byType(TextField), 'Fix the cart total\nAll tests must pass.');
    await tap(tester, text('Current branch'));
    expect(on(BranchSheet, find.text('This project isn\'t on GitHub')), findsOneWidget);
    await tester.tap(on(BranchSheet, find.text('New branch on GitHub')));
    await tester.tap(on(BranchSheet, find.text('New branch')));
    await settle(tester);
    expect(on(BranchSheet, find.text('workstream/fix-the-cart-total')), findsOneWidget);
    await tester.enterText(on(BranchSheet, find.byType(TextField)), 'fix cart total');
    await tester.tap(on(BranchSheet, find.text('Done')));
    await settle(tester);
    expect(text('New branch'), findsOneWidget);
    expect(text('fix-cart-total, from main'), findsOneWidget);

    // Another model for the orchestrator. Until the agents are touched, its agent does the tasks with it.
    await tap(tester, row('Claude').first);
    await tester.tap(on(ModelSheet, find.text('Sonnet 5.6')));
    await settle(tester);
    await tester.tap(on(ModelSheet, find.text('Max')));
    await settle(tester);
    await tester.tap(on(ModelSheet, find.text('Done')));
    await settle(tester);
    expect(text('Sonnet 5.6, max effort'), findsNWidgets(2));

    // Gemini helps too, with a lower effort, and two agents work at once.
    await tap(tester, find.descendant(of: row('Gemini'), matching: find.byType(Switch)));
    await tap(tester, row('Gemini'));
    expect(on(ModelSheet, find.text('Sonnet 5.6')), findsNothing);
    await tester.tap(on(ModelSheet, find.text('Low')));
    await settle(tester);
    await tester.tap(on(ModelSheet, find.text('Done')));
    await settle(tester);
    expect(text('Gemini 4 Neon, low effort'), findsOneWidget);
    expect(text('The orchestrator decides, up to 4'), findsOneWidget);
    await tap(tester, find.byTooltip('More'));
    expect(text('One task after another'), findsOneWidget);
    await tap(tester, find.byTooltip('More'));
    expect(text('Each in its own copy'), findsOneWidget);

    await tap(tester, text('Low autonomy'));
    await tester.tap(on(LevelSheet, find.text('Medium autonomy')));
    await settle(tester);
    await tap(tester, text('Check before work goes in'));
    await tester.enterText(on(CheckSheet, find.byType(TextField)), ' npm test ');
    await tester.tap(on(CheckSheet, find.text('Done')));
    await settle(tester);
    expect(text('Runs your tests and builds by itself.'), findsOneWidget);
    expect(text('npm test'), findsOneWidget);

    await tester.tap(text('Start on Studio PC'));
    await settle(tester);
    expect(remote.wanted.single..remove('request'), {
      'workstream': true,
      'text': 'Fix the cart total\nAll tests must pass.',
      'folder': r'C:\Projects\shop',
      'readOnly': false,
      'orchestrator': {'agent': 'claude', 'model': 'claude-sonnet-5-6', 'effort': 'max'},
      'agents': [
        {'agent': 'claude', 'model': 'claude-sonnet-5-6', 'effort': 'max'},
        {'agent': 'gemini', 'model': 'gemini-4-neon-high', 'effort': 'low'},
      ],
      'parallel': 2,
      'fixed': true,
      'check': 'npm test',
      'autonomy': 'medium',
      'branch': {'mode': 'local', 'name': 'fix-cart-total'},
    });
    // The new room is open, and closing it goes back home.
    expect(find.byType(RoomScreen), findsOneWidget);
    expect(page, findsNothing);
    expect(app.drafts, isEmpty);
    expect(app.pcs.first.rooms.first.name, 'Made here');
    await tester.pageBack();
    await settle(tester);
    expect(find.byType(HomeScreen), findsOneWidget);
  });

  testWidgets('a workstream needs a goal, and what can\'t work is not offered', (tester) async {
    final (_, remote) = await open(tester);
    await tester.tap(text('Start on Studio PC'));
    await settle(tester);
    expect(text('Write what should be finished first.'), findsOneWidget);
    expect(tester.testTextInput.isVisible, isTrue);
    await tester.enterText(find.byType(TextField), 'Look around');
    await settle(tester);
    expect(text('Write what should be finished first.'), findsNothing);

    // Without Git there are no branches, and agents work one at a time.
    await tap(tester, text('shop'));
    expect(on(FolderSheet, find.text('No folder')), findsNothing);
    await tester.tap(on(FolderSheet, find.text('search')));
    await settle(tester);
    expect(text('No branch'), findsOneWidget);
    expect(text('One at a time. More needs a Git project with a commit.'), findsOneWidget);
    expect(find.byTooltip('More'), findsNothing);

    // Read only hides what would change something, and doesn't ask for it either.
    await tap(tester, text('Read only'));
    for (final gone in ['No branch', 'At once', 'Low autonomy', 'Check before work goes in']) {
      expect(text(gone), findsNothing, reason: gone);
    }
    // Nobody left to do the tasks.
    await tap(tester, find.byType(Switch).first);
    await tester.tap(text('Start on Studio PC'));
    await settle(tester);
    expect(find.text('Allow at least one agent to take tasks.'), findsOneWidget);
    expect(remote.wanted, isEmpty);
    await tap(tester, find.byType(Switch).first);
    await tester.tap(text('Start on Studio PC'));
    await settle(tester);
    final wanted = remote.wanted.single;
    expect((wanted['readOnly'], wanted['folder'], wanted.containsKey('branch'), wanted.containsKey('parallel')), (true, r'C:\Projects\search', false, false));
  });

  testWidgets('makes a room with or without a first message', (tester) async {
    final (app, remote) = await open(tester);
    await tester.tap(text('Room'));
    await settle(tester);
    expect(text('Make the room on Studio PC'), findsOneWidget);
    expect(text('Claude leads'), findsOneWidget);
    expect(text('Current branch'), findsNothing);
    await tap(tester, text('Claude leads'));
    await tester.tap(on(AgentSheet, find.text('ChatGPT')));
    await settle(tester);
    expect(text('ChatGPT leads'), findsOneWidget);
    expect(text('GPT-6.3 Astra, high effort'), findsOneWidget);
    await tap(tester, text('Pipeline'));
    expect(text('Claude plans'), findsOneWidget);
    expect(text('ChatGPT builds'), findsOneWidget);
    expect(text('Gemini reviews'), findsOneWidget);
    await tap(tester, text('Council'));
    expect(text('Gemini is the judge'), findsOneWidget);
    await tap(tester, text('Run commands without asking'));
    await tap(tester, text('shop'));
    await tester.tap(on(FolderSheet, find.text('No folder')));
    await settle(tester);
    await tester.enterText(find.byType(TextField), 'Which currency rounds differently?');
    await settle(tester);
    // An agent that couldn't start is said in the new room.
    remote.startFails = 'Claude is not signed in.';
    await tester.tap(text('Start on Studio PC'));
    await settle(tester);
    expect(remote.wanted.single..remove('request'), {
      'workstream': false,
      'text': 'Which currency rounds differently?',
      'readOnly': false,
      'mode': 'council',
      'lead': 'gemini',
      'runCommands': true,
    });
    expect(find.byType(RoomScreen), findsOneWidget);
    expect(find.text('Claude is not signed in.'), findsOneWidget);
    expect(app.drafts, isEmpty);
  });

  testWidgets('asking again after a lost answer names the same request', (tester) async {
    final (app, remote) = await open(tester);
    await tester.enterText(find.byType(TextField), 'Fix it');
    remote.makeFails = ApiError('The PC did not answer.');
    for (var i = 0; i < 2; i++) {
      await tester.tap(text('Start on Studio PC'));
      await settle(tester);
    }
    expect(page, findsOneWidget);
    expect(find.text('The PC did not answer.'), findsWidgets);
    expect(app.drafts['new'], 'Fix it');
    expect(remote.wanted[1]['request'], remote.wanted[0]['request']);
    // Something else is another request.
    await tester.enterText(find.byType(TextField), 'Fix it all');
    await tester.tap(text('Start on Studio PC'), warnIfMissed: false);
    await settle(tester);
    ScaffoldMessenger.of(tester.element(page)).clearSnackBars();
    await settle(tester);
    if (remote.wanted.length < 3) {
      await tester.tap(text('Start on Studio PC'));
      await settle(tester);
    }
    expect(remote.wanted.last['request'], isNot(remote.wanted.first['request']));
    // The words are still there after closing the page.
    await tester.tap(find.byTooltip('Close'));
    await settle(tester);
    await tester.tap(find.text('New'));
    await settle(tester);
    expect(text('Fix it all'), findsOneWidget);
  });

  testWidgets('looks through the folders of the PC', (tester) async {
    final (_, remote) = await open(tester);
    await tap(tester, text('shop'));
    expect(on(FolderSheet, find.text('Project on Studio PC')), findsOneWidget);
    await tester.tap(on(FolderSheet, find.text('Another folder')));
    await settle(tester);
    expect(on(FolderSheet, find.text('Home')), findsOneWidget);
    // A folder that can't be opened says so, and the list stays.
    await tester.tap(on(FolderSheet, find.text(r'D:\')));
    await settle(tester);
    expect(on(FolderSheet, find.textContaining('doesn’t let the app')), findsOneWidget);
    expect(on(FolderSheet, find.text('Home')), findsOneWidget);
    await tester.tap(on(FolderSheet, find.text(r'C:\')));
    await settle(tester);
    await tester.tap(on(FolderSheet, find.text('Projects')));
    await settle(tester);
    expect(on(FolderSheet, find.text(r'Up to C:\')), findsOneWidget);
    await tester.scrollUntilVisible(on(FolderSheet, find.text('3 more folders aren\'t shown.')), 200, scrollable: on(FolderSheet, find.byType(Scrollable)));
    await tester.scrollUntilVisible(on(FolderSheet, find.text('notes')), -100, scrollable: on(FolderSheet, find.byType(Scrollable)));
    await tester.tap(on(FolderSheet, find.text('notes')));
    await settle(tester);
    expect(on(FolderSheet, find.text('No folders in here.')), findsOneWidget);
    await tester.tap(on(FolderSheet, find.text('Use notes')));
    await settle(tester);
    expect(find.byType(FolderSheet), findsNothing);
    expect(text('notes'), findsOneWidget);
    expect(text('Commit once on the PC to use branches.'), findsOneWidget);
    expect(remote.wanted, isEmpty);
  });

  testWidgets('an older PC, one that is off, and one without agents say what to do', (tester) async {
    final (app, _) = await open(tester);
    await tester.enterText(find.byType(TextField), 'Fix it');
    bool canStart() => tester.widget<FilledButton>(find.byType(FilledButton).last).onPressed != null;
    expect(canStart(), isTrue);
    await tap(tester, text('Office PC'));
    expect(text('AI Agent Room on Office PC is too old for this. Update it there, then start work from here.'), findsOneWidget);
    expect(canStart(), false);
    // A PC that is off can't be chosen.
    await tap(tester, text('Laptop'));
    expect(text('Start on Office PC'), findsOneWidget);
    (app.pcs[1].remote! as FakeRemote).offers = {...offers, 'agents': <Object>[]};
    await tap(tester, text('Try again'));
    expect(text('No agent is connected on Office PC. Connect one there, in Settings.'), findsOneWidget);
    expect(canStart(), false);
    // What was chosen for the first PC is still there.
    await tap(tester, text('Studio PC'));
    expect(text(r'C:\Projects\shop'), findsOneWidget);
    expect(text('Fix it'), findsOneWidget);
    expect(canStart(), true);
    // The line drops while the page is open.
    app.pcs.first
      ..link = Link.offline
      ..notifyListeners();
    await settle(tester);
    expect(find.textContaining('Studio PC can\'t be reached now.'), findsOneWidget);
    expect(canStart(), false);
  });

  testWidgets('with one PC there is nothing to choose', (tester) async {
    final (app, _) = await open(tester, first: (app) => app.pcs = [app.pcs.first]);
    expect(app.pcs.length, 1);
    expect(text('Studio PC'), findsNothing);
    expect(text('Start on Studio PC'), findsOneWidget);
  });

  // Small phones, large text and an open keyboard: anything that doesn't fit fails the test by itself.
  for (final (size, scale, keyboard) in const [
    (Size(320, 568), 1.0, 0.0),
    (Size(360, 640), 1.0, 290.0),
    (Size(360, 740), 1.3, 0.0),
    (Size(320, 640), 2.0, 0.0),
    (Size(360, 740), 2.0, 300.0),
    (Size(840, 480), 1.0, 0.0),
    (Size(800, 360), 1.0, 200.0),
    (Size(800, 1280), 1.0, 0.0),
  ]) {
    testWidgets('the New page fits ${size.width.round()} by ${size.height.round()} with text at $scale and a keyboard of $keyboard', (tester) async {
      final (app, _) = await open(tester, size: size, text: scale);
      tester.view.viewInsets = FakeViewPadding(bottom: keyboard * 3);
      await settle(tester);
      Future<void> scroll() async {
        for (final list in [find.byType(ListView).last, find.byType(CustomScrollView)]) {
          if (list.evaluate().isEmpty) continue;
          for (final way in [-2000.0, 2000.0]) {
            await tester.drag(list.last, Offset(0, way), warnIfMissed: false);
            await settle(tester);
          }
        }
        expect(tester.takeException(), isNull);
      }

      await scroll();
      final form = tester.element(page);
      final shopGit = FolderInfo.fromJson(gits[r'C:\Projects\website']!);
      final choices = NewChoices.fromJson(offers);
      for (final sheet in <Widget>[
        ModelSheet(
          title: 'Orchestrator',
          about: 'Plans the work and checks the results.',
          agents: choices.agents,
          pick: Pick.usual(choices.agents.first),
          onPick: (_) {},
        ),
        AgentSheet(
          title: 'Who leads',
          about: 'The model of each agent is set on Studio PC, in Settings.',
          agents: choices.agents,
          chosen: 'claude',
          onPick: (_) {},
        ),
        FolderSheet(pc: app.pcs.first, projects: choices.projects, chosen: choices.projects.first, canSkip: true, onPick: (_) {}),
        FolderSheet(pc: app.pcs.first, projects: const [], chosen: null, canSkip: false, onPick: (_) {}),
        BranchSheet(git: shopGit, mode: 'local', name: 'workstream/fix-the-cart-total-and-remove-the', onPick: (_, _) {}),
        LevelSheet(levels: choices.levels, chosen: 'low', onPick: (_) {}),
        CheckSheet(check: 'npm test', apart: true, onPick: (_) {}),
      ]) {
        showSheet(form, (_) => sheet);
        await settle(tester);
        expect(find.byWidget(sheet), findsOneWidget);
        await scroll();
        Navigator.of(form).pop();
        await settle(tester);
      }
      await tester.tap(text('Room'));
      await settle(tester);
      await scroll();
    });
  }

  test('names a branch after the goal, in whole words', () {
    expect(suggestedBranch('Fix the cart total\nAnd more'), 'workstream/fix-the-cart-total');
    expect(suggestedBranch('Fix the cart total, remove the code nobody uses, and show prices'), 'workstream/fix-the-cart-total-remove-the-code');
    expect(suggestedBranch(' !? '), 'workstream/work');
    expect(suggestedBranch('a' * 60), 'workstream/${'a' * 40}');
  });

  test('keeps an effort only where the model takes it', () {
    final [claude, chatgpt, gemini] = NewChoices.fromJson(offers).agents;
    expect(Pick.usual(gemini).toJson(), {'agent': 'gemini', 'model': 'gemini-4-neon-high', 'effort': 'high'});
    expect(Pick.fit('chatgpt', chatgpt.models.first, 'max').words, 'GPT-6.3 Astra, auto effort');
    expect(Pick.fit('gemini', gemini.models.last, 'high').words, 'Default model');
    expect(Pick.fit('claude', claude.models.first, 'xhigh').words, 'Opus 5.6, extra high effort');
    expect(modelWords(ModelOffer.fromJson(const {'name': 'fable'})), 'Fable');
    expect((folderName(r'C:\Projects\shop'), folderName(r'C:\'), folderName('/home/sam/shop')), ('shop', r'C:\', 'shop'));
  });
}
