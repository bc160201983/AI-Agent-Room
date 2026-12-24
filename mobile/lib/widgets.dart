import 'package:material_ui/material_ui.dart';

import 'models.dart';
import 'state.dart';
import 'ui.dart';

String count(int n, String one, [String? many]) => '$n ${n == 1 ? one : many ?? '${one}s'}';

// A PC, drawn as its screen: lit with the agents at work on it, amber when one waits for you, dark when it can't be reached.
class PcScreen extends StatelessWidget {
  const PcScreen(this.pc, {super.key, this.width = 118, this.words = true});
  final Pc pc;
  final double width;
  // Off where the screen is too small to read.
  final bool words;

  static String about(Pc pc) {
    if (pc.state == Link.offline) return 'Offline';
    if (pc.state == Link.connecting && !pc.roomsLoaded) return 'Connecting';
    if (pc.approvals.isNotEmpty) return count(pc.approvals.length, 'needs you', 'need you');
    return pc.agents > 0 ? '${pc.agents} working' : 'Idle';
  }

  @override
  Widget build(BuildContext context) {
    final text = about(pc);
    final off = pc.state == Link.offline;
    final asking = !off && pc.approvals.isNotEmpty;
    final marks = off ? const <String>[] : pc.marks.take(4).toList();
    final label = Text(
      text,
      textScaler: TextScaler.noScaling,
      style: TextStyle(
        color: asking
            ? askColor
            : marks.isNotEmpty
            ? textColor
            : off
            ? faint
            : muted,
        fontSize: 12.5,
        height: 1.2,
        fontWeight: FontWeight.w600,
      ),
    );
    return _Monitor(
      width: width,
      border: asking
          ? askColor
          : off
          ? edge
          : const Color(0xFF45454D),
      fill: off
          ? canvas
          : asking
          ? const Color(0xFF2B2315)
          : marks.isNotEmpty
          ? raised
          : card,
      child: !words
          ? Center(
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  for (final (i, agent) in marks.take(3).indexed)
                    Padding(
                      padding: EdgeInsets.only(left: i == 0 ? 0 : 7),
                      child: AgentMark(agent, size: 26),
                    ),
                ],
              ),
            )
          : marks.isEmpty
          ? Center(child: text == 'Connecting' ? Breathing(child: label) : label)
          : Column(
              mainAxisAlignment: MainAxisAlignment.center,
              children: [
                Row(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    for (final (i, agent) in marks.indexed)
                      Padding(
                        padding: EdgeInsets.only(left: i == 0 ? 0 : 9),
                        child: AgentMark(agent, size: marks.length > 3 ? 18 : 22),
                      ),
                  ],
                ),
                const SizedBox(height: 9),
                label,
              ],
            ),
    );
  }
}

// The empty screen that adds another PC.
class NewScreen extends StatelessWidget {
  const NewScreen({super.key, this.width = 118});
  final double width;
  @override
  Widget build(BuildContext context) => _Monitor(
    width: width,
    border: edge,
    fill: canvas,
    child: const Center(child: Icon(Icons.add_rounded, color: soft, size: 28)),
  );
}

// Three plain screens, for the first pairing.
class Screens extends StatelessWidget {
  const Screens({super.key});
  @override
  Widget build(BuildContext context) => ExcludeSemantics(
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.end,
      children: [
        for (final (i, agent) in const ['claude', 'chatgpt', 'gemini'].indexed) ...[
          if (i > 0) const SizedBox(width: 12),
          Flexible(
            child: _Monitor(
              width: 96,
              border: const Color(0xFF45454D),
              fill: raised,
              child: Center(child: AgentMark(agent, size: 34)),
            ),
          ),
        ],
      ],
    ),
  );
}

class _Monitor extends StatelessWidget {
  const _Monitor({required this.width, required this.border, required this.fill, required this.child});
  final double width;
  final Color border;
  final Color fill;
  final Widget child;
  @override
  Widget build(BuildContext context) => SizedBox(
    width: width,
    child: FittedBox(
      child: CustomPaint(
        painter: _MonitorPainter(border, fill),
        child: SizedBox(
          width: 118,
          height: 88,
          child: Padding(padding: const EdgeInsets.only(bottom: 13), child: child),
        ),
      ),
    ),
  );
}

