import 'dart:async';
import 'dart:math' show pi;

import 'package:material_ui/material_ui.dart' hide Step;

import '../api.dart';
import '../models.dart';
import '../state.dart';
import '../ui.dart';
import 'rooms.dart';

class RoomScreen extends StatefulWidget {
  const RoomScreen({super.key, required this.app, required this.roomId, required this.name});
  final AppState app;
  final String roomId;
  final String name;
  @override
  State<RoomScreen> createState() => _RoomScreenState();
}

class _RoomScreenState extends State<RoomScreen> {
  RoomDetail? _room;
  String? _error;
  final Map<String, String> _live = {};
  final _text = TextEditingController();
  StreamSubscription<RemoteEvent>? _events;
  Timer? _reload;
  bool _sending = false;
  bool _stoppedHere = false;

  @override
  void initState() {
    super.initState();
    widget.app.openRoom = widget.roomId;
    widget.app.addListener(_changed);
    _events = widget.app.events.listen(_event);
    _load();
  }

  @override
  void dispose() {
    if (widget.app.openRoom == widget.roomId) widget.app.openRoom = null;
    widget.app.removeListener(_changed);
    _events?.cancel();
    _reload?.cancel();
    _text.dispose();
    super.dispose();
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  void _event(RemoteEvent event) {
    if (event.roomId != widget.roomId) return;
    if (event.type == 'live') {
      setState(() => _live['${event.data['agent']}'] = '${event.data['text'] ?? ''}');
      return;
    }
    if (event.type == 'run' && event.data['state'] != 'started') {
      _live.clear();
      _stoppedHere = event.data['state'] == 'stopped';
    }
    _reload?.cancel();
    _reload = Timer(const Duration(milliseconds: 350), _load);
  }

  Future<void> _load() async {
    final remote = widget.app.remote;
    if (remote == null) return;
    try {
      final room = await remote.room(widget.roomId);
      if (!mounted) return;
      setState(() {
        _room = room;
        _error = null;
        if (!room.busy) _live.clear();
      });
    } catch (err) {
      if (mounted) setState(() => _error = '$err');
    }
  }

  Future<void> _send({bool? now}) async {
    final text = _text.text.trim();
    final remote = widget.app.remote;
    if (text.isEmpty || remote == null) return;
    final busy = now ?? (_room?.busy ?? false);
    setState(() => _sending = true);
    try {
      await remote.send(widget.roomId, text, now: busy);
      _text.clear();
      if (busy && mounted) {
        ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Sent. The agents read it at their next step.')));
      }
      _stoppedHere = false;
      await _load();
    } on ApiError catch (err) {
      if (err.busy && !busy && mounted) {
        // The agents started working while this was being written.
        await _load();
        if (mounted) showProblem(context, 'Agents started working. Send again to pass it to them now.');
      } else if (mounted) {
        showProblem(context, err);
      }
    } finally {
      if (mounted) setState(() => _sending = false);
    }
  }

  Future<void> _act(Future<void> Function(Remote remote) work) async {
    final remote = widget.app.remote;
    if (remote == null) return;
    try {
      await work(remote);
      await _load();
    } catch (err) {
      if (mounted) showProblem(context, err);
    }
  }

  Future<void> _stop() async {
    final sure = await confirm(context,
        title: 'Stop the work?',
        body: 'The agents stop at once. You can continue later; a workstream picks up where it stopped.',
        yes: 'Stop',
        no: 'Keep working');
    if (sure) await _act((remote) => remote.stop(widget.roomId));
  }

  void _tasks() {
    final room = _room;
    if (room == null) return;
    // What is being worked on or stuck comes first, then what is left, then what is done.
    const order = ['doing', 'blocked', 'todo', 'done'];
    final tasks = [
      for (final status in order) ...room.tasks.where((t) => t.status == status),
      ...room.tasks.where((t) => !order.contains(t.status)),
    ];
    final done = room.tasks.where((t) => t.status == 'done').length;
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: card,
      isScrollControlled: true,
      showDragHandle: true,
      shape: const RoundedRectangleBorder(borderRadius: BorderRadius.vertical(top: Radius.circular(22)), side: BorderSide(color: edge)),
      builder: (context) => DraggableScrollableSheet(
        expand: false,
        initialChildSize: 0.6,
        maxChildSize: 0.92,
        builder: (context, controller) => ListView(
          controller: controller,
          padding: const EdgeInsets.fromLTRB(22, 0, 22, 24),
          children: [
            Row(children: [
              const Expanded(child: Text('Tasks', style: TextStyle(color: textColor, fontSize: 20, fontWeight: FontWeight.w500))),
              if (tasks.isNotEmpty) Text('$done of ${tasks.length} done', style: const TextStyle(color: muted, fontSize: 13.5)),
            ]),
            if (room.goal != null && room.goal!.isNotEmpty) ...[
              const SizedBox(height: 8),
              Text(room.goal!, style: const TextStyle(color: muted, fontSize: 14, height: 1.45)),
            ],
            const SizedBox(height: 16),
            if (tasks.isNotEmpty) TaskBar(done: done, total: tasks.length),
            const SizedBox(height: 8),
            if (tasks.isEmpty) const Text('No tasks yet. The orchestrator adds them as it plans.', style: TextStyle(color: muted, height: 1.45)),
            for (final (i, task) in tasks.indexed) _TaskRow(task: task, last: i == tasks.length - 1),
          ],
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final room = _room;
    final busy = room?.busy ?? false;
    final approvals = room == null
        ? <CommandRequest>[]
        : {for (final r in room.commands) r.id: r, for (final r in widget.app.approvals.values.where((r) => r.roomId == widget.roomId)) r.id: r}
            .values
            .toList();
    final showContinue = room != null && !busy && room.canContinue && (room.workstream || _stoppedHere);
    // The approval box below already says who waits for you, so the live line starts with the others.
    final work = room == null || approvals.isEmpty
        ? room?.work ?? <Work>[]
        : [...room.work.where((w) => !waiting(w.text)), ...room.work.where((w) => waiting(w.text))];
    final progress = room?.tasksTotal != null ? '${room!.tasksDone} of ${room.tasksTotal} tasks done' : null;
    return Scaffold(
      appBar: AppBar(
        toolbarHeight: 64,
        titleSpacing: 4,
        iconTheme: const IconThemeData(color: soft),
        shape: const Border(bottom: BorderSide(color: line)),
        title: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(room?.name ?? widget.name, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w500)),
          const SizedBox(height: 2),
          Text(
            busy
                ? (room?.status ?? 'Working')
                : showContinue
                    ? ['Stopped', ?progress].join(', ')
                    : progress ?? 'Idle',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontSize: 13, fontWeight: FontWeight.w400, color: muted),
          ),
        ]),
        actions: [
          if (room?.workstream == true) Padding(
              padding: EdgeInsets.only(right: busy ? 4 : 8),
              child: IconButton(tooltip: 'Tasks', icon: const Icon(Icons.checklist_rounded), onPressed: _tasks),
            ),
          if (busy)
            Padding(
              padding: const EdgeInsets.only(right: 14),
              child: FilledButton.icon(
                onPressed: _stop,
                style: quietButton.copyWith(
                  minimumSize: const WidgetStatePropertyAll(Size(0, 38)),
                  padding: const WidgetStatePropertyAll(EdgeInsets.symmetric(horizontal: 14)),
                ),
                icon: const Icon(Icons.stop_rounded, size: 18),
                label: const Text('Stop'),
              ),
            ),
        ],
      ),
      body: Column(children: [
        Expanded(
          child: room == null
              ? Center(
                  child: _error != null
                      ? Padding(padding: const EdgeInsets.all(24), child: Text(_error!, textAlign: TextAlign.center, style: const TextStyle(color: danger, height: 1.45)))
                      : const CircularProgressIndicator(),
                )
              : RefreshIndicator(
                  color: ink,
                  backgroundColor: paper,
                  onRefresh: _load,
                  child: ListView.builder(
                    reverse: true,
                    padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
                    itemCount: room.messages.length + (room.earlier > 0 ? 1 : 0),
                    itemBuilder: (context, index) {
                      if (index == room.messages.length) {
                        return Padding(
                          padding: const EdgeInsets.all(12),
                          child: Text('${room.earlier} earlier messages are on the PC.', textAlign: TextAlign.center, style: const TextStyle(color: muted, fontSize: 13)),
                        );
                      }
                      return _MessageView(message: room.messages[room.messages.length - 1 - index]);
                    },
                  ),
                ),
        ),
        // While agents work: their plan, then what is happening now, like the PC app.
        if (busy && room != null) for (final plan in room.plans) PlanCard(plan: plan, named: room.plans.length > 1),
        if (busy && room != null && work.isNotEmpty) LiveLine(work: work, live: _live, started: room.started, status: room.status),
        for (final request in approvals)
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 0, 12, 8),
            child: ApprovalCard(request: request, onAnswer: (ok) async {
              await widget.app.answer(request, ok);
              await _load();
            }),
          ),
        if (showContinue)
          _Stopped(room: room, onContinue: () => _act((remote) => remote.carryOn(widget.roomId))),
        _Composer(controller: _text, busy: busy, fresh: room?.messages.isEmpty ?? true, sending: _sending, onSend: () => _send()),
      ]),
    );
  }
}

