import 'dart:async';
import 'dart:convert';

import 'package:flutter/widgets.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';

import 'api.dart';
import 'desk.dart';
import 'drafts.dart';
import 'github.dart';
import 'models.dart';
import 'notify.dart';
import 'ui.dart';

enum Link { connecting, connected, offline }

// One paired PC: the line to it, its rooms and the commands waiting there.
class Pc extends ChangeNotifier {
  Pc(this.app, this.connection);
  final AppState app;
  Connection connection;
  Remote? remote;
  Link link = Link.offline;
  String? problem;
  List<RoomSummary> rooms = [];
  bool roomsLoaded = false;
  // How much of each plan is used. Null until this PC's page asked for it.
  Limits? limits;
  bool _limitsAsked = false;
  // Its projects on GitHub, and whether it has GitHub's program to add more. An older PC app has none.
  List<ProjectLine> projects = [];
  bool github = false;
  // It can connect rooms to GitHub and make new projects there. Older PC apps can't.
  bool creates = false;
  final Map<String, Desk> _desks = {};
  Timer? _projectsSoon;
  late OneAtATime _askingProjects = OneAtATime(_fetchProjects);
  final Map<String, CommandRequest> approvals = {};

  final _events = StreamController<RemoteEvent>.broadcast();
  Stream<RemoteEvent> get events => _events.stream;
  StreamSubscription<RemoteEvent>? _stream;
  Timer? _retry;
  Timer? _refresh;
  late OneAtATime _asking = OneAtATime(_fetchRooms);
  int _failures = 0;
  DateTime? _heard;
  // Runs whose end was already announced, so a refresh doesn't say it twice.
  final Set<String> _ended = {};
  // Messages whose answer got lost. Sent again, they are the same message, which the PC doesn't take twice.
  final _requests = Requests();
  // Much later, the same words are a new message.
  static const _sameMessage = Duration(minutes: 2);
  // The alert shown for each waiting command, taken down once it is answered.
  final Map<String, Future<int?>> _alerts = {};
  bool _gone = false;

  // Trying again on its own doesn't count as connecting, so a PC that is off doesn't flicker.
  Link get state => link == Link.connecting && _failures > 0 ? Link.offline : link;
  String get id => connection.id;
  String get name => connection.label;
  List<RoomSummary> get busy => [
    for (final room in rooms)
      if (room.busy) room,
  ];
  // Agents at work here. A room that is starting counts as one until it says who works.
  int get agents => busy.fold(0, (sum, room) => sum + (room.work.isEmpty ? 1 : room.work.length));
  // Who is working here, each once.
  List<String> get marks => {for (final room in busy) ...room.work.map((w) => w.agent)}.toList();

  // The line to it, for a request that can't wait.
  Remote get line => remote ?? (throw ApiError('$name can\'t be reached now.'));

  // Writes to the agents in a room. While they work, it goes to them at their next step.
  Future<void> say(String roomId, String text, {bool now = false}) =>
      _requests.once('message $roomId', {'text': text}, (request) => line.send(roomId, text, now: now, request: request), within: _sameMessage);

  // Asks beside the work.
  Future<void> askAside(String roomId, String text) =>
      _requests.once('question $roomId', {'text': text}, (request) => line.aside(roomId, text, request: request), within: _sameMessage);

  // What the pages about one of its projects share.
  Desk desk(String repo) => _desks.putIfAbsent(repo.toLowerCase(), () => Desk(this, repo));

  String roomName(String roomId) => rooms.where((r) => r.id == roomId).firstOrNull?.name ?? 'a room';

  void start() {
    _stop();
    remote = Remote(connection);
    _connect();
    refreshRooms();
    askProjects();
  }

