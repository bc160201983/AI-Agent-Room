import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../desk.dart';
import '../drafts.dart';
import '../form.dart';
import '../github.dart';
import '../models.dart';
import '../ui.dart';
import '../widgets.dart';
import 'change.dart';
import 'github_issue.dart';
import 'github_parts.dart';
import 'github_reply.dart';

void openPull(BuildContext context, Desk desk, int number) => Navigator.of(context).push(
  MaterialPageRoute<void>(
    builder: (_) => PullScreen(desk: desk, number: number),
  ),
);

// The ways to merge, in words.
String mergeWay(String way) => switch (way) {
  'squash' => 'All its changes go in as one commit',
  'rebase' => 'Its commits go in one after the other',
  _ => 'All its commits go in',
};

// Asks before a pull request goes in. It gives back the act that merges exactly what was looked at, or nothing.
Future<Map<String, dynamic>?> askMerge(BuildContext context, Desk desk, Pull pull, {List<String>? ways}) async {
  final view = desk.page?.overview;
  final way = (ways ?? view?.ways)?.firstOrNull ?? 'merge';
  final bad = pull.checks == 'failed'
      ? 'A check failed. '
      : pull.checks == 'running'
      ? 'Its checks still run. '
      : '';
  final yes = await sure(
    context,
    title: 'Merge into ${pull.base}?',
    about: '${bad}Everyone who uses the project gets this work with the next version.',
    yes: 'Merge',
    rows: [
      FormRow(lead: rowGlyph(Icons.merge_rounded), title: pull.title, about: mergeWay(way)),
      FormRow(lead: rowGlyph(Icons.difference_outlined), title: count(pull.count, 'changed file'), about: _lines(pull.added, pull.removed)),
      if (pull.fixes.isNotEmpty && pull.base == view?.branch)
        FormRow(
          lead: rowGlyph(Icons.adjust_rounded),
          title: 'Closes ${listed([for (final (number, _) in pull.fixes) '#$number'])}',
          about: pull.fixes.map((fix) => fix.$2).join(', '),
        ),
    ],
  );
  return yes ? {'do': 'merge', 'number': pull.number, 'head': pull.head, 'way': way} : null;
}

String _lines(int added, int removed) => '${count(added, 'line')} added, $removed removed';

// One pull request: whether it can go in, what it changes, and what was said.
class PullScreen extends StatefulWidget {
  const PullScreen({super.key, required this.desk, required this.number});
  final Desk desk;
  final int number;
  @override
  State<PullScreen> createState() => _PullScreenState();
}

class _PullScreenState extends State<PullScreen> with Follows, Sending {
  @override
  Desk get desk => widget.desk;
  int get _number => widget.number;
  late final _read = Read(() => desk.pull(_number))..addListener(_loaded);
  late final String _place = gitPlace(desk.repo, number: _number, pull: true);
  late final String _key = '${desk.pc.id}/github/${desk.repo}#$_number';
  String _hint = '';
  Timer? _again;

  Drafts get _drafts => desk.pc.app.drafts;
  PullLine? get _line => page?.overview?.pulls.where((pull) => pull.number == _number).firstOrNull;

  @override
  void initState() {
    super.initState();
    desk.pc.app.entered(desk.pc, _place);
    _read.load();
  }

  @override
  void dispose() {
    desk.pc.app.left(desk.pc, _place);
    _again?.cancel();
    _read.dispose();
    super.dispose();
  }

  void _loaded() {
    // GitHub looks for conflicts only when it is asked, and has the answer a moment later.
    if (_again == null && _read.value?.fit == 'unknown' && _read.value!.open) _again = Timer(const Duration(seconds: 4), _read.load);
    setState(() {});
  }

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

  Future<void> _merge(Pull pull) async {
    final merge = await askMerge(context, desk, pull);
    if (merge != null && mounted) await _act(merge, 'Merged into ${pull.base}.');
  }

  Future<void> _close() async {
    final yes = await sure(
      context,
      title: 'Close pull request $_number?',
      about: 'It isn\'t merged, and everyone sees that on GitHub. The branch stays, and you can open it again.',
      yes: 'Close it',
    );
    if (yes && mounted) await _act({'do': 'closePull'}, 'Pull request $_number is closed.');
  }

