// The shapes the PC app sends. They match shared/phone.ts in the PC app.

String _s(dynamic v) => v is String ? v : '';
int _i(dynamic v) => v is num ? v.toInt() : 0;
double _d(dynamic v) => v is num ? v.toDouble() : 0;
String? _text(dynamic v) => v is String && v.trim().isNotEmpty ? v : null;
List<T> _list<T>(dynamic v, T Function(Map<String, dynamic>) make) =>
    v is List ? v.whereType<Map>().map((e) => make(Map<String, dynamic>.from(e))).toList() : <T>[];

// How far the phone's clock is ahead of the PC's, so times from the PC count up correctly here.
int _offset(Map<String, dynamic> j) => j['clock'] is num ? DateTime.now().millisecondsSinceEpoch - _i(j['clock']) : 0;

DateTime? _time(dynamic v, int offset) => v is num ? DateTime.fromMillisecondsSinceEpoch(v.toInt() + offset) : null;

class Work {
  Work(this.agent, this.text, [this.since]);
  final String agent;
  final String text;
  // When the agent started this step, by the phone's clock.
  final DateTime? since;
  factory Work.fromJson(Map<String, dynamic> j, [int offset = 0]) => Work(_s(j['agent']), _s(j['text']), _time(j['since'], offset));
}

class CommandRequest {
  CommandRequest({required this.id, required this.roomId, required this.agent, required this.command, required this.cwd});
  final String id;
  final String roomId;
  final String agent;
  final String command;
  final String cwd;
  factory CommandRequest.fromJson(Map<String, dynamic> j) =>
      CommandRequest(id: _s(j['id']), roomId: _s(j['roomId']), agent: _s(j['providerId']), command: _s(j['command']), cwd: _s(j['cwd']));
}

class RoomSummary {
  RoomSummary.fromJson(Map<String, dynamic> j)
    : id = _s(j['id']),
      name = _s(j['name']),
      workstream = j['workstream'] == true,
      busy = j['busy'] == true,
      work = _list(j['work'], (w) => Work.fromJson(w, _offset(j))),
      asking = _i(j['asking']),
      tasksDone = j['tasks'] is Map ? _i(j['tasks']['done']) : null,
      tasksTotal = j['tasks'] is Map ? _i(j['tasks']['total']) : null,
      preview = _s(j['preview']),
      updatedAt = DateTime.fromMillisecondsSinceEpoch(_i(j['updatedAt']));
  final String id;
  final String name;
  final bool workstream;
  final bool busy;
  final List<Work> work;
  final int asking;
  final int? tasksDone;
  final int? tasksTotal;
  final String preview;
  final DateTime updatedAt;
  // An ordinary room can have an orchestrator with tasks too.
  bool get orchestrated => workstream || tasksTotal != null;
}

class Step {
  Step.fromJson(Map<String, dynamic> j) : agent = _s(j['agent']), kind = _s(j['kind']), target = _s(j['target']), state = _s(j['state']);
  final String agent;
  final String kind;
  final String target;
  final String state;
}

class Message {
  Message.fromJson(Map<String, dynamic> j)
    : id = _s(j['id']),
      role = _s(j['role']),
      agent = j['agent'] is String ? j['agent'] as String : null,
      task = j['task'] is String ? j['task'] as String : null,
      content = _s(j['content']),
      shortened = j['shortened'] == true,
      time = DateTime.fromMillisecondsSinceEpoch(_i(j['timestamp'])),
      steps = _list(j['steps'], Step.fromJson),
      notes = j['notes'] is List ? (j['notes'] as List).whereType<String>().toList() : const [];
  final String id;
  final String role;
  final String? agent;
  final String? task;
  final String content;
  final bool shortened;
  final DateTime time;
  final List<Step> steps;
  final List<String> notes;
}

// Something the app itself saw that shows a task is done: a check that passed, a review, a file that was read.
class Proof {
  Proof.fromJson(Map<String, dynamic> j) : kind = _s(j['kind']), text = _s(j['text']);
  final String kind;
  final String text;
}