  void _stop() {
    _retry?.cancel();
    _refresh?.cancel();
    _refresh = null;
    _projectsSoon?.cancel();
    _projectsSoon = null;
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
        _heard = DateTime.now();
        if (link != Link.connected) {
          link = Link.connected;
          problem = null;
          _failures = 0;
          notifyListeners();
          refreshRooms();
          askProjects();
          for (final desk in _desks.values) {
            desk.reconnected();
          }
        }
        if (event.type != 'connected') _handle(event);
      },
      onError: (Object err) => _dropped(err),
      onDone: () => _dropped(null),
      cancelOnError: true,
    );
  }

  void _dropped(Object? err) {
    if (remote == null) return;
    if (err is ApiError && err.unpaired) {
      app.remove(this, why: '$name no longer knows this phone. Pair it again to see its rooms.');
      return;
    }
    link = Link.offline;
    _forgetRequests();
    problem = err == null ? 'The connection dropped.' : '$err';
    _failures++;
    notifyListeners();
    // A PC that is off for the night is asked less and less often.
    final wait = [2, 5, 10, 20, 30, 60][_failures.clamp(1, 6) - 1];
    _retry = Timer(Duration(seconds: wait), _connect);
  }

  void reconnectNow() {
    if (remote == null) return;
    _failures = 0;
    _forgetRequests();
    _connect();
    refreshRooms();
  }

  // A request that was under way when the line went may never be answered, so nothing waits for it.
  void _forgetRequests() {
    _asking = OneAtATime(_fetchRooms);
    _askingProjects = OneAtATime(_fetchProjects);
  }

  // The app is on screen again. A line that has been silent may have died while the phone slept.
  void resumed() {
    if (link == Link.connecting && _failures == 0) return;
    final heard = _heard;
    if (link != Link.connected || heard == null || DateTime.now().difference(heard) > const Duration(seconds: 30)) {
      reconnectNow();
    } else {
      refreshRooms();
    }
  }

  void _handle(RemoteEvent event) {
    _events.add(event);
    switch (event.type) {
      case 'removed':
        app.remove(this, why: '$name removed this phone. Pair it again to see its rooms.');
        return;
      case 'command':
        _asked(CommandRequest.fromJson(Map<String, dynamic>.from(event.data['request'] as Map)));
        notifyListeners();
      case 'limits':
        // The PC heard from its agents.
        if (_limitsAsked) askLimits();
        return;
      case 'github':
        _projectsSoon ??= Timer(const Duration(milliseconds: 900), () {
          _projectsSoon = null;
          askProjects();
        });
        _desks['${event.data['repo']}'.toLowerCase()]?.changed();
        return;
      case 'github_news':
        _news(event.data);
        return;
      case 'command_done':
        _answered('${event.data['requestId']}');
        notifyListeners();
      case 'run':
        final state = event.data['state'];
        if (state == 'started') {
          _ended.remove(event.roomId);
        } else {
          for (final request in approvals.values.where((r) => r.roomId == event.roomId).toList()) {
            _answered(request.id);
          }
          _ended.add(event.roomId);
          if (!app.watching(this, event.roomId)) {
            final text = state == 'finished'
                ? 'The agents finished.'
                : state == 'stopped'
                ? 'The work was stopped.'
                : 'The work stopped with an error: ${event.data['error'] ?? ''}';
            Notifier.instance.show(_place(event.roomId), text, pcId: id, roomId: event.roomId);
          }
        }
    }
    if (event.type != 'live') _scheduleRefresh();
  }

  // Somebody wrote on GitHub. Without a number it is about more than one thing.
  void _news(Map<String, dynamic> news) {
    final repo = '${news['repo'] ?? ''}';
    final first = app.projects.where((project) => sameRepo(project.$2.repo, repo)).firstOrNull;
    // Another PC has the same project, and it tells this too.
    if (first != null && first.$1 != this) return;
    final place = gitPlace(repo, number: news['number'] is num ? (news['number'] as num).toInt() : null, pull: news['pull'] == true);
    if (app.watching(this, place)) return;
    Notifier.instance.show('${news['title'] ?? 'GitHub'}', '${news['body'] ?? ''}', pcId: id, roomId: place);
  }

  void _asked(CommandRequest request, {bool alert = true}) {
    if (approvals.containsKey(request.id)) return;
    approvals[request.id] = request;
    if (alert && !app.watching(this, request.roomId)) {
      _alerts[request.id] = Notifier.instance.show(
        '${agentName(request.agent)} wants to run a command',
        '${request.command}\n${_place(request.roomId)}',
        pcId: id,
        roomId: request.roomId,
        urgent: true,
      );
    }
  }

  void _answered(String requestId) {
    approvals.remove(requestId);
    _alerts.remove(requestId)?.then((shown) {
      if (shown != null) Notifier.instance.cancel(shown);
    });
  }

  // The room, and the PC too when there is more than one.
  String _place(String roomId) => app.pcs.length > 1 ? '${roomName(roomId)} on $name' : roomName(roomId);

  // Events that keep coming don't put it off.
  void _scheduleRefresh() {
    _refresh ??= Timer(const Duration(milliseconds: 900), () {
      _refresh = null;
      refreshRooms();
    });
  }

  Future<void> refreshRooms() => _asking();

  Future<void> _fetchRooms() async {
    final client = remote;
    if (client == null) return;
    final asking = _asking;
    bool old() => !identical(client, remote) || !identical(asking, _asking);
    // A command that is asked for while the answer is on its way may not be in it.
    var known = approvals.keys.toSet();
    try {
      final next = await client.rooms();
      if (old()) return;
      final before = {for (final room in busy) room.id};
      rooms = next;
      roomsLoaded = true;
      if (link == Link.connected) problem = null;
      for (final room in next) {
        // Work that ended while the line was down.
        if (!room.busy && before.contains(room.id) && !_ended.contains(room.id) && !app.foreground) {
          Notifier.instance.show(_place(room.id), 'The agents are no longer working.', pcId: id, roomId: room.id);
        }
        if (!room.busy) _ended.remove(room.id);
      }
      // Commands that were asked for while this phone wasn't connected.
      final waits = {
        for (final room in next)
          if (room.asking > 0) room.id: room.asking,
      };
      for (final request in approvals.values.where((r) => known.contains(r.id) && !waits.containsKey(r.roomId)).toList()) {
        _answered(request.id);
      }
      for (final MapEntry(key: roomId, value: count) in waits.entries) {
        if (approvals.values.where((r) => r.roomId == roomId).length == count) continue;
        known = approvals.keys.toSet();
        final detail = await client.room(roomId);
        if (old()) return;
        final waiting = {for (final request in detail.commands) request.id};
        for (final request in approvals.values.where((r) => r.roomId == roomId && known.contains(r.id) && !waiting.contains(r.id)).toList()) {
          _answered(request.id);
        }
        for (final request in detail.commands) {
          _asked(request, alert: !app.foreground);
        }
      }
      notifyListeners();
    } on ApiError catch (err) {
      if (old()) return;
      if (err.unpaired) {
        await app.remove(this, why: '$name no longer knows this phone. Pair it again to see its rooms.');
      } else {
        problem = err.message;
        notifyListeners();
      }
    }
  }

  Future<void> askProjects() => _askingProjects();

  Future<void> _fetchProjects() async {
    final client = remote;
    final asking = _askingProjects;
    if (client == null) return;
    try {
      final answer = await client.github('/github');
      if (answer is! Map || !identical(client, remote) || !identical(asking, _askingProjects)) return;
      github = answer['there'] == true;
      creates = answer['creates'] == true;
      projects = [
        for (final line in answer['projects'] is List ? answer['projects'] as List : const <dynamic>[])
          if (line is Map) ProjectLine.fromJson(Map<String, dynamic>.from(line)),
      ];
    } on ApiError catch (err) {
      // What was known stays, unless the PC app there has no GitHub.
      if (err.status != 404 || !identical(client, remote)) return;
      github = creates = false;
      projects = [];
    }
    notifyListeners();
  }

  // An older PC app has no answer to this, and then nothing shows.
  Future<void> askLimits() async {
    final client = remote;
    if (client == null) return;
    _limitsAsked = true;
    try {
      final next = await client.limits();
      if (!identical(client, remote)) return;
      limits = next;
      notifyListeners();
    } on ApiError {
      // What was known stays.
    }
  }

  Future<void> answer(CommandRequest request, bool approved) async {
    try {
      await remote?.answer(request.id, approved);
    } on ApiError catch (err) {
      // Someone answered on the PC first.
      if (err.status == 404) _answered(request.id);
      notifyListeners();
      rethrow;
    }
    _answered(request.id);
    notifyListeners();
  }

  @override
  void notifyListeners() {
    if (!_gone) super.notifyListeners();
  }

  @override
  void dispose() {
    _gone = true;
    _stop();
    for (final request in approvals.keys.toList()) {
      _answered(request);
    }
    for (final desk in _desks.values) {
      desk.dispose();
    }
    _events.close();
    super.dispose();
  }
}

