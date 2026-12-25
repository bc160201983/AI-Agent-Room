import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../models.dart';
import '../ui.dart';
import '../widgets.dart';
import 'change.dart';

// Lists show this many lines before "Show all".
const _few = 4;

// Everything about a room that isn't said in its chat: who does what, which files changed, what it used, and what
// the agents remember.
class OverviewView extends StatefulWidget {
  const OverviewView({super.key, required this.room, required this.overview, required this.onRefresh, required this.load, this.github});
  final RoomDetail room;
  final Overview overview;
  final Future<void> Function() onRefresh;
  // Fetches one change with its lines.
  final Future<Change> Function(Change change) load;
  // What GitHub has to do with the room, if its folder belongs to a project there.
  final Widget? github;
  @override
  State<OverviewView> createState() => _OverviewViewState();
}

class _OverviewViewState extends State<OverviewView> with AutomaticKeepAliveClientMixin {
  final Set<String> _open = {};

  @override
  bool get wantKeepAlive => true;

  void _flip(String key) => setState(() => _open.contains(key) ? _open.remove(key) : _open.add(key));

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final room = widget.room;
    final about = widget.overview;
    final usage = about.usage;
    final changes = _open.contains('changes') ? about.changes : about.changes.take(_few).toList();
    final waiting = about.changes.where((c) => c.state == 'pending').length;
    final most = about.members.fold(1, (most, m) => math.max(most, m.tokens));
    return RefreshIndicator(
      color: ink,
      backgroundColor: paper,
      onRefresh: widget.onRefresh,
      child: ListView(
        physics: const AlwaysScrollableScrollPhysics(),
        padding: const EdgeInsets.fromLTRB(side, 12, side, 28),
        children: [
          _Figures([
            if (room.orchestrated) ('Tasks done', '${room.tasksDone ?? 0}', 'of ${room.tasksTotal ?? 0}'),
            ('Time working', _worked(about.worked), ''),
            ('Files changed', '${about.files}', ''),
            // Work from before the PC wrote its use down has none.
            if (usage != null && usage.total > 0) ('Tokens', short(usage.total), usage.usd > 0 ? money(usage.usd) : ''),
          ]),
          ?widget.github,
          if (about.members.isNotEmpty) ...[
            const _Heading('Agents'),
            for (final member in about.members)
              _MemberRow(member, share: member.tokens / most, work: room.work.where((w) => w.agent == member.agent).firstOrNull),
          ],
          if (about.changes.isNotEmpty) ...[
            _Heading('Changes', note: waiting > 0 ? '$waiting waiting for your OK' : null),
            for (final change in changes)
              _ChangeRow(
                change,
                onTap: () => Navigator.of(context).push(
                  MaterialPageRoute<void>(
                    builder: (_) => ChangeScreen(change: change, load: widget.load),
                  ),
                ),
              ),
            if (about.changes.length > _few) _More(open: _open.contains('changes'), all: 'All ${about.changes.length} changes', onTap: () => _flip('changes')),
          ],
          if (usage != null && usage.total > 0) ...[const _Heading('Tokens'), _Tokens(usage)],
          if (about.memory.any((m) => m.$2.isNotEmpty)) ...[
            const _Heading('What the agents remember'),
            for (final (title, items) in about.memory)
              if (items.isNotEmpty) _Remembered(title: title, items: items, open: _open.contains(title), onTap: () => _flip(title)),
          ],
          if (about.setup.isNotEmpty) ...[
            const _Heading('Setup'),
            for (final (name, value) in about.setup)
              Padding(
                padding: const EdgeInsets.symmetric(vertical: 7),
                child: Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Expanded(
                      flex: 5,
                      child: Text(name, style: const TextStyle(color: muted, fontSize: 15, height: 1.4)),
                    ),
                    const SizedBox(width: 14),
                    Expanded(
                      flex: 7,
                      child: Text(value, style: const TextStyle(color: textColor, fontSize: 15, height: 1.4)),
                    ),
                  ],
                ),
              ),
          ],
        ],
      ),
    );
  }
}

// Minutes are close enough here.
String _worked(Duration time) => time.inHours > 0 ? '${time.inHours}h ${time.inMinutes % 60}m' : '${time.inMinutes}m';