class Task {
  Task.fromJson(Map<String, dynamic> j)
    : number = _i(j['number']),
      title = _s(j['title']),
      status = _s(j['status']),
      agent = _text(j['agent']),
      result = _text(j['result']),
      stoppedPartway = j['stoppedPartway'] == true,
      details = _s(j['details']),
      after = j['after'] is List ? (j['after'] as List).whereType<num>().map((n) => n.toInt()).toList() : const [],
      tries = _i(j['tries']),
      gate = _text(j['gate']),
      gateFailed = j['gateFailed'] == true,
      review = _text(j['review']),
      proof = _list(j['proof'], Proof.fromJson),
      took = j['tookMs'] is num ? Duration(milliseconds: _i(j['tookMs'])) : null,
      tokens = _i(j['tokens']),
      usd = _d(j['usd']);
  final int number;
  final String title;
  final String status;
  final String? agent;
  final String? result;
  final bool stoppedPartway;
  // Everything below comes from newer PC apps only.
  final String details;
  // The tasks that have to be done first.
  final List<int> after;
  final int tries;
  // What became of the work, such as "Check passed".
  final String? gate;
  final bool gateFailed;
  // What a reviewer asked to change.
  final String? review;
  final List<Proof> proof;
  final Duration? took;
  final int tokens;
  final double usd;
}

// A question beside the chat, or its answer.
class SideMessage {
  SideMessage.fromJson(Map<String, dynamic> j)
    : id = _s(j['id']),
      mine = j['role'] == 'user',
      content = _s(j['content']),
      passed = _text(j['passed']),
      timestamp = _i(j['timestamp']);
  final String id;
  final bool mine;
  final String content;
  // Set when the orchestrator got the message: "read" while it works, "started" when the message started the work.
  final String? passed;
  final int timestamp;
}

class SideChat {
  SideChat.fromJson(Map<String, dynamic> j)
    : agent = _text(j['agent']),
      answering = j['answering'] == true,
      messages = _list(j['messages'], SideMessage.fromJson);
  final String? agent;
  final bool answering;
  final List<SideMessage> messages;
}

// An agent in a room and what it did there.
class Member {
  Member.fromJson(Map<String, dynamic> j)
    : agent = _s(j['agent']),
      role = _s(j['role']),
      model = _s(j['model']),
      tasks = _i(j['tasks']),
      worked = Duration(milliseconds: _i(j['workedMs'])),
      tokens = _i(j['tokens']);
  final String agent;
  final String role;
  final String model;
  final int tasks;
  final Duration worked;
  final int tokens;
}

// A file an agent changed or wants to change.
class Change {
  Change.fromJson(Map<String, dynamic> j)
    : id = _s(j['id']),
      path = _s(j['path']),
      state = _s(j['state']),
      agent = _text(j['agent']),
      about = _s(j['about']),
      added = _i(j['added']),
      removed = _i(j['removed']),
      diff = _s(j['diff']),
      more = j['more'] == true;
  final String id;
  final String path;
  // pending, applied, rejected or reverted
  final String state;
  final String? agent;
  final String about;
  final int added;
  final int removed;
  // Only when one change is asked for, and whether the PC has more lines than it sent.
  final String diff;
  final bool more;
  int get _cut => path.lastIndexOf(RegExp(r'[\\/]'));
  String get name => path.substring(_cut + 1);
  String get folder => _cut < 1 ? '' : path.substring(0, _cut);
}

// What a room used, the way the PC app counts it.
class Usage {
  Usage.fromJson(Map<String, dynamic> j)
    : fresh = _i(j['fresh']),
      cached = _i(j['cached']),
      output = _i(j['output']),
      usd = _d(j['usd']),
      worth = _d(j['worth']);
  final int fresh;
  final int cached;
  final int output;
  // Paid, and what the work on plans would have cost at API prices.
  final double usd;
  final double worth;
  int get total => fresh + cached + output;
}

