import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../markdown.dart';
import '../models.dart';
import '../ui.dart';
import 'tasks.dart';

const _known = {'doing', 'blocked', 'done'};

String stateTitle(String state) => switch (state) {
  'doing' => 'In progress',
  'blocked' => 'Blocked',
  'done' => 'Done',
  _ => 'To do',
};

// A workstream's tasks in columns, one for each state. Swipe sideways to go from one to the next.
class BoardView extends StatefulWidget {
  const BoardView({super.key, required this.room, required this.latest, required this.onRefresh});
  final RoomDetail room;
  // The room as it changes, for a task that stays open.
  final ValueListenable<RoomDetail?> latest;
  final Future<void> Function() onRefresh;
  @override
  State<BoardView> createState() => _BoardViewState();
}

class _BoardViewState extends State<BoardView> with AutomaticKeepAliveClientMixin {
  bool _list = false;
  bool _goalOpen = false;
  late int _at = _start();
  late PageController _pages = _controller();
  final _names = {
    for (final state in ['todo', 'doing', 'blocked', 'done']) state: GlobalKey(),
  };

  @override
  bool get wantKeepAlive => true;

  PageController _controller() => PageController(viewportFraction: 0.88, initialPage: _at);

  // Coming back from the list, the board opens at the column it was left at.
  void _swap() {
    if (_list) {
      _pages.dispose();
      _pages = _controller();
    }
    setState(() => _list = !_list);
  }