// Shown while the work is stopped, with the button that carries on.
class _Stopped extends StatelessWidget {
  const _Stopped({required this.room, required this.onContinue});
  final RoomDetail room;
  final VoidCallback onContinue;
  @override
  Widget build(BuildContext context) {
    final left = room.tasks.where((t) => t.status == 'todo' || t.status == 'doing').length;
    return Container(
      width: double.infinity,
      margin: const EdgeInsets.fromLTRB(12, 0, 12, 8),
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(16), border: Border.all(color: edge)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        const Text('The work is stopped', style: TextStyle(color: textColor, fontSize: 15, fontWeight: FontWeight.w500)),
        const SizedBox(height: 3),
        Text('${left == 0 ? '' : left == 1 ? '1 task is left. ' : '$left tasks are left. '}It picks up where it stopped.',
            style: const TextStyle(color: muted, fontSize: 14, height: 1.45)),
        const SizedBox(height: 12),
        FilledButton.icon(
          style: FilledButton.styleFrom(minimumSize: const Size.fromHeight(46)),
          onPressed: onContinue,
          icon: const Icon(Icons.play_arrow_rounded, size: 20),
          label: const Text('Continue'),
        ),
      ]),
    );
  }
}

// An agent's plan while it works: a check for done steps, a spinner for the step in progress, a circle for the rest.
class PlanCard extends StatefulWidget {
  const PlanCard({super.key, required this.plan, this.named = false});
  final Plan plan;
  // Name the agent when more than one has a plan.
  final bool named;
  @override
  State<PlanCard> createState() => _PlanCardState();
}

