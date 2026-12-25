import 'package:material_ui/material_ui.dart';

import '../models.dart';
import '../state.dart';
import '../ui.dart';
import '../widgets.dart';
import 'github.dart';
import 'new.dart';
import 'pair.dart';
import 'pc.dart';
import 'room.dart';
import 'settings.dart';

void openRoomScreen(BuildContext context, AppState app, Pc pc, RoomSummary room) => Navigator.of(context).push(
  MaterialPageRoute<void>(
    builder: (_) => RoomScreen(app: app, pc: pc, roomId: room.id, name: room.name),
  ),
);

void openPcScreen(BuildContext context, AppState app, Pc pc) => Navigator.of(context).push(
  MaterialPageRoute<void>(
    builder: (_) => PcPage(app: app, pc: pc),
  ),
);

void openPairScreen(BuildContext context, AppState app) => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => PairScreen(app: app)));

// Rooms shown under each PC before "All rooms", and projects before the page with all of them.
const _shown = 4;

// Everything at once: every PC, what waits for you, what is being worked on, and the latest rooms of each PC.
class HomeScreen extends StatelessWidget {
  const HomeScreen({super.key, required this.app});
  final AppState app;

  // What is going on, in a few words.
  (String, String) _headline() {
    final pcs = app.pcs;
    final asks = app.approvals.length;
    final agents = app.agents;
    final on = pcs.where((pc) => pc.agents > 0).map((pc) => pc.name).toList();
    final where = on.length > 2 ? '${on.length} PCs' : on.join(' and ');
    if (asks > 0) {
      final who = {for (final (_, request) in app.approvals) request.agent};
      return (
        who.length == 1 ? '${agentName(who.single)} needs your OK' : '$asks commands need your OK',
        agents > 0 ? '${count(agents, 'agent')} at work on $where' : '',
      );
    }
    if (agents > 0) return ('${count(agents, 'agent')} at work', 'On $where');
    final up = pcs.where((pc) => pc.link == Link.connected).length;
    if (up == 0) {
      if (pcs.any((pc) => pc.state == Link.connecting)) return ('Connecting', pcs.length == 1 ? 'To ${pcs.single.name}' : 'To your ${pcs.length} PCs');
      return (pcs.length == 1 ? '${pcs.single.name} is offline' : 'Your PCs are offline', 'Check that Tailscale is on, on this phone and on the PC.');
    }
    return (
      'Nothing running',
      pcs.length == 1
          ? '${pcs.single.name} is connected'
          : up == pcs.length
          ? 'All $up PCs are connected'
          : '$up of ${pcs.length} PCs are connected',
    );
  }

  @override
  Widget build(BuildContext context) {
    final (title, sub) = _headline();
    final several = app.pcs.length > 1;
    final working = app.working;
    return Scaffold(
      // In line with the cards at the right.
      floatingActionButton: Padding(
        padding: const EdgeInsets.only(right: side - kFloatingActionButtonMargin),
        child: _NewButton(app),
      ),
      body: SafeArea(
        bottom: false,
        child: RefreshIndicator(
          color: ink,
          backgroundColor: paper,
          onRefresh: app.refresh,
          child: ListView(
            // The last room can be scrolled out from under the button.
            padding: EdgeInsets.only(top: 14, bottom: 92 + MediaQuery.paddingOf(context).bottom),
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(side, 0, 6, 0),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Expanded(
                      child: Padding(
                        padding: const EdgeInsets.only(top: 8),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Semantics(header: true, child: Text(title, style: headline)),
                            if (sub.isNotEmpty) ...[const SizedBox(height: 6), Text(sub, style: const TextStyle(color: muted, fontSize: 15.5, height: 1.4))],
                          ],
                        ),
                      ),
                    ),
                    IconButton(
                      tooltip: 'Settings',
                      icon: const Icon(Icons.settings_outlined, color: soft),
                      onPressed: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => SettingsScreen(app: app))),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 22),
              _PcStrip(app: app),
              const SizedBox(height: 26),
              if (app.notice != null)
                Padding(
                  padding: const EdgeInsets.fromLTRB(side, 0, side, 16),
                  child: Note(text: app.notice!, action: 'Close', onAction: app.closeNotice),
                ),
              for (final (pc, request) in app.approvals)
                Padding(
                  key: ValueKey('${pc.id}/${request.id}'),
                  padding: const EdgeInsets.fromLTRB(side, 0, side, 12),
                  child: ApprovalCard(
                    request: request,
                    where: several ? '${pc.roomName(request.roomId)} on ${pc.name}' : pc.roomName(request.roomId),
                    onAnswer: (ok) => pc.answer(request, ok),
                  ),
                ),
              if (working.isNotEmpty) ...[
                const _Title('Working now'),
                for (final (pc, room) in working)
                  Padding(
                    padding: const EdgeInsets.fromLTRB(side, 0, side, 12),
                    child: WorkingCard(room: room, pc: several ? pc.name : null, onTap: () => openRoomScreen(context, app, pc, room)),
                  ),
                const SizedBox(height: 10),
              ],
              ..._github(context),
              for (final pc in app.pcs) ..._section(context, pc),
            ],
          ),
        ),
      ),
    );
  }

  // The projects on GitHub, each once, whatever PC it comes through. PCs without any show nothing.
  List<Widget> _github(BuildContext context) {
    final projects = app.projects;
    if (projects.isEmpty && app.gitPcs.isEmpty) return const [];
    return [
      _Title(
        'GitHub',
        onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => GitHubScreen(app: app))),
      ),
      for (final (pc, project) in projects.take(_shown)) ProjectRow(pc, project),
      if (projects.isEmpty) AddProjectRow(app),
      const SizedBox(height: 18),
    ];
  }

  List<Widget> _section(BuildContext context, Pc pc) {
    final idle = [
      for (final room in pc.rooms)
        if (!room.busy) room,
    ];
    // The cards above already hold every room of this PC.
    if (idle.isEmpty && pc.rooms.isNotEmpty) return const [];
    final off = pc.state == Link.offline;
    return [
      _Title(pc.name, onTap: () => openPcScreen(context, app, pc)),
      if (off)
        Padding(
          padding: EdgeInsets.fromLTRB(side, 0, 4, idle.isEmpty ? 0 : 4),
          child: Row(
            children: [
              Expanded(
                child: Text(
                  idle.isEmpty ? 'This PC can\'t be reached now.' : 'Offline. These rooms may have changed.',
                  style: const TextStyle(color: muted, fontSize: 14.5, height: 1.4),
                ),
              ),
              TextButton(onPressed: pc.reconnectNow, child: const Text('Try again')),
            ],
          ),
        )
      else if (!pc.roomsLoaded && pc.problem != null)
        Padding(
          padding: const EdgeInsets.fromLTRB(side, 0, 4, 0),
          child: Row(
            children: [
              Expanded(
                child: Text(pc.problem!, style: const TextStyle(color: muted, fontSize: 14.5, height: 1.4)),
              ),
              TextButton(onPressed: pc.refreshRooms, child: const Text('Try again')),
            ],
          ),
        )
      else if (!pc.roomsLoaded)
        const Padding(
          padding: EdgeInsets.fromLTRB(side, 4, side, 8),
          child: Text('Loading its rooms', style: TextStyle(color: muted, fontSize: 14.5)),
        )
      else if (idle.isEmpty)
        const Padding(
          padding: EdgeInsets.fromLTRB(side, 2, side, 8),
          child: Text('No rooms yet. Start one with New.', style: TextStyle(color: muted, fontSize: 14.5, height: 1.4)),
        ),
      for (final room in idle.take(_shown)) RoomRow(room: room, onTap: () => openRoomScreen(context, app, pc, room)),
      if (idle.length > _shown)
        Align(
          alignment: Alignment.centerLeft,
          child: Padding(
            padding: const EdgeInsets.only(left: side + 38),
            child: TextButton(onPressed: () => openPcScreen(context, app, pc), child: Text('All ${pc.rooms.length} rooms')),
          ),
        ),
      const SizedBox(height: 18),
    ];
  }
}

