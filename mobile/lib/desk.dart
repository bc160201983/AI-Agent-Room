import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';

import 'api.dart';
import 'github.dart';
import 'state.dart';

// Something that is read once and then again when it changed. The last answer stays until a newer one is there.
class Read<T> extends ChangeNotifier {
  Read(this._ask);
  final Future<T> Function() _ask;
  T? value;
  String? problem;
  bool _gone = false;
  late final OneAtATime _asking = OneAtATime(_fetch);
  // How it stood in the project's list.
  (String?,)? _mark;

  Future<void> load() => _asking();

  // Reads it again when it stands differently in the list than the last time, or when it couldn't be read.
  void compare(String? mark) {
    final same = _mark == null || _mark!.$1 == mark;
    _mark = (mark,);
    if (!same || problem != null) load();
  }

  Future<void> _fetch() async {
    if (_gone) return;
    try {
      final next = await _ask();
      if (_gone) return;
      value = next;
      problem = null;
    } catch (err) {
      if (_gone) return;
      problem = '$err';
    }
    notifyListeners();
  }

  @override
  void dispose() {
    _gone = true;
    super.dispose();
  }
}

// Names requests, so that pressing again after the answer got lost is the same request, which the PC never does twice.
class Requests {
  // Requests whose answer never came, by what they are about. The PC may have done them.
  final Map<String, (String, String, DateTime)> _unanswered = {};

  // With a time, the same words count as a new request after it. A message can say the same again later on.
  Future<T> once<T>(String about, Map<String, dynamic> what, Future<T> Function(String request) ask, {Duration? within}) async {
    final words = jsonEncode(what);
    final lost = _unanswered[about];
    final same = lost != null && lost.$1 == words && (within == null || DateTime.now().difference(lost.$3) < within);
    final request = same ? lost.$2 : newId();
    _unanswered[about] = (words, request, DateTime.now());
    try {
      final answer = await ask(request);
      _unanswered.remove(about);
      return answer;
    } on ApiError catch (err) {
      // The PC said no, so pressing again is a new try.
      if (err.status != 0) _unanswered.remove(about);
      rethrow;
    }
  }
}

// Asks for something that may take the PC many minutes, like sending a whole project. While the PC is at it, the same
// request is made again and waits for the same answer.
Future<dynamic> askPatiently(Pc pc, String path, Map<String, dynamic> body) async {
  for (var turn = 1; ; turn++) {
    final asked = DateTime.now();
    try {
      return await pc.line.github(path, body);
    } on ApiError catch (err) {
      final waited = DateTime.now().difference(asked) > const Duration(seconds: 100);
      if (err.status != 0 || !waited || turn == 15) rethrow;
    }
  }
}

// One project on GitHub, as one PC follows it. The pages about the project share it. It is asked again when the PC says
// that something changed, and only while a page is open.
class Desk extends ChangeNotifier {
  Desk(this.pc, this.repo);
  final Pc pc;
  final String repo;
  Project? page;
  String? problem;
  Timer? _soon;
  bool _gone = false;
  late OneAtATime _asking = OneAtATime(_fetch);
  final _requests = Requests();

  String get name => shortRepo(repo);
  bool job(String name) => page?.jobs.contains(name) ?? false;

  Future<void> load() => _asking();

  Future<void> _fetch() async {
    final asking = _asking;
    Project? next;
    String? wrong;
    try {
      next = Project.fromJson(await _ask(''));
    } catch (err) {
      wrong = '$err';
    }
    if (_gone || !identical(asking, _asking)) return;
    page = next ?? page;
    problem = wrong;
    notifyListeners();
  }

  // The PC said that something is different. Events that keep coming don't put it off.
  void changed() {
    if (!hasListeners) return;
    _soon ??= Timer(const Duration(milliseconds: 350), () {
      _soon = null;
      load();
    });
  }

  // The line to the PC is back. A request from before may never be answered, so nothing waits for it.
  void reconnected() {
    _asking = OneAtATime(_fetch);
    if (hasListeners) load();
  }

  Future<Map<String, dynamic>> _ask(String path, [Map<String, dynamic>? body]) async =>
      Map<String, dynamic>.from(await _raw(path, body) as Map? ?? const <String, dynamic>{});

  Future<dynamic> _raw(String path, [Map<String, dynamic>? body]) => pc.line.github('/github/$repo$path', body);

  Future<Issue> issue(int number) async => Issue.fromJson(await _ask('/issues/$number'));
  Future<Pull> pull(int number) async => Pull.fromJson(await _ask('/pulls/$number'));
  Future<Brief> brief(int number) async => Brief.fromJson(await _ask('/issues/$number/brief'));
  Future<List<Patch>> changes(int number) async => _rows(await _raw('/pulls/$number/changes'), Patch.fromJson);
  Future<List<IssueLine>> findIssues(String words, String which) async =>
      _rows(await _raw('/find', {'what': 'issues', 'words': words, 'which': which}), IssueLine.fromJson);
  Future<List<PullLine>> findPulls(String words, String which) async =>
      _rows(await _raw('/find', {'what': 'pulls', 'words': words, 'which': which}), PullLine.fromJson);
  // The words for the agents when something about a pull request should change.
  Future<String> wanted(int number, String text) async => '${(await _ask('/pulls/$number/wanted', {'text': text}))['text']}';

  static List<T> _rows<T>(dynamic rows, T Function(Map<String, dynamic>) make) => [
    for (final row in rows is List ? rows : const <dynamic>[])
      if (row is Map) make(Map<String, dynamic>.from(row)),
  ];

  // What an act is about. Closing takes the place of opening again, so an old request can't come back between them.
  static String _about(Map<String, dynamic> act) {
    final what = act['do'];
    final state = const {'close', 'reopen', 'closePull', 'reopenPull'}.contains(what);
    return '${state ? 'state' : what} ${act['number'] ?? ''}';
  }

  // Does something on GitHub or on the PC, and gives the number of what it made.
  Future<int?> act(Map<String, dynamic> act) async {
    final answer = await _requests.once(_about(act), act, (request) => _ask('/act', {'request': request, 'act': act}));
    // After it is removed there is no page to read.
    if (act['do'] != 'unfollow') await load();
    return answer['number'] is num ? (answer['number'] as num).toInt() : null;
  }

  // Tells the PC something that the user needn't hear about when it fails.
  Future<void> tell(Map<String, dynamic> act) async {
    try {
      await _ask('/act', {'request': newId(), 'act': act});
    } on ApiError {
      // It is told again the next time.
    }
  }

  // Asks GitHub again, and waits until it answered.
  Future<void> refresh() async {
    final before = page?.overview?.at;
    await act({'do': 'refresh'});
    final done = Completer<void>();
    void look() {
      final now = page;
      if (!done.isCompleted && now != null && !now.loading && (now.overview?.at != before || now.problem != null)) done.complete();
    }

    addListener(look);
    look();
    await done.future.timeout(const Duration(seconds: 20), onTimeout: () {});
    removeListener(look);
  }

  @override
  void dispose() {
    _gone = true;
    _soon?.cancel();
    super.dispose();
  }
}