class _PlanCardState extends State<PlanCard> {
  bool _open = true;

  @override
  Widget build(BuildContext context) {
    final plan = widget.plan;
    final current = plan.current;
    final summary = current != null
        ? current.active ?? current.text
        : plan.total > 0 && plan.done == plan.total
            ? 'All steps done'
            : '${plan.done} of ${plan.total} done';
    return Container(
      margin: const EdgeInsets.fromLTRB(12, 0, 12, 8),
      decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(16), border: Border.all(color: edge)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        InkWell(
          borderRadius: BorderRadius.circular(16),
          onTap: () => setState(() => _open = !_open),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(14, 12, 10, 12),
            child: Row(children: [
              const Text('Plan', style: TextStyle(color: textColor, fontSize: 14, fontWeight: FontWeight.w500)),
              const SizedBox(width: 8),
              Text('${plan.done}/${plan.total}', style: const TextStyle(color: muted, fontSize: 13, fontFeatures: tabular)),
              if (widget.named) ...[
                const SizedBox(width: 10),
                ExcludeSemantics(child: AgentMark(plan.agent, size: 14)),
                const SizedBox(width: 6),
                Text(agentName(plan.agent), style: const TextStyle(color: muted, fontSize: 13)),
              ],
              const SizedBox(width: 10),
              Expanded(child: Text(_open ? '' : summary, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 13))),
              Icon(_open ? Icons.expand_more_rounded : Icons.chevron_right_rounded, size: 18, color: muted),
            ]),
          ),
        ),
        if (_open)
          Container(
            constraints: const BoxConstraints(maxHeight: 190),
            decoration: const BoxDecoration(border: Border(top: BorderSide(color: line))),
            child: ListView(
              shrinkWrap: true,
              padding: const EdgeInsets.fromLTRB(14, 6, 14, 10),
              children: [
                for (final step in plan.steps) _PlanRow(step: step, doneOnly: plan.doneOnly),
                if (plan.more > 0)
                  Padding(
                    padding: const EdgeInsets.only(top: 4),
                    child: Text('${plan.more} more ${plan.more == 1 ? 'step' : 'steps'} not shown', style: const TextStyle(color: muted, fontSize: 13)),
                  ),
              ],
            ),
          ),
      ]),
    );
  }
}

