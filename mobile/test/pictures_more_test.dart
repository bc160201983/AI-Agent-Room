// Draws the side chat, the board and the overview with made-up work. Set PHONE_PICTURES to a folder to run it.
import 'dart:io';
import 'dart:ui' as ui;

import 'package:agent_room_remote/models.dart';
import 'package:agent_room_remote/screens/change.dart';
import 'package:agent_room_remote/screens/home.dart';
import 'package:agent_room_remote/screens/new.dart';
import 'package:agent_room_remote/screens/pc.dart';
import 'package:agent_room_remote/screens/room.dart';
import 'package:agent_room_remote/state.dart';
import 'package:agent_room_remote/ui.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fakes.dart';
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

  Future<void> draw(WidgetTester tester, String name, Widget page, {Future<void> Function()? then, double text = 1}) async {
    tester.view
      ..physicalSize = const Size(412, 892) * 2.5
      ..devicePixelRatio = 2.5
      ..padding = const FakeViewPadding(top: 34 * 2.5, bottom: 20 * 2.5)
      ..viewPadding = const FakeViewPadding(top: 34 * 2.5, bottom: 20 * 2.5);
    tester.platformDispatcher.textScaleFactorTestValue = text;
    addTearDown(tester.view.reset);
    addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
    final key = GlobalKey();
    await tester.pumpWidget(
      RepaintBoundary(
        key: key,
        child: MaterialApp(debugShowCheckedModeBanner: false, theme: appTheme(), home: const Scaffold()),
      ),
    );
    tester.state<NavigatorState>(find.byType(Navigator)).push(MaterialPageRoute<void>(builder: (_) => page));
    Future<void> settle() async {
      for (var i = 0; i < 12; i++) {
        await tester.pump(const Duration(milliseconds: 60));
      }
    }

    await settle();
    if (then != null) {
      await then();
      await settle();
    }
    await tester.runAsync(() async {
      final image = await (key.currentContext!.findRenderObject()! as RenderRepaintBoundary).toImage(pixelRatio: 2.5);
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      File('$folder/$name.png').writeAsBytesSync(bytes!.buffer.asUint8List());
    });
    await tester.pumpWidget(const SizedBox());
  }

  RoomScreen screen(AppState app) => RoomScreen(app: app, pc: app.pcs.first, roomId: 'checkout', name: 'Checkout cleanup');

  AppState full({Map<String, dynamic>? side}) {
    final app = shop();
    final pc = app.pcs.first..approvals.clear();
    (pc.remote! as FakeRemote).details = {'checkout': fullDetail(side: side)};
    return app;
  }

  testWidgets('side chat', (tester) async {
    await draw(tester, 'side', screen(full()), then: () => tester.tap(find.text('Side chat')));
    await draw(tester, 'side-empty', screen(full(side: const {'agent': 'claude', 'messages': <Object>[]})), then: () => tester.tap(find.text('Side chat')));
  }, skip: skip);

  testWidgets('starting a workstream and a room', (tester) async {
    const goal = 'Fix the cart total, remove the code nobody uses, and show prices in the shop\'s currency. All tests must pass.';
    AppState ready({String words = goal}) {
      final app = shop();
      app.pcs.forEach(withNew);
      if (words.isNotEmpty) app.drafts['new'] = words;
      return app;
    }

    Future<void> still() async {
      for (var i = 0; i < 8; i++) {
        await tester.pump(const Duration(milliseconds: 60));
      }
    }

    Future<void> tap(Finder what) async {
      await tester.ensureVisible(what);
      await still();
      await tester.tap(what);
      await still();
    }

    // Down to a row, so that it is there to tap.
    Future<void> down(String words) async {
      await tester.scrollUntilVisible(find.text(words), 200, scrollable: find.byType(Scrollable).first);
      await still();
    }

    Future<void> end() async {
      for (var i = 0; i < 4; i++) {
        await tester.drag(find.byType(ListView), const Offset(0, -900));
        await still();
      }
    }

    // As chosen in the pictures the design was approved with.
    Future<void> choose() async {
      await tap(find.text('Current branch'));
      await tester.tap(find.text('New branch'));
      await still();
      await tester.enterText(find.byType(TextField).last, 'fix-cart-total');
      await tester.tap(find.text('Done'));
      await still();
      await down('Gemini');
      await tap(find.byType(Switch).at(2));
      await down('Check before work goes in');
      await tap(find.byTooltip('More'));
      await tap(find.text('Check before work goes in'));
      await tester.enterText(find.byType(TextField).last, 'npm test');
      await tester.tap(find.text('Done'));
      await still();
      await tester.drag(find.byType(ListView), const Offset(0, 3000));
      await still();
    }

    debugDisableShadows = false;
    await draw(tester, 'new-home', HomeScreen(app: ready()));
    debugDisableShadows = true;
    await draw(tester, 'new', NewPage(app: ready()), then: choose);
    await draw(
      tester,
      'new-end',
      NewPage(app: ready()),
      then: () async {
        await choose();
        await end();
      },
    );
    await draw(tester, 'new-folder', NewPage(app: ready()), then: () => tap(find.text('shop')));
    await draw(
      tester,
      'new-browse',
      NewPage(app: ready()),
      then: () async {
        await tap(find.text('shop'));
        await tester.tap(find.text('Another folder'));
        await still();
        await tester.tap(find.text(r'C:\').last);
        await still();
        await tester.tap(find.text('Projects').last);
      },
    );
    await draw(
      tester,
      'new-model',
      NewPage(app: ready()),
      then: () async {
        await down('Orchestrator');
        await tap(find.text('Claude').first);
      },
    );
    await draw(
      tester,
      'new-branch',
      NewPage(app: ready()),
      then: () async {
        await tap(find.text('Current branch'));
        await tester.tap(find.text('New branch'));
      },
    );
    await draw(
      tester,
      'new-level',
      NewPage(app: ready()),
      then: () async {
        await down('Low autonomy');
        await tap(find.text('Low autonomy'));
      },
    );
    Future<void> room() => tap(find.text('Room'));
    await draw(
      tester,
      'new-room',
      NewPage(app: ready(words: '')),
      then: room,
    );
    await draw(
      tester,
      'new-room-end',
      NewPage(app: ready(words: '')),
      then: () async {
        await room();
        await tap(find.text('Pipeline'));
        await end();
      },
    );
    await draw(tester, 'new-large-text', NewPage(app: ready()), text: 1.5);
    await draw(tester, 'new-large-text-end', NewPage(app: ready()), text: 1.5, then: end);
    await draw(tester, 'new-old-pc', NewPage(app: shop()));
  }, skip: skip);

  testWidgets('deleting a room', (tester) async {
    await draw(tester, 'delete', screen(full()), then: () => tester.tap(find.byTooltip('Delete workstream')));
    await draw(tester, 'delete-large-text', screen(full()), text: 1.5, then: () => tester.tap(find.byTooltip('Delete workstream')));
  }, skip: skip);

  testWidgets('board', (tester) async {
    Future<void> open() async {
      await tester.tap(find.textContaining('Board '));
      for (var i = 0; i < 8; i++) {
        await tester.pump(const Duration(milliseconds: 60));
      }
    }

    await draw(tester, 'chat', screen(full()));
    await draw(tester, 'board', screen(full()), then: open);
    await draw(tester, 'board-large-text', screen(full()), text: 1.5, then: open);
    await draw(
      tester,
      'board-todo',
      screen(full()),
      then: () async {
        await open();
        await tester.tap(find.text('To do'));
      },
    );
    await draw(
      tester,
      'board-blocked',
      screen(full()),
      then: () async {
        await open();
        await tester.tap(find.text('Blocked'));
      },
    );
    await draw(
      tester,
      'task',
      screen(full()),
      then: () async {
        await open();
        await tester.tap(find.text('Done'));
        for (var i = 0; i < 20; i++) {
          await tester.pump(const Duration(milliseconds: 60));
        }
        await tester.tap(find.text('Add up prices in the cart'));
      },
    );
    await draw(
      tester,
      'board-list',
      screen(full()),
      then: () async {
        await open();
        await tester.tap(find.byTooltip('Show a list'));
      },
    );
  }, skip: skip);

  testWidgets('overview', (tester) async {
    await draw(tester, 'overview', screen(full()), then: () => tester.tap(find.text('Overview')));
    await draw(
      tester,
      'overview-below',
      screen(full()),
      then: () async {
        await tester.tap(find.text('Overview'));
        for (var i = 0; i < 10; i++) {
          await tester.pump(const Duration(milliseconds: 60));
        }
        await tester.drag(find.byType(ListView).last, const Offset(0, -640));
        await tester.pump();
        await tester.tap(find.text('Key decisions'));
      },
    );
    await draw(tester, 'change', ChangeScreen(change: Change.fromJson(changes[1]), load: (_) async => Change.fromJson({...changes[1], 'diff': cartDiff})));
    final app = shop();
    (app.pcs[1].remote! as FakeRemote).plans = plans;
    await draw(tester, 'pc-limits', PcPage(app: app, pc: app.pcs[1]));
  }, skip: skip);
}