// Every paired PC, and what is shared between them.
class AppState extends ChangeNotifier with WidgetsBindingObserver {
  AppState() {
    WidgetsBinding.instance.addObserver(this);
  }

  static const _storage = FlutterSecureStorage();
  List<Pc> pcs = [];
  bool loaded = false;
  // Why a PC disappeared from the list, until the person closes it.
  String? notice;
  bool keepConnected = false;
  String phoneName = 'My phone';
  bool foreground = true;
  // Messages written but not sent yet, by room.
  final drafts = Drafts();
  // Android lets this app show alerts.
  bool alerts = true;
  // What is on screen, with what is under it.
  final List<(String, String)> _open = [];

  List<(Pc, CommandRequest)> get approvals => [
    for (final pc in pcs)
      for (final request in pc.approvals.values) (pc, request),
  ];
  // Rooms with agents at work, on any PC.
  List<(Pc, RoomSummary)> get working => [
    for (final pc in pcs)
      for (final room in pc.busy) (pc, room),
  ];
  int get agents => pcs.fold(0, (sum, pc) => sum + pc.agents);

  // Every project on GitHub once, through the first PC that has it and can be reached.
  List<(Pc, ProjectLine)> get projects {
    final all = [
      for (final up in const [true, false])
        for (final pc in pcs)
          if ((pc.state == Link.connected) == up)
            for (final project in pc.projects) (pc, project),
    ];
    final seen = <String>{};
    return [
      for (final one in all)
        if (seen.add(one.$2.repo.toLowerCase())) one,
    ];
  }

