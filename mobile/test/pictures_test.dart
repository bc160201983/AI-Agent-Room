// Draws the screens with made-up rooms, to look at them without a phone. Set PHONE_PICTURES to a folder to run it.
import 'dart:convert';
import 'dart:io';
import 'dart:ui' as ui;

import 'package:agent_room_remote/screens/home.dart';
import 'package:agent_room_remote/screens/pair.dart';
import 'package:agent_room_remote/screens/pc.dart';
import 'package:agent_room_remote/screens/room.dart';
import 'package:agent_room_remote/screens/settings.dart';
import 'package:agent_room_remote/state.dart';
import 'package:agent_room_remote/ui.dart';
import 'package:flutter/rendering.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

import 'fakes.dart';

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

  Future<void> draw(
    WidgetTester tester,
    String name,
    Widget page, {
    Future<void> Function()? then,
    bool back = false,
    Size size = const Size(412, 892),
    double text = 1,
  }) async {
    // The shadows of a test are black outlines.
    debugDisableShadows = false;
    final pushedPage = back ? page : null;
    tester.view
      ..physicalSize = size * 2.5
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
        child: MaterialApp(debugShowCheckedModeBanner: false, theme: appTheme(), home: pushedPage == null ? page : const Scaffold()),
      ),
    );
    await tester.pump(const Duration(milliseconds: 300));
    if (pushedPage != null) {
      // Opened from another screen, so it has its way back.
      tester.state<NavigatorState>(find.byType(Navigator)).push(MaterialPageRoute<void>(builder: (_) => pushedPage));
      for (var i = 0; i < 12; i++) {
        await tester.pump(const Duration(milliseconds: 60));
      }
    }
    if (then != null) {
      await then();
      for (var i = 0; i < 8; i++) {
        await tester.pump(const Duration(milliseconds: 60));
      }
    }
    await tester.runAsync(() async {
      final image = await (key.currentContext!.findRenderObject()! as RenderRepaintBoundary).toImage(pixelRatio: 2.5);
      final bytes = await image.toByteData(format: ui.ImageByteFormat.png);
      File('$folder/$name.png').writeAsBytesSync(bytes!.buffer.asUint8List());
    });
    await tester.pumpWidget(const SizedBox());
    debugDisableShadows = true;
  }

  RoomScreen checkoutRoom(AppState app) => RoomScreen(app: app, pc: app.pcs.first, roomId: 'checkout', name: 'Checkout cleanup');

  testWidgets('home', (tester) async {
    final app = shop();
    await draw(tester, 'home', HomeScreen(app: app));
    await draw(tester, 'home-below', HomeScreen(app: app), then: () => tester.drag(find.byType(ListView).first, const Offset(0, -640)));
    await draw(tester, 'home-large-text', HomeScreen(app: app), text: 1.5);
    app.pcs.first
      ..approvals.clear()
      ..rooms = [
        for (final r in app.pcs.first.rooms)
          if (!r.busy) r,
      ];
    await draw(tester, 'home-quiet', HomeScreen(app: app));
  }, skip: skip);

  testWidgets('one PC', (tester) async {
    final app = shop();
    await draw(tester, 'pc', PcPage(app: app, pc: app.pcs[1]), back: true);
    await draw(tester, 'pc-offline', PcPage(app: app, pc: app.pcs[2]), back: true);
    await draw(tester, 'settings', SettingsScreen(app: app), back: true);
  }, skip: skip);

  testWidgets('a room', (tester) async {
    final app = shop();
    await draw(tester, 'room-approval', checkoutRoom(app), back: true);
    await draw(tester, 'room-large-text', checkoutRoom(app), back: true, text: 1.5);
    final first = app.pcs.first..approvals.clear();
    (first.remote! as FakeRemote).details = {'checkout': checkoutDetail(asking: false), 'review': cartReview};
    await draw(tester, 'room-working', checkoutRoom(app), back: true);
    await draw(tester, 'room-agents', checkoutRoom(app), back: true, then: () => tester.tap(find.text('Checking the cart totals')));
    await draw(tester, 'room-tasks', checkoutRoom(app), back: true, then: () => tester.tap(find.textContaining('Board ')));
    await draw(tester, 'room-reply', RoomScreen(app: app, pc: first, roomId: 'review', name: 'Cart review'), back: true);
    (first.remote! as FakeRemote).details = {
      'checkout': {
        // The PC marks what was running as stopped.
        ...jsonDecode(jsonEncode(checkoutDetail(asking: false)).replaceAll('"state":"running"', '"state":"stopped"')) as Map<String, dynamic>,
        'busy': false,
        'work': <Object>[],
        'plans': <Object>[],
        'canContinue': true,
      },
    };
    await draw(tester, 'room-stopped', checkoutRoom(app), back: true);
  }, skip: skip);

  testWidgets('pairing', (tester) async {
    await draw(tester, 'pair-first', PairScreen(app: AppState()..loaded = true));
    await draw(tester, 'pair-more', PairScreen(app: shop()), back: true);
  }, skip: skip);
}