class _PlanRow extends StatelessWidget {
  const _PlanRow({required this.step, required this.doneOnly});
  final PlanStep step;
  final bool doneOnly;
  @override
  Widget build(BuildContext context) {
    final (label, color) = switch (step.status) {
      'completed' => ('Done', liveColor),
      'in_progress' => ('In progress', liveColor),
      'cancelled' => ('Cancelled', muted),
      'blocked' => ('Blocked', askColor),
      _ => (doneOnly ? 'Not done' : 'To do', muted),
    };
    final icon = switch (step.status) {
      'completed' => const Icon(Icons.check_circle_outline_rounded, size: 16, color: liveColor),
      'in_progress' => const Padding(padding: EdgeInsets.all(1.5), child: Ring()),
      'cancelled' => const Icon(Icons.do_not_disturb_on_outlined, size: 16, color: muted),
      'blocked' => const Icon(Icons.error_outline_rounded, size: 16, color: askColor),
      _ => const Icon(Icons.circle_outlined, size: 16, color: muted),
    };
    final textStyle = TextStyle(
      fontSize: 14,
      height: 1.35,
      color: step.status == 'completed' || step.status == 'cancelled' ? muted : textColor,
      decoration: step.status == 'cancelled' ? TextDecoration.lineThrough : null,
    );
    return Semantics(
      label: '${step.text}, $label',
      excludeSemantics: true,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Padding(padding: const EdgeInsets.only(top: 1), child: icon),
          const SizedBox(width: 9),
          Expanded(child: Text(step.text, style: textStyle)),
          if (step.status == 'in_progress' || step.status == 'blocked' || step.status == 'cancelled') ...[
            const SizedBox(width: 8),
            Text(label, style: TextStyle(color: color, fontSize: 13)),
          ],
        ]),
      ),
    );
  }
}

// Under the latest message while agents work: what is happening now and for how long, like the PC app.
// Tapping it lists every agent, and what they are writing.
class LiveLine extends StatefulWidget {
  const LiveLine({super.key, required this.work, required this.live, this.started, this.status});
  final List<Work> work;
  final Map<String, String> live;
  final DateTime? started;
  final String? status;
  @override
  State<LiveLine> createState() => _LiveLineState();
}