  // Where another project can be added.
  List<Pc> get gitPcs => [
    for (final pc in pcs)
      if (pc.github && pc.state == Link.connected) pc,
  ];

  // The person has this room, or this issue, in front of them, so nothing about it needs an alert.
  bool watching(Pc pc, String roomId) => foreground && _open.lastOrNull == (pc.id, roomId);
  void entered(Pc pc, String roomId) => _open.add((pc.id, roomId));
  void left(Pc pc, String roomId) {
    final at = _open.lastIndexOf((pc.id, roomId));
    if (at >= 0) _open.removeAt(at);
  }

  Future<void> load() async {
    try {
      final saved = await _storage.read(key: 'pcs');
      final rows = saved == null ? const [] : jsonDecode(saved) as List;
      var found = rows.whereType<Map>().map((j) => Connection.fromJson(Map<String, dynamic>.from(j))).nonNulls.toList();
      if (saved == null) {
        // The app used to know one PC only. Keep that pairing.
        final old = await _storage.read(key: 'connection');
        final only = old == null ? null : Connection.fromJson(Map<String, dynamic>.from(jsonDecode(old) as Map));
        if (only != null) {
          found = [only];
          await _save(found);
          await _storage.delete(key: 'connection');
        }
      }
      pcs = [for (final connection in found) _make(connection)];
      keepConnected = await _storage.read(key: 'keepConnected') == 'yes';
      phoneName = await _storage.read(key: 'phoneName') ?? phoneName;
    } catch (_) {
      // What can't be read is left as it is, and pairing again replaces it.
    }
    await _loadDrafts();
    drafts.onSent = () {
      if (!foreground) unawaited(_saveDrafts());
    };
    loaded = true;
    notifyListeners();
    for (final pc in pcs) {
      pc.start();
    }
    if (pcs.isNotEmpty) unawaited(lookAtAlerts());
    if (keepConnected && pcs.isNotEmpty) await Notifier.instance.keepConnected(true);
  }

  // What was written before Android ended the app. Words for a PC that is gone went with it.
  Future<void> _loadDrafts() async {
    try {
      final saved = await _storage.read(key: 'drafts');
      if (saved == null) return;
      for (final MapEntry(:key, :value) in (jsonDecode(saved) as Map).entries) {
        final here = key is String && (!key.contains('/') || key.startsWith('new ') || pcs.any((pc) => key.startsWith('${pc.id}/')));
        if (here && value is String) drafts[key] = value;
      }
      drafts.changed = false;
    } catch (_) {
      // Then nothing was written.
    }
  }

