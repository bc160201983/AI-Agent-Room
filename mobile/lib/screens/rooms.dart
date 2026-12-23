import 'package:material_ui/material_ui.dart';

import '../models.dart';
import '../state.dart';
import '../ui.dart';
import 'room.dart';

class RoomsScreen extends StatelessWidget {
  const RoomsScreen({super.key, required this.app});
  final AppState app;

  void _open(BuildContext context, RoomSummary room) {
    Navigator.of(context).push(MaterialPageRoute(builder: (_) => RoomScreen(app: app, roomId: room.id, name: room.name)));
  }

  Future<void> _menu(BuildContext context, String choice) async {
    if (choice == 'background') {
      await app.setKeepConnected(!app.keepConnected);
    } else if (choice == 'unpair') {
      final sure = await confirm(context,
          title: 'Unpair this phone?', body: 'The phone forgets the PC. To pair again, show a new code on the PC.', yes: 'Unpair', no: 'Cancel');
      if (sure) await app.unpair();
    }
  }

  @override
  Widget build(BuildContext context) {
    final approvals = app.approvals.values.toList();
    return Scaffold(
      appBar: AppBar(
        toolbarHeight: 92,
        titleSpacing: 22,
        title: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          const Text('Rooms', style: TextStyle(fontSize: 28, fontWeight: FontWeight.w500, letterSpacing: -0.5)),
          const SizedBox(height: 3),
          Row(children: [
            Container(
              width: 7,
              height: 7,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: app.link == Link.connected ? liveColor : app.link == Link.connecting ? askColor : danger,
              ),
            ),
            const SizedBox(width: 8),
            Flexible(
              child: Text(
                app.link == Link.connected
                    ? 'Connected to ${app.connection?.pc ?? 'your PC'}'
                    : app.link == Link.connecting
                        ? 'Connecting…'
                        : 'Not connected',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(fontSize: 13.5, fontWeight: FontWeight.w400, color: muted),
              ),
            ),
          ]),
        ]),
        actions: [
          PopupMenuButton<String>(
            iconColor: muted,
            onSelected: (choice) => _menu(context, choice),
            itemBuilder: (context) => [
              PopupMenuItem(
                value: 'background',
                child: Semantics(
                  checked: app.keepConnected,
                  child: Row(children: [
                    const Expanded(child: Text('Stay connected in the background')),
                    if (app.keepConnected) const Padding(padding: EdgeInsets.only(left: 12), child: Icon(Icons.check_rounded, size: 19, color: liveColor)),
                  ]),
                ),
              ),
              const PopupMenuItem(value: 'unpair', child: Text('Unpair this phone')),
            ],
          ),
        ],
      ),
      body: RefreshIndicator(
        color: ink,
        backgroundColor: paper,
        onRefresh: () async {
          if (app.link != Link.connected) app.reconnectNow();
          await app.refreshRooms();
        },
        child: ListView(
          padding: const EdgeInsets.only(top: 4, bottom: 24),
          children: [
            if (app.link == Link.offline && app.problem != null)
              _Banner(text: app.problem!, action: 'Try again', onAction: app.reconnectNow),
            for (final request in approvals)
              Padding(
                padding: const EdgeInsets.fromLTRB(14, 0, 14, 12),
                child: ApprovalCard(request: request, roomName: app.roomName(request.roomId), onAnswer: (ok) => app.answer(request, ok)),
              ),
            if (!app.roomsLoaded && app.problem == null)
              const Padding(padding: EdgeInsets.only(top: 80), child: Center(child: CircularProgressIndicator())),
            if (app.roomsLoaded && app.rooms.isEmpty)
              const Padding(
                padding: EdgeInsets.only(top: 80),
                child: Center(child: Text('No rooms yet. Make one on the PC.', style: TextStyle(color: muted))),
              ),
            for (final room in app.rooms) _RoomTile(room: room, onTap: () => _open(context, room)),
          ],
        ),
      ),
    );
  }
}

