import 'package:material_ui/material_ui.dart';

import 'github.dart';
import 'notify.dart';
import 'screens/github.dart';
import 'screens/home.dart';
import 'screens/pair.dart';
import 'screens/room.dart';
import 'state.dart';
import 'ui.dart';

final navigator = GlobalKey<NavigatorState>();

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final app = AppState();
  try {
    await Notifier.instance.init();
  } catch (_) {
    // The app works without alerts.
  }
  Notifier.instance.onOpen = (pcId, roomId) => openRoom(app, pcId, roomId);
  runApp(AgentRoomApp(app: app));
  await app.load();
  final launched = await Notifier.instance.launchRoom();
  if (launched != null) openRoom(app, launched.$1, launched.$2);
}

// Opens the room, or the issue on GitHub, that an alert was about.
void openRoom(AppState app, String pcId, String roomId) {
  final nav = navigator.currentState;
  final pc = app.pcs.where((pc) => pc.id == pcId).firstOrNull;
  if (nav == null || pc == null) return;
  nav.popUntil((route) => route.isFirst);
  final git = readGitPlace(roomId);
  if (git != null) {
    nav.push(
      MaterialPageRoute<void>(
        builder: (_) => gitScreen(app, pc.desk(git.$1), number: git.$2, pull: git.$3),
      ),
    );
    return;
  }
  final name = pc.rooms.where((room) => room.id == roomId).firstOrNull?.name ?? 'Room';
  nav.push(
    MaterialPageRoute<void>(
      builder: (_) => RoomScreen(app: app, pc: pc, roomId: roomId, name: name),
    ),
  );
}

class AgentRoomApp extends StatelessWidget {
  const AgentRoomApp({super.key, required this.app});
  final AppState app;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'AI Agent Room',
      debugShowCheckedModeBanner: false,
      navigatorKey: navigator,
      theme: appTheme(),
      home: ListenableBuilder(
        listenable: app,
        builder: (context, _) {
          if (!app.loaded) return const Scaffold();
          return app.pcs.isEmpty ? PairScreen(app: app) : HomeScreen(app: app);
        },
      ),
    );
  }
}