// Everything about a room that isn't said in its chat.
class Overview {
  Overview.fromJson(Map<String, dynamic> j)
    : worked = Duration(milliseconds: _i(j['workedMs'])),
      files = _i(j['files']),
      members = _list(j['members'], Member.fromJson),
      changes = _list(j['changes'], Change.fromJson),
      usage = j['usage'] is Map ? Usage.fromJson(Map<String, dynamic>.from(j['usage'] as Map)) : null,
      memory = _list(j['memory'], (m) => (_s(m['title']), m['items'] is List ? (m['items'] as List).whereType<String>().toList() : const <String>[])),
      setup = _list(j['setup'], (m) => (_s(m['name']), _s(m['value'])));
  final Duration worked;
  final int files;
  final List<Member> members;
  final List<Change> changes;
  final Usage? usage;
  final List<(String, List<String>)> memory;
  final List<(String, String)> setup;
}

// How much of a plan an agent has used, as its own program reported it.
class PlanLimit {
  PlanLimit.fromJson(Map<String, dynamic> j, [int offset = 0])
    : agent = _s(j['agent']),
      name = _s(j['name']),
      percent = _i(j['percent']),
      resets = _time(j['resets'], offset),
      resetText = _text(j['resetText']);
  final String agent;
  final String name;
  final int percent;
  final DateTime? resets;
  // When it starts again the way the agent's program wrote it, if that is all there is.
  final String? resetText;
}

// What a PC knows about the plans of its agents. While it asks them again, it sends what it knew.
class Limits {
  Limits.fromJson(Map<String, dynamic> j) : list = _list(j['limits'], (l) => PlanLimit.fromJson(l, _offset(j))), checking = j['checking'] == true;
  final List<PlanLimit> list;
  final bool checking;
}

// One step of an agent's plan: pending, in_progress, completed, cancelled or blocked.
class PlanStep {
  PlanStep(this.text, this.status, [this.active]);
  final String text;
  final String status;
  // What the agent calls the step while working on it, e.g. "Running tests".
  final String? active;
  factory PlanStep.fromJson(Map<String, dynamic> j) => PlanStep(_s(j['text']), _s(j['status']), j['active'] is String ? j['active'] as String : null);
}

// An agent's plan for the work in progress.
class Plan {
  Plan(this.agent, this.steps, {this.more = 0, this.doneOnly = false});
  final String agent;
  final List<PlanStep> steps;
  final int more;
  final bool doneOnly;
  factory Plan.fromJson(Map<String, dynamic> j) =>
      Plan(_s(j['agent']), _list(j['steps'], PlanStep.fromJson), more: _i(j['more']), doneOnly: j['doneOnly'] == true);
  int get done => steps.where((s) => s.status == 'completed').length;
  int get total => steps.where((s) => s.status != 'cancelled').length;
  PlanStep? get current => steps.where((s) => s.status == 'in_progress').firstOrNull;
}

class RoomDetail extends RoomSummary {
  RoomDetail.fromJson(super.j)
    : status = j['status'] is String ? j['status'] as String : null,
      started = _time(j['started'], _offset(j)),
      plans = _list(j['plans'], Plan.fromJson),
      live = j['live'] is Map ? Map<String, String>.from((j['live'] as Map).map((k, v) => MapEntry('$k', '$v'))) : {},
      goal = j['goal'] is String ? j['goal'] as String : null,
      tasks = _list(j['taskList'], Task.fromJson),
      messages = _list(j['messages'], Message.fromJson),
      earlier = _i(j['earlier']),
      commands = _list(j['commands'], CommandRequest.fromJson),
      canContinue = j['canContinue'] == true,
      canDelete = j['canDelete'] == true,
      side = j['side'] is Map ? SideChat.fromJson(Map<String, dynamic>.from(j['side'] as Map)) : null,
      overview = j['overview'] is Map ? Overview.fromJson(Map<String, dynamic>.from(j['overview'] as Map)) : null,
      github = _text(j['github']),
      super.fromJson();
  final String? status;
  // When the agents started this run, by the phone's clock.
  final DateTime? started;
  final List<Plan> plans;
  final Map<String, String> live;
  final String? goal;
  final List<Task> tasks;
  final List<Message> messages;
  final int earlier;
  final List<CommandRequest> commands;
  final bool canContinue;
  // Older PC apps don't send these three.
  final bool canDelete;
  final SideChat? side;
  final Overview? overview;
  // The project on GitHub that its folder belongs to, as owner/name. Older PC apps don't know it.
  final String? github;
}

