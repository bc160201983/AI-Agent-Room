import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../desk.dart';
import '../form.dart';
import '../github.dart';
import '../ui.dart';
import 'github_parts.dart';
import 'github_reply.dart';
import 'new.dart';

void openIssue(BuildContext context, Desk desk, int number) => Navigator.of(context).push(
  MaterialPageRoute<void>(
    builder: (_) => IssueScreen(desk: desk, number: number),
  ),
);

// One issue: what was reported and said, and what can be done about it.
class IssueScreen extends StatefulWidget {
  const IssueScreen({super.key, required this.desk, required this.number});
  final Desk desk;
  final int number;
  @override
  State<IssueScreen> createState() => _IssueScreenState();
}

class _IssueScreenState extends State<IssueScreen> with Follows, Sending {
  @override
  Desk get desk => widget.desk;
  int get _number => widget.number;
  late final _read = Read(() => desk.issue(_number))..addListener(_loaded);
  late final String _key = '${desk.pc.id}/github/${desk.repo}#$_number';
  late final _text = TextEditingController(text: desk.pc.app.drafts[_key]);
  final _scroll = ScrollController();
  late final String _place = gitPlace(desk.repo, number: _number);
  String _hint = '';

  IssueLine? get _line => page?.overview?.issues.where((issue) => issue.number == _number).firstOrNull;

  @override
  void initState() {
    super.initState();
    desk.pc.app.entered(desk.pc, _place);
    _read.load();
  }

  @override
  void dispose() {
    desk.pc.app.left(desk.pc, _place);
    _text.text.trim().isEmpty ? desk.pc.app.drafts.remove(_key) : desk.pc.app.drafts[_key] = _text.text;
    _read.dispose();
    _text.dispose();
    _scroll.dispose();
    super.dispose();
  }

  void _loaded() => setState(() {});

  @override
  void changed() {
    super.changed();
    if (page?.overview != null) _read.compare(_line?.mark);
  }

  Future<void> _act(Map<String, dynamic> act, String done) async {
    if (!await send(() => desk.act({...act, 'number': _number}))) return;
    say(done);
    if (mounted) await _read.load();
  }

  Future<void> _post() async {
    final text = _text.text.trim();
    await send(() async {
      await desk.act({'do': 'comment', 'number': _number, 'text': text});
      _text.clear();
      if (!mounted) return;
      await _read.load();
      _toEnd();
    });
  }

  Future<void> _write() async {
    if (page?.writers.isEmpty ?? true) return showProblem(context, noWriter(desk.pc));
    final hint = _text.text.trim();
    await send(() async {
      await desk.act({'do': 'write', 'number': _number, 'hint': hint});
      _hint = hint;
      _text.clear();
      _toEnd();
    });
  }

  void _toEnd() => WidgetsBinding.instance.addPostFrameCallback((_) {
    if (mounted && _scroll.hasClients) _scroll.animateTo(_scroll.position.maxScrollExtent, duration: const Duration(milliseconds: 260), curve: Curves.easeOut);
  });

  Future<void> _close() async {
    final reason = await showSheet<String>(context, (_) => _CloseSheet(number: _number));
    if (reason != null && mounted) await _act({'do': 'close', 'reason': reason}, 'Issue $_number is closed.');
  }

  Future<void> _labels(IssueLine issue) async {
    final now = [for (final label in issue.labels) label.name];
    final next = await showSheet<List<String>>(context, (_) => LabelSheet(all: page?.overview?.labels ?? const [], chosen: now, yes: 'Save'));
    if (next == null || !mounted || next.toSet().difference(now.toSet()).isEmpty && now.toSet().difference(next.toSet()).isEmpty) return;
    await _act({'do': 'label', 'labels': next}, 'The labels are changed.');
  }

  // The form of a new workstream, with the issue in it. Nothing starts before the user presses Start there.
  Future<void> _give() async {
    final nav = Navigator.of(context);
    await send(() async {
      final brief = await desk.brief(_number);
      if (!mounted) return;
      unawaited(
        nav.push(
          MaterialPageRoute<void>(
            fullscreenDialog: true,
            builder: (_) => NewPage(app: desk.pc.app, pc: desk.pc, brief: brief),
          ),
        ),
      );
    });
  }