class _RoomTile extends StatelessWidget {
  const _RoomTile({required this.room, required this.onTap});
  final RoomSummary room;
  final VoidCallback onTap;
  @override
  Widget build(BuildContext context) {
    final tasks = room.tasksTotal ?? 0;
    return Material(
      color: Colors.transparent,
      shape: const Border(top: BorderSide(color: line)),
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(22, 16, 22, 17),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Row(children: [
              Expanded(
                child: Text(room.name,
                    maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: textColor, fontWeight: FontWeight.w500, fontSize: 16.5)),
              ),
              // Working, but no agent has said on what yet.
              if (room.busy && room.work.isEmpty) const Padding(padding: EdgeInsets.only(left: 10), child: Ring()),
              const SizedBox(width: 10),
              // With tasks, the bar below already says it is a workstream.
              Text(room.workstream && tasks == 0 ? 'Workstream, ${ago(room.updatedAt)}' : ago(room.updatedAt),
                  style: const TextStyle(color: muted, fontSize: 12.5)),
            ]),
            if (room.asking > 1 || room.asking == 1 && !room.work.any((w) => waiting(w.text))) ...[
              const SizedBox(height: 7),
              Text(room.asking == 1 ? '1 command waiting for approval' : '${room.asking} commands waiting for approval',
                  style: const TextStyle(color: askColor, fontSize: 14)),
            ],
            for (final work in room.work)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Row(children: [
                  AgentMark(work.agent),
                  const SizedBox(width: 9),
                  Expanded(
                    child: Text(work.text,
                        maxLines: 1, overflow: TextOverflow.ellipsis, style: TextStyle(color: waiting(work.text) ? askColor : muted, fontSize: 14)),
                  ),
                  if (work.since != null) ...[
                    const SizedBox(width: 10),
                    Ticking(
                      builder: (context, now) => Text(elapsed(now.difference(work.since!).isNegative ? Duration.zero : now.difference(work.since!)),
                          style: const TextStyle(color: muted, fontSize: 12.5, fontFeatures: tabular)),
                    ),
                  ],
                ]),
              ),
            if (room.work.isEmpty && room.preview.isNotEmpty) ...[
              const SizedBox(height: 6),
              Text(room.preview, maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 14, height: 1.45)),
            ],
            if (tasks > 0) ...[
              const SizedBox(height: 13),
              Row(children: [
                Expanded(child: TaskBar(done: room.tasksDone!, total: tasks)),
                const SizedBox(width: 12),
                Text('${room.tasksDone} of $tasks tasks', style: const TextStyle(color: muted, fontSize: 12.5)),
              ]),
            ],
          ]),
        ),
      ),
    );
  }
}

class _Banner extends StatelessWidget {
  const _Banner({required this.text, required this.action, required this.onAction});
  final String text;
  final String action;
  final VoidCallback onAction;
  @override
  Widget build(BuildContext context) => Container(
        margin: const EdgeInsets.fromLTRB(14, 0, 14, 14),
        padding: const EdgeInsets.fromLTRB(16, 14, 14, 14),
        decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(16), border: Border.all(color: edge)),
        child: Row(children: [
          Expanded(child: Text(text, style: const TextStyle(color: soft, fontSize: 14, height: 1.45))),
          const SizedBox(width: 12),
          FilledButton(style: quietButton, onPressed: onAction, child: Text(action)),
        ]),
      );
}

// An agent asks to run a command. Approve or decline, as on the PC.
class ApprovalCard extends StatefulWidget {
  const ApprovalCard({super.key, required this.request, required this.onAnswer, this.roomName});
  final CommandRequest request;
  final String? roomName;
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
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(16), border: Border.all(color: askColor.withValues(alpha: 0.42))),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          MarkTile(request.agent),
          const SizedBox(width: 11),
          Expanded(
            child: Text.rich(
              TextSpan(children: [
                TextSpan(text: '${agentName(request.agent)} wants to run a command'),
                if (widget.roomName != null)
                  TextSpan(text: ' in ${widget.roomName}', style: const TextStyle(color: muted, fontWeight: FontWeight.w400)),
              ]),
              style: const TextStyle(color: textColor, fontWeight: FontWeight.w500, fontSize: 15, height: 1.35),
            ),
          ),
        ]),
        const SizedBox(height: 12),
        Container(
          width: double.infinity,
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 11),
          decoration: BoxDecoration(color: well, borderRadius: BorderRadius.circular(10)),
          child: SelectableText(request.command, style: const TextStyle(fontFamily: 'monospace', fontSize: 13, height: 1.4, color: Color(0xFFFFCF7A))),
        ),
        const SizedBox(height: 8),
        Text('Runs in ${request.cwd}', maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 12.5)),
        const SizedBox(height: 12),
        Choices(
          no: FilledButton(style: quietButton, onPressed: _busy ? null : () => _answer(false), child: const Text('Decline')),
          yes: FilledButton(
            style: FilledButton.styleFrom(backgroundColor: askColor),
            onPressed: _busy ? null : () => _answer(true),
            child: const Text('Run command'),
          ),
        ),
      ]),
    );
  }
}