class _Heading extends StatelessWidget {
  const _Heading(this.text, {this.note});
  final String text;
  final String? note;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 30, bottom: 8),
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.baseline,
      textBaseline: TextBaseline.alphabetic,
      children: [
        Expanded(
          child: Semantics(header: true, child: Text(text, style: sectionTitle)),
        ),
        if (note != null) Text(note!, style: const TextStyle(color: askColor, fontSize: 14)),
      ],
    ),
  );
}

// The room in four numbers, two on a line.
class _Figures extends StatelessWidget {
  const _Figures(this.figures);
  final List<(String, String, String)> figures;
  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) => Wrap(
      children: [
        for (final (i, (name, value, more)) in figures.indexed)
          SizedBox(
            width: box.maxWidth / 2,
            child: Container(
              margin: EdgeInsets.only(right: i.isEven ? 9 : 0, left: i.isOdd ? 9 : 0),
              padding: const EdgeInsets.symmetric(vertical: 12),
              decoration: BoxDecoration(
                border: Border(bottom: BorderSide(color: i < figures.length - (figures.length.isOdd ? 1 : 2) ? edge : Colors.transparent)),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(name, style: const TextStyle(color: muted, fontSize: 14, height: 1.4)),
                  Text.rich(
                    TextSpan(
                      children: [
                        TextSpan(
                          text: value,
                          style: const TextStyle(color: textColor, fontSize: 25, fontWeight: FontWeight.w600, letterSpacing: -0.7),
                        ),
                        if (more.isNotEmpty) TextSpan(text: '  $more'),
                      ],
                    ),
                    style: const TextStyle(color: muted, fontSize: 14.5, height: 1.3, fontFeatures: tabular),
                  ),
                ],
              ),
            ),
          ),
      ],
    ),
  );
}

// One agent: its part, its model, how much it did, and what it does now.
class _MemberRow extends StatelessWidget {
  const _MemberRow(this.member, {required this.share, this.work});
  final Member member;
  final double share;
  final Work? work;
  @override
  Widget build(BuildContext context) {
    final did = [
      if (member.tasks > 0) count(member.tasks, 'task'),
      if (member.worked > Duration.zero) _worked(member.worked),
      if (member.tokens > 0) '${short(member.tokens)} tokens',
    ];
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 11),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          MarkTile(member.agent, size: 36),
          const SizedBox(width: 13),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Text(
                      agentName(member.agent),
                      style: const TextStyle(color: textColor, fontSize: 16, height: 1.3, fontWeight: FontWeight.w600, letterSpacing: -0.2),
                    ),
                    const SizedBox(width: 9),
                    Expanded(
                      child: Text(
                        member.role,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(color: muted, fontSize: 14, height: 1.3),
                      ),
                    ),
                    if (work != null) Semantics(label: 'At work', child: const Ring(size: 14)),
                  ],
                ),
                Text(modelNames(member.model), style: const TextStyle(color: muted, fontSize: 14, height: 1.45)),
                if (member.tokens > 0)
                  Container(
                    height: 4,
                    margin: const EdgeInsets.only(top: 8, bottom: 4),
                    alignment: Alignment.centerLeft,
                    decoration: BoxDecoration(color: raised, borderRadius: BorderRadius.circular(2)),
                    child: FractionallySizedBox(
                      widthFactor: share.clamp(0.015, 1),
                      child: Container(
                        decoration: BoxDecoration(color: soft, borderRadius: BorderRadius.circular(2)),
                      ),
                    ),
                  ),
                const SizedBox(height: 2),
                Text(
                  did.isEmpty ? 'Nothing yet' : did.join(', '),
                  style: const TextStyle(color: soft, fontSize: 14, height: 1.4, fontFeatures: tabular),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _ChangeRow extends StatelessWidget {
  const _ChangeRow(this.change, {required this.onTap});
  final Change change;
  final VoidCallback onTap;
  @override
  Widget build(BuildContext context) {
    final pending = change.state == 'pending';
    return InkWell(
      borderRadius: BorderRadius.circular(12),
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 9),
        child: Row(
          children: [
            Icon(
              pending
                  ? Icons.pending_outlined
                  : change.state == 'applied'
                  ? Icons.check_rounded
                  : Icons.close_rounded,
              size: 20,
              color: pending ? askColor : muted,
              semanticLabel: changeState(change.state),
            ),
            const SizedBox(width: 13),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    change.name,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(color: textColor, fontSize: 15.5, height: 1.35, fontWeight: FontWeight.w500, letterSpacing: -0.2),
                  ),
                  if (change.folder.isNotEmpty)
                    Text(
                      change.folder,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(color: muted, fontSize: 13.5, height: 1.4),
                    ),
                ],
              ),
            ),
            const SizedBox(width: 12),
            LineCount(change),
            const SizedBox(width: 2),
            const Icon(Icons.chevron_right_rounded, size: 21, color: faint),
          ],
        ),
      ),
    );
  }
}