  // Tells the agents in its room what should be different. Nothing goes to GitHub.
  Future<void> _ask(Worker worker) async {
    final text = await showSheet<String>(
      context,
      (_) => WriteSheet(
        title: 'Ask for changes',
        about: 'The agents in ${worker.name} get this. It isn\'t posted on GitHub.',
        name: 'What should change',
        text: _drafts['$_key wanted'] ?? '',
        no: 'Cancel',
        yes: 'Send',
        onChanged: (text) => _drafts['$_key wanted'] = text,
      ),
    );
    if (text == null || !mounted) return;
    final pc = desk.pc;
    final busy = pc.rooms.any((room) => room.id == worker.room && room.busy);
    await send(() async {
      final words = await desk.wanted(_number, text);
      try {
        await pc.say(worker.room, words, now: busy);
      } on ApiError catch (err) {
        if (!err.busy || busy) rethrow;
        // The agents started working while this was being written.
        await pc.refreshRooms();
        throw ApiError('Agents started working there. Send again to pass it to them now.');
      }
      _drafts.sent('$_key wanted', text);
      unawaited(pc.refreshRooms());
      say(busy ? 'Sent. The agents read it at their next step.' : 'Sent. The agents are starting.');
    });
  }

  Future<void> _comment() async {
    var write = false;
    final text = await showSheet<String>(
      context,
      (sheet) => WriteSheet(
        title: 'Write a comment',
        about: 'It is posted as you, for everyone on GitHub.',
        name: 'Comment',
        text: _drafts[_key] ?? '',
        no: 'Cancel',
        yes: 'Post',
        onChanged: (text) => _drafts[_key] = text,
        more: (text) => Group([
          FormRow(
            lead: rowGlyph(Icons.auto_awesome_outlined),
            title: 'Let an agent write it',
            about: 'What you wrote here tells it what to say',
            end: chevron,
            onTap: () {
              write = true;
              Navigator.pop(sheet, text.text.trim());
            },
          ),
        ], sheet: true),
      ),
    );
    if (text == null || !mounted) return;
    if (write && (page?.writers.isEmpty ?? true)) return showProblem(context, noWriter(desk.pc));
    await send(() async {
      await desk.act(write ? {'do': 'write', 'number': _number, 'hint': text} : {'do': 'comment', 'number': _number, 'text': text});
      _drafts.sent(_key, text);
      if (write) {
        _hint = text;
      } else {
        await _read.load();
      }
    });
  }

