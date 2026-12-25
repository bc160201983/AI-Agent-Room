// The user's projects on GitHub, in the shapes the PC sends. The phone never talks to GitHub itself: a PC does, where the
// user is signed in.

String _s(dynamic v) => v is String ? v : '';
int _i(dynamic v) => v is num ? v.toInt() : 0;
String? _text(dynamic v) => v is String && v.trim().isNotEmpty ? v : null;
DateTime _at(dynamic v) => DateTime.fromMillisecondsSinceEpoch(_i(v));
Map<String, dynamic> _map(dynamic v) => v is Map ? Map<String, dynamic>.from(v) : const {};
T? _one<T>(dynamic v, T Function(Map<String, dynamic>) make) => v is Map ? make(Map<String, dynamic>.from(v)) : null;
List<T> _list<T>(dynamic v, T Function(Map<String, dynamic>) make) =>
    v is List ? [for (final e in v.whereType<Map>()) make(Map<String, dynamic>.from(e))] : <T>[];
List<String> _words(dynamic v) => v is List ? [...v.whereType<String>()] : const [];

bool sameRepo(String one, String other) => one.toLowerCase() == other.toLowerCase();
String shortRepo(String repo) => repo.split('/').last;

// A name for a new project the way GitHub writes it, and as the PC does: other characters become a line.
String repoName(String text) {
  var name = text.trim().replaceAll(RegExp(r'[^A-Za-z0-9._-]'), '-').replaceAll(RegExp('-+'), '-').replaceAll(RegExp(r'^-|-$'), '');
  if (name.endsWith('.git')) name = name.substring(0, name.length - 4);
  return RegExp(r'^\.*$').hasMatch(name) ? '' : name.substring(0, name.length.clamp(0, 100));
}

// A project in a list.
class ProjectLine {
  ProjectLine.fromJson(Map<String, dynamic> j)
    : repo = _s(j['repo']),
      name = _text(j['name']) ?? shortRepo(_s(j['repo'])),
      folder = _text(j['folder']),
      issues = j['issues'] is num ? _i(j['issues']) : null,
      pulls = j['pulls'] is num ? _i(j['pulls']) : null,
      news = _i(j['news']),
      loading = j['loading'] == true,
      problem = _text(j['problem']);
  final String repo;
  final String name;
  // Where it is on the PC, if the PC knows.
  final String? folder;
  // How many are open. Null until GitHub answered once.
  final int? issues;
  final int? pulls;
  // How many have something new from others.
  final int news;
  final bool loading;
  final String? problem;
}

class GitLabel {
  GitLabel.fromJson(Map<String, dynamic> j) : name = _s(j['name']), color = _s(j['color']);
  final String name;
  // Six digits, without a # before them.
  final String color;
}

// An issue in a list.
class IssueLine {
  IssueLine.fromJson(Map<String, dynamic> j)
    : number = _i(j['number']),
      title = _s(j['title']),
      by = _s(j['by']),
      at = _at(j['at']),
      open = j['open'] == true,
      reason = _text(j['reason']),
      labels = _list(j['labels'], GitLabel.fromJson),
      comments = _i(j['comments']),
      last = _at(j['last']),
      lastBy = _s(j['lastBy']);
  final int number;
  final String title;
  final String by;
  final DateTime at;
  final bool open;
  // Why it was closed: completed, not_planned or duplicate.
  final String? reason;
  final List<GitLabel> labels;
  final int comments;
  // When something was last said in it, and by whom.
  final DateTime last;
  final String lastBy;

  // It is another one when something in it changed.
  String get mark => [open, reason, comments, last.millisecondsSinceEpoch, title, for (final label in labels) label.name].join('|');
}

// Something somebody wrote.
class Said {
  Said.fromJson(Map<String, dynamic> j) : by = _s(j['by']), at = _at(j['at']), body = _s(j['body']);
  final String by;
  final DateTime at;
  final String body;
}

// One issue with everything in it.
class Issue extends IssueLine {
  Issue.fromJson(super.j) : url = _s(j['url']), body = _s(j['body']), said = _list(j['said'], Said.fromJson), earlier = _i(j['earlier']), super.fromJson();
  final String url;
  final String body;
  final List<Said> said;
  // Older comments that were left out.
  final int earlier;
}

// A pull request in a list.
class PullLine {
  PullLine.fromJson(Map<String, dynamic> j)
    : number = _i(j['number']),
      title = _s(j['title']),
      by = _s(j['by']),
      at = _at(j['at']),
      open = j['open'] == true,
      merged = j['merged'] == true,
      draft = j['draft'] == true,
      branch = _s(j['branch']),
      base = _s(j['base']),
      checks = _s(j['checks']),
      comments = _i(j['comments']),
      last = _at(j['last']),
      lastBy = _s(j['lastBy']);
  final int number;
  final String title;
  final String by;
  final DateTime at;
  final bool open;
  final bool merged;
  final bool draft;
  final String branch;
  final String base;
  // none, running, passed or failed
  final String checks;
  final int comments;
  final DateTime last;
  final String lastBy;

