import 'dart:async';
import 'dart:convert';

import 'package:flutter/widgets.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';

import 'api.dart';
import 'models.dart';
import 'notify.dart';
import 'ui.dart';

enum Link { connecting, connected, offline }

// The connection to the PC, the room list and approvals waiting anywhere.
class AppState extends ChangeNotifier with WidgetsBindingObserver {
  AppState() {
    WidgetsBinding.instance.addObserver(this);
  }

  static const _storage = FlutterSecureStorage();
  Connection? connection;
  Remote? remote;
  bool loaded = false;
  Link link = Link.offline;
  String? problem;
  // Why this phone was unpaired, shown on the pairing screen.
  String? unpairedBecause;
  List<RoomSummary> rooms = [];
  bool roomsLoaded = false;
  final Map<String, CommandRequest> approvals = {};
  bool keepConnected = false;
  String? openRoom;
  bool foreground = true;

  final _events = StreamController<RemoteEvent>.broadcast();
  Stream<RemoteEvent> get events => _events.stream;
  StreamSubscription<RemoteEvent>? _stream;
  Timer? _retry;
  Timer? _refresh;
  int _failures = 0;
  final Map<String, String> _names = {};

  Future<void> load() async {
    try {
      final saved = await _storage.read(key: 'connection');
      if (saved != null) connection = Connection.fromJson(Map<String, dynamic>.from(jsonDecode(saved) as Map));
      keepConnected = await _storage.read(key: 'keepConnected') == 'yes';
    } catch (_) {
      connection = null;
    }
    loaded = true;
    notifyListeners();
    if (connection != null) _start();
  }

  Future<void> paired(Connection next) async {
    await _storage.write(key: 'connection', value: jsonEncode(next.toJson()));
    connection = next;
    unpairedBecause = null;
    rooms = [];
    roomsLoaded = false;
    approvals.clear();
    notifyListeners();
    await Notifier.instance.askPermission();
    _start();
  }

  Future<void> unpair([String? why]) async {
    _stop();
    await _storage.delete(key: 'connection');
    await Notifier.instance.keepConnected(false);
    connection = null;
    unpairedBecause = why;
    rooms = [];
    approvals.clear();
    notifyListeners();
  }

  Future<void> setKeepConnected(bool on) async {
    keepConnected = on;
    await _storage.write(key: 'keepConnected', value: on ? 'yes' : 'no');
    if (on) await Notifier.instance.askPermission();
    await Notifier.instance.keepConnected(on && connection != null);
    notifyListeners();
  }

  void _start() {
    _stop();
    remote = Remote(connection!);
    if (keepConnected) Notifier.instance.keepConnected(true);
    _connect();
    refreshRooms();
  }

  void _stop() {
    _retry?.cancel();
    _refresh?.cancel();
    _stream?.cancel();
    _stream = null;
    remote?.close();
    remote = null;
    link = Link.offline;
  }

  void _connect() {
    final client = remote;
    if (client == null) return;
    _retry?.cancel();
    _stream?.cancel();
    link = Link.connecting;
    notifyListeners();
    _stream = client.events().listen(
      (event) {
        if (link != Link.connected) {
          link = Link.connected;
          problem = null;
          _failures = 0;
          notifyListeners();
          refreshRooms();
        }
        if (event.type != 'connected') _handle(event);
      },
      onError: (Object err) => _dropped(err),
      onDone: () => _dropped(null),
      cancelOnError: true,
    );
  }

  void _dropped(Object? err) {
    if (err is ApiError && err.unpaired) {
      unpair('The PC no longer knows this phone. Pair it again.');
      return;
    }
    if (remote == null) return;
    link = Link.offline;
    problem = err == null ? 'The connection to the PC dropped.' : '$err';
    _failures++;
    notifyListeners();
    final wait = [2, 5, 10, 20, 30][_failures.clamp(1, 5) - 1];
    _retry = Timer(Duration(seconds: wait), _connect);
  }

  void reconnectNow() {
    _failures = 0;
    _connect();
    refreshRooms();
  }

  void _handle(RemoteEvent event) {
    _events.add(event);
    switch (event.type) {
      case 'removed':
        unpair('This phone was removed on the PC.');
        return;
      case 'command':
        final request = CommandRequest.fromJson(Map<String, dynamic>.from(event.data['request'] as Map));
        approvals[request.id] = request;
        notifyListeners();
        if (!foreground || openRoom != request.roomId) {
          Notifier.instance.show('${agentName(request.agent)} wants to run a command', '${request.command}\nin ${_room(request.roomId)}',
              roomId: request.roomId, urgent: true);
        }
        break;
      case 'command_done':
        approvals.remove(event.data['requestId']);
        notifyListeners();
        break;
      case 'run':
        final state = event.data['state'];
        approvals.removeWhere((_, request) => request.roomId == event.roomId && state != 'started');
        if (state != 'started' && (!foreground || openRoom != event.roomId)) {
          final name = _room(event.roomId);
          final text = state == 'finished'
              ? 'The agents finished.'
              : state == 'stopped'
                  ? 'The work was stopped.'
                  : 'The work stopped with an error: ${event.data['error'] ?? ''}';
          Notifier.instance.show(name, text, roomId: event.roomId);
        }
        break;
    }
    if (event.type != 'live') _scheduleRefresh();
  }

  String _room(String id) => _names[id] ?? 'a room';

  void _scheduleRefresh() {
    _refresh?.cancel();
    _refresh = Timer(const Duration(milliseconds: 900), refreshRooms);
  }

  Future<void> refreshRooms() async {
    final client = remote;
    if (client == null) return;
    try {
      final next = await client.rooms();
      if (!identical(client, remote)) return;
      rooms = next;
      roomsLoaded = true;
      for (final room in next) {
        _names[room.id] = room.name;
      }
      // Approvals waiting from before this phone connected.
      final asking = next.where((room) => room.asking > 0).map((room) => room.id).toSet();
      approvals.removeWhere((_, request) => !asking.contains(request.roomId));
      for (final id in asking) {
        final detail = await client.room(id);
        for (final request in detail.commands) {
          approvals[request.id] = request;
        }
      }
      notifyListeners();
    } on ApiError catch (err) {
      if (err.unpaired) {
        await unpair('The PC no longer knows this phone. Pair it again.');
      } else {
        problem = err.message;
        notifyListeners();
      }
    }
  }

  Future<void> answer(CommandRequest request, bool approved) async {
    await remote?.answer(request.id, approved);
    approvals.remove(request.id);
    notifyListeners();
  }

  String roomName(String id) => _names[id] ?? 'Room';

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    foreground = state == AppLifecycleState.resumed;
    if (state == AppLifecycleState.resumed && connection != null && link != Link.connected) reconnectNow();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _stop();
    _events.close();
    super.dispose();
  }
}
