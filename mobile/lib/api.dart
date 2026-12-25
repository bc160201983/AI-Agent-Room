import 'dart:async';
import 'dart:convert';
import 'dart:math' show Random;

import 'package:http/http.dart' as http;

import 'models.dart';

const defaultPort = 47821;

class ApiError implements Exception {
  ApiError(this.message, {this.status = 0, this.busy = false});
  final String message;
  final int status;
  // The agents are working, so a message can only go to them as a note.
  final bool busy;
  bool get unpaired => status == 401;
  @override
  String toString() => message;
}

// One paired PC: where it is, the key it gave this phone, and what to call it.
class Connection {
  Connection({required this.id, required this.host, required this.key, required this.pc, this.name});
  final String id;
  final String host;
  final String key;
  // The name the PC gave.
  final String pc;
  // The name chosen on this phone, if any.
  final String? name;
  String get label => name ?? pc;
  Connection renamed(String? next) => Connection(id: id, host: host, key: key, pc: pc, name: next);
  // Paired again. The id and the name it has on this phone stay.
  Connection insteadOf(Connection old) => Connection(id: old.id, host: host, key: key, pc: pc, name: old.name);
  Map<String, dynamic> toJson() => {'id': id, 'host': host, 'key': key, 'pc': pc, 'name': ?name};
  static Connection? fromJson(Map<String, dynamic> j) => j['host'] is String && j['key'] is String
      ? Connection(
          // Pairings from before the app followed several PCs have no id.
          id: j['id'] is String ? j['id'] : newId(),
          host: j['host'],
          key: j['key'],
          pc: j['pc'] is String ? j['pc'] : 'PC',
          name: j['name'] is String ? j['name'] : null,
        )
      : null;
}

String newId() {
  final random = Random.secure();
  return List.generate(12, (_) => random.nextInt(256).toRadixString(16).padLeft(2, '0')).join();
}

// "100.101.5.7", "100.101.5.7:47821" or "my-pc:47821" become host:port.
String normalizeAddress(String input) {
  var text = input.trim().replaceFirst(RegExp(r'^https?://', caseSensitive: false), '');
  text = text.split('/').first;
  if (text.isEmpty) return '';
  final hasPort = RegExp(r':\d+$').hasMatch(text);
  return hasPort ? text : '$text:$defaultPort';
}

String _message(Object err) {
  if (err is ApiError) return err.message;
  if (err is TimeoutException) return 'The PC did not answer. Check that it is on, and that Tailscale is on, on this phone and on the PC.';
  final text = '$err';
  if (text.contains('Connection refused')) {
    return 'The PC is on, but AI Agent Room isn\'t open there, or its Settings, General, Let phones and other PCs connect is off.';
  }
  if (text.contains('No route to host') || text.contains('Network is unreachable') || text.contains('Failed host lookup')) {
    return 'This phone can\'t reach the PC. Turn on Tailscale on the phone and check the address.';
  }
  return 'Could not reach the PC: $text';
}

Future<T> _guard<T>(Future<T> Function() work) async {
  try {
    return await work();
  } on ApiError {
    rethrow;
  } catch (err) {
    throw ApiError(_message(err));
  }
}

dynamic _decode(http.Response res) {
  dynamic body;
  try {
    body = res.body.isEmpty ? null : jsonDecode(res.body);
  } catch (_) {
    body = null;
  }
  if (res.statusCode >= 200 && res.statusCode < 300) return body;
  final error = body is Map && body['error'] is String ? body['error'] as String : 'The PC answered with error ${res.statusCode}.';
  throw ApiError(error, status: res.statusCode, busy: body is Map && body['busy'] == true);
}

// The PC says something at least every 25 seconds, so a longer silence means the line is gone.
const quietTime = Duration(seconds: 70);

const _json = {'Content-Type': 'application/json'};

Future<Connection> pair(String address, String code, String device) => _guard(() async {
  final host = normalizeAddress(address);
  if (host.isEmpty) throw ApiError('Enter the address shown on the PC.');
  final res = await http
      .post(Uri.parse('http://$host/api/pair'), headers: _json, body: jsonEncode({'code': code, 'device': device}))
      .timeout(const Duration(seconds: 15));
  final body = _decode(res) as Map;
  return Connection(id: newId(), host: host, key: body['key'] as String, pc: body['pc'] is String ? body['pc'] as String : 'PC');
});

// Asks a PC for something one request at a time. Whoever asks while an answer is on its way gets the next one,
// which has everything that happened until now, and an older answer never replaces a newer one.
class OneAtATime {
  OneAtATime(this._ask);
  final Future<void> Function() _ask;
  Future<void>? _running;
  Future<void>? _next;

  Future<void> call() {
    final running = _running;
    if (running == null) return _running = _ask().whenComplete(() => _running = null);
    Future<void> again(_) {
      _next = null;
      return call();
    }

    return _next ??= running.then(again, onError: again);
  }
}

class Remote {
  Remote(this.connection);
  final Connection connection;
  final http.Client _client = http.Client();

  Uri _uri(String path) => Uri.parse('http://${connection.host}/api$path');
  Map<String, String> get _auth => {'Authorization': 'Bearer ${connection.key}'};

  Future<dynamic> _get(String path) => _guard(() async => _decode(await _client.get(_uri(path), headers: _auth).timeout(const Duration(seconds: 20))));

  Future<dynamic> _post(String path, [Map<String, dynamic> body = const {}]) =>
      _guard(() async => _decode(await _client.post(_uri(path), headers: {..._auth, ..._json}, body: jsonEncode(body)).timeout(const Duration(seconds: 20))));