class _MonitorPainter extends CustomPainter {
  const _MonitorPainter(this.border, this.fill);
  final Color border;
  final Color fill;
  @override
  void paint(Canvas canvas, Size size) {
    final metal = Paint()..color = border;
    final middle = size.width / 2;
    final bottom = size.height - 13;
    canvas.drawRect(Rect.fromLTRB(middle - 8, bottom, middle + 8, size.height - 2), metal);
    canvas.drawRRect(RRect.fromLTRBR(middle - 21, size.height - 4, middle + 21, size.height, const Radius.circular(2)), metal);
    final screen = RRect.fromLTRBR(1, 1, size.width - 1, bottom, const Radius.circular(11));
    canvas.drawRRect(screen, Paint()..color = fill);
    canvas.drawRRect(
      screen,
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2
        ..color = border,
    );
  }

  @override
  bool shouldRepaint(_MonitorPainter old) => old.border != border || old.fill != fill;
}

// One agent's line: its tile, what it is doing, and for how long.
class WorkLine extends StatelessWidget {
  const WorkLine(this.work, {super.key, this.named = false});
  final Work work;
  final bool named;
  @override
  Widget build(BuildContext context) {
    final asking = waiting(work.text);
    return Row(
      children: [
        MarkTile(work.agent, size: 28),
        const SizedBox(width: 11),
        Expanded(
          child: Text.rich(
            TextSpan(
              children: [
                if (named)
                  TextSpan(
                    text: '${agentName(work.agent)}  ',
                    style: const TextStyle(color: textColor, fontWeight: FontWeight.w600),
                  ),
                TextSpan(text: work.text),
              ],
            ),
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(color: asking ? askColor : soft, fontSize: 14.5, height: 1.3),
          ),
        ),
        if (work.since != null) ...[
          const SizedBox(width: 10),
          Ticking(
            builder: (context, now) => Text(
              since(now, work.since),
              style: const TextStyle(color: muted, fontSize: 13, fontFeatures: tabular),
            ),
          ),
        ],
      ],
    );
  }
}

// A room with agents at work.
class WorkingCard extends StatelessWidget {
  const WorkingCard({super.key, required this.room, required this.onTap, this.pc});
  final RoomSummary room;
  // Named when rooms from several PCs are together.
  final String? pc;
  final VoidCallback onTap;
  @override
  Widget build(BuildContext context) {
    final total = room.tasksTotal ?? 0;
    return Material(
      color: card,
      borderRadius: BorderRadius.circular(22),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(18, 16, 18, 18),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                room.name,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(color: textColor, fontWeight: FontWeight.w600, fontSize: 17.5, height: 1.3, letterSpacing: -0.3),
              ),
              if (pc != null)
                Padding(
                  padding: const EdgeInsets.only(top: 1),
                  child: Text(pc!, style: const TextStyle(color: muted, fontSize: 14, height: 1.4)),
                ),
              const SizedBox(height: 6),
              for (final work in room.work) Padding(padding: const EdgeInsets.only(top: 8), child: WorkLine(work)),
              if (room.work.isEmpty)
                const Padding(
                  padding: EdgeInsets.only(top: 8),
                  child: Row(
                    children: [
                      Ring(size: 16),
                      SizedBox(width: 11),
                      Text('Starting', style: TextStyle(color: soft, fontSize: 14.5)),
                    ],
                  ),
                ),
              if (total > 0) ...[const SizedBox(height: 16), _TasksLine(done: room.tasksDone ?? 0, total: total)],
            ],
          ),
        ),
      ),
    );
  }
}

// The tasks as a bar, with the count beside it, or under it when the text is large.
class _TasksLine extends StatelessWidget {
  const _TasksLine({required this.done, required this.total});
  final int done;
  final int total;
  @override
  Widget build(BuildContext context) {
    final bar = TaskBar(done: done, total: total);
    final words = Text('$done of $total tasks', style: const TextStyle(color: muted, fontSize: 13));
    if (MediaQuery.textScalerOf(context).scale(1) > 1.5) {
      return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [bar, const SizedBox(height: 8), words]);
    }
    return Row(
      children: [
        Expanded(child: bar),
        const SizedBox(width: 14),
        words,
      ],
    );
  }
}