// A model that an agent can use, and the efforts it takes.
class ModelOffer {
  ModelOffer.fromJson(Map<String, dynamic> j)
    : id = _s(j['id']),
      name = _s(j['name']),
      efforts = j['efforts'] is List ? [...(j['efforts'] as List).whereType<String>()] : const [],
      own = _text(j['own']);
  final String id;
  final String name;
  final List<String> efforts;
  // The effort in the model's own name, used until another is chosen.
  final String? own;
}

// An agent that is connected on a PC. The first model is the one it uses there.
class AgentOffer {
  AgentOffer.fromJson(Map<String, dynamic> j) : agent = _s(j['agent']), effort = _s(j['effort']), models = _list(j['models'], ModelOffer.fromJson);
  final String agent;
  final String effort;
  final List<ModelOffer> models;
}

// How much a workstream's agents may do before they ask.
class Level {
  Level.fromJson(Map<String, dynamic> j) : id = _s(j['id']), title = _s(j['title']), about = _s(j['about']);
  final String id;
  final String title;
  final String about;
}

// What a new room or workstream on a PC can use.
class NewChoices {
  NewChoices.fromJson(Map<String, dynamic> j)
    : agents = [
        for (final agent in _list(j['agents'], AgentOffer.fromJson))
          if (agent.models.isNotEmpty) agent,
      ],
      lead = _s(j['lead']),
      judge = _s(j['judge']),
      pipeline = j['pipeline'] is List ? [...(j['pipeline'] as List).whereType<String>()] : const [],
      projects = j['projects'] is List ? [...(j['projects'] as List).whereType<String>()] : const [],
      levels = _list(j['levels'], Level.fromJson),
      most = _i(j['most']);
  final List<AgentOffer> agents;
  final String lead;
  final String judge;
  // Who plans, builds and reviews.
  final List<String> pipeline;
  final List<String> projects;
  final List<Level> levels;
  // The most agents at work at once.
  final int most;
}

class Folder {
  Folder.fromJson(Map<String, dynamic> j) : name = _s(j['name']), path = _s(j['path']);
  final String name;
  final String path;
}

// The folders in one folder of a PC, or the places to start from.
class FolderList {
  FolderList.fromJson(Map<String, dynamic> j)
    : path = _s(j['path']),
      parent = _text(j['parent']),
      folders = _list(j['folders'], Folder.fromJson),
      more = _i(j['more']);
  final String path;
  final String? parent;
  final List<Folder> folders;
  // How many are left out of a very long list.
  final int more;
}

// What Git says about a folder.
class FolderInfo {
  FolderInfo.fromJson(Map<String, dynamic> j)
    : repo = j['repo'] == true,
      committed = j['repo'] == true && j['commits'] == true,
      branch = _text(j['branch']),
      github = j['github'] == true;
  final bool repo;
  // There is something to branch from.
  final bool committed;
  final String? branch;
  final bool github;
}

// A room that the PC just made, and why its agents didn't start, if they didn't.
class Made {
  Made.fromJson(Map<String, dynamic> j) : id = _s(j['id']), name = _s(j['name']), problem = _text(j['problem']);
  final String id;
  final String name;
  final String? problem;
}

// One event from the PC's event stream.
class RemoteEvent {
  RemoteEvent(this.type, this.data);
  final String type;
  final Map<String, dynamic> data;
  String get roomId => _s(data['roomId'] ?? (data['request'] is Map ? data['request']['roomId'] : null));
}