  // The same column stays in view when the one for blocked tasks comes or goes.
  @override
  void didUpdateWidget(BoardView old) {
    super.didUpdateWidget(old);
    final before = _columnsOf(old.room);
    final state = before[_at.clamp(0, before.length - 1)].$1;
    final now = _columns.indexWhere((c) => c.$1 == state);
    if (now < 0 || now == _at) return;
    _at = now;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && _pages.hasClients) _pages.jumpToPage(_at);
    });
  }

  @override
  void dispose() {
    _pages.dispose();
    super.dispose();
  }

  // The column for blocked tasks is only there when it holds one.
  static List<(String, List<Task>)> _columnsOf(RoomDetail room) {
    List<Task> of(String state) => [
      for (final t in room.tasks)
        if (state == 'todo' ? !_known.contains(t.status) : t.status == state) t,
    ];
    final blocked = of('blocked');
    return [('todo', of('todo')), ('doing', of('doing')), if (blocked.isNotEmpty) ('blocked', blocked), ('done', of('done'))];
  }

  List<(String, List<Task>)> get _columns => _columnsOf(widget.room);

  // Opens where the work is.
  int _start() {
    final columns = _columns;
    final doing = columns.indexWhere((c) => c.$1 == 'doing' && c.$2.isNotEmpty);
    if (doing >= 0) return doing;
    final first = columns.indexWhere((c) => c.$2.isNotEmpty);
    return first < 0 ? 0 : first;
  }

  void _open(Task task) => openTask(context, task, widget.latest);

  // With large text the names of the columns don't all fit, so the one in view comes along.
  void _turned(int at) {
    setState(() => _at = at);
    final name = _names[_columns[at.clamp(0, _columns.length - 1)].$1]?.currentContext;
    if (name != null) Scrollable.ensureVisible(name, alignment: 0.5, duration: const Duration(milliseconds: 200));
  }

  void _go(int at) => MediaQuery.disableAnimationsOf(context)
      ? _pages.jumpToPage(at)
      : _pages.animateToPage(at, duration: const Duration(milliseconds: 260), curve: Curves.easeOutCubic);

  @override
  Widget build(BuildContext context) {
    super.build(context);
    return LayoutBuilder(builder: _board);
  }

  Widget _board(BuildContext context, BoxConstraints box) {
    final room = widget.room;
    final columns = _columns;
    final at = _at.clamp(0, columns.length - 1);
    final goal = room.goal?.trim() ?? '';
    final top = Padding(
      padding: const EdgeInsets.fromLTRB(side, 12, 6, 0),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: Semantics(
              button: goal.isNotEmpty,
              expanded: goal.isEmpty ? null : _goalOpen,
              child: GestureDetector(
                onTap: goal.isEmpty ? null : () => setState(() => _goalOpen = !_goalOpen),
                child: Container(
                  constraints: BoxConstraints(maxHeight: box.maxHeight / 2),
                  padding: const EdgeInsets.only(top: 4),
                  child: SingleChildScrollView(
                    child: Text(
                      goal.isEmpty ? 'The orchestrator adds tasks as it plans.' : goal,
                      maxLines: _goalOpen ? null : 2,
                      overflow: _goalOpen ? null : TextOverflow.ellipsis,
                      style: TextStyle(color: goal.isEmpty ? muted : textColor, fontSize: 16, height: 1.4, letterSpacing: -0.2, fontWeight: FontWeight.w500),
                    ),
                  ),
                ),
              ),
            ),
          ),
          IconButton(
            tooltip: _list ? 'Show the board' : 'Show a list',
            icon: Icon(_list ? Icons.view_column_outlined : Icons.format_list_bulleted_rounded, color: soft, size: 22),
            onPressed: _swap,
          ),
        ],
      ),
    );
    // With the keyboard open, what little room there is goes to the tasks.
    final scale = MediaQuery.textScalerOf(context).scale(1);
    final roomy = box.maxHeight >= 150 + 110 * scale;
    final named = box.maxHeight >= 90 + 40 * scale;
    if (_list) {
      return Column(
        children: [
          if (roomy) top,
          Expanded(
            child: TasksView(room: room, onRefresh: widget.onRefresh, onOpen: _open),
          ),
        ],
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (roomy) top,
        if (named)
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.fromLTRB(side - 6, 8, side - 6, 2),
            child: Row(
              children: [
                for (final (i, (state, tasks)) in columns.indexed)
                  Semantics(
                    key: _names[state],
                    button: true,
                    selected: i == at,
                    child: InkWell(
                      borderRadius: BorderRadius.circular(12),
                      onTap: () => _go(i),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 13),
                        child: Row(
                          children: [
                            CustomPaint(size: const Size.square(14), painter: TaskMark(state)),
                            const SizedBox(width: 5),
                            Text(
                              stateTitle(state),
                              style: TextStyle(
                                color: i == at ? textColor : muted,
                                fontSize: 14,
                                fontWeight: i == at ? FontWeight.w600 : FontWeight.w500,
                                letterSpacing: -0.2,
                              ),
                            ),
                            const SizedBox(width: 5),
                            Text(
                              '${tasks.length}',
                              style: TextStyle(color: i == at ? soft : muted, fontSize: 14, fontFeatures: tabular),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ),
        Expanded(
          child: PageView.builder(
            controller: _pages,
            padEnds: false,
            onPageChanged: _turned,
            itemCount: columns.length,
            itemBuilder: (context, i) =>
                _Column(room: room, state: columns[i].$1, tasks: columns[i].$2, last: i == columns.length - 1, onRefresh: widget.onRefresh, onOpen: _open),
          ),
        ),
      ],
    );
  }
}

class _Column extends StatelessWidget {
  const _Column({required this.room, required this.state, required this.tasks, required this.last, required this.onRefresh, required this.onOpen});
  final RoomDetail room;
  final String state;
  final List<Task> tasks;
  // Nothing comes after it, so it keeps off the edge of the screen itself.
  final bool last;
  final Future<void> Function() onRefresh;
  final void Function(Task task) onOpen;
  @override
  Widget build(BuildContext context) => RefreshIndicator(
    color: ink,
    backgroundColor: paper,
    onRefresh: onRefresh,
    child: ListView(
      physics: const AlwaysScrollableScrollPhysics(),
      padding: EdgeInsets.fromLTRB(side, 6, last ? side : 0, 24),
      children: [
        if (tasks.isEmpty)
          Container(
            height: 92,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              border: Border.all(color: line, width: 1.5),
              borderRadius: BorderRadius.circular(18),
            ),
            child: Text(state == 'done' ? 'Nothing done yet' : 'No tasks here', style: const TextStyle(color: muted, fontSize: 14.5)),
          ),
        for (final (i, task) in tasks.indexed)
          Padding(
            key: ValueKey(task.number),
            padding: EdgeInsets.only(top: i == 0 ? 0 : 10),
            child: TaskCard(task: task, work: _workOn(task, room), waits: _waits(task, room), onTap: () => onOpen(task)),
          ),
      ],
    ),
  );
}

// What a task's agent does right now.
Work? _workOn(Task task, RoomDetail room) => task.status == 'doing' ? room.work.where((w) => w.agent == task.agent).firstOrNull : null;

// The tasks before this one that aren't done yet.
List<int> _waits(Task task, RoomDetail room) => [
  for (final number in task.after)
    if (room.tasks.any((t) => t.number == number && t.status != 'done')) number,
];

// One task on the board: who has it, and what matters most in its state.
class TaskCard extends StatelessWidget {
  const TaskCard({super.key, required this.task, required this.onTap, this.work, this.waits = const []});
  final Task task;
  final VoidCallback onTap;
  final Work? work;
  final List<int> waits;
  @override
  Widget build(BuildContext context) {
    final done = task.status == 'done';
    final blocked = task.status == 'blocked';
    final result = task.result?.trim() ?? '';
    final gate = task.gate;
    Widget words(String text, Color color, {int lines = 2}) => Padding(
      padding: const EdgeInsets.only(top: 6),
      child: Text(
        plainText(text),
        maxLines: lines,
        overflow: TextOverflow.ellipsis,
        style: TextStyle(color: color, fontSize: 14.5, height: 1.42),
      ),
    );
    return Material(
      color: card,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(18),
        side: blocked ? BorderSide(color: askColor.withValues(alpha: 0.42)) : BorderSide.none,
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 13, 16, 15),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Row(
                children: [
                  Expanded(
                    child: Text(
                      'Task ${task.number}',
                      style: const TextStyle(color: muted, fontSize: 13.5, height: 1.4, fontFeatures: tabular),
                    ),
                  ),
                  if (task.agent != null) AgentMark(task.agent, size: 18, quiet: done),
                ],
              ),
              const SizedBox(height: 5),
              Text(
                task.title,
                style: TextStyle(color: done ? soft : textColor, fontSize: 16.5, height: 1.36, fontWeight: FontWeight.w500, letterSpacing: -0.25),
              ),
              if (task.stoppedPartway) words('Stopped partway', askColor),
              if (blocked && result.isNotEmpty) words(result, askColor, lines: 4),
              if (task.status == 'todo' && task.details.isNotEmpty) words(task.details, muted),
              if (task.status == 'todo' && waits.isNotEmpty) _Fact(Icons.schedule_rounded, 'Waits for task ${listed(waits)}'),
              if (work != null) Padding(padding: const EdgeInsets.only(top: 11), child: _Now(work!)),
              if (done && result.isNotEmpty) words(result, muted),
              if (gate != null) _Fact(task.gateFailed ? Icons.error_outline_rounded : Icons.check_rounded, gate, color: task.gateFailed ? askColor : liveColor),
            ],
          ),
        ),
      ),
    );
  }
}