  Future<List<RoomSummary>> rooms() async =>
      ((await _get('/rooms')) as List).whereType<Map>().map((j) => RoomSummary.fromJson(Map<String, dynamic>.from(j))).toList();

  Future<RoomDetail> room(String id) async => RoomDetail.fromJson(Map<String, dynamic>.from(await _get('/rooms/${Uri.encodeComponent(id)}') as Map));

  // Asking again with the same "request" is the same message. An older PC app takes it as a new one.
  Future<void> send(String roomId, String text, {bool now = false, String? request}) =>
      _post('/rooms/${Uri.encodeComponent(roomId)}/messages', {'text': text, 'now': now, 'request': ?request});

  // A question beside the chat. The answer comes with the room.
  Future<void> aside(String roomId, String text, {String? request}) => _post('/rooms/${Uri.encodeComponent(roomId)}/side', {'text': text, 'request': ?request});

  Future<Change> change(String roomId, String id) async =>
      Change.fromJson(Map<String, dynamic>.from(await _get('/rooms/${Uri.encodeComponent(roomId)}/changes/${Uri.encodeComponent(id)}') as Map));

  Future<Limits> limits() async => Limits.fromJson(Map<String, dynamic>.from(await _get('/limits') as Map));

  Future<void> stop(String roomId) => _post('/rooms/${Uri.encodeComponent(roomId)}/stop');

  // Deletes a room for good, or puts it into the PC's archive. Agents at work there are stopped.
  Future<void> delete(String roomId, {required bool archive}) => _post('/rooms/${Uri.encodeComponent(roomId)}/delete', {'archive': archive});

  // What a new room can use there. An older PC app has no answer to this.
  Future<NewChoices> choices() async => NewChoices.fromJson(Map<String, dynamic>.from(await _get('/new') as Map));

  // The folders in a folder, or the places to start from.
  Future<FolderList> folders(String path) async => FolderList.fromJson(Map<String, dynamic>.from(await _post('/folders', {'path': path}) as Map));

  Future<FolderInfo> folder(String path) async => FolderInfo.fromJson(Map<String, dynamic>.from(await _post('/folder', {'path': path}) as Map));

  // Makes a room or a workstream. Asking again with the same "request" gives the same room.
  Future<Made> make(Map<String, dynamic> wanted) async => Made.fromJson(Map<String, dynamic>.from(await _post('/new', wanted) as Map));

  // Something about GitHub, which the PC asks for there. With a body it is sent. Reading several things on GitHub, or
  // bringing a branch there first, takes longer than what the PC knows itself.
  Future<dynamic> github(String path, [Map<String, dynamic>? body]) => _guard(() async {
    final res = body == null
        ? _client.get(_uri(path), headers: _auth).timeout(const Duration(seconds: 60))
        : _client.post(_uri(path), headers: {..._auth, ..._json}, body: jsonEncode(body)).timeout(const Duration(seconds: 120));
    return _decode(await res);
  });

  Future<void> carryOn(String roomId) => _post('/rooms/${Uri.encodeComponent(roomId)}/continue');

  Future<void> answer(String requestId, bool approved) => _post('/commands/${Uri.encodeComponent(requestId)}', {'approved': approved});

  // Tells the PC to forget this phone. An older PC app, or one that is off, may not hear it.
  Future<void> unpair() async {
    await _client.post(_uri('/unpair'), headers: {..._auth, ..._json}, body: '{}').timeout(const Duration(seconds: 3));
  }

  // Server-sent events. The stream ends when the connection drops; the caller connects again.
  // Cancelling it closes the connection at once.
  Stream<RemoteEvent> events() {
    StreamSubscription<String>? lines;
    var cancelled = false;
    late final StreamController<RemoteEvent> out;
    Future<void> fail(Object err) async {
      if (cancelled) return;
      out.addError(err is ApiError ? err : ApiError(_message(err)));
      await out.close();
    }

    out = StreamController<RemoteEvent>(
      onListen: () async {
        try {
          final request = http.Request('GET', _uri('/events'))..headers.addAll(_auth);
          final res = await _client.send(request).timeout(const Duration(seconds: 20));
          if (cancelled) {
            await res.stream.listen(null).cancel();
            return;
          }
          if (res.statusCode != 200) {
            _decode(await http.Response.fromStream(res));
            throw ApiError('The PC refused the event stream.', status: res.statusCode);
          }
          out.add(RemoteEvent('connected', const {}));
          var type = 'message';
          final data = StringBuffer();
          lines = res.stream
              .timeout(quietTime)
              .transform(utf8.decoder)
              .transform(const LineSplitter())
              .listen(
                (line) {
                  if (line.isEmpty) {
                    if (data.isNotEmpty) {
                      try {
                        final parsed = jsonDecode(data.toString());
                        if (parsed is Map) out.add(RemoteEvent(type, Map<String, dynamic>.from(parsed)));
                      } catch (_) {}
                    }
                    type = 'message';
                    data.clear();
                  } else if (line.startsWith('event:')) {
                    type = line.substring(6).trim();
                  } else if (line.startsWith('data:')) {
                    if (data.isNotEmpty) data.write('\n');
                    data.write(line.substring(5).trimLeft());
                  }
                },
                onError: fail,
                onDone: () {
                  if (!cancelled) out.close();
                },
                cancelOnError: true,
              );
        } catch (err) {
          await fail(err);
        }
      },
      onCancel: () async {
        cancelled = true;
        await lines?.cancel();
      },
    );
    return out.stream;
  }

  void close() => _client.close();
}