  Future<void> _saveDrafts() async {
    if (!loaded || !drafts.changed) return;
    drafts.changed = false;
    try {
      await _storage.write(key: 'drafts', value: jsonEncode(drafts));
    } catch (_) {
      // They are saved the next time.
      drafts.changed = true;
    }
  }

  // Whether alerts can be seen at all, which may have changed in Android's settings.
  Future<void> lookAtAlerts() async {
    final next = await Notifier.instance.allowed();
    if (next == alerts) return;
    alerts = next;
    notifyListeners();
  }

  Future<void> askForAlerts() async {
    alerts = await Notifier.instance.askPermission();
    notifyListeners();
  }

  Pc _make(Connection connection) => Pc(this, connection)..addListener(refreshScreens);
  void refreshScreens() => notifyListeners();

  Future<void> _save(List<Connection> list) => _storage.write(key: 'pcs', value: jsonEncode([for (final c in list) c.toJson()]));
  Future<void> _saveAll() => _save([for (final pc in pcs) pc.connection]);

  // Adds a PC, or replaces the pairing when that PC was paired before.
  Future<Pc> paired(Connection next, {String? as}) async {
    final old = pcs.indexWhere((pc) => pc.connection.host == next.host);
    // The PC keeps the id it has here, because drafts and earlier alerts name it.
    final pc = _make(old < 0 ? next : next.insteadOf(pcs[old].connection));
    if (old < 0) {
      pcs = [...pcs, pc];
    } else {
      final replaced = pcs[old];
      pcs = [...pcs]..[old] = pc;
      replaced.dispose();
      // The PC would list this phone twice otherwise.
      if (replaced.connection.key != next.key) _goodbye(replaced.connection);
    }
    notice = null;
    if (as != null) {
      phoneName = as;
      await _storage.write(key: 'phoneName', value: as);
    }
    await _saveAll();
    notifyListeners();
    pc.start();
    await askForAlerts();
    if (keepConnected) await Notifier.instance.keepConnected(true);
    return pc;
  }

  // Takes this phone off a PC's list. A PC that can't be reached keeps it there.
  void _goodbye(Connection connection) {
    final remote = Remote(connection);
    unawaited(remote.unpair().catchError((_) {}).whenComplete(remote.close));
  }

  // Forgets a PC. With a reason, the PC ended it; without one, the person did, and the PC is told.
  Future<void> remove(Pc pc, {String? why}) async {
    if (!pcs.contains(pc)) return;
    pcs = [
      for (final other in pcs)
        if (other != pc) other,
    ];
    notice = why;
    if (why == null) _goodbye(pc.connection);
    drafts.removeWhere((key, _) => key.startsWith('${pc.id}/'));
    pc.dispose();
    notifyListeners();
    await _saveAll();
    if (pcs.isEmpty) await Notifier.instance.keepConnected(false);
  }

  Future<void> rename(Pc pc, String name) async {
    final next = name.trim();
    pc.connection = pc.connection.renamed(next.isEmpty || next == pc.connection.pc ? null : next);
    notifyListeners();
    await _saveAll();
  }

  Future<void> setKeepConnected(bool on) async {
    keepConnected = on;
    notifyListeners();
    await _storage.write(key: 'keepConnected', value: on ? 'yes' : 'no');
    if (on) await askForAlerts();
    await Notifier.instance.keepConnected(on && pcs.isNotEmpty);
  }

  void closeNotice() {
    notice = null;
    notifyListeners();
  }

  // Asks every PC again, and tries the ones that dropped.
  Future<void> refresh() => Future.wait([
    for (final pc in pcs)
      if (pc.link == Link.connected) ...[pc.refreshRooms(), pc.askProjects()] else Future.sync(pc.reconnectNow),
  ]);

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    foreground = state == AppLifecycleState.resumed;
    if (foreground) {
      for (final pc in pcs) {
        pc.resumed();
      }
      if (pcs.isNotEmpty) unawaited(lookAtAlerts());
    } else {
      // Android may end the app at any time from now on.
      unawaited(_saveDrafts());
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    for (final pc in pcs) {
      pc.dispose();
    }
    super.dispose();
  }
}
