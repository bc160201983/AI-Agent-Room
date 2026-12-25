import 'package:material_ui/material_ui.dart';

import '../models.dart';
import '../ui.dart';

String changeState(String state) => switch (state) {
  'pending' => 'Waiting for your OK on the PC',
  'applied' => 'In the project',
  'rejected' => 'Turned down',
  'reverted' => 'Taken back',
  _ => state,
};

// How many lines a change adds and removes.
class LineCount extends StatelessWidget {
  const LineCount(this.change, {super.key});
  final Change change;
  @override
  Widget build(BuildContext context) => Semantics(
    label: '${change.added} lines added, ${change.removed} removed',
    excludeSemantics: true,
    child: Text.rich(
      TextSpan(
        children: [
          if (change.added > 0 || change.removed == 0)
            TextSpan(
              text: '+${change.added}',
              style: const TextStyle(color: liveColor),
            ),
          if (change.added > 0 && change.removed > 0) const TextSpan(text: '  '),
          if (change.removed > 0)
            TextSpan(
              text: '−${change.removed}',
              style: const TextStyle(color: danger),
            ),
        ],
      ),
      style: const TextStyle(fontSize: 14, fontFeatures: tabular),
    ),
  );
}

// One changed file, line by line.
class ChangeScreen extends StatefulWidget {
  const ChangeScreen({super.key, required this.change, required this.load});
  final Change change;
  final Future<Change> Function(Change change) load;
  @override
  State<ChangeScreen> createState() => _ChangeScreenState();
}

class _ChangeScreenState extends State<ChangeScreen> {
  late Future<Change> _whole = widget.load(widget.change);

  void _again() => setState(() {
    _whole = widget.load(widget.change);
  });

  @override
  Widget build(BuildContext context) => FutureBuilder(future: _whole, builder: _page);

  Widget _page(BuildContext context, AsyncSnapshot<Change> answer) {
    // It may have been approved since the list was made.
    final change = answer.data ?? widget.change;
    final pending = change.state == 'pending';
    return Scaffold(
      appBar: AppBar(
        toolbarHeight: 64,
        titleSpacing: 2,
        title: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(change.name, maxLines: 1, overflow: TextOverflow.ellipsis),
            if (change.folder.isNotEmpty)
              Text(
                change.folder,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(fontSize: 13.5, height: 1.35, fontWeight: FontWeight.w400, letterSpacing: 0, color: muted),
              ),
          ],
        ),
        actions: const [SizedBox(width: 12)],
      ),
      body: ListView(
        padding: EdgeInsets.only(top: 6, bottom: 28 + MediaQuery.paddingOf(context).bottom),
        children: [
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: side),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    if (change.agent != null) ...[MarkTile(change.agent, size: 28), const SizedBox(width: 11)],
                    Expanded(
                      child: Text(
                        change.agent == null ? '' : agentName(change.agent),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(color: textColor, fontWeight: FontWeight.w600, fontSize: 15.5, letterSpacing: -0.2),
                      ),
                    ),
                    const SizedBox(width: 12),
                    LineCount(change),
                  ],
                ),
                if (change.about.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(top: 11),
                    child: Text(change.about, style: const TextStyle(color: textColor, fontSize: 16, height: 1.5, letterSpacing: -0.1)),
                  ),
                Padding(
                  padding: const EdgeInsets.only(top: 8, bottom: 16),
                  child: Text(changeState(change.state), style: TextStyle(color: pending ? askColor : muted, fontSize: 14.5, height: 1.4)),
                ),
              ],
            ),
          ),
          if (answer.hasError)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: side),
              child: Note(text: '${answer.error}', action: 'Try again', onAction: _again),
            )
          else if (answer.connectionState != ConnectionState.done)
            const Padding(
              padding: EdgeInsets.all(28),
              child: Center(child: Ring(size: 22)),
            )
          else
            DiffView(change.diff),
          if (change.more)
            const Padding(
              padding: EdgeInsets.fromLTRB(side, 14, side, 0),
              child: Text('The rest of this change is on the PC.', style: TextStyle(color: muted, fontSize: 14.5, height: 1.4)),
            ),
        ],
      ),
    );
  }
}

enum _Kind { same, added, removed, gap }

// The lines of a change: green came in, red went out. Long lines scroll sideways together.
class DiffView extends StatelessWidget {
  const DiffView(this.diff, {super.key});
  final String diff;

  static final _hunk = RegExp(r'^@@ -\d+(?:,\d+)? \+(\d+)');

  static List<(_Kind, int?, String)> _lines(String diff) {
    final out = <(_Kind, int?, String)>[];
    var number = 0;
    var started = false;
    for (final text in diff.split('\n')) {
      final hunk = _hunk.firstMatch(text);
      if (hunk != null) {
        number = int.parse(hunk.group(1)!);
        if (started) out.add((_Kind.gap, null, ''));
        started = true;
      } else if (!started || text.startsWith(r'\')) {
        continue;
      } else if (text.startsWith('+')) {
        out.add((_Kind.added, number++, text.substring(1)));
      } else if (text.startsWith('-')) {
        out.add((_Kind.removed, null, text.substring(1)));
      } else if (text.isNotEmpty) {
        out.add((_Kind.same, number++, text.substring(1)));
      }
    }
    return out;
  }

  @override
  Widget build(BuildContext context) {
    final lines = _lines(diff);
    return LayoutBuilder(
      builder: (context, box) => ColoredBox(
        color: well,
        child: SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: ConstrainedBox(
            constraints: BoxConstraints(minWidth: box.maxWidth),
            child: IntrinsicWidth(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  const SizedBox(height: 10),
                  for (final (kind, number, text) in lines)
                    kind == _Kind.gap
                        ? Container(height: 1, margin: const EdgeInsets.symmetric(vertical: 10), color: edge)
                        : Container(
                            color: switch (kind) {
                              _Kind.added => liveColor.withValues(alpha: 0.13),
                              _Kind.removed => danger.withValues(alpha: 0.13),
                              _ => null,
                            },
                            padding: const EdgeInsets.fromLTRB(0, 2, side, 2),
                            child: Row(
                              children: [
                                SizedBox(
                                  width: 44,
                                  child: Text(
                                    number == null ? '' : '$number',
                                    textAlign: TextAlign.right,
                                    style: const TextStyle(fontFamily: 'monospace', color: faint, fontSize: 12, height: 1.5),
                                  ),
                                ),
                                SizedBox(
                                  width: 26,
                                  child: Text(
                                    switch (kind) {
                                      _Kind.added => '+',
                                      _Kind.removed => '−',
                                      _ => '',
                                    },
                                    textAlign: TextAlign.center,
                                    style: TextStyle(fontFamily: 'monospace', color: kind == _Kind.added ? liveColor : danger, fontSize: 13, height: 1.5),
                                  ),
                                ),
                                Text(
                                  text,
                                  style: TextStyle(fontFamily: 'monospace', color: kind == _Kind.same ? muted : textColor, fontSize: 13, height: 1.5),
                                ),
                              ],
                            ),
                          ),
                  const SizedBox(height: 10),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