// A room where nothing is running.
class RoomRow extends StatelessWidget {
  const RoomRow({super.key, required this.room, required this.onTap});
  final RoomSummary room;
  final VoidCallback onTap;
  @override
  Widget build(BuildContext context) {
    final total = room.tasksTotal ?? 0;
    final done = room.tasksDone ?? 0;
    final about = room.asking > 0
        ? '${count(room.asking, 'command')} waiting for you'
        : total > 0
        ? done == total
              ? 'All ${count(total, 'task')} done'
              : '$done of $total tasks done'
        : room.preview.isNotEmpty
        ? room.preview
        : room.workstream
        ? 'Workstream, not started'
        : 'No messages yet';
    return InkWell(
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: side, vertical: 11),
        child: Row(
          children: [
            if (total > 0)
              TaskRing(done: done, total: total, size: 36)
            else
              Container(
                width: 36,
                height: 36,
                alignment: Alignment.center,
                decoration: const BoxDecoration(color: card, shape: BoxShape.circle),
                child: Icon(room.workstream ? Icons.account_tree_outlined : Icons.chat_bubble_outline_rounded, size: 17, color: muted),
              ),
            const SizedBox(width: 14),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Text(
                          room.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(color: textColor, fontWeight: FontWeight.w500, fontSize: 16, letterSpacing: -0.2),
                        ),
                      ),
                      const SizedBox(width: 12),
                      Text(ago(room.updatedAt), style: const TextStyle(color: muted, fontSize: 13)),
                    ],
                  ),
                  const SizedBox(height: 2),
                  Text(
                    about,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(color: room.asking > 0 ? askColor : muted, fontSize: 14, height: 1.4),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

// An agent asks to run a command. Run it or decline, as on the PC.
class ApprovalCard extends StatefulWidget {
  const ApprovalCard({super.key, required this.request, required this.onAnswer, this.where, this.more = 0, this.docked = false});
  final CommandRequest request;
  // The room and PC, when the card is shown outside the room.
  final String? where;
  // How many others wait behind this one.
  final int more;
  // Part of the bar at the bottom of a room, which has its own surface.
  final bool docked;
  final Future<void> Function(bool approved) onAnswer;
  @override
  State<ApprovalCard> createState() => _ApprovalCardState();
}

class _ApprovalCardState extends State<ApprovalCard> {
  bool _busy = false;

  Future<void> _answer(bool approved) async {
    setState(() => _busy = true);
    try {
      await widget.onAnswer(approved);
    } catch (err) {
      if (mounted) showProblem(context, err);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final request = widget.request;
    final about = [?widget.where, if (widget.more > 0) '${widget.more} more waiting'].join(', ');
    return Container(
      padding: widget.docked ? const EdgeInsets.fromLTRB(14, 12, 14, 12) : const EdgeInsets.fromLTRB(16, 16, 16, 16),
      decoration: BoxDecoration(color: const Color(0xFF2B2315), borderRadius: BorderRadius.circular(widget.docked ? 18 : 22)),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              MarkTile(request.agent, size: 36),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      '${agentName(request.agent)} wants to run a command',
                      style: const TextStyle(color: textColor, fontWeight: FontWeight.w600, fontSize: 15.5, height: 1.3, letterSpacing: -0.2),
                    ),
                    if (about.isNotEmpty) Text(about, style: const TextStyle(color: Color(0xFFB7A88B), fontSize: 13.5, height: 1.4)),
                  ],
                ),
              ),
            ],
          ),
          const SizedBox(height: 12),
          Container(
            width: double.infinity,
            constraints: const BoxConstraints(maxHeight: 170),
            decoration: BoxDecoration(color: const Color(0xFF17130B), borderRadius: BorderRadius.circular(12)),
            child: SingleChildScrollView(
              padding: const EdgeInsets.fromLTRB(14, 12, 14, 12),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  SelectableText(
                    request.command,
                    style: const TextStyle(fontFamily: 'monospace', fontSize: 14, height: 1.45, color: Color(0xFFFFD78A)),
                  ),
                  const SizedBox(height: 4),
                  Text('In ${request.cwd}', style: const TextStyle(color: Color(0xFF9C8F76), fontSize: 13, height: 1.4)),
                ],
              ),
            ),
          ),
          const SizedBox(height: 12),
          Choices(
            no: FilledButton(
              style: FilledButton.styleFrom(backgroundColor: const Color(0xFF3D3320), foregroundColor: textColor),
              onPressed: _busy ? null : () => _answer(false),
              child: const Text('Decline'),
            ),
            yes: FilledButton(
              style: FilledButton.styleFrom(backgroundColor: askColor),
              onPressed: _busy ? null : () => _answer(true),
              child: const Text('Run command'),
            ),
          ),
        ],
      ),
    );
  }
}