  String get mark => [open, merged, draft, checks, comments, last.millisecondsSinceEpoch, title, branch, base].join('|');
}

// A review. Its state is approved, changes_requested, commented or dismissed.
class Review extends Said {
  Review.fromJson(super.j) : state = _s(j['state']), super.fromJson();
  final String state;
}

// One pull request with everything in it.
class Pull extends PullLine {
  Pull.fromJson(super.j)
    : url = _s(j['url']),
      body = _s(j['body']),
      head = _s(j['head']),
      fit = _s(j['fit']),
      added = _i(j['added']),
      removed = _i(j['removed']),
      count = _i(j['count']),
      parts = _list(j['parts'], (p) => (_s(p['name']), _s(p['state']))),
      reviews = _list(j['reviews'], Review.fromJson),
      fixes = _list(j['fixes'], (f) => (_i(f['number']), _s(f['title']))),
      said = _list(j['said'], Said.fromJson),
      earlier = _i(j['earlier']),
      super.fromJson();
  final String url;
  final String body;
  // The commit that is shown. Only this one is merged.
  final String head;
  // unknown while GitHub works it out, clean, conflicts, or blocked by a rule of the project
  final String fit;
  final int added;
  final int removed;
  // Changed files.
  final int count;
  // Each check and how it went.
  final List<(String, String)> parts;
  final List<Review> reviews;
  // The issues it closes.
  final List<(int, String)> fixes;
  final List<Said> said;
  final int earlier;
}

// A changed file with its lines.
class Patch {
  Patch.fromJson(Map<String, dynamic> j)
    : path = _s(j['path']),
      status = _s(j['status']),
      added = _i(j['added']),
      removed = _i(j['removed']),
      patch = _s(j['patch']),
      cut = j['cut'] == true;
  final String path;
  // added, removed, modified or renamed
  final String status;
  final int added;
  final int removed;
  final String patch;
  // There is more of it on GitHub.
  final bool cut;
}

class ReleaseFile {
  ReleaseFile.fromJson(Map<String, dynamic> j) : name = _s(j['name']), size = _i(j['size']), downloads = _i(j['downloads']);
  final String name;
  final int size;
  final int downloads;
}

class Release {
  Release.fromJson(Map<String, dynamic> j)
    : tag = _s(j['tag']),
      name = _s(j['name']),
      at = _at(j['at']),
      draft = j['draft'] == true,
      pre = j['pre'] == true,
      latest = j['latest'] == true,
      downloads = _i(j['downloads']),
      files = _list(j['files'], ReleaseFile.fromJson),
      url = _s(j['url']),
      body = _s(j['body']);
  final String tag;
  final String name;
  final DateTime at;
  // Only the project's owners see it.
  final bool draft;
  final bool pre;
  final bool latest;
  final int downloads;
  final List<ReleaseFile> files;
  final String url;
  final String body;

  // The name without the version, which most names start with.
  String get about {
    final name = this.name.trim();
    if (!name.toLowerCase().startsWith(tag.toLowerCase())) return name;
    final rest = name.substring(tag.length);
    // v1.2.0 is no part of v1.2.01.
    return RegExp(r'^[\w.]').hasMatch(rest) ? name : rest.replaceFirst(RegExp(r'^[\s:,|–—-]+'), '');
  }
}

// Everything the lists of a project show, from the last time the PC asked GitHub.
class RepoView {
  RepoView.fromJson(Map<String, dynamic> j)
    : me = _s(j['me']),
      about = _s(j['about']),
      url = _s(j['url']),
      mayWrite = j['mayWrite'] == true,
      branch = _s(j['branch']),
      branches = _words(j['branches']),
      ways = _words(j['ways']),
      labels = _list(j['labels'], GitLabel.fromJson),
      issues = _list(j['issues'], IssueLine.fromJson),
      issueCount = _i(j['issueCount']),
      pulls = _list(j['pulls'], PullLine.fromJson),
      pullCount = _i(j['pullCount']),
      releases = _list(j['releases'], Release.fromJson),
      at = _i(j['at']);
  // The account on the PC.
  final String me;
  final String about;
  final String url;
  // Closing, labels, merging and releases need this. Anyone may write a comment.
  final bool mayWrite;
  // The usual branch, and all of them.
  final String branch;
  final List<String> branches;
  // The ways to merge that the project allows, the usual one first.
  final List<String> ways;
  final List<GitLabel> labels;
  final List<IssueLine> issues;
  final int issueCount;
  final List<PullLine> pulls;
  final int pullCount;
  final List<Release> releases;
  final int at;
}

