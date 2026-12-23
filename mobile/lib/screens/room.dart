import 'dart:async';

import 'package:material_ui/material_ui.dart';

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
    final sure = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        backgroundColor: surface,
        title: const Text('Stop the work?'),
        content: const Text('The agents stop at once. You can continue later; a workstream picks up where it stopped.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Keep working')),
          TextButton(onPressed: () => Navigator.pop(context, true), child: const Text('Stop')),
        ],
      ),
    );
    if (sure == true) await _act((remote) => remote.stop(widget.roomId));
  }

  void _tasks() {
    final room = _room;
    if (room == null) return;
    showModalBottomSheet<void>(
      context: context,
      backgroundColor: rail,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (context) => DraggableScrollableSheet(
        expand: false,
        initialChildSize: 0.6,
        maxChildSize: 0.92,
        builder: (context, controller) => ListView(
          controller: controller,
          padding: const EdgeInsets.fromLTRB(18, 0, 18, 24),
          children: [
            const Text('Tasks', style: TextStyle(color: textColor, fontSize: 17, fontWeight: FontWeight.w600)),
            if (room.goal != null && room.goal!.isNotEmpty) ...[
              const SizedBox(height: 6),
              Text(room.goal!, style: const TextStyle(color: muted, height: 1.35)),
            ],
            const SizedBox(height: 12),
            if (room.tasks.isEmpty) const Text('No tasks yet. The orchestrator adds them as it plans.', style: TextStyle(color: muted)),
            for (final task in room.tasks) _TaskRow(task: task),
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
    return Scaffold(
      appBar: AppBar(
        title: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(room?.name ?? widget.name, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w600)),
          Text(
            busy ? (room?.status ?? 'Working') : room?.tasksTotal != null ? '${room!.tasksDone} of ${room.tasksTotal} tasks done' : 'Idle',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: const TextStyle(fontSize: 12, color: muted),
          ),
        ]),
        actions: [
          if (room?.workstream == true) IconButton(tooltip: 'Tasks', icon: const Icon(Icons.checklist_rounded), onPressed: _tasks),
          if (busy)
            Padding(
              padding: const EdgeInsets.only(right: 8),
              child: TextButton.icon(
                onPressed: _stop,
                style: TextButton.styleFrom(foregroundColor: danger),
                icon: const Icon(Icons.stop_circle_outlined, size: 20),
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
                      ? Padding(padding: const EdgeInsets.all(24), child: Text(_error!, style: const TextStyle(color: danger)))
                      : const CircularProgressIndicator(),
                )
              : RefreshIndicator(
                  onRefresh: _load,
                  child: ListView.builder(
                    reverse: true,
                    padding: const EdgeInsets.fromLTRB(12, 12, 12, 12),
                    itemCount: room.messages.length + (room.earlier > 0 ? 1 : 0),
                    itemBuilder: (context, index) {
                      if (index == room.messages.length) {
                        return Padding(
                          padding: const EdgeInsets.all(12),
                          child: Text('${room.earlier} earlier messages are on the PC.', textAlign: TextAlign.center, style: const TextStyle(color: muted, fontSize: 12)),
                        );
                      }
                      return _Bubble(message: room.messages[room.messages.length - 1 - index]);
                    },
                  ),
                ),
        ),
        // While agents work: their plan, then what is happening now, like the PC app.
        if (busy && room != null) for (final plan in room.plans) PlanCard(plan: plan, named: room.plans.length > 1),
        if (busy && room != null && room.work.isNotEmpty) LiveLine(work: room.work, live: _live, started: room.started, status: room.status),
        for (final request in approvals)
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 0, 12, 10),
            child: ApprovalCard(request: request, onAnswer: (ok) async {
              await widget.app.answer(request, ok);
              await _load();
            }),
          ),
        if (showContinue)
          Padding(
            padding: const EdgeInsets.fromLTRB(12, 0, 12, 6),
            child: Align(
              alignment: Alignment.centerLeft,
              child: FilledButton.tonalIcon(
                onPressed: () => _act((remote) => remote.carryOn(widget.roomId)),
                icon: const Icon(Icons.play_arrow_rounded),
                label: const Text('Continue'),
              ),
            ),
          ),
        _Composer(controller: _text, busy: busy, sending: _sending, onSend: () => _send()),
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
      margin: const EdgeInsets.fromLTRB(12, 0, 12, 6),
      decoration: BoxDecoration(color: surface, borderRadius: BorderRadius.circular(12), border: Border.all(color: line)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        InkWell(
          borderRadius: BorderRadius.circular(12),
          onTap: () => setState(() => _open = !_open),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(12, 9, 8, 9),
            child: Row(children: [
              const Icon(Icons.checklist_rounded, size: 16, color: muted),
              const SizedBox(width: 7),
              const Text('Plan', style: TextStyle(color: textColor, fontSize: 13, fontWeight: FontWeight.w600)),
              const SizedBox(width: 7),
              Text('${plan.done}/${plan.total}', style: const TextStyle(color: muted, fontSize: 12, fontFeatures: [FontFeature.tabularFigures()])),
              if (widget.named) ...[
                const SizedBox(width: 8),
                AgentDot(plan.agent),
                const SizedBox(width: 5),
                Text(agentName(plan.agent), style: const TextStyle(color: muted, fontSize: 12)),
              ],
              const SizedBox(width: 8),
              Expanded(child: Text(_open ? '' : summary, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 12))),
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
              padding: const EdgeInsets.fromLTRB(12, 6, 12, 8),
              children: [
                for (final step in plan.steps) _PlanRow(step: step, doneOnly: plan.doneOnly),
                if (plan.more > 0)
                  Padding(
                    padding: const EdgeInsets.only(top: 4),
                    child: Text('${plan.more} more ${plan.more == 1 ? 'step' : 'steps'} not shown', style: const TextStyle(color: muted, fontSize: 12)),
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
    final working = step.status == 'in_progress';
    final (label, color) = switch (step.status) {
      'completed' => ('Done', accent),
      'in_progress' => ('In progress', accent),
      'cancelled' => ('Cancelled', muted),
      'blocked' => ('Blocked', warn),
      _ => (doneOnly ? 'Not done' : 'To do', muted),
    };
    final icon = switch (step.status) {
      'completed' => const Icon(Icons.check_circle_outline_rounded, size: 16, color: accent),
      'in_progress' => const SizedBox(width: 16, height: 16, child: Padding(padding: EdgeInsets.all(2), child: CircularProgressIndicator(strokeWidth: 1.8, color: accent))),
      'cancelled' => const Icon(Icons.do_not_disturb_on_outlined, size: 16, color: muted),
      'blocked' => const Icon(Icons.error_outline_rounded, size: 16, color: warn),
      _ => const Icon(Icons.circle_outlined, size: 16, color: muted),
    };
    final textStyle = TextStyle(
      fontSize: 13,
      height: 1.35,
      color: working ? accent : step.status == 'completed' || step.status == 'cancelled' ? muted : textColor,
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
            Text(label, style: TextStyle(color: color, fontSize: 11.5)),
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
        padding: const EdgeInsets.fromLTRB(8, 2, 8, 6),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Semantics(
            button: true,
            expanded: _open,
            // Read as one line, with what a tap does.
            excludeSemantics: true,
            label: [head.text, if (head.since != null) since(head.since), if (others > 0) '$others more'].join(', '),
            hint: _open ? 'Hide what each agent is doing' : 'Show what each agent is doing',
            child: InkWell(
              borderRadius: BorderRadius.circular(8),
              onTap: () => setState(() => _open = !_open),
              child: Padding(
                padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 6),
                child: Row(children: [
                  const SizedBox(width: 13, height: 13, child: CircularProgressIndicator(strokeWidth: 1.8, color: accent)),
                  const SizedBox(width: 9),
                  Flexible(
                    child: Text(head.text, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: textColor, fontSize: 13.5)),
                  ),
                  if (head.since != null) ...[
                    const SizedBox(width: 8),
                    Text(since(head.since), style: const TextStyle(color: muted, fontSize: 13, fontFeatures: [FontFeature.tabularFigures()])),
                  ],
                  if (others > 0) ...[
                    const SizedBox(width: 8),
                    Text('+$others agent${others == 1 ? '' : 's'}', style: const TextStyle(color: muted, fontSize: 13)),
                  ],
                  const SizedBox(width: 4),
                  AnimatedRotation(
                    turns: _open ? 0.25 : 0,
                    duration: const Duration(milliseconds: 150),
                    child: const Icon(Icons.chevron_right_rounded, size: 18, color: muted),
                  ),
                ]),
              ),
            ),
          ),
          if (_open)
            Container(
              margin: const EdgeInsets.only(left: 12, top: 2),
              padding: const EdgeInsets.only(left: 12),
              decoration: const BoxDecoration(border: Border(left: BorderSide(color: line))),
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                for (final w in widget.work)
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 3),
                    child: Row(children: [
                      AgentDot(w.agent),
                      const SizedBox(width: 7),
                      Text(agentName(w.agent), style: TextStyle(color: agentColor(w.agent), fontSize: 13, fontWeight: FontWeight.w600)),
                      const SizedBox(width: 6),
                      Expanded(child: Text(w.text, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 13))),
                      if (w.since != null) Text(since(w.since), style: const TextStyle(color: muted, fontSize: 12, fontFeatures: [FontFeature.tabularFigures()])),
                    ]),
                  ),
                for (final entry in writing.take(2))
                  Padding(
                    padding: const EdgeInsets.only(top: 4, bottom: 2),
                    child: Text(
                      '${agentName(entry.key)}: ${entry.value.replaceAll(RegExp(r'\s+'), ' ').trim()}',
                      maxLines: 3,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(color: muted, fontSize: 12.5, height: 1.35, fontStyle: FontStyle.italic),
                    ),
                  ),
                if (widget.started != null || widget.status != null)
                  Padding(
                    padding: const EdgeInsets.only(top: 4),
                    child: Text(
                      [if (widget.status != null && !widget.work.any((w) => w.text == widget.status)) widget.status!, if (widget.started != null) 'Working for ${since(widget.started)}'].join(' · '),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(color: muted, fontSize: 12),
                    ),
                  ),
              ]),
            ),
        ]),
      );
    });
  }
}

