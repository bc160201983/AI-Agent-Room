import 'package:flutter/services.dart';
import 'package:flutter_local_notifications/flutter_local_notifications.dart';

// Alerts for approvals and finished work, and the optional background connection.
class Notifier {
  Notifier._();
  static final Notifier instance = Notifier._();

  final _plugin = FlutterLocalNotificationsPlugin();
  static const _channel = MethodChannel('agent_room/keep_connected');
  void Function(String roomId)? onOpen;
  bool _ready = false;
  int _next = 1;

  Future<void> init() async {
    if (_ready) return;
    const settings = InitializationSettings(android: AndroidInitializationSettings('ic_stat_room'));
    await _plugin.initialize(
      settings: settings,
      onDidReceiveNotificationResponse: (response) {
        final room = response.payload;
        if (room != null && room.isNotEmpty) onOpen?.call(room);
      },
    );
    _ready = true;
  }

  Future<bool> askPermission() async {
    final android = _plugin.resolvePlatformSpecificImplementation<AndroidFlutterLocalNotificationsPlugin>();
    return await android?.requestNotificationsPermission() ?? true;
  }

  Future<void> show(String title, String body, {required String roomId, bool urgent = false}) async {
    if (!_ready) return;
    final details = NotificationDetails(
      android: AndroidNotificationDetails(
        urgent ? 'approvals' : 'work',
        urgent ? 'Approvals' : 'Finished work',
        channelDescription: urgent ? 'An agent wants to run a command.' : 'Agents finished or stopped in a room.',
        importance: urgent ? Importance.high : Importance.defaultImportance,
        priority: urgent ? Priority.high : Priority.defaultPriority,
        icon: 'ic_stat_room',
      ),
    );
    await _plugin.show(id: _next++, title: title, body: body, notificationDetails: details, payload: roomId);
  }

  Future<String?> launchRoom() async {
    final details = await _plugin.getNotificationAppLaunchDetails();
    return details?.didNotificationLaunchApp == true ? details?.notificationResponse?.payload : null;
  }

  // Keeps the app running in the background, with a quiet notification, so alerts still arrive.
  Future<void> keepConnected(bool on) async {
    try {
      await _channel.invokeMethod(on ? 'start' : 'stop');
    } on PlatformException catch (_) {}
  }
}
