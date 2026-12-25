import 'package:material_ui/material_ui.dart';

import '../models.dart';
import '../ui.dart';
import '../widgets.dart';

// The bar at the bottom of a room: what is happening now or what waits for you, and the box you write in.
class Dock extends StatelessWidget {
  const Dock({
    super.key,
    required this.room,
    required this.approvals,
    required this.canContinue,
    required this.text,
    required this.sending,
    required this.onSend,
    required this.onStop,
    required this.onContinue,
    required this.onAnswer,
    required this.maxHeight,
    this.offline,
    this.hint,
  });
  final RoomDetail? room;
  // The rest of the room keeps what is left, also while the keyboard is open.
  final double maxHeight;
  // The PC's name, when it can't be reached.
  final String? offline;
  // Set in the side chat, where the button only sends and never stops the agents.
  final String? hint;
  final List<CommandRequest> approvals;
  final bool canContinue;
  final TextEditingController text;
  final bool sending;
  final VoidCallback onSend;
  final VoidCallback onStop;
  // Null while it is asked for.
  final VoidCallback? onContinue;
  final Future<void> Function(CommandRequest request, bool approved) onAnswer;

  @override
  Widget build(BuildContext context) {
    final room = this.room;
    final busy = room?.busy ?? false;
    // The approval says who waits for you, so the live line starts with the others.
    final work = [...?room?.work.where((w) => approvals.isEmpty || !waiting(w.text))];
    final ask = approvals.firstOrNull;
    // A long message scrolls in its box before it fills the bar: large text and an open keyboard leave few lines.
    final lines = ((maxHeight / 2 - 42) / (MediaQuery.textScalerOf(context).scale(16) * 1.35)).floor().clamp(1, 6);
    return Container(
      decoration: const BoxDecoration(
        color: card,
        borderRadius: BorderRadius.vertical(top: Radius.circular(26)),
      ),
      child: SafeArea(
        top: false,
        child: Container(
          constraints: BoxConstraints(maxHeight: maxHeight),
          padding: const EdgeInsets.all(10),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Flexible(
                child: SingleChildScrollView(
                  // Where it doesn't all fit, the buttons of a waiting command stay in view.
                  reverse: ask != null,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (offline != null)
                        Padding(
                          padding: const EdgeInsets.fromLTRB(10, 4, 10, 10),
                          child: Text('$offline is offline. Trying again.', style: const TextStyle(color: askColor, fontSize: 14, height: 1.4)),
                        ),
                      if (busy && work.isNotEmpty) LiveLine(work: work, plans: room!.plans, started: room.started, onStop: onStop),
                      if (busy && work.isEmpty && ask == null)
                        const Padding(
                          padding: EdgeInsets.fromLTRB(10, 6, 10, 14),
                          child: Row(
                            children: [
                              Ring(size: 16),
                              SizedBox(width: 12),
                              Text('Starting', style: TextStyle(color: soft, fontSize: 15)),
                            ],
                          ),
                        ),
                      if (ask != null)
                        Padding(
                          padding: const EdgeInsets.only(bottom: 10),
                          child: ApprovalCard(
                            key: ValueKey(ask.id),
                            request: ask,
                            more: approvals.length - 1,
                            docked: true,
                            onAnswer: (ok) => onAnswer(ask, ok),
                          ),
                        ),
                      if (canContinue) _Stopped(room: room!, onContinue: onContinue),
                    ],
                  ),
                ),
              ),
              _Composer(
                text: text,
                maxLines: lines,
                busy: busy && hint == null,
                hint:
                    hint ??
                    (busy
                        ? 'Tell the agents at work'
                        : room?.messages.isEmpty ?? true
                        ? 'Message the room'
                        : 'Send a follow-up'),
                sending: sending,
                onSend: onSend,
                onStop: onStop,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

// Shown while a workstream is stopped, with the button that carries on.
class _Stopped extends StatelessWidget {
  const _Stopped({required this.room, required this.onContinue});
  final RoomDetail room;
  final VoidCallback? onContinue;
  @override
  Widget build(BuildContext context) {
    final left = room.tasks.where((t) => t.status == 'todo' || t.status == 'doing').length;
    final words = Text(
      left == 0 ? 'The work is stopped' : 'Stopped with ${count(left, 'task')} left',
      style: const TextStyle(color: textColor, fontSize: 15, height: 1.4, fontWeight: FontWeight.w500),
    );
    final button = FilledButton.icon(onPressed: onContinue, icon: const Icon(Icons.play_arrow_rounded, size: 20), label: const Text('Continue'));
    return Padding(
      padding: const EdgeInsets.fromLTRB(10, 2, 0, 12),
      child: MediaQuery.textScalerOf(context).scale(1) > 1.5
          ? Column(crossAxisAlignment: CrossAxisAlignment.start, children: [words, const SizedBox(height: 10), button])
          : Row(
              children: [
                Expanded(child: words),
                const SizedBox(width: 12),
                button,
              ],
            ),
    );
  }
}

// What the agents do right now and for how long. Tapping it lists every agent, with the plans they follow.
class LiveLine extends StatefulWidget {
  const LiveLine({super.key, required this.work, this.plans = const [], this.started, this.onStop});
  final List<Work> work;
  final List<Plan> plans;
  final DateTime? started;
  final VoidCallback? onStop;
  @override
  State<LiveLine> createState() => _LiveLineState();
}

class _LiveLineState extends State<LiveLine> {
  bool _open = false;

  // "Step 2 of 5: Adding up the prices"
  static String? _planLine(Plan? plan) {
    if (plan == null || plan.total == 0) return null;
    final now = plan.current;
    if (now == null) return '${plan.done} of ${plan.total} steps done';
    return 'Step ${(plan.done + 1).clamp(1, plan.total)} of ${plan.total}: ${now.active ?? now.text}';
  }

  @override
  Widget build(BuildContext context) {
    final work = widget.work;
    final head = work.first;
    final about = _planLine(widget.plans.where((p) => p.agent == head.agent).firstOrNull);
    final agents = {for (final w in work) w.agent}.toList();
    return Ticking(
      builder: (context, now) {
        final time = since(now, head.since);
        return Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Semantics(
              button: true,
              expanded: _open,
              excludeSemantics: true,
              label: ['${agentName(head.agent)}: ${head.text}', if (time.isNotEmpty) time, if (work.length > 1) '${work.length - 1} more', ?about].join(', '),
              hint: _open ? 'Hide what each agent is doing' : 'Show what each agent is doing',
              onTap: () => setState(() => _open = !_open),
              child: InkWell(
                borderRadius: BorderRadius.circular(16),
                onTap: () => setState(() => _open = !_open),
                child: Padding(
                  padding: const EdgeInsets.fromLTRB(6, 4, 6, 12),
                  child: Row(
                    children: [
                      _Stack(agents.take(3).toList()),
                      const SizedBox(width: 12),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              _open ? count(work.length, 'agent at work', 'agents at work') : head.text,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                color: waiting(head.text) && !_open ? askColor : textColor,
                                fontSize: 15,
                                height: 1.35,
                                fontWeight: FontWeight.w500,
                                letterSpacing: -0.2,
                              ),
                            ),
                            if (_open && widget.started != null)
                              Text(
                                'For ${since(now, widget.started)}',
                                style: const TextStyle(color: muted, fontSize: 13.5, height: 1.4, fontFeatures: tabular),
                              )
                            else if (!_open && (about != null || work.length > 1))
                              Text(
                                about ?? '${count(work.length - 1, 'other agent')} at work',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(color: muted, fontSize: 13.5, height: 1.4),
                              ),
                          ],
                        ),
                      ),
                      const SizedBox(width: 10),
                      if (!_open)
                        Text(
                          time,
                          style: const TextStyle(color: muted, fontSize: 13.5, fontFeatures: tabular),
                        ),
                      const SizedBox(width: 4),
                      Icon(_open ? Icons.expand_more_rounded : Icons.expand_less_rounded, size: 22, color: muted),
                    ],
                  ),
                ),
              ),
            ),
            if (_open)
              Padding(
                padding: const EdgeInsets.fromLTRB(8, 0, 8, 12),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    for (final w in work) ...[
                      Padding(padding: const EdgeInsets.symmetric(vertical: 6), child: WorkLine(w, named: true)),
                      for (final plan in widget.plans.where((p) => p.agent == w.agent)) PlanList(plan: plan),
                    ],
                    for (final plan in widget.plans.where((p) => !work.any((w) => w.agent == p.agent))) ...[
                      Padding(
                        padding: const EdgeInsets.only(top: 8, bottom: 2),
                        child: Text(
                          '${agentName(plan.agent)}\'s plan',
                          style: const TextStyle(color: textColor, fontSize: 14.5, fontWeight: FontWeight.w600),
                        ),
                      ),
                      PlanList(plan: plan),
                    ],
                    if (widget.onStop != null)
                      Padding(
                        padding: const EdgeInsets.only(top: 10),
                        child: FilledButton.icon(
                          style: quietButton,
                          onPressed: widget.onStop,
                          icon: const Icon(Icons.stop_rounded, size: 20),
                          label: const Text('Stop the work'),
                        ),
                      ),
                  ],
                ),
              ),
          ],
        );
      },
    );
  }
}