class _LiveLineState extends State<LiveLine> {
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final head = widget.work.first;
    final others = widget.work.length - 1;
    final writing = widget.live.entries.where((e) => e.value.trim().isNotEmpty).toList();
    return Ticking(builder: (context, now) {
      String since(DateTime? time) => time == null ? '' : elapsed(now.difference(time).isNegative ? Duration.zero : now.difference(time));
      return Container(
        width: double.infinity,
        margin: const EdgeInsets.fromLTRB(12, 0, 12, 8),
        decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(16), border: Border.all(color: edge)),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Semantics(
            button: true,
            expanded: _open,
            // Read as one line, with what a tap does.
            excludeSemantics: true,
            label: [head.text, if (head.since != null) since(head.since), if (others > 0) '$others more'].join(', '),
            hint: _open ? 'Hide what each agent is doing' : 'Show what each agent is doing',
            child: InkWell(
              borderRadius: BorderRadius.circular(16),
              onTap: () => setState(() => _open = !_open),
              child: Padding(
                padding: const EdgeInsets.fromLTRB(10, 9, 10, 9),
                child: Row(children: [
                  MarkTile(head.agent, size: 26),
                  const SizedBox(width: 11),
                  Expanded(
                    child: Text(head.text,
                        maxLines: 1, overflow: TextOverflow.ellipsis, style: TextStyle(color: waiting(head.text) ? askColor : textColor, fontSize: 14.5)),
                  ),
                  if (others > 0) ...[
                    const SizedBox(width: 10),
                    Text('+$others agent${others == 1 ? '' : 's'}', style: const TextStyle(color: muted, fontSize: 13)),
                  ],
                  const SizedBox(width: 10),
                  waiting(head.text) ? const Icon(Icons.error_outline_rounded, size: 16, color: askColor) : const Ring(),
                  if (head.since != null) ...[
                    const SizedBox(width: 8),
                    Text(since(head.since), style: const TextStyle(color: muted, fontSize: 13, fontFeatures: tabular)),
                  ],
                  const SizedBox(width: 2),
                  AnimatedRotation(
                    turns: _open ? 0.5 : 0,
                    duration: const Duration(milliseconds: 150),
                    child: const Icon(Icons.expand_less_rounded, size: 20, color: muted),
                  ),
                ]),
              ),
            ),
          ),
          if (_open)
            Container(
              width: double.infinity,
              padding: const EdgeInsets.fromLTRB(14, 8, 14, 12),
              decoration: const BoxDecoration(border: Border(top: BorderSide(color: line))),
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                for (final w in widget.work)
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 4),
                    child: Row(children: [
                      ExcludeSemantics(child: AgentMark(w.agent)),
                      const SizedBox(width: 9),
                      Text(agentName(w.agent), style: const TextStyle(color: textColor, fontSize: 14, fontWeight: FontWeight.w500)),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(w.text,
                            maxLines: 1, overflow: TextOverflow.ellipsis, style: TextStyle(color: waiting(w.text) ? askColor : muted, fontSize: 14)),
                      ),
                      if (w.since != null) ...[
                        const SizedBox(width: 8),
                        Text(since(w.since), style: const TextStyle(color: muted, fontSize: 12.5, fontFeatures: tabular)),
                      ],
                    ]),
                  ),
                for (final entry in writing.take(2))
                  Padding(
                    padding: const EdgeInsets.only(top: 6, bottom: 2),
                    child: Text(
                      '${agentName(entry.key)}: ${entry.value.replaceAll(RegExp(r'\s+'), ' ').trim()}',
                      maxLines: 3,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(color: soft, fontSize: 14, height: 1.45),
                    ),
                  ),
                if (widget.started != null || widget.status != null)
                  Padding(
                    padding: const EdgeInsets.only(top: 6),
                    child: Text(
                      [if (widget.status != null && !widget.work.any((w) => w.text == widget.status)) widget.status!, if (widget.started != null) 'Working for ${since(widget.started)}'].join(' · '),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(color: muted, fontSize: 12.5),
                    ),
                  ),
              ]),
            ),
        ]),
      );
    });
  }
}