class _Bubble extends StatelessWidget {
  const _Bubble({required this.message});
  final Message message;
  @override
  Widget build(BuildContext context) {
    final mine = message.role == 'user';
    final system = message.role == 'system';
    final running = message.steps.where((s) => s.state == 'running').toList();
    final recent = running.isNotEmpty ? running : message.steps.reversed.take(3).toList().reversed.toList();
    return Align(
      alignment: mine ? Alignment.centerRight : Alignment.centerLeft,
      child: Container(
        constraints: BoxConstraints(maxWidth: MediaQuery.sizeOf(context).width * (mine ? 0.85 : 0.94)),
        margin: const EdgeInsets.symmetric(vertical: 5),
        padding: const EdgeInsets.fromLTRB(12, 10, 12, 10),
        decoration: BoxDecoration(
          color: mine ? accent.withValues(alpha: 0.12) : system ? Colors.transparent : surface,
          borderRadius: BorderRadius.circular(14),
          border: Border.all(color: mine ? accent.withValues(alpha: 0.3) : line),
        ),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          if (!mine)
            Padding(
              padding: const EdgeInsets.only(bottom: 6),
              child: Row(children: [
                AgentDot(message.agent),
                const SizedBox(width: 7),
                Text(system ? 'Room' : agentName(message.agent), style: TextStyle(color: agentColor(message.agent), fontWeight: FontWeight.w600, fontSize: 13)),
                if (message.task != null) ...[
                  const SizedBox(width: 6),
                  Flexible(child: Text(message.task!, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 12))),
                ],
                const Spacer(),
                Text(ago(message.time), style: const TextStyle(color: muted, fontSize: 11)),
              ]),
            ),
          if (message.content.trim().isNotEmpty) MessageText(message.content),
          if (message.content.trim().isEmpty && message.steps.isNotEmpty)
            const Text('Working…', style: TextStyle(color: muted, fontStyle: FontStyle.italic)),
          if (message.shortened)
            const Padding(padding: EdgeInsets.only(top: 6), child: Text('Shortened. The full reply is on the PC.', style: TextStyle(color: muted, fontSize: 12))),
          for (final step in recent)
            Padding(
              padding: const EdgeInsets.only(top: 5),
              child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Icon(
                  step.state == 'running' ? Icons.more_horiz : step.state == 'done' ? Icons.check : Icons.close,
                  size: 14,
                  color: step.state == 'failed' ? danger : muted,
                ),
                const SizedBox(width: 6),
                Expanded(
                  child: Text(stepText(step.kind, step.state, step.target),
                      maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 12)),
                ),
              ]),
            ),
          for (final note in message.notes)
            Container(
              margin: const EdgeInsets.only(top: 8),
              padding: const EdgeInsets.all(8),
              decoration: BoxDecoration(border: Border.all(color: line), borderRadius: BorderRadius.circular(8)),
              child: Text('You, while it worked: $note', style: const TextStyle(color: muted, fontSize: 12.5)),
            ),
        ]),
      ),
    );
  }
}