  @override
  Widget build(BuildContext context) {
    final issue = _read.value;
    final line = issue ?? _line;
    final may = page?.mayWrite ?? false;
    final worker = page?.onIssue(_number);
    final open = line?.open ?? false;
    return Scaffold(
      appBar: gitBar(
        context,
        'Issue $_number',
        sub: desk.name,
        actions: [
          BarButton(Icons.open_in_new_rounded, 'Open on GitHub', issue == null ? null : () => openLink(context, issue.url), size: 22),
          BarMenu({
            if (may && line != null) ...{
              'Labels': () => _labels(line),
              (open ? 'Close' : 'Open again'): open ? _close : () => _act({'do': 'reopen'}, 'Issue $_number is open again.'),
            },
          }, on: !sending),
        ],
      ),
      body: RefreshIndicator(
        color: ink,
        backgroundColor: paper,
        onRefresh: _read.load,
        child: ListView(
          controller: _scroll,
          physics: const AlwaysScrollableScrollPhysics(),
          padding: const EdgeInsets.fromLTRB(side, 6, side, 20),
          children: [
            if (line != null) ...[
              Semantics(header: true, child: Text(line.title, style: bigTitle)),
              const SizedBox(height: 8),
              tags([
                if (line.open)
                  const Tag('Open', icon: Icons.adjust_rounded, color: liveColor)
                else
                  Tag(switch (line.reason) {
                    'not_planned' => 'Closed, not planned',
                    'duplicate' => 'Closed as a duplicate',
                    _ => 'Closed',
                  }, icon: line.reason == null || line.reason == 'completed' ? Icons.check_circle_outline_rounded : Icons.block_rounded),
                for (final label in line.labels) Tag(label.name, dot: labelColor(label.color)),
                if (may) Tag('Label', icon: Icons.add_rounded, color: muted, onTap: sending ? null : () => _labels(line)),
              ]),
            ],
            if (worker != null || open) ...[
              const SizedBox(height: 14),
              FilledButton.icon(
                onPressed: worker != null
                    ? () => openWorker(context, desk, worker)
                    : sending
                    ? null
                    : _give,
                icon: const Icon(Icons.account_tree_outlined, size: 19),
                label: Text(
                  worker == null
                      ? 'Give it to agents'
                      : worker.workstream
                      ? 'Open the workstream'
                      : 'Open the room',
                ),
              ),
            ],
            const SizedBox(height: 22),
            if (issue == null)
              Nothing(problem: _read.problem, onAgain: _read.load)
            else ...[
              if (_read.problem != null)
                Padding(
                  padding: const EdgeInsets.only(bottom: 16),
                  child: Note(text: _read.problem!, action: 'Try again', onAction: _read.load),
                ),
              SaidView(by: issue.by, at: issue.at, body: issue.body.trim().isEmpty ? '*Nothing was written.*' : issue.body),
              Conversation(said: issue.said, earlier: issue.earlier, url: issue.url),
            ],
            WaitingReply(
              desk: desk,
              number: _number,
              hint: _hint,
              onPosted: () async {
                await _read.load();
                _toEnd();
              },
            ),
          ],
        ),
      ),
      // Below the page and not in it, so that a note about what went wrong doesn't cover it.
      bottomNavigationBar: ReplyBar(text: _text, sending: sending, onSend: _post, onWrite: desk.job('reply-$_number') ? null : _write),
    );
  }
}

class _CloseSheet extends StatefulWidget {
  const _CloseSheet({required this.number});
  final int number;
  @override
  State<_CloseSheet> createState() => _CloseSheetState();
}

class _CloseSheetState extends State<_CloseSheet> {
  String _reason = 'completed';

  @override
  Widget build(BuildContext context) {
    FormRow one(String reason, IconData icon, String title, String about) =>
        FormRow(lead: rowGlyph(icon), title: title, about: about, end: _reason == reason ? chosenMark : null, onTap: () => setState(() => _reason = reason));
    return Sheet(
      title: 'Close issue ${widget.number}?',
      about: 'Everyone sees it on GitHub. You can open it again.',
      slivers: [
        Sheet.part(
          Group([
            one('completed', Icons.check_circle_outline_rounded, 'Completed', 'It is fixed or done'),
            one('not_planned', Icons.block_rounded, 'Not planned', 'You won\'t work on it'),
          ], sheet: true),
        ),
        Sheet.part(const SizedBox(height: 18)),
      ],
      below: Choices(
        no: FilledButton(style: sheetButton, onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        yes: FilledButton(onPressed: () => Navigator.pop(context, _reason), child: const Text('Close issue')),
      ),
    );
  }
}

// Which labels an issue has. It gives back all that are ticked.
class LabelSheet extends StatefulWidget {
  const LabelSheet({super.key, required this.all, required this.chosen, required this.yes});
  final List<GitLabel> all;
  final List<String> chosen;
  final String yes;
  @override
  State<LabelSheet> createState() => _LabelSheetState();
}

class _LabelSheetState extends State<LabelSheet> {
  late final _on = widget.chosen.toSet();

