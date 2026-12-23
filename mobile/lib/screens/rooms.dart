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
      final sure = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          backgroundColor: surface,
          title: const Text('Unpair this phone?'),
          content: const Text('The phone forgets the PC. To pair again, show a new code on the PC.'),
          actions: [
            TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('Cancel')),
            TextButton(onPressed: () => Navigator.pop(context, true), child: const Text('Unpair')),
          ],
        ),
      );
      if (sure == true) await app.unpair();
    }
  }

  @override
  Widget build(BuildContext context) {
    final approvals = app.approvals.values.toList();
    return Scaffold(
      appBar: AppBar(
        titleSpacing: 18,
        title: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          const Text('Rooms', style: TextStyle(fontWeight: FontWeight.w600)),
          Row(children: [
            Container(
              width: 7,
              height: 7,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: app.link == Link.connected ? accent : app.link == Link.connecting ? warn : danger,
              ),
            ),
            const SizedBox(width: 6),
            Text(
              app.link == Link.connected
                  ? 'Connected to ${app.connection?.pc ?? 'your PC'}'
                  : app.link == Link.connecting
                      ? 'Connecting…'
                      : 'Not connected',
              style: const TextStyle(fontSize: 12, color: muted),
            ),
          ]),
        ]),
        actions: [
          PopupMenuButton<String>(
            color: surface,
            onSelected: (choice) => _menu(context, choice),
            itemBuilder: (context) => [
              CheckedPopupMenuItem(value: 'background', checked: app.keepConnected, child: const Text('Stay connected in the background')),
              const PopupMenuItem(value: 'unpair', child: Text('Unpair this phone')),
            ],
          ),
        ],
      ),
      body: RefreshIndicator(
        onRefresh: () async {
          if (app.link != Link.connected) app.reconnectNow();
          await app.refreshRooms();
        },
        child: ListView(
          padding: const EdgeInsets.fromLTRB(14, 6, 14, 24),
          children: [
            if (app.link == Link.offline && app.problem != null)
              _Banner(text: app.problem!, action: 'Try again', onAction: app.reconnectNow),
            for (final request in approvals) ...[
              ApprovalCard(request: request, roomName: app.roomName(request.roomId), onAnswer: (ok) => app.answer(request, ok)),
              const SizedBox(height: 10),
            ],
            if (!app.roomsLoaded && app.problem == null)
              const Padding(padding: EdgeInsets.only(top: 80), child: Center(child: CircularProgressIndicator())),
            if (app.roomsLoaded && app.rooms.isEmpty)
              const Padding(
                padding: EdgeInsets.only(top: 80),
                child: Center(child: Text('No rooms yet. Make one on the PC.', style: TextStyle(color: muted))),
              ),
            for (final room in app.rooms) ...[
              _RoomTile(room: room, onTap: () => _open(context, room)),
              const SizedBox(height: 10),
            ],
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
    return Card(
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(14, 12, 14, 12),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Row(children: [
              if (room.busy) ...[const Pulse(), const SizedBox(width: 8)],
              Expanded(
                child: Text(room.name,
                    maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: textColor, fontWeight: FontWeight.w600, fontSize: 15.5)),
              ),
              if (room.workstream) const _Tag(text: 'Workstream'),
              const SizedBox(width: 8),
              Text(ago(room.updatedAt), style: const TextStyle(color: muted, fontSize: 12)),
            ]),
            if (room.asking > 0) ...[
              const SizedBox(height: 6),
              Text(room.asking == 1 ? '1 command waiting for approval' : '${room.asking} commands waiting for approval',
                  style: const TextStyle(color: warn, fontSize: 13)),
            ],
            for (final work in room.work)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Row(children: [
                  AgentDot(work.agent),
                  const SizedBox(width: 7),
                  Text(agentName(work.agent), style: const TextStyle(color: textColor, fontSize: 13)),
                  const SizedBox(width: 6),
                  Expanded(
                    child: Text(work.text, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 13)),
                  ),
                  if (work.since != null)
                    Ticking(
                      builder: (context, now) => Text(elapsed(now.difference(work.since!).isNegative ? Duration.zero : now.difference(work.since!)),
                          style: const TextStyle(color: muted, fontSize: 12, fontFeatures: [FontFeature.tabularFigures()])),
                    ),
                ]),
              ),
            if (room.work.isEmpty && room.preview.isNotEmpty) ...[
              const SizedBox(height: 6),
              Text(room.preview, maxLines: 2, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 13, height: 1.35)),
            ],
            if (room.tasksTotal != null && room.tasksTotal! > 0) ...[
              const SizedBox(height: 9),
              Row(children: [
                Expanded(
                  child: ClipRRect(
                    borderRadius: BorderRadius.circular(3),
                    child: LinearProgressIndicator(
                      value: room.tasksDone! / room.tasksTotal!,
                      minHeight: 4,
                      backgroundColor: line,
                      color: accent,
                    ),
                  ),
                ),
                const SizedBox(width: 10),
                Text('${room.tasksDone} of ${room.tasksTotal} tasks', style: const TextStyle(color: muted, fontSize: 12)),
              ]),
            ],
          ]),
        ),
      ),
    );
  }
}