  @override
  Widget build(BuildContext context) {
    final pull = _read.value;
    final line = pull ?? _line;
    final may = page?.mayWrite ?? false;
    final worker = pull == null ? null : page?.onPull(pull);
    final open = pull?.open ?? false;
    final ready = open && !pull!.draft && pull.fit != 'conflicts';
    final base = line?.base ?? '';
    // Reviews with words belong to the conversation too.
    final said = [
      ...?pull?.said,
      for (final review in pull?.reviews ?? const <Review>[])
        if (review.body.trim().isNotEmpty) review,
    ]..sort((a, b) => a.at.compareTo(b.at));
    return Scaffold(
      appBar: gitBar(
        context,
        'Pull request $_number',
        sub: desk.name,
        actions: [
          BarButton(Icons.open_in_new_rounded, 'Open on GitHub', pull == null ? null : () => openLink(context, pull.url), size: 22),
          BarMenu({
            if (may && pull != null && !pull.merged)
              (open ? 'Close' : 'Open again'): open ? _close : () => _act({'do': 'reopenPull'}, 'Pull request $_number is open again.'),
          }, on: !sending),
        ],
      ),
      body: RefreshIndicator(
        color: ink,
        backgroundColor: paper,
        onRefresh: _read.load,
        child: ListView(
          physics: const AlwaysScrollableScrollPhysics(),
          padding: const EdgeInsets.fromLTRB(side, 6, side, 20),
          children: [
            if (line != null) ...[
              Semantics(header: true, child: Text(line.title, style: bigTitle)),
              const SizedBox(height: 8),
              tags([
                if (line.merged)
                  const Tag('Merged', icon: Icons.merge_rounded)
                else if (!line.open)
                  const Tag('Closed', icon: Icons.block_rounded)
                else if (line.draft)
                  const Tag('Draft', icon: Icons.merge_rounded)
                else
                  const Tag('Open', icon: Icons.merge_rounded, color: liveColor),
                for (final (number, _) in pull?.fixes ?? const <(int, String)>[]) Tag('Fixes #$number', onTap: () => openIssue(context, desk, number)),
                Tag('Into $base'),
              ]),
              const SizedBox(height: 12),
            ],
            if (pull == null)
              Nothing(problem: _read.problem, onAgain: _read.load)
            else ...[
              if (_read.problem != null)
                Padding(
                  padding: const EdgeInsets.only(bottom: 16),
                  child: Note(text: _read.problem!, action: 'Try again', onAction: _read.load),
                ),
              if (pull.body.trim().isEmpty) const Text('Nothing was written about it.', style: small) else GitWords(pull.body),
              const SizedBox(height: 20),
              if (_standing(pull) case final rows when rows.isNotEmpty) ...[Group(rows), const SizedBox(height: 14)],
              Group([
                FormRow(
                  lead: rowGlyph(Icons.difference_outlined),
                  title: count(pull.count, 'changed file'),
                  about: _lines(pull.added, pull.removed),
                  end: chevron,
                  onTap: () => Navigator.of(context).push(
                    MaterialPageRoute<void>(
                      builder: (_) => FilesScreen(desk: desk, pull: pull),
                    ),
                  ),
                ),
                if (worker != null)
                  FormRow(
                    lead: rowGlyph(Icons.account_tree_outlined),
                    title: worker.workstream ? 'Open the workstream' : 'Open the room',
                    about: 'The agents can go on there',
                    end: chevron,
                    onTap: () => openWorker(context, desk, worker),
                  ),
                FormRow(
                  lead: rowGlyph(Icons.chat_bubble_outline_rounded),
                  title: 'Write a comment',
                  about: said.isEmpty ? 'Nobody wrote one yet' : count(said.length + pull.earlier, 'comment'),
                  end: chevron,
                  onTap: sending || desk.job('reply-$_number') ? null : _comment,
                ),
              ]),
              Conversation(said: said, earlier: pull.earlier, url: pull.url),
            ],
            WaitingReply(desk: desk, number: _number, hint: _hint, onPosted: _read.load),
          ],
        ),
      ),
      bottomNavigationBar: !open || !may && worker == null
          ? null
          : Foot(() {
              final merge = FilledButton(
                onPressed: ready && !sending ? () => _merge(pull) : null,
                child: Text('Merge into $base', maxLines: 1, overflow: TextOverflow.ellipsis),
              );
              if (worker == null) return merge;
              final ask = FilledButton(style: quietButton, onPressed: sending ? null : () => _ask(worker), child: const Text('Ask changes'));
              return may ? Choices(no: ask, yes: merge) : ask;
            }()),
    );
  }

  // Whether it can go in: who looked at it, what the checks say, and whether it still fits.
  List<Widget> _standing(Pull pull) {
    if (!pull.open) return const [];
    FormRow row(IconData icon, Color color, String title, [String about = '']) => FormRow(
      lead: Icon(icon, color: color, size: 22),
      title: title,
      about: about,
    );
    // Only the last word of each reviewer counts.
    final reviews = <String, Review>{
      for (final review in pull.reviews)
        if (review.state == 'approved' || review.state == 'changes_requested' || review.state == 'dismissed') review.by: review,
    }..removeWhere((_, review) => review.state == 'dismissed');
    List<String> parts(String state) => [
      for (final (name, now) in pull.parts)
        if (now == state) name,
    ];
    final passed = parts('passed');
    final running = parts('running');
    return [
      if (pull.draft) row(Icons.edit_outlined, askColor, 'This is a draft', 'It can be merged when it is marked as ready on GitHub'),
      for (final review in reviews.values)
        review.state == 'approved'
            ? row(Icons.check_circle_outline_rounded, liveColor, 'Reviewed by ${review.by}', 'Approved')
            : row(Icons.error_outline_rounded, askColor, 'Reviewed by ${review.by}', 'Asks for changes'),
      for (final name in parts('failed')) row(Icons.error_outline_rounded, danger, '$name failed', 'A check on GitHub'),
      if (running.isNotEmpty)
        FormRow(lead: const Ring(size: 18), title: running.length == 1 ? '${running.single} is running' : '${running.length} checks are running'),
      if (passed.isNotEmpty)
        row(
          Icons.check_circle_outline_rounded,
          liveColor,
          passed.length == 1 ? '${passed.single} passed' : '${passed.length} checks passed',
          passed.length == 1 ? '' : passed.join(', '),
        ),
      switch (pull.fit) {
        'clean' => row(Icons.check_circle_outline_rounded, liveColor, 'No conflicts with ${pull.base}'),
        'conflicts' => row(Icons.error_outline_rounded, danger, 'Conflicts with ${pull.base}', 'The branch has to be brought up to date first'),
        'blocked' => row(Icons.error_outline_rounded, askColor, 'Not ready to merge', 'A rule of the project is in the way, such as a missing review'),
        _ => row(Icons.schedule_rounded, muted, 'GitHub is looking for conflicts', 'Pull down to look again'),
      },
    ];
  }
}

