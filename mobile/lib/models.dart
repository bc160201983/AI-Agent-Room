// The shapes the PC app sends. They match shared/phone.ts in the PC app.

String _s(dynamic v) => v is String ? v : '';
int _i(dynamic v) => v is num ? v.toInt() : 0;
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
  factory CommandRequest.fromJson(Map<String, dynamic> j) => CommandRequest(
      id: _s(j['id']), roomId: _s(j['roomId']), agent: _s(j['providerId']), command: _s(j['command']), cwd: _s(j['cwd']));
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
}

class Step {
  Step.fromJson(Map<String, dynamic> j)
      : agent = _s(j['agent']),
        kind = _s(j['kind']),
        target = _s(j['target']),
        state = _s(j['state']);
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

class Task {
  Task.fromJson(Map<String, dynamic> j)
      : number = _i(j['number']),
        title = _s(j['title']),
        status = _s(j['status']),
        agent = j['agent'] is String ? j['agent'] as String : null,
        result = j['result'] is String ? j['result'] as String : null,
        stoppedPartway = j['stoppedPartway'] == true;
  final int number;
  final String title;
  final String status;
  final String? agent;
  final String? result;
  final bool stoppedPartway;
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
}

// One event from the PC's event stream.
class RemoteEvent {
  RemoteEvent(this.type, this.data);
  final String type;
  final Map<String, dynamic> data;
  String get roomId => _s(data['roomId'] ?? (data['request'] is Map ? data['request']['roomId'] : null));
}