class _TaskRow extends StatelessWidget {
  const _TaskRow({required this.task});
  final Task task;
  @override
  Widget build(BuildContext context) {
    final (label, color) = switch (task.status) {
      'done' => ('Done', accent),
      'doing' => ('Working', warn),
      'blocked' => ('Blocked', danger),
      _ => (task.stoppedPartway ? 'Stopped partway' : 'To do', muted),
    };
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 7),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          Text('TASK-${task.number}', style: const TextStyle(color: muted, fontSize: 12, fontFamily: 'monospace')),
          const SizedBox(width: 8),
          Expanded(child: Text(task.title, style: const TextStyle(color: textColor, fontSize: 14))),
          const SizedBox(width: 8),
          Container(
            padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 2),
            decoration: BoxDecoration(color: color.withValues(alpha: 0.12), borderRadius: BorderRadius.circular(6)),
            child: Text(label, style: TextStyle(color: color, fontSize: 11.5)),
          ),
        ]),
        if (task.agent != null)
          Padding(
            padding: const EdgeInsets.only(top: 3),
            child: Row(children: [
              AgentDot(task.agent, size: 6),
              const SizedBox(width: 6),
              Text(agentName(task.agent), style: const TextStyle(color: muted, fontSize: 12)),
            ]),
          ),
        if (task.result != null && task.result!.trim().isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            child: Text(task.result!, maxLines: 4, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 12.5, height: 1.35)),
          ),
      ]),
    );
  }
}