// A reply that isn't sent yet, and the agent that wrote it.
class Draft {
  Draft.fromJson(Map<String, dynamic> j) : text = _s(j['text']), by = _text(j['by']);
  final String text;
  final String? by;
}

// What an agent suggests for one issue.
class Guess {
  Guess.fromJson(Map<String, dynamic> j)
    : number = _i(j['number']),
      title = _s(j['title']),
      label = _text(j['label']),
      of = j['of'] is num ? _i(j['of']) : null,
      why = _s(j['why']),
      reply = _text(j['reply']),
      on = j['on'] == true;
  final int number;
  final String title;
  final String? label;
  // The issue it repeats. It is closed with a link to that one.
  final int? of;
  final String why;
  final String? reply;
  // The user agrees.
  final bool on;
}

class Sorting {
  Sorting.fromJson(Map<String, dynamic> j) : by = _text(j['by']), read = _i(j['read']), rows = _list(j['rows'], Guess.fromJson);
  final String? by;
  // How many issues the agent read.
  final int read;
  final List<Guess> rows;
}

// A release that is being written. It stays on the PC until it is published or saved as a draft on GitHub.
class NewRelease {
  const NewRelease({
    required this.tag,
    required this.title,
    required this.from,
    required this.notes,
    required this.files,
    required this.pre,
    this.by,
    this.since,
  });
  NewRelease.fromJson(Map<String, dynamic> j)
    : tag = _s(j['tag']),
      title = _s(j['title']),
      from = _s(j['from']),
      notes = _s(j['notes']),
      by = _text(j['by']),
      since = _text(j['since']),
      files = _words(j['files']),
      pre = j['pre'] == true;
  final String tag;
  final String title;
  // The branch it is made from.
  final String from;
  final String notes;
  // The agent that wrote the notes, as long as nobody changed them, and what it wrote them from.
  final String? by;
  final String? since;
  // Files on the PC.
  final List<String> files;
  final bool pre;

  NewRelease changed({String? tag, String? title, String? from, String? notes, List<String>? files, bool? pre}) => NewRelease(
    tag: tag ?? this.tag,
    title: title ?? this.title,
    from: from ?? this.from,
    notes: notes ?? this.notes,
    files: files ?? this.files,
    pre: pre ?? this.pre,
    by: notes == null || notes == this.notes ? by : null,
    since: notes == null || notes == this.notes ? since : null,
  );

  // What the user can change in it.
  Map<String, dynamic> toJson() => {'tag': tag, 'title': title, 'from': from, 'notes': notes, 'files': files, 'pre': pre};
}

// A room that works on a project.
class Worker {
  Worker.fromJson(Map<String, dynamic> j)
    : room = _s(j['room']),
      name = _s(j['name']),
      workstream = j['workstream'] == true,
      issue = j['issue'] is num ? _i(j['issue']) : null,
      pull = j['pull'] is num ? _i(j['pull']) : null;
  final String room;
  final String name;
  final bool workstream;
  final int? issue;
  final int? pull;
}

// Everything a project's page shows.
class Project extends ProjectLine {
  Project.fromJson(super.j)
    : overview = _one(j['overview'], RepoView.fromJson),
      replies = {
        for (final MapEntry(:key, :value) in _map(j['replies']).entries)
          if (int.tryParse(key) case final number? when value is Map) number: Draft.fromJson(_map(value)),
      },
      sort = _one(j['sort'], Sorting.fromJson),
      release = _one(j['release'], NewRelease.fromJson),
      sizes = j['sizes'] is List ? [for (final size in j['sizes'] as List) size is num ? size.toInt() : null] : const [],
      jobs = _words(j['jobs']).toSet(),
      failed = {for (final MapEntry(:key, :value) in _map(j['failed']).entries) key: '$value'},
      rooms = _list(j['rooms'], Worker.fromJson),
      writers = _words(j['writers']),
      super.fromJson();
  // Null until GitHub answered once.
  final RepoView? overview;
  // Replies that wait, by the number of their issue.
  final Map<int, Draft> replies;
  final Sorting? sort;
  final NewRelease? release;
  // The sizes of the release's files, in the same order. Null for one that is gone.
  final List<int?> sizes;
  // What goes on right now: sort, apply, notes, release, or reply-12. And why one of them didn't work.
  final Set<String> jobs;
  final Map<String, String> failed;
  final List<Worker> rooms;
  // The agents that can write here, the usual one first.
  final List<String> writers;

