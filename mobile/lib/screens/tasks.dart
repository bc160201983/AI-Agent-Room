import 'dart:math' show pi;

import 'package:material_ui/material_ui.dart';

import '../models.dart';
import '../ui.dart';

// A workstream's goal and its tasks: what is worked on or stuck first, then what is left, then what is done.
class TasksView extends StatefulWidget {
  const TasksView({super.key, required this.room, required this.onRefresh});
  final RoomDetail room;
  final Future<void> Function() onRefresh;
  @override
  State<TasksView> createState() => _TasksViewState();
}

class _TasksViewState extends State<TasksView> with AutomaticKeepAliveClientMixin {
  bool _goalOpen = false;

  @override
  bool get wantKeepAlive => true;

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final room = widget.room;
    final goal = room.goal?.trim() ?? '';
    const known = {'doing', 'blocked', 'todo', 'done'};
    final groups = [
      (
        'In progress',
        [
          for (final t in room.tasks)
            if (t.status == 'doing') t,
        ],
      ),
      (
        'Blocked',
        [
          for (final t in room.tasks)
            if (t.status == 'blocked') t,
        ],
      ),
      (
        'To do',
        [
          for (final t in room.tasks)
            if (t.status == 'todo' || !known.contains(t.status)) t,
        ],
      ),
      (
        'Done',
        [
          for (final t in room.tasks)
            if (t.status == 'done') t,
        ],
      ),
    ];
    final done = groups.last.$2.length;
    return RefreshIndicator(
      color: ink,
      backgroundColor: paper,
      onRefresh: widget.onRefresh,
      child: ListView(
        physics: const AlwaysScrollableScrollPhysics(),
        padding: const EdgeInsets.fromLTRB(side, 14, side, 24),
        children: [
          if (goal.isNotEmpty)
            GestureDetector(
              onTap: () => setState(() => _goalOpen = !_goalOpen),
              child: Text(
                goal,
                maxLines: _goalOpen ? null : 4,
                overflow: _goalOpen ? null : TextOverflow.ellipsis,
                style: const TextStyle(color: textColor, fontSize: 18, height: 1.42, letterSpacing: -0.3, fontWeight: FontWeight.w500),
              ),
            ),
          if (room.tasks.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(top: 18),
              child: TaskBar(done: done, total: room.tasks.length, height: 7),
            ),
          if (room.tasks.isEmpty)
            const Padding(
              padding: EdgeInsets.only(top: 16),
              child: Text('No tasks yet. The orchestrator adds them as it plans.', style: TextStyle(color: muted, fontSize: 15.5, height: 1.5)),
            ),
          for (final (title, tasks) in groups)
            if (tasks.isNotEmpty) ...[
              Padding(
                padding: const EdgeInsets.only(top: 26, bottom: 4),
                child: Semantics(
                  header: true,
                  child: Text(
                    title,
                    style: const TextStyle(color: muted, fontSize: 14.5, fontWeight: FontWeight.w500),
                  ),
                ),
              ),
              for (final task in tasks) _TaskRow(key: ValueKey(task.number), task: task),
            ],
        ],
      ),
    );
  }
}

class _TaskRow extends StatefulWidget {
  const _TaskRow({super.key, required this.task});
  final Task task;
  @override
  State<_TaskRow> createState() => _TaskRowState();
}

class _TaskRowState extends State<_TaskRow> {
  bool _open = false;
  @override
  Widget build(BuildContext context) {
    final task = widget.task;
    final done = task.status == 'done';
    final result = task.result?.trim() ?? '';
    final label = switch (task.status) {
      'done' => 'Done',
      'doing' => 'In progress',
      'blocked' => 'Blocked',
      _ => 'To do',
    };
    return InkWell(
      borderRadius: BorderRadius.circular(12),
      onTap: result.isEmpty ? null : () => setState(() => _open = !_open),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 10),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(
              padding: const EdgeInsets.only(top: 2),
              child: Semantics(
                label: label,
                child: CustomPaint(size: const Size.square(19), painter: _TaskMark(task.status)),
              ),
            ),
            const SizedBox(width: 14),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(task.title, style: TextStyle(color: done ? soft : textColor, fontSize: 16, height: 1.4, letterSpacing: -0.2)),
                  if (task.stoppedPartway) const Text('Stopped partway', style: TextStyle(color: askColor, fontSize: 14, height: 1.45)),
                  if (result.isNotEmpty)
                    Padding(
                      padding: const EdgeInsets.only(top: 2),
                      child: Text(
                        result,
                        maxLines: _open ? null : 2,
                        overflow: _open ? null : TextOverflow.ellipsis,
                        style: TextStyle(color: task.status == 'blocked' ? askColor : muted, fontSize: 14, height: 1.45),
                      ),
                    ),
                ],
              ),
            ),
            const SizedBox(width: 12),
            Padding(
              padding: const EdgeInsets.only(top: 3),
              child: Text(
                '${task.number}',
                semanticsLabel: 'Task ${task.number}',
                style: const TextStyle(color: faint, fontSize: 13.5, fontFeatures: tabular),
              ),
            ),
            const SizedBox(width: 10),
            SizedBox(
              width: 18,
              child: task.agent == null
                  ? null
                  : Padding(
                      padding: const EdgeInsets.only(top: 2),
                      child: AgentMark(task.agent, size: 18, quiet: done),
                    ),
            ),
          ],
        ),
      ),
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
        canvas.drawCircle(middle, 9, Paint()..color = const Color(0xFF3D3D44));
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