class _More extends StatelessWidget {
  const _More({required this.open, required this.all, required this.onTap});
  final bool open;
  final String all;
  final VoidCallback onTap;
  @override
  Widget build(BuildContext context) => Align(
    alignment: Alignment.centerLeft,
    child: Padding(
      padding: const EdgeInsets.only(left: 21),
      child: TextButton(onPressed: onTap, child: Text(open ? 'Show fewer' : all)),
    ),
  );
}

// Where the tokens went: what came from a cache costs little, what an agent wrote costs the most.
class _Tokens extends StatelessWidget {
  const _Tokens(this.usage);
  final Usage usage;
  static const _shades = [Color(0xFF4A4A53), Color(0xFF93939C), paper];
  @override
  Widget build(BuildContext context) {
    final parts = [('Read again from a cache', usage.cached), ('New input', usage.fresh), ('Written by agents', usage.output)];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const SizedBox(height: 4),
        Row(
          children: [
            for (final (i, (_, tokens)) in parts.indexed)
              if (tokens > 0)
                Expanded(
                  // A small part keeps a visible piece.
                  flex: math.max(tokens * 1000 ~/ math.max(usage.total, 1), 18),
                  child: Container(
                    height: 9,
                    margin: EdgeInsets.only(right: i == 2 ? 0 : 3),
                    decoration: BoxDecoration(color: _shades[i], borderRadius: BorderRadius.circular(3)),
                  ),
                ),
          ],
        ),
        const SizedBox(height: 10),
        for (final (i, (name, tokens)) in parts.indexed)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 4),
            child: Row(
              children: [
                Container(
                  width: 10,
                  height: 10,
                  decoration: BoxDecoration(color: _shades[i], borderRadius: BorderRadius.circular(3)),
                ),
                const SizedBox(width: 11),
                Expanded(
                  child: Text(name, style: const TextStyle(color: soft, fontSize: 15, height: 1.4)),
                ),
                Text(
                  short(tokens),
                  style: const TextStyle(color: textColor, fontSize: 15, fontFeatures: tabular),
                ),
              ],
            ),
          ),
        if (usage.worth > 0 || usage.usd > 0)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Text(
              [
                if (usage.usd > 0) 'You paid ${money(usage.usd)} for API use.',
                if (usage.worth > 0) 'Your plans cover ${usage.usd > 0 ? 'the rest' : 'this'}. At API prices it would be ${money(usage.worth)}.',
              ].join(' '),
              style: const TextStyle(color: muted, fontSize: 14, height: 1.45),
            ),
          ),
      ],
    );
  }
}

class _Remembered extends StatelessWidget {
  const _Remembered({required this.title, required this.items, required this.open, required this.onTap});
  final String title;
  final List<String> items;
  final bool open;
  final VoidCallback onTap;
  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    expanded: open,
    child: InkWell(
      borderRadius: BorderRadius.circular(12),
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 11),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                Expanded(
                  child: Text(
                    title,
                    style: const TextStyle(color: textColor, fontSize: 15.5, fontWeight: FontWeight.w500, letterSpacing: -0.2),
                  ),
                ),
                Text(
                  '${items.length}',
                  style: const TextStyle(color: muted, fontSize: 14.5, fontFeatures: tabular),
                ),
                const SizedBox(width: 6),
                Icon(open ? Icons.expand_less_rounded : Icons.expand_more_rounded, size: 21, color: muted),
              ],
            ),
            if (open)
              for (final item in items)
                Padding(
                  padding: const EdgeInsets.only(top: 9, right: 20),
                  child: Text(item, style: const TextStyle(color: soft, fontSize: 15, height: 1.45)),
                ),
          ],
        ),
      ),
    ),
  );
}
