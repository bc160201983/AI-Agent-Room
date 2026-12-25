import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_local_notifications/flutter_local_notifications.dart';

// An alert replaces one with the same number, and alerts stay on screen after the app closes. So each start counts from
// the clock, above the number of the background connection's own notification.
int firstAlert(DateTime now) => 1000 + (now.millisecondsSinceEpoch ~/ 1000 & 0x3fffffff);

// Alerts for approvals and finished work, and the optional background connection.
class Notifier {
  static Notifier instance = Notifier();

  final _plugin = FlutterLocalNotificationsPlugin();
  static const _channel = MethodChannel('agent_room/keep_connected');
  void Function(String pcId, String roomId)? onOpen;
  bool _ready = false;
  int _next = firstAlert(DateTime.now());

  Future<void> init() async {
    if (_ready) return;
    const settings = InitializationSettings(android: AndroidInitializationSettings('ic_stat_room'));
    await _plugin.initialize(
      settings: settings,
      onDidReceiveNotificationResponse: (response) {
        final place = readPlace(response.payload);
        if (place != null) onOpen?.call(place.$1, place.$2);
      },
    );
    _ready = true;
  }

  Future<bool> askPermission() async {
    if (!_ready) return true;
    final android = _plugin.resolvePlatformSpecificImplementation<AndroidFlutterLocalNotificationsPlugin>();
    return await android?.requestNotificationsPermission() ?? true;
  }

  // Whether Android shows them.
  Future<bool> allowed() async {
    if (!_ready) return true;
    final android = _plugin.resolvePlatformSpecificImplementation<AndroidFlutterLocalNotificationsPlugin>();
    return await android?.areNotificationsEnabled() ?? true;
  }

  // Returns the alert's number, to take it down later.
  Future<int?> show(String title, String body, {required String pcId, required String roomId, bool urgent = false}) async {
    if (!_ready) return null;
    final id = _next++;
    final (channel, name, about) = urgent
        ? ('approvals', 'Approvals', 'An agent wants to run a command.')
        : roomId.startsWith('github:')
        ? ('github', 'GitHub', 'Somebody wrote in one of your projects.')
        : ('work', 'Finished work', 'Agents finished or stopped in a room.');
    final details = NotificationDetails(
      android: AndroidNotificationDetails(
        channel,
        name,
        channelDescription: about,
        importance: urgent ? Importance.high : Importance.defaultImportance,
        priority: urgent ? Priority.high : Priority.defaultPriority,
        icon: 'ic_stat_room',
      ),
    );
    await _plugin.show(id: id, title: title, body: body, notificationDetails: details, payload: place(pcId, roomId));
    return id;
  }

  Future<void> cancel(int id) async {
    if (_ready) await _plugin.cancel(id: id);
  }

  Future<(String, String)?> launchRoom() async {
    if (!_ready) return null;
    final details = await _plugin.getNotificationAppLaunchDetails();
    return details?.didNotificationLaunchApp == true ? readPlace(details?.notificationResponse?.payload) : null;
  }

  // Keeps the app running in the background, with a quiet notification, so alerts still arrive.
  Future<void> keepConnected(bool on) async {
    try {
      await _channel.invokeMethod(on ? 'start' : 'stop');
    } on PlatformException catch (_) {
    } on MissingPluginException catch (_) {}
  }
}

// What an alert opens: a room on one of the PCs, or something on GitHub.
String place(String pcId, String roomId) => jsonEncode({'pc': pcId, 'room': roomId});

(String, String)? readPlace(String? payload) {
  if (payload == null) return null;
  try {
    final data = jsonDecode(payload);
    if (data is Map && data['pc'] is String && data['room'] is String) return (data['pc'] as String, data['room'] as String);
  } catch (_) {
    // An alert from an older version of the app.
  }
  return null;
}