  @override
  Widget build(BuildContext context) => Sheet(
    title: 'Labels',
    slivers: [
      if (widget.all.isEmpty) Sheet.part(const Text('This project has no labels.', style: small)),
      if (widget.all.isNotEmpty)
        Sheet.part(
          Group([
            for (final label in widget.all)
              Semantics(
                checked: _on.contains(label.name),
                child: FormRow(
                  lead: Container(
                    width: 12,
                    height: 12,
                    decoration: BoxDecoration(color: labelColor(label.color), shape: BoxShape.circle),
                  ),
                  title: label.name,
                  end: _on.contains(label.name) ? chosenMark : null,
                  onTap: () => setState(() => _on.contains(label.name) ? _on.remove(label.name) : _on.add(label.name)),
                ),
              ),
          ], sheet: true),
        ),
      Sheet.part(const SizedBox(height: 18)),
    ],
    below: Choices(
      no: FilledButton(style: sheetButton, onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
      yes: FilledButton(onPressed: () => Navigator.pop(context, _on.toList()), child: Text(widget.yes)),
    ),
  );
}

// A new issue in a project.
class IssueForm extends StatefulWidget {
  const IssueForm({super.key, required this.desk});
  final Desk desk;
  @override
  State<IssueForm> createState() => _IssueFormState();
}

class _IssueFormState extends State<IssueForm> with Follows, Sending {
  @override
  Desk get desk => widget.desk;
  Map<String, String> get _drafts => desk.pc.app.drafts;
  late final String _key = '${desk.pc.id}/github/${desk.repo}/new';
  late final _title = TextEditingController(text: _drafts['$_key title']);
  late final _text = TextEditingController(text: _drafts[_key]);
  List<String> _labels = const [];

  @override
  void dispose() {
    for (final (key, field) in [('$_key title', _title), (_key, _text)]) {
      field.text.trim().isEmpty ? _drafts.remove(key) : _drafts[key] = field.text;
      field.dispose();
    }
    super.dispose();
  }

  Future<void> _post() async {
    final nav = Navigator.of(context);
    await send(() async {
      final number = await desk.act({'do': 'newIssue', 'title': _title.text.trim(), 'text': _text.text.trim(), 'labels': _labels});
      _title.clear();
      _text.clear();
      if (!mounted) return;
      number == null
          ? nav.pop()
          : unawaited(
              nav.pushReplacement(
                MaterialPageRoute<void>(
                  builder: (_) => IssueScreen(desk: desk, number: number),
                ),
              ),
            );
    });
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: gitBar(context, 'New issue', sub: desk.name),
    body: ListView(
      padding: const EdgeInsets.fromLTRB(side, 8, side, 24),
      children: [
        WordsBox(name: 'Title', hint: 'What is it about?', text: _title, most: 3, onChanged: (_) => setState(() {})),
        const SizedBox(height: 12),
        WordsBox(name: 'Description', hint: 'What happens, and what should happen?', text: _text, lines: 6, most: 16),
        if (page?.mayWrite ?? false) ...[
          const SizedBox(height: 12),
          Group([
            FormRow(
              lead: rowGlyph(Icons.label_outline_rounded),
              title: 'Labels',
              about: _labels.isEmpty ? 'None' : _labels.join(', '),
              end: chevron,
              onTap: () async {
                final next = await showSheet<List<String>>(context, (_) => LabelSheet(all: page?.overview?.labels ?? const [], chosen: _labels, yes: 'Done'));
                if (next != null && mounted) setState(() => _labels = next);
              },
            ),
          ]),
        ],
      ],
    ),
    bottomNavigationBar: Foot(
      FilledButton(onPressed: sending || _title.text.trim().isEmpty ? null : _post, child: Text(sending ? 'Posting' : 'Post on GitHub')),
    ),
  );
}