class _Fact extends StatelessWidget {
  const _Fact(this.icon, this.text, {this.color = muted});
  final IconData icon;
  final String text;
  final Color color;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 9),
    child: Row(
      children: [
        Icon(icon, size: 16, color: color),
        const SizedBox(width: 7),
        Expanded(
          child: Text(text, style: TextStyle(color: color, fontSize: 14, height: 1.4)),
        ),
      ],
    ),
  );
}

// What an agent does on the task, and for how long.
class _Now extends StatelessWidget {
  const _Now(this.work);
  final Work work;
  @override
  Widget build(BuildContext context) {
    final asking = waiting(work.text);
    return Row(
      children: [
        asking ? const Icon(Icons.pan_tool_outlined, size: 15, color: askColor) : const Ring(size: 14),
        const SizedBox(width: 9),
        Expanded(
          child: Text(
            work.text,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(color: asking ? askColor : liveColor, fontSize: 14.5, height: 1.35),
          ),
        ),
        const SizedBox(width: 10),
        Ticking(
          builder: (context, now) => Text(
            since(now, work.since),
            style: const TextStyle(color: muted, fontSize: 13, fontFeatures: tabular),
          ),
        ),
      ],
    );
  }
}

// Opens one task over the board, and keeps it up to date while it is open.
Future<void> openTask(BuildContext context, Task task, ValueListenable<RoomDetail?> latest) => showModalBottomSheet<void>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  backgroundColor: const Color(0xFF19191C),
  barrierColor: Colors.black.withValues(alpha: 0.6),
  shape: const RoundedRectangleBorder(borderRadius: BorderRadius.vertical(top: Radius.circular(26))),
  builder: (_) => DraggableScrollableSheet(
    expand: false,
    initialChildSize: 0.8,
    minChildSize: 0.4,
    maxChildSize: 0.96,
    builder: (context, scroll) => ValueListenableBuilder(
      valueListenable: latest,
      builder: (context, room, _) {
        final now = room?.tasks.where((t) => t.number == task.number).firstOrNull ?? task;
        return TaskSheet(task: now, work: room == null ? null : _workOn(now, room), scroll: scroll);
      },
    ),
  ),
);