// Your messages sit in a bubble on the right. Agents write on the page, beside their mark.
class _MessageView extends StatelessWidget {
  const _MessageView({required this.message});
  final Message message;
  @override
  Widget build(BuildContext context) {
    final system = message.role == 'system';
    final running = message.steps.where((s) => s.state == 'running').toList();
    final recent = running.isNotEmpty ? running : message.steps.reversed.take(3).toList().reversed.toList();
    final body = [
      if (message.content.trim().isNotEmpty) MessageText(message.content, color: system ? muted : textColor),
      if (message.content.trim().isEmpty && message.steps.isNotEmpty) const Text('Working…', style: TextStyle(color: muted, fontSize: 15)),
      if (message.shortened)
        const Padding(padding: EdgeInsets.only(top: 6), child: Text('Shortened. The full reply is on the PC.', style: TextStyle(color: muted, fontSize: 13))),
      for (final step in recent) _StepRow(step: step),
      for (final note in message.notes)
        Container(
          margin: const EdgeInsets.only(top: 10),
          padding: const EdgeInsets.only(left: 12),
          decoration: const BoxDecoration(border: Border(left: BorderSide(color: edge, width: 2))),
          child: Text('You, while it worked: $note', style: const TextStyle(color: soft, fontSize: 14, height: 1.45)),
        ),
    ];
    if (message.role == 'user') {
      return Align(
        alignment: Alignment.centerRight,
        child: Container(
          constraints: BoxConstraints(maxWidth: MediaQuery.sizeOf(context).width * 0.82),
          margin: const EdgeInsets.symmetric(vertical: 9),
          padding: const EdgeInsets.fromLTRB(16, 11, 16, 11),
          decoration: BoxDecoration(color: raised, borderRadius: BorderRadius.circular(18)),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: body),
        ),
      );
    }
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 9),
      child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
        system
            ? Container(
                width: 32,
                height: 32,
                alignment: Alignment.center,
                decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(9), border: Border.all(color: edge)),
                child: const Logo(size: 17),
              )
            : ExcludeSemantics(child: MarkTile(message.agent)),
        const SizedBox(width: 13),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            ConstrainedBox(
              constraints: const BoxConstraints(minHeight: 32),
              child: Row(children: [
                Text(system ? 'Room' : agentName(message.agent), style: const TextStyle(color: textColor, fontWeight: FontWeight.w500, fontSize: 15)),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(message.task ?? '', maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 13.5)),
                ),
                const SizedBox(width: 8),
                Text(ago(message.time), style: const TextStyle(color: muted, fontSize: 12.5)),
              ]),
            ),
            ...body,
          ]),
        ),
      ]),
    );
  }
}

// One thing an agent did or is doing: read a file, ran a command, prepared an edit.
class _StepRow extends StatelessWidget {
  const _StepRow({required this.step});
  final Step step;
  @override
  Widget build(BuildContext context) {
    final running = step.state == 'running';
    final color = running ? liveColor : muted;
    return Padding(
      padding: const EdgeInsets.only(top: 8),
      child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Padding(
          padding: const EdgeInsets.only(top: 3),
          child: running
              ? const Ring()
              : Icon(step.state == 'done' ? Icons.check_rounded : Icons.close_rounded, size: 14, color: step.state == 'failed' ? danger : muted),
        ),
        const SizedBox(width: 9),
        Expanded(
          child: Text.rich(
            TextSpan(text: '${stepVerb(step.kind, step.state)} ', children: [
              TextSpan(text: step.target, style: TextStyle(fontFamily: 'monospace', fontSize: 12.5, color: running ? const Color(0xFF9FE6CB) : soft)),
            ]),
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(color: color, fontSize: 14, height: 1.4),
          ),
        ),
      ]),
    );
  }
}

class _TaskRow extends StatelessWidget {
  const _TaskRow({required this.task, required this.last});
  final Task task;
  final bool last;
  @override
  Widget build(BuildContext context) {
    final done = task.status == 'done';
    final (label, color) = switch (task.status) {
      'done' => ('Done', muted),
      'doing' => ('Working', liveColor),
      'blocked' => ('Blocked', askColor),
      _ => (task.stoppedPartway ? 'Stopped partway' : 'To do', muted),
    };
    final result = task.result?.trim() ?? '';
    return Container(
      padding: const EdgeInsets.symmetric(vertical: 13),
      decoration: last ? null : const BoxDecoration(border: Border(bottom: BorderSide(color: edge))),
      child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Padding(
          padding: const EdgeInsets.only(top: 2),
          child: Semantics(label: label, child: CustomPaint(size: const Size.square(17), painter: _TaskMark(task.status))),
        ),
        const SizedBox(width: 13),
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text(task.title, style: TextStyle(color: done ? muted : textColor, fontSize: 15, height: 1.4)),
            // The mark already says "to do" and "done".
            if (!done && label != 'To do')
              Padding(
                padding: const EdgeInsets.only(top: 2),
                child: ExcludeSemantics(child: Text(label, style: TextStyle(color: color, fontSize: 13.5))),
              ),
            if (result.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 3),
                child: Text(result, maxLines: 4, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 13.5, height: 1.45)),
              ),
          ]),
        ),
        const SizedBox(width: 12),
        Padding(
          padding: const EdgeInsets.only(top: 3),
          child: Text('TASK-${task.number}', style: const TextStyle(color: muted, fontSize: 12, fontFeatures: tabular)),
        ),
        if (task.agent != null) ...[
          const SizedBox(width: 10),
          Padding(padding: const EdgeInsets.only(top: 3), child: AgentMark(task.agent, size: 16, quiet: done)),
        ],
      ]),
    );
  }
}

