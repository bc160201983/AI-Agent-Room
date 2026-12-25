// A PC app in miniature, listening on this computer, so the phone's connection can be cut, refused and brought back.
import 'dart:convert';
import 'dart:io';

class FakePc {
  FakePc(this.name);
  final String name;
  // The keys of the phones paired here, a new one for each pairing.
  final List<String> keys = [];
  int _pairings = 0;
  List<Map<String, dynamic>> rooms = [];
  List<Map<String, dynamic>> commands = [];
  final List<String> asked = [];
  // What it knows about the plans of its agents, or null as in an older PC app.
  Map<String, dynamic>? plans;
  int plansAsked = 0;
  bool knowsPhone = true;
  // How long the list of rooms takes, or null when it is never answered.
  Duration? listTakes = Duration.zero;
  int lists = 0;
  int _listing = 0;
  int mostAtOnce = 0;
  int port = 0;
  HttpServer? _server;
  final List<HttpResponse> _streams = [];
  int get lines => _streams.length;
  String get host => '127.0.0.1:$port';

  Future<void> start() async {
    final server = _server = await HttpServer.bind(InternetAddress.loopbackIPv4, port);
    port = server.port;
    server.listen(_answer);
  }

  Future<void> stop() async {
    _streams.clear();
    await _server?.close(force: true);
  }

  Future<void> say(String type, Map<String, dynamic> data) async {
    for (final stream in _streams) {
      stream.write('event: $type\ndata: ${jsonEncode({'type': type, ...data})}\n\n');
      await stream.flush();
    }
  }

  Future<void> _answer(HttpRequest req) async {
    final path = req.uri.path.replaceFirst('/api', '');
    final body = req.method == 'POST' ? await utf8.decoder.bind(req).join() : '';
    void reply(int status, Object data) {
      req.response
        ..statusCode = status
        ..headers.contentType = ContentType.json
        ..write(jsonEncode(data))
        ..close();
    }

    if (path == '/pair') {
      knowsPhone = true;
      final key = '${name}_${++_pairings}'.padRight(30, 'k').replaceAll(' ', '_');
      keys.add(key);
      return reply(200, {'key': key, 'phoneId': 'p', 'pc': name});
    }
    if (!knowsPhone || !keys.any((key) => req.headers.value('authorization') == 'Bearer $key')) return reply(401, {'error': 'This device is not paired.'});
    if (path == '/events') {
      req.response.bufferOutput = false;
      req.response.headers.contentType = ContentType('text', 'event-stream');
      req.response.write(': connected\n\n');
      await req.response.flush();
      _streams.add(req.response);
      return;
    }
    if (req.method == 'GET' && path == '/rooms') {
      lists++;
      final takes = listTakes;
      if (takes == null) return;
      if (++_listing > mostAtOnce) mostAtOnce = _listing;
      await Future<void>.delayed(takes);
      _listing--;
      return reply(200, [
        for (final room in rooms) {...room, 'asking': commands.where((c) => c['roomId'] == room['id']).length},
      ]);
    }
    if (req.method == 'GET' && path == '/limits') {
      plansAsked++;
      return plans == null ? reply(404, {'error': 'Not found.'}) : reply(200, plans!);
    }
    if (req.method == 'GET') {
      final room = rooms.where((r) => path == '/rooms/${r['id']}').firstOrNull;
      return room == null
          ? reply(404, {'error': 'This room no longer exists.'})
          : reply(200, {...room, 'messages': [], 'commands': commands.where((c) => c['roomId'] == room['id']).toList()});
    }
    asked.add('$path $body'.trim());
    if (path == '/unpair') keys.removeWhere((key) => req.headers.value('authorization') == 'Bearer $key');
    if (path.startsWith('/commands/')) {
      final id = path.split('/').last;
      if (!commands.any((c) => c['id'] == id)) return reply(404, {'error': 'This command was already answered.'});
      commands.removeWhere((c) => c['id'] == id);
    }
    reply(200, {'ok': true});
  }
}