// Everything the PC knows about one task.
class TaskSheet extends StatelessWidget {
  const TaskSheet({super.key, required this.task, this.work, this.scroll});
  final Task task;
  final Work? work;
  final ScrollController? scroll;
  @override
  Widget build(BuildContext context) {
    final result = task.result?.trim() ?? '';
    final facts = [
      if (task.took != null) ('Time', elapsed(task.took!)),
      if (task.tokens > 0) ('Tokens', short(task.tokens)),
      if (task.usd > 0) ('Cost', money(task.usd)),
      if (task.after.isNotEmpty) ('After', 'Task ${listed(task.after)}'),
      if (task.tries > 0) ('Tried again', task.tries == 1 ? 'Once' : '${task.tries} times'),
    ];
    Widget part(String title, Widget body, {Color color = textColor}) => Padding(
      padding: const EdgeInsets.only(top: 24),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Semantics(
            header: true,
            child: Text(title, style: sectionTitle.copyWith(fontSize: 16, color: color)),
          ),
          const SizedBox(height: 7),
          body,
        ],
      ),
    );
    return ListView(
      controller: scroll,
      padding: const EdgeInsets.fromLTRB(20, 10, 20, 32),
      children: [
        Center(
          child: Container(
            width: 38,
            height: 4,
            decoration: BoxDecoration(color: const Color(0xFF45454D), borderRadius: BorderRadius.circular(2)),
          ),
        ),
        const SizedBox(height: 18),
        Row(
          children: [
            CustomPaint(size: const Size.square(18), painter: TaskMark(task.status)),
            const SizedBox(width: 9),
            Expanded(
              child: Text(
                'Task ${task.number}, ${stateTitle(task.status).toLowerCase()}',
                style: TextStyle(
                  color: switch (task.status) {
                    'doing' => liveColor,
                    'blocked' => askColor,
                    _ => muted,
                  },
                  fontSize: 14.5,
                  fontWeight: FontWeight.w500,
                ),
              ),
            ),
            if (task.agent != null) ...[
              AgentMark(task.agent, size: 17),
              const SizedBox(width: 7),
              Text(agentName(task.agent), style: const TextStyle(color: soft, fontSize: 14.5)),
            ],
          ],
        ),
        const SizedBox(height: 10),
        Text(
          task.title,
          style: const TextStyle(color: textColor, fontSize: 22, height: 1.28, fontWeight: FontWeight.w600, letterSpacing: -0.5),
        ),
        if (work != null) Padding(padding: const EdgeInsets.only(top: 14), child: _Now(work!)),
        if (task.gate != null)
          _Fact(task.gateFailed ? Icons.error_outline_rounded : Icons.check_rounded, task.gate!, color: task.gateFailed ? askColor : liveColor),
        if (facts.isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(top: 18),
            child: Wrap(
              spacing: 28,
              runSpacing: 12,
              children: [
                for (final (name, value) in facts)
                  Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(name, style: const TextStyle(color: muted, fontSize: 13.5, height: 1.4)),
                      Text(
                        value,
                        style: const TextStyle(
                          color: textColor,
                          fontSize: 16.5,
                          height: 1.35,
                          fontWeight: FontWeight.w500,
                          letterSpacing: -0.2,
                          fontFeatures: tabular,
                        ),
                      ),
                    ],
                  ),
              ],
            ),
          ),
        if (result.isNotEmpty)
          part(
            task.status == 'blocked' ? 'Why it stopped' : 'Result',
            MarkdownText(result, color: soft, size: 15.5),
            color: task.status == 'blocked' ? askColor : textColor,
          ),
        if (task.proof.isNotEmpty)
          part(
            'Evidence',
            Column(
              children: [
                for (final proof in task.proof)
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 4),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Padding(
                          padding: const EdgeInsets.only(top: 3),
                          child: Icon(_proofIcon(proof.kind), size: 16, color: liveColor),
                        ),
                        const SizedBox(width: 10),
                        Expanded(
                          child: Text(proof.text, style: const TextStyle(color: soft, fontSize: 15, height: 1.45)),
                        ),
                      ],
                    ),
                  ),
              ],
            ),
          ),
        if (task.review != null) part('Changes asked for', MarkdownText(task.review!, color: soft, size: 15.5), color: askColor),
        if (task.details.isNotEmpty) part('What to do', MarkdownText(task.details, color: soft, size: 15.5)),
        if (result.isEmpty && task.details.isEmpty && task.proof.isEmpty)
          const Padding(
            padding: EdgeInsets.only(top: 20),
            child: Text('No details yet.', style: TextStyle(color: muted, fontSize: 15)),
          ),
      ],
    );
  }
}

IconData _proofIcon(String kind) => switch (kind) {
  'review' => Icons.verified_user_outlined,
  'command' || 'check' => Icons.terminal_rounded,
  'answer' => Icons.people_outline_rounded,
  'read' => Icons.description_outlined,
  _ => Icons.check_rounded,
};