  bool get mayWrite => overview?.mayWrite ?? false;
  Worker? onIssue(int number) => rooms.where((room) => room.issue == number).lastOrNull;
  Worker? onPull(Pull pull) =>
      rooms.where((room) => room.pull == pull.number).lastOrNull ??
      rooms.where((room) => room.issue != null && room.pull == null && pull.fixes.any((fix) => fix.$1 == room.issue)).lastOrNull;
}

// A project of the user, to choose from.
class ProjectChoice {
  ProjectChoice.fromJson(Map<String, dynamic> j) : repo = _s(j['repo']), about = _s(j['about']), private = j['private'] == true;
  final String repo;
  final String about;
  final bool private;
}

// How an issue goes to the agents, for the form of a new workstream.
class Brief {
  Brief.fromJson(Map<String, dynamic> j)
    : repo = _s(j['repo']),
      number = _i(j['number']),
      name = _s(j['name']),
      goal = _s(j['goal']),
      branch = _s(j['branch']),
      folder = _text(j['folder']);
  final String repo;
  final int number;
  final String name;
  final String goal;
  final String branch;
  final String? folder;
}

// What would go to a new project on GitHub, and what stays on the PC.
class First {
  First.fromJson(Map<String, dynamic> j)
    : me = _s(j['me']),
      name = _s(j['name']),
      folder = _text(j['folder']),
      part = j['part'] == true,
      branch = _s(j['branch']),
      commits = _i(j['commits']),
      files = _i(j['files']),
      bytes = _i(j['bytes']),
      waiting = _i(j['waiting']),
      left = [
        if (j['leftOut'] is List)
          for (final one in j['leftOut'] as List)
            if (one is Map) (name: _s(one['name']), why: _s(one['why'])),
      ],
      more = _i(j['more']);
  // The account that is signed in on the PC.
  final String me;
  // The name that suits the folder.
  final String name;
  // The project's own folder. Without one the project starts on GitHub.
  final String? folder;
  // The room's folder is only a part of the project.
  final bool part;
  final String branch;
  // What is in Git already. With nothing there, the files go as a first commit.
  final int commits;
  final int files;
  final int bytes;
  // Changed files that aren't committed. They don't go along.
  final int waiting;
  // What stays on the PC, with 'private', 'large', 'ownProject' or 'packages' as the reason.
  final List<({String name, String why})> left;
  // How many more stay there than are named.
  final int more;
}

// A pull request to make.
class NewPull {
  const NewPull({this.title = '', this.text = '', this.branch = '', this.base = '', this.room});
  NewPull.fromJson(Map<String, dynamic> j)
    : title = _s(j['title']),
      text = _s(j['text']),
      branch = _s(j['branch']),
      base = _s(j['base']),
      room = _text(j['room']);
  final String title;
  final String text;
  final String branch;
  final String base;
  // The room whose work it is. The PC brings its branch to GitHub first.
  final String? room;
}

// What GitHub has to do with a room.
class Beside {
  Beside.fromJson(Map<String, dynamic> j)
    : repo = _s(j['repo']),
      followed = j['followed'] == true,
      byHand = j['byHand'] == true,
      empty = j['empty'] == true,
      issue = _one(j['issue'], Issue.fromJson),
      pull = _one(j['pull'], Pull.fromJson),
      branch = _text(j['branch']),
      base = _s(j['base']),
      ways = j['ways'] is List ? _words(j['ways']) : null,
      uncommitted = _i(j['uncommitted']),
      canMake = j['canMake'] == true,
      open = [
        if (j['open'] is List)
          for (final issue in j['open'] as List)
            if (issue is Map) (number: _i(issue['number']), title: _s(issue['title'])),
      ];
  final String repo;
  // The project has a page in the app.
  final bool followed;
  // The user connected the room to it. Its folder isn't a copy of the project.
  final bool byHand;
  // The project is still empty, so nothing of the folder is there yet.
  final bool empty;
  final Issue? issue;
  final Pull? pull;
  final String? branch;
  final String base;
  // The ways to merge, the usual one first, and none for an account that may not. Null when the PC doesn't say.
  final List<String>? ways;
  // Changed files that aren't committed.
  final int uncommitted;
  // There is work on a branch of its own that no pull request has yet.
  final bool canMake;
  // The open issues, to choose the one that the room works on.
  final List<({int number, String title})> open;
}

// What an alert about GitHub opens. It takes the place of a room's id, and no room has such an id.
String gitPlace(String repo, {int? number, bool pull = false}) => 'github:$repo${number == null ? '' : '/${pull ? 'pulls' : 'issues'}/$number'}';

(String, int?, bool)? readGitPlace(String place) {
  final found = RegExp(r'^github:([^/]+/[^/]+)(?:/(issues|pulls)/(\d+))?$').firstMatch(place);
  return found == null ? null : (found[1]!, found[3] == null ? null : int.parse(found[3]!), found[2] == 'pulls');
}
