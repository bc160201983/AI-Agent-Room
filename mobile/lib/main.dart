import 'package:material_ui/material_ui.dart';

import 'notify.dart';
import 'screens/pair.dart';
import 'screens/room.dart';
import 'screens/rooms.dart';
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
  Notifier.instance.onOpen = (roomId) => openRoom(app, roomId);
  runApp(AgentRoomApp(app: app));
  await app.load();
  final launched = await Notifier.instance.launchRoom();
  if (launched != null) openRoom(app, launched);
}

void openRoom(AppState app, String roomId) {
  final nav = navigator.currentState;
  if (nav == null || app.connection == null) return;
  nav.popUntil((route) => route.isFirst);
  nav.push(MaterialPageRoute(builder: (_) => RoomScreen(app: app, roomId: roomId, name: app.roomName(roomId))));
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
          if (!app.loaded) return const Scaffold(body: Center(child: CircularProgressIndicator()));
          return app.connection == null ? PairScreen(app: app) : RoomsScreen(app: app);
        },
      ),
    );
  }
}