// An empty circle to do, half full while worked on, an amber alert when stuck, and a check when done.
class _TaskMark extends CustomPainter {
  const _TaskMark(this.status);
  final String status;
  @override
  void paint(Canvas canvas, Size size) {
    canvas.scale(size.width / 18);
    const middle = Offset(9, 9);
    final stroke = Paint()
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.7
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round;
    switch (status) {
      case 'done':
        canvas.drawCircle(middle, 9, Paint()..color = const Color(0xFF46464D));
        canvas.drawPath(Path()..addPolygon(const [Offset(5.5, 9.3), Offset(7.9, 11.7), Offset(12.6, 6.8)], false), stroke..color = textColor);
      case 'doing':
        canvas.drawCircle(middle, 8, stroke..color = liveColor);
        canvas.drawArc(Rect.fromCircle(center: middle, radius: 5), -pi / 2, pi, true, Paint()..color = liveColor);
      case 'blocked':
        canvas.drawCircle(middle, 8, stroke..color = askColor);
        canvas.drawLine(const Offset(9, 5.4), const Offset(9, 9.6), stroke);
        canvas.drawCircle(const Offset(9, 12.5), 1.05, Paint()..color = askColor);
      default:
        canvas.drawCircle(middle, 8, stroke..color = const Color(0xFF6D6D76));
    }
  }

  @override
  bool shouldRepaint(_TaskMark old) => old.status != status;
}

class _Composer extends StatelessWidget {
  const _Composer({required this.controller, required this.busy, required this.fresh, required this.sending, required this.onSend});
  final TextEditingController controller;
  final bool busy;
  // Nothing has been said in the room yet.
  final bool fresh;
  final bool sending;
  final VoidCallback onSend;
  @override
  Widget build(BuildContext context) {
    return SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(12, 0, 12, 10),
        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
          Container(
            padding: const EdgeInsets.all(6),
            decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(16), border: Border.all(color: edge)),
            child: Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
              Expanded(
                child: TextField(
                  controller: controller,
                  minLines: 1,
                  maxLines: 6,
                  textCapitalization: TextCapitalization.sentences,
                  style: const TextStyle(color: textColor, fontSize: 15.5, height: 1.35),
                  decoration: InputDecoration(
                    hintText: busy ? 'Tell the agents at work' : fresh ? 'Message the room' : 'Send a follow-up',
                    hintStyle: const TextStyle(color: muted, fontSize: 15.5),
                    isDense: true,
                    filled: false,
                    border: InputBorder.none,
                    enabledBorder: InputBorder.none,
                    focusedBorder: InputBorder.none,
                    contentPadding: const EdgeInsets.fromLTRB(10, 9, 8, 10),
                  ),
                ),
              ),
              const SizedBox(width: 6),
              IconButton.filled(
                tooltip: busy ? 'Send now' : 'Send',
                onPressed: sending ? null : onSend,
                style: IconButton.styleFrom(
                  backgroundColor: paper,
                  foregroundColor: ink,
                  disabledBackgroundColor: raised,
                  fixedSize: const Size.square(40),
                  tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                  shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(11)),
                ),
                icon: sending ? const Ring(size: 16) : Icon(busy ? Icons.bolt_rounded : Icons.arrow_upward_rounded, size: 21),
              ),
            ]),
          ),
          if (busy)
            const Padding(
              padding: EdgeInsets.fromLTRB(6, 8, 6, 0),
              child: Text('Agents are working. They read it at their next step.', style: TextStyle(color: muted, fontSize: 12.5)),
            ),
        ]),
      ),
    );
  }
}