class _Composer extends StatelessWidget {
  const _Composer({required this.controller, required this.busy, required this.sending, required this.onSend});
  final TextEditingController controller;
  final bool busy;
  final bool sending;
  final VoidCallback onSend;
  @override
  Widget build(BuildContext context) {
    return SafeArea(
      top: false,
      child: Container(
        padding: const EdgeInsets.fromLTRB(12, 8, 8, 8),
        decoration: const BoxDecoration(color: canvas, border: Border(top: BorderSide(color: line))),
        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
          if (busy)
            const Padding(
              padding: EdgeInsets.only(left: 4, bottom: 6),
              child: Text('Agents are working. Your message reaches them at their next step.', style: TextStyle(color: muted, fontSize: 12)),
            ),
          Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
            Expanded(
              child: TextField(
                controller: controller,
                minLines: 1,
                maxLines: 6,
                textCapitalization: TextCapitalization.sentences,
                decoration: InputDecoration(
                  hintText: busy ? 'Tell the agents at work' : 'Message the room',
                  isDense: true,
                  contentPadding: const EdgeInsets.symmetric(horizontal: 12, vertical: 11),
                ),
              ),
            ),
            const SizedBox(width: 6),
            IconButton.filled(
              tooltip: busy ? 'Send now' : 'Send',
              onPressed: sending ? null : onSend,
              icon: sending
                  ? const SizedBox(width: 18, height: 18, child: CircularProgressIndicator(strokeWidth: 2))
                  : Icon(busy ? Icons.bolt_rounded : Icons.arrow_upward_rounded),
            ),
          ]),
        ]),
      ),
    );
  }
}
