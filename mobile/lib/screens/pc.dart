import 'package:material_ui/material_ui.dart';

import '../state.dart';
import '../ui.dart';
import '../widgets.dart';
import 'home.dart';
import 'pair.dart';

// One PC: whether it is connected, what runs there, and all its rooms.
class PcPage extends StatefulWidget {
  const PcPage({super.key, required this.app, required this.pc});
  final AppState app;
  final Pc pc;
  @override
  State<PcPage> createState() => _PcPageState();
}

class _PcPageState extends State<PcPage> {
  AppState get app => widget.app;
  Pc get pc => widget.pc;

  @override
  void initState() {
    super.initState();
    app.addListener(_moved);
  }

  @override
  void dispose() {
    app.removeListener(_moved);
    super.dispose();
  }

  // The PC removed this phone, so there is nothing left to show about it.
  void _moved() {
    if (mounted && !app.pcs.contains(pc)) Navigator.of(context).popUntil((route) => route.isFirst);
  }

  Future<void> _rename(BuildContext context) async {
    final field = TextEditingController(text: pc.name);
    final next = await showDialog<String>(
      context: context,
      builder: (context) => Dialog(
        backgroundColor: const Color(0xFF1F1F23),
        insetPadding: const EdgeInsets.symmetric(horizontal: 26, vertical: 24),
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(24)),
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(22),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text(
                'Rename this PC',
                style: TextStyle(color: textColor, fontSize: 20, fontWeight: FontWeight.w600, letterSpacing: -0.4),
              ),
              const SizedBox(height: 16),
              TextField(
                controller: field,
                autofocus: true,
                maxLength: 40,
                textCapitalization: TextCapitalization.words,
                onSubmitted: (text) => Navigator.pop(context, text),
                decoration: InputDecoration(
                  labelText: 'Name',
                  helperText: 'Only on this phone. The PC calls itself ${pc.connection.pc}.',
                  helperMaxLines: 3,
                  counterText: '',
                ),
              ),
              const SizedBox(height: 20),
              Choices(
                no: FilledButton(style: quietButton, onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
                yes: FilledButton(onPressed: () => Navigator.pop(context, field.text), child: const Text('Rename')),
              ),
            ],
          ),
        ),
      ),
    );
    if (next != null) await app.rename(pc, next);
  }

  Future<void> _remove(BuildContext context) async {
    final nav = Navigator.of(context);
    final sure = await confirm(
      context,
      title: 'Remove ${pc.name}?',
      body: 'Its rooms leave this phone. Work on the PC goes on. To add it again, show a new pairing code on that PC.',
      yes: 'Remove',
      no: 'Cancel',
    );
    if (!sure) return;
    nav.popUntil((route) => route.isFirst);
    await app.remove(pc);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: app,
    builder: (context, _) {
      final off = pc.state == Link.offline;
      final idle = [
        for (final room in pc.rooms)
          if (!room.busy) room,
      ];
      final about = [
        pc.state == Link.connected
            ? 'Connected'
            : off
            ? 'Offline'
            : 'Connecting',
        if (pc.roomsLoaded) count(pc.rooms.length, 'room'),
      ];
      return Scaffold(
        appBar: AppBar(
          actions: [
            PopupMenuButton<String>(
              tooltip: 'More',
              iconColor: soft,
              onSelected: (choice) => switch (choice) {
                'rename' => _rename(context),
                'pair' => _pairAgain(context),
                _ => _remove(context),
              },
              itemBuilder: (context) => const [
                PopupMenuItem(value: 'rename', child: Text('Rename')),
                PopupMenuItem(value: 'pair', child: Text('Pair again')),
                PopupMenuItem(value: 'remove', child: Text('Remove from this phone')),
              ],
            ),
            const SizedBox(width: 6),
          ],
        ),
        body: RefreshIndicator(
          color: ink,
          backgroundColor: paper,
          onRefresh: () async => pc.link == Link.connected ? await Future.wait([pc.refreshRooms(), pc.askLimits()]) : pc.reconnectNow(),
          child: ListView(
            padding: EdgeInsets.only(bottom: 28 + MediaQuery.paddingOf(context).bottom),
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(side, 4, side, 26),
                child: Row(
                  children: [
                    ExcludeSemantics(
                      child: Hero(tag: 'pc ${pc.id}', child: PcScreen(pc, width: 118)),
                    ),
                    const SizedBox(width: 18),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Semantics(header: true, child: Text(pc.name, style: headline.copyWith(fontSize: 26))),
                          const SizedBox(height: 8),
                          for (final (i, line) in about.indexed)
                            Text(line, style: TextStyle(color: i == 0 && pc.state == Link.connected ? liveColor : muted, fontSize: 14.5, height: 1.45)),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
              if (off)
                Padding(
                  padding: const EdgeInsets.fromLTRB(side, 0, side, 16),
                  child: Note(text: pc.problem ?? 'This PC can\'t be reached now.', action: 'Try again', onAction: pc.reconnectNow),
                ),
              for (final request in pc.approvals.values)
                Padding(
                  key: ValueKey(request.id),
                  padding: const EdgeInsets.fromLTRB(side, 0, side, 12),
                  child: ApprovalCard(request: request, where: pc.roomName(request.roomId), onAnswer: (ok) => pc.answer(request, ok)),
                ),
              for (final room in pc.busy)
                Padding(
                  padding: const EdgeInsets.fromLTRB(side, 0, side, 12),
                  child: WorkingCard(room: room, onTap: () => openRoomScreen(context, app, pc, room)),
                ),
              if (pc.busy.isNotEmpty) const SizedBox(height: 8),
              _Plans(pc),
              for (final room in idle) RoomRow(room: room, onTap: () => openRoomScreen(context, app, pc, room)),
              if (pc.roomsLoaded && pc.rooms.isEmpty)
                const Padding(
                  padding: EdgeInsets.fromLTRB(side, 4, side, 0),
                  child: Text('No rooms yet. Start one with New on the home screen.', style: TextStyle(color: muted, fontSize: 15, height: 1.45)),
                ),
            ],
          ),
        ),
      );
    },
  );

  void _pairAgain(BuildContext context) {
    final nav = Navigator.of(context);
    nav.popUntil((route) => route.isFirst);
    nav.push(
      MaterialPageRoute<void>(
        builder: (_) => PairScreen(app: app, address: pc.connection.host),
      ),
    );
  }
}

// The plans of this PC's agents. They are asked for when the page opens, and an older PC app has nothing to say.
class _Plans extends StatefulWidget {
  const _Plans(this.pc);
  final Pc pc;
  @override
  State<_Plans> createState() => _PlansState();
}

class _PlansState extends State<_Plans> {
  bool _asked = false;

  void _ask() {
    if (_asked || widget.pc.link != Link.connected) return;
    _asked = true;
    widget.pc.askLimits();
  }

  @override
  void initState() {
    super.initState();
    _ask();
  }

  // The page can open before the line does.
  @override
  void didUpdateWidget(_Plans old) {
    super.didUpdateWidget(old);
    _ask();
  }

  @override
  Widget build(BuildContext context) {
    final limits = widget.pc.limits;
    if (limits == null || limits.list.isEmpty && !limits.checking) return const SizedBox.shrink();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        PlanLimits(limits),
        Padding(
          padding: const EdgeInsets.fromLTRB(side, 6, side, 6),
          child: Semantics(header: true, child: const Text('Rooms', style: sectionTitle)),
        ),
      ],
    );
  }
}