// The files a pull request changes.
class FilesScreen extends StatefulWidget {
  const FilesScreen({super.key, required this.desk, required this.pull});
  final Desk desk;
  final Pull pull;
  @override
  State<FilesScreen> createState() => _FilesScreenState();
}

class _FilesScreenState extends State<FilesScreen> {
  late final _read = Read(() => widget.desk.changes(widget.pull.number))
    ..addListener(() => setState(() {}))
    ..load();

  @override
  void dispose() {
    _read.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final files = _read.value;
    final left = files == null ? 0 : widget.pull.count - files.length;
    return Scaffold(
      appBar: gitBar(context, count(widget.pull.count, 'changed file'), sub: _lines(widget.pull.added, widget.pull.removed)),
      body: ListView(
        padding: EdgeInsets.only(top: 6, bottom: 28 + MediaQuery.paddingOf(context).bottom),
        children: [
          if (files == null)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: side),
              child: Nothing(problem: _read.problem, onAgain: _read.load),
            ),
          for (final file in files ?? const <Patch>[])
            GitRow(
              mark: Icon(
                switch (file.status) {
                  'added' => Icons.add_rounded,
                  'removed' => Icons.remove_rounded,
                  'renamed' => Icons.drive_file_rename_outline_rounded,
                  _ => Icons.edit_outlined,
                },
                size: 20,
                color: muted,
                semanticLabel: file.status,
              ),
              title: _change(file).name,
              about: _change(file).folder.isEmpty ? _status(file) : _change(file).folder,
              // A picture has no lines.
              end: file.added + file.removed == 0 ? null : Padding(padding: const EdgeInsets.only(top: 2), child: LineCount(_change(file))),
              onTap: () => Navigator.of(context).push(
                MaterialPageRoute<void>(
                  builder: (_) => PatchScreen(file: file, url: widget.pull.url),
                ),
              ),
            ),
          if (left > 0) quietLine('${count(left, 'more file')} on GitHub.'),
        ],
      ),
    );
  }
}

String _status(Patch file) => switch (file.status) {
  'added' => 'New file',
  'removed' => 'Deleted',
  'renamed' => 'Renamed',
  _ => 'Changed',
};

Change _change(Patch file) => Change.fromJson({'path': file.path, 'added': file.added, 'removed': file.removed});

// One changed file, line by line.
class PatchScreen extends StatelessWidget {
  const PatchScreen({super.key, required this.file, required this.url});
  final Patch file;
  final String url;
  @override
  Widget build(BuildContext context) {
    final change = _change(file);
    return Scaffold(
      appBar: gitBar(context, change.name, sub: change.folder),
      body: ListView(
        padding: EdgeInsets.only(top: 6, bottom: 28 + MediaQuery.paddingOf(context).bottom),
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(side, 0, side, 16),
            child: Row(
              children: [
                Expanded(child: Text(_status(file), style: small)),
                LineCount(change),
              ],
            ),
          ),
          if (file.patch.isEmpty) quietLine('GitHub shows no lines of this file. It may be a picture or a program.') else DiffView(file.patch),
          if (file.cut)
            Padding(
              padding: const EdgeInsets.fromLTRB(side, 8, side, 0),
              child: Align(
                alignment: Alignment.centerLeft,
                child: TextButton(onPressed: () => openLink(context, '$url/files'), child: const Text('See the rest on GitHub')),
              ),
            ),
        ],
      ),
    );
  }
}

// A new pull request: from a branch on GitHub, or from the work in a room.
class PullForm extends StatefulWidget {
  const PullForm({super.key, required this.desk, this.start = const NewPull(), this.uncommitted = 0});
  final Desk desk;
  final NewPull start;
  // Files in the room's folder that are committed on the way.
  final int uncommitted;
  @override
  State<PullForm> createState() => _PullFormState();
}

