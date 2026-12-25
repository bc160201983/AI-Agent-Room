import 'package:material_ui/material_ui.dart';

import '../desk.dart';
import '../form.dart';
import '../github.dart';
import '../ui.dart';
import '../widgets.dart';
import 'github_issue.dart';
import 'github_parts.dart';
import 'github_reply.dart';

// What an agent suggests for each issue. Nothing changes on GitHub before the ticked ones are applied.
class SortScreen extends StatefulWidget {
  const SortScreen({super.key, required this.desk});
  final Desk desk;
  @override
  State<SortScreen> createState() => _SortScreenState();
}

class _SortScreenState extends State<SortScreen> with Follows, Sending {
  @override
  Desk get desk => widget.desk;
  int _part = 0;
  // Ticks that the PC doesn't have yet.
  final Map<int, bool> _ticks = {};
  // Applying began while this page was open.
  bool _applying = false;

  bool _on(Guess guess) => _ticks[guess.number] ?? guess.on;

  @override
  void changed() {
    super.changed();
    final now = page;
    if (now == null || !mounted) return;
    if (desk.job('apply')) _applying = true;
    if (!_applying || desk.job('apply')) return;
    _applying = false;
    if (now.sort == null) {
      say('Done. GitHub has it all.');
      if (ModalRoute.of(context)?.isCurrent ?? false) Navigator.of(context).pop();
    }
  }

  Future<void> _tick(List<int> numbers, bool on) async {
    setState(() => _ticks.addAll({for (final number in numbers) number: on}));
    try {
      await desk.act({'do': 'tick', 'numbers': numbers, 'on': on});
    } catch (err) {
      if (mounted) showProblem(context, err);
    }
    if (mounted) setState(() => _ticks.removeWhere((number, tick) => numbers.contains(number) && tick == on));
  }

  Future<void> _reply(Guess guess) async {
    final first = guess.reply ?? '';
    final (drafts, key) = (desk.pc.app.drafts, '${desk.pc.id}/github/${desk.repo}#${guess.number} sorted');
    final next = await showSheet<String>(
      context,
      (_) => WriteSheet(
        title: 'Reply to #${guess.number}',
        about: guess.title,
        text: drafts.edited(key, first),
        no: 'No reply',
        yes: 'Save',
        onChanged: (text) => drafts.edit(key, first, text),
      ),
    );
    if (next == null) return;
    if (next == first) return drafts.editDone(key);
    if (await send(() => desk.act({'do': 'reword', 'number': guess.number, 'text': next.isEmpty ? null : next}))) drafts.editDone(key);
  }

  Future<void> _apply(List<Guess> ticked, int others) async {
    final labels = ticked.where((g) => g.label != null).length;
    final replies = ticked.where((g) => g.reply != null).length;
    final closes = ticked.where((g) => g.of != null).length;
    final yes = await sure(
      context,
      title: 'Apply the ${ticked.length} ticked?',
      about:
          'Everyone can see it on GitHub.${others > 0 ? ' ${others == 1 ? 'The other one stays as it is' : 'The other $others stay as they are'}, and this list goes away.' : ''}',
      yes: 'Apply',
      rows: [
        if (labels > 0) FormRow(lead: rowGlyph(Icons.label_outline_rounded), title: count(labels, 'label'), about: 'Added to the issues'),
        if (replies > 0) FormRow(lead: rowGlyph(Icons.chat_bubble_outline_rounded), title: count(replies, 'reply', 'replies'), about: 'Posted as you'),
        if (closes > 0)
          FormRow(
            lead: rowGlyph(Icons.block_rounded),
            title: closes == 1 ? '1 issue closed' : '$closes issues closed',
            about: 'As duplicates, with a link to the first one',
          ),
        if (labels + replies + closes == 0)
          FormRow(lead: rowGlyph(Icons.check_rounded), title: 'Nothing to change', about: 'The ticked ones have no label or reply'),
      ],
    );
    if (yes && mounted) await send(() => desk.act({'do': 'apply'}));
  }

  Future<void> _drop() async {
    final nav = Navigator.of(context);
    final yes = await sure(
      context,
      title: 'Discard these suggestions?',
      about: 'Nothing changes on GitHub. An agent can sort the issues again later.',
      no: 'Keep them',
      yes: 'Discard',
    );
    if (yes && mounted && await send(() => desk.act({'do': 'dropSort'}))) nav.pop();
  }