class _Tag extends StatelessWidget {
  const _Tag({required this.text});
  final String text;
  @override
  Widget build(BuildContext context) => Container(
        padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 2),
        decoration: BoxDecoration(border: Border.all(color: line), borderRadius: BorderRadius.circular(6)),
        child: Text(text, style: const TextStyle(color: muted, fontSize: 11)),
      );
}

class _Banner extends StatelessWidget {
  const _Banner({required this.text, required this.action, required this.onAction});
  final String text;
  final String action;
  final VoidCallback onAction;
  @override
  Widget build(BuildContext context) => Container(
        margin: const EdgeInsets.only(bottom: 12),
        padding: const EdgeInsets.fromLTRB(12, 8, 6, 8),
        decoration: BoxDecoration(
          color: danger.withValues(alpha: 0.08),
          borderRadius: BorderRadius.circular(12),
          border: Border.all(color: danger.withValues(alpha: 0.35)),
        ),
        child: Row(children: [
          Expanded(child: Text(text, style: const TextStyle(color: danger, fontSize: 13, height: 1.35))),
          TextButton(onPressed: onAction, child: Text(action)),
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
      decoration: BoxDecoration(
        color: warn.withValues(alpha: 0.07),
        borderRadius: BorderRadius.circular(14),
        border: Border.all(color: warn.withValues(alpha: 0.45)),
      ),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          AgentDot(request.agent),
          const SizedBox(width: 8),
          Expanded(
            child: Text(
              '${agentName(request.agent)} wants to run a command${widget.roomName != null ? ' in ${widget.roomName}' : ''}',
              style: const TextStyle(color: textColor, fontWeight: FontWeight.w600, fontSize: 13.5),
            ),
          ),
        ]),
        const SizedBox(height: 9),
        Container(
          width: double.infinity,
          padding: const EdgeInsets.all(10),
          decoration: BoxDecoration(color: rail, borderRadius: BorderRadius.circular(8), border: Border.all(color: line)),
          child: SelectableText(request.command, style: const TextStyle(fontFamily: 'monospace', fontSize: 12.5, color: textColor)),
        ),
        const SizedBox(height: 6),
        Text(request.cwd, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(color: muted, fontSize: 11.5)),
        const SizedBox(height: 10),
        Row(children: [
          Expanded(
            child: OutlinedButton(onPressed: _busy ? null : () => _answer(false), child: const Text('Decline')),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: FilledButton(onPressed: _busy ? null : () => _answer(true), child: const Text('Run command')),
          ),
        ]),
      ]),
    );
  }
}