// Starts a workstream or a room.
class _NewButton extends StatelessWidget {
  const _NewButton(this.app);
  final AppState app;
  @override
  Widget build(BuildContext context) => FloatingActionButton.extended(
    onPressed: () => openNewScreen(context, app),
    backgroundColor: paper,
    foregroundColor: ink,
    elevation: 6,
    extendedPadding: const EdgeInsets.fromLTRB(16, 0, 22, 0),
    extendedIconLabelSpacing: 8,
    shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20)),
    icon: const Icon(Icons.add_rounded, size: 24),
    label: const Text('New', style: TextStyle(fontSize: 16.5, fontWeight: FontWeight.w600, letterSpacing: -0.2)),
  );
}

class _Title extends StatelessWidget {
  const _Title(this.text, {this.onTap});
  final String text;
  final VoidCallback? onTap;
  @override
  Widget build(BuildContext context) => Semantics(
    header: true,
    button: onTap != null,
    child: InkWell(
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(side, 10, 14, 10),
        child: Row(
          children: [
            Expanded(
              child: Text(text, maxLines: 1, overflow: TextOverflow.ellipsis, style: sectionTitle),
            ),
            if (onTap != null) const Icon(Icons.chevron_right_rounded, color: muted, size: 22),
          ],
        ),
      ),
    ),
  );
}

// The PCs side by side, and an empty screen that adds another.
class _PcStrip extends StatelessWidget {
  const _PcStrip({required this.app});
  final AppState app;
  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      // Three PCs fit side by side on a phone.
      final width = ((box.maxWidth - side * 2 - 12 * 2) / 3).clamp(100.0, 138.0);
      return SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        padding: const EdgeInsets.symmetric(horizontal: side - 6),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            for (final pc in app.pcs)
              _Tile(
                width: width,
                label: '${pc.name}, ${PcScreen.about(pc)}',
                name: pc.name,
                dim: pc.state == Link.offline,
                onTap: () => openPcScreen(context, app, pc),
                child: Hero(
                  tag: 'pc ${pc.id}',
                  child: PcScreen(pc, width: width),
                ),
              ),
            _Tile(
              width: width,
              label: 'Add a PC',
              name: 'Add a PC',
              dim: true,
              onTap: () => openPairScreen(context, app),
              child: NewScreen(width: width),
            ),
          ],
        ),
      );
    },
  );
}

class _Tile extends StatelessWidget {
  const _Tile({required this.width, required this.label, required this.name, required this.child, required this.onTap, this.dim = false});
  final double width;
  final String label;
  final String name;
  final bool dim;
  final Widget child;
  final VoidCallback onTap;
  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: label,
    excludeSemantics: true,
    child: InkWell(
      borderRadius: BorderRadius.circular(18),
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.all(6),
        child: Column(
          children: [
            child,
            const SizedBox(height: 10),
            SizedBox(
              width: width,
              child: Text(
                name,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                textAlign: TextAlign.center,
                style: TextStyle(color: dim ? muted : textColor, fontSize: 14.5, fontWeight: FontWeight.w500),
              ),
            ),
          ],
        ),
      ),
    ),
  );
}