  @override
  Widget build(BuildContext context) {
    final sort = page?.sort;
    final applying = desk.job('apply');
    final rows = sort?.rows ?? const <Guess>[];
    final parts = [
      rows,
      [
        for (final guess in rows)
          if (guess.of != null) guess,
      ],
      [
        for (final guess in rows)
          if (guess.reply != null) guess,
      ],
    ];
    final ticked = [
      for (final guess in rows)
        if (_on(guess)) guess,
    ];
    final failed = page?.failed['apply'];
    return Scaffold(
      appBar: gitBar(
        context,
        sort == null ? 'Sorting' : '${agentName(sort.by)} read ${count(sort.read, 'issue')}',
        sub: applying
            ? 'Changing GitHub now'
            : failed == null
            ? 'Nothing has changed on GitHub yet'
            : desk.name,
        actions: [
          BarMenu({
            if (rows.isNotEmpty && !applying) ...{
              'Tick all': () => _tick([for (final guess in rows) guess.number], true),
              'Tick none': () => _tick([for (final guess in rows) guess.number], false),
              'Discard': _drop,
            },
          }),
        ],
      ),
      body: sort == null
          ? ListView(
              padding: const EdgeInsets.fromLTRB(side, 6, side, 20),
              children: [page == null ? Nothing(problem: desk.problem, onAgain: desk.load) : const Note(text: 'No suggestions wait here any more.')],
            )
          : ListView(
              padding: const EdgeInsets.fromLTRB(side, 6, side, 20),
              children: [
                Segments(['All ${rows.length}', 'Duplicates ${parts[1].length}', 'Replies ${parts[2].length}'], _part, (part) => setState(() => _part = part)),
                const SizedBox(height: 14),
                if (failed != null) ...[Note(text: 'It stopped half way. $failed', color: danger), const SizedBox(height: 14)],
                if (parts[_part].isEmpty)
                  Text(_part == 1 ? 'No issue repeats another one.' : 'No reply was needed.', style: small)
                else
                  Group([for (final guess in parts[_part]) _row(guess, applying)]),
              ],
            ),
      bottomNavigationBar: sort == null
          ? null
          : Foot(
              applying
                  ? Row(
                      children: [
                        const Ring(size: 18),
                        const SizedBox(width: 13),
                        Expanded(child: Text('${ticked.length} to go', style: rowName)),
                        FilledButton(
                          style: quietButton,
                          onPressed: sending ? null : () => send(() => desk.act({'do': 'stop', 'job': 'apply'})),
                          child: const Text('Stop'),
                        ),
                      ],
                    )
                  : FilledButton(
                      onPressed: ticked.isEmpty || sending ? null : () => _apply(ticked, rows.length - ticked.length),
                      child: Text(ticked.isEmpty ? 'Nothing is ticked' : 'Apply the ${ticked.length} ticked'),
                    ),
            ),
    );
  }

  Widget _row(Guess guess, bool applying) {
    final on = _on(guess);
    final label = page?.overview?.labels.where((label) => label.name == guess.label).firstOrNull;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Semantics(
          checked: on,
          label: 'Apply #${guess.number}',
          child: InkWell(
            onTap: applying ? null : () => _tick([guess.number], !on),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(16, 14, 14, 28),
              child: Container(
                width: 22,
                height: 22,
                decoration: BoxDecoration(
                  color: on ? paper : null,
                  border: on ? null : Border.all(color: faint, width: 1.6),
                  borderRadius: BorderRadius.circular(7),
                ),
                child: on ? const Icon(Icons.check_rounded, size: 17, color: ink) : null,
              ),
            ),
          ),
        ),
        Expanded(
          child: InkWell(
            onTap: () => openIssue(context, desk, guess.number),
            child: Padding(
              padding: const EdgeInsets.fromLTRB(0, 13, 14, 9),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(guess.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: rowName),
                  Text('#${guess.number}. ${guess.why}${guess.of == null ? '' : ' Closes with a link to #${guess.of}.'}'.trim(), style: small),
                  const SizedBox(height: 4),
                  tags([
                    if (guess.label != null) Tag(guess.label!, dot: labelColor(label?.color ?? '')),
                    if (guess.reply != null)
                      Tag('Reply ready', icon: Icons.chat_bubble_outline_rounded, onTap: applying || sending ? null : () => _reply(guess)),
                  ]),
                ],
              ),
            ),
          ),
        ),
      ],
    );
  }
}

// Asks before an agent reads all issues, and which one it is.
Future<String?> askSort(BuildContext context, Desk desk) {
  final writers = desk.page!.writers;
  final issues = desk.page!.issues ?? 0;
  var chosen = writers.first;
  return showSheet<String>(
    context,
    (context) => StatefulBuilder(
      builder: (context, set) => Sheet(
        title: 'Sort ${count(issues, 'issue')}?',
        about: 'An agent reads them and suggests labels, duplicates and replies. Nothing changes on GitHub until you apply it.',
        slivers: [
          Sheet.part(
            Group([
              for (final agent in writers)
                FormRow(lead: MarkTile(agent), title: agentName(agent), end: agent == chosen ? chosenMark : null, onTap: () => set(() => chosen = agent)),
            ], sheet: true),
          ),
          Sheet.part(const SizedBox(height: 18)),
        ],
        below: Choices(
          no: FilledButton(style: sheetButton, onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          yes: FilledButton(onPressed: () => Navigator.pop(context, chosen), child: const Text('Sort')),
        ),
      ),
    ),
  );
}