// The agents at work, one tile over the next.
class _Stack extends StatelessWidget {
  const _Stack(this.agents);
  final List<String> agents;
  @override
  Widget build(BuildContext context) => SizedBox(
    width: 36 + (agents.length - 1) * 27.0,
    height: 36,
    child: Stack(
      children: [
        for (final (i, agent) in agents.indexed.toList().reversed)
          Positioned(
            left: i * 27,
            child: Container(
              padding: const EdgeInsets.all(2),
              decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(13)),
              child: MarkTile(agent, size: 32),
            ),
          ),
      ],
    ),
  );
}

// An agent's plan: a check for done steps, a ring for the step in progress, a circle for the rest.
class PlanList extends StatelessWidget {
  const PlanList({super.key, required this.plan});
  final Plan plan;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(39, 0, 0, 8),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (final step in plan.steps) _PlanRow(step: step, doneOnly: plan.doneOnly),
        if (plan.more > 0)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            child: Text('${count(plan.more, 'more step')} not shown', style: const TextStyle(color: muted, fontSize: 13.5)),
          ),
      ],
    ),
  );
}

class _PlanRow extends StatelessWidget {
  const _PlanRow({required this.step, required this.doneOnly});
  final PlanStep step;
  final bool doneOnly;
  @override
  Widget build(BuildContext context) {
    final (label, icon) = switch (step.status) {
      'completed' => ('Done', const Icon(Icons.check_rounded, size: 16, color: muted)),
      'in_progress' => ('In progress', const Padding(padding: EdgeInsets.all(1), child: Ring(size: 14))),
      'cancelled' => ('Cancelled', const Icon(Icons.remove_rounded, size: 16, color: muted)),
      'blocked' => ('Blocked', const Icon(Icons.error_outline_rounded, size: 16, color: askColor)),
      _ => (doneOnly ? 'Not done' : 'To do', const Icon(Icons.circle_outlined, size: 14, color: faint)),
    };
    final over = step.status == 'completed' || step.status == 'cancelled';
    return Semantics(
      container: true,
      label: '${step.text}, $label',
      excludeSemantics: true,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            SizedBox(width: 16, height: 20, child: Center(child: icon)),
            const SizedBox(width: 9),
            Expanded(
              child: Text(
                step.text,
                style: TextStyle(
                  fontSize: 14.5,
                  height: 1.4,
                  color: over
                      ? muted
                      : step.status == 'in_progress'
                      ? textColor
                      : soft,
                  decoration: step.status == 'cancelled' ? TextDecoration.lineThrough : null,
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _Composer extends StatelessWidget {
  const _Composer({
    required this.text,
    required this.maxLines,
    required this.busy,
    required this.hint,
    required this.sending,
    required this.onSend,
    required this.onStop,
  });
  final TextEditingController text;
  final int maxLines;
  final bool busy;
  final String hint;
  final bool sending;
  final VoidCallback onSend;
  final VoidCallback onStop;
  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.all(5),
    decoration: BoxDecoration(color: const Color(0xFF2A2A30), borderRadius: BorderRadius.circular(25)),
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.end,
      children: [
        Expanded(
          child: TextField(
            controller: text,
            minLines: 1,
            maxLines: maxLines,
            textCapitalization: TextCapitalization.sentences,
            style: const TextStyle(color: textColor, fontSize: 16, height: 1.35),
            decoration: InputDecoration(
              hintText: hint,
              hintStyle: const TextStyle(color: muted, fontSize: 16),
              isDense: true,
              filled: false,
              border: InputBorder.none,
              enabledBorder: InputBorder.none,
              focusedBorder: InputBorder.none,
              contentPadding: const EdgeInsets.fromLTRB(14, 11, 8, 11),
            ),
          ),
        ),
        const SizedBox(width: 6),
        // With nothing written, the button stops the agents at work.
        ListenableBuilder(
          listenable: text,
          builder: (context, _) {
            final empty = text.text.trim().isEmpty;
            final stops = busy && empty;
            return IconButton.filled(
              tooltip: stops
                  ? 'Stop the work'
                  : busy
                  ? 'Send now'
                  : 'Send',
              onPressed: sending || empty && !stops
                  ? null
                  : stops
                  ? onStop
                  : onSend,
              style: IconButton.styleFrom(
                // Stopping is possible at any time, but it isn't what the bar asks for.
                backgroundColor: stops ? const Color(0xFF44444C) : paper,
                foregroundColor: stops ? textColor : ink,
                disabledBackgroundColor: const Color(0xFF3A3A41),
                disabledForegroundColor: muted,
                fixedSize: const Size.square(42),
                shape: const CircleBorder(),
              ),
              icon: sending ? const Ring(size: 16) : Icon(stops ? Icons.stop_rounded : Icons.arrow_upward_rounded, size: 22),
            );
          },
        ),
      ],
    ),
  );
}