class _PullFormState extends State<PullForm> with Follows, Sending {
  @override
  Desk get desk => widget.desk;
  // What was written for another branch says nothing about this one.
  late final String _key = '${desk.pc.id}/github/${desk.repo}/pull ${widget.start.room ?? ''} ${widget.start.branch}'.trimRight();
  late final _title = KeptText(desk.pc.app.drafts, '$_key title', first: widget.start.title);
  late final _text = KeptText(desk.pc.app.drafts, _key, first: widget.start.text);
  late String _branch = widget.start.branch;
  late String _base = widget.start.base;
  bool _draft = false;

  String get _into => _base.isEmpty ? page?.overview?.branch ?? '' : _base;

  @override
  void dispose() {
    _title.dispose();
    _text.dispose();
    super.dispose();
  }

  Future<void> _pick(String title, String chosen, ValueChanged<String> onPick) async {
    final branches = page?.overview?.branches ?? const <String>[];
    final next = await showSheet<String>(context, (_) => PickSheet(title: title, options: branches, chosen: chosen));
    if (next != null && mounted) setState(() => onPick(next));
  }

  Future<void> _make() async {
    final nav = Navigator.of(context);
    final (title, text) = (_title.text.trim(), _text.text.trim());
    await send(() async {
      final number = await desk.act({
        'do': 'newPull',
        'title': title,
        'text': text,
        'branch': _branch,
        'base': _into,
        'room': ?widget.start.room,
        'draft': _draft,
      });
      _title.sent(title);
      _text.sent(text);
      if (!mounted) return;
      number == null
          ? nav.pop()
          : unawaited(
              nav.pushReplacement(
                MaterialPageRoute<void>(
                  builder: (_) => PullScreen(desk: desk, number: number),
                ),
              ),
            );
    });
  }

  @override
  Widget build(BuildContext context) {
    final fixed = widget.start.room != null;
    final files = widget.uncommitted;
    return Scaffold(
      appBar: gitBar(context, 'New pull request', sub: desk.name),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(side, 8, side, 24),
        children: [
          WordsBox(name: 'Title', hint: 'What does it change?', text: _title, most: 3, onChanged: (_) => setState(() {})),
          const SizedBox(height: 12),
          WordsBox(name: 'Description', hint: 'What was wrong, and what is different now?', text: _text, lines: 6, most: 16),
          const SizedBox(height: 12),
          Group([
            FormRow(
              lead: rowGlyph(Icons.call_split_rounded),
              title: _branch.isEmpty ? 'Choose a branch' : _branch,
              about: fixed ? 'The branch with the work' : 'The branch with the work, on GitHub',
              end: fixed ? null : chevron,
              onTap: fixed ? null : () => _pick('The branch with the work', _branch, (next) => _branch = next),
            ),
            FormRow(
              lead: rowGlyph(Icons.merge_rounded),
              title: 'Into $_into',
              about: 'Where it goes when you merge it',
              end: chevron,
              onTap: () => _pick('Where it goes', _into, (next) => _base = next),
            ),
            SwitchRow(
              icon: Icons.edit_outlined,
              title: 'Draft',
              about: _draft ? 'On. It can\'t be merged yet.' : 'Off. It is ready to look at.',
              on: _draft,
              onChanged: (on) => setState(() => _draft = on),
            ),
          ]),
          if (_branch.isNotEmpty && _branch == _into)
            const Padding(
              padding: EdgeInsets.fromLTRB(2, 12, 2, 0),
              child: Text('Both are the same branch. A pull request needs a branch of its own.', style: TextStyle(color: askColor, fontSize: 14, height: 1.45)),
            ),
          if (fixed)
            Padding(
              padding: const EdgeInsets.fromLTRB(2, 12, 2, 0),
              child: Text(
                [
                  if (files == 1) '1 file isn\'t committed yet, so it is committed first.',
                  if (files > 1) '$files files aren\'t committed yet, so they are committed first.',
                  '${desk.pc.name} brings the branch to GitHub.',
                ].join(' '),
                style: small,
              ),
            ),
        ],
      ),
      bottomNavigationBar: Foot(
        FilledButton(
          onPressed: sending || _title.text.trim().isEmpty || _branch.isEmpty || _into.isEmpty || _branch == _into ? null : _make,
          child: Text(sending ? 'Making it' : 'Make pull request'),
        ),
      ),
    );
  }
}
