import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../desk.dart';
import '../form.dart';
import '../github.dart';
import '../models.dart';
import '../state.dart';
import '../ui.dart';
import '../widgets.dart';
import 'github.dart';
import 'github_connect.dart';
import 'github_issue.dart';
import 'github_parts.dart';
import 'github_pull.dart';

// What GitHub has to do with a room: the issue it works on, its branch, and the pull request with its work.
class RoomGitHub extends StatefulWidget {
  const RoomGitHub({super.key, required this.pc, required this.room, required this.repo, required this.onWords, required this.onChanged});
  final Pc pc;
  final RoomDetail room;
  final String repo;
  // Puts words into the message box of the room, to look over and send.
  final ValueChanged<String> onWords;
  // Reads the room again, when it may belong to another project now.
  final Future<void> Function() onChanged;
  @override
  State<RoomGitHub> createState() => _RoomGitHubState();
}

class _RoomGitHubState extends State<RoomGitHub> with Follows, Sending {
  @override
  late final Desk desk = widget.pc.desk(widget.repo);
  late final _read = Read<Beside?>(() async {
    final found = await widget.pc.line.github('/rooms/${Uri.encodeComponent(widget.room.id)}/github');
    return found is Map ? Beside.fromJson(Map<String, dynamic>.from(found)) : null;
  })..addListener(() => setState(() {}));

  @override
  void initState() {
    super.initState();
    _read.load();
  }

  @override
  void didUpdateWidget(RoomGitHub old) {
    super.didUpdateWidget(old);
    // The agents are done, so there may be something to make a pull request from.
    if (old.room.busy && !widget.room.busy) _read.load();
  }

  @override
  void dispose() {
    _read.dispose();
    super.dispose();
  }

  // It is read again when its issue or its pull request stands differently in the lists.
  @override
  void changed() {
    super.changed();
    final view = page?.overview;
    final beside = _read.value;
    if (view == null || beside == null && _read.problem == null) return;
    _read.compare(
      [
        for (final issue in view.issues)
          if (issue.number == beside?.issue?.number) issue.mark,
        for (final pull in view.pulls)
          if (pull.number == beside?.pull?.number || pull.branch == beside?.branch) pull.mark,
      ].join('/'),
    );
  }

  Future<void> _follow() => send(() async {
    await widget.pc.line.github('/github/follow', {'repo': widget.repo});
    await widget.pc.askProjects();
    await Future.wait([_read.load(), desk.load()]);
  });

  Future<void> _disconnect() => send(() async {
    await widget.pc.line.github(roomPath(widget.room, 'connect'), {'repo': null});
    await widget.onChanged();
  });

  // The folder is there now, so there are a branch and maybe work for a pull request.
  Future<void> _sent() async {
    if (mounted) await Future.wait([_read.load(), desk.load()]);
  }

  Future<void> _make(Beside beside) async {
    final nav = Navigator.of(context);
    await send(() async {
      final start = await widget.pc.line.github('/rooms/${Uri.encodeComponent(widget.room.id)}/github/pull');
      if (!mounted) return;
      unawaited(
        nav
            .push(
              MaterialPageRoute<void>(
                builder: (_) => PullForm(desk: desk, start: NewPull.fromJson(Map<String, dynamic>.from(start as Map)), uncommitted: beside.uncommitted),
              ),
            )
            .then((_) => mounted ? _read.load() : null),
      );
    });
  }

  // The room works on the issue that is chosen, and its words go into the message box.
  Future<void> _choose(Beside beside) async {
    final names = [for (final issue in beside.open) '#${issue.number} ${issue.title}'];
    final now = beside.open.indexWhere((issue) => issue.number == beside.issue?.number);
    final name = await showSheet<String>(
      context,
      (_) => PickSheet(
        title: 'Choose an issue',
        about: 'It goes into your message, where you can change it before you send it.',
        options: names,
        chosen: now < 0 ? '' : names[now],
        icon: Icons.adjust_rounded,
      ),
    );
    if (name == null || !mounted) return;
    await send(() async {
      final brief = await widget.pc.line.github('/rooms/${Uri.encodeComponent(widget.room.id)}/github/issue', {
        'number': beside.open[names.indexOf(name)].number,
      });
      if (!mounted) return;
      unawaited(_read.load());
      if (brief is Map) widget.onWords(Brief.fromJson(Map<String, dynamic>.from(brief)).goal);
    });
  }

  Future<void> _merge(Pull pull) async {
    final merge = await askMerge(context, desk, pull, ways: _read.value?.ways);
    if (merge == null || !mounted || !await send(() => desk.act(merge))) return;
    say('Merged into ${pull.base}.');
    if (mounted) await _read.load();
  }

  @override
  Widget build(BuildContext context) {
    final beside = _read.value;
    final issue = beside?.issue;
    final pull = beside?.pull;
    final branch = beside?.branch;
    final may = beside?.ways?.isNotEmpty ?? page?.mayWrite ?? false;
    final busy = widget.room.busy;
    final button = beside == null || !beside.followed
        ? null
        : beside.empty
        ? FilledButton(
            onPressed: sending ? null : () => openCreate(context, widget.pc, room: widget.room, into: beside.repo, onMade: _sent),
            child: const Text('Send this folder to GitHub'),
          )
        : pull != null && pull.open
        ? may && !pull.draft && pull.fit != 'conflicts'
              ? FilledButton(
                  onPressed: sending ? null : () => _merge(pull),
                  child: Text('Merge into ${pull.base}', maxLines: 1, overflow: TextOverflow.ellipsis),
                )
              : null
        : beside.canMake
        ? FilledButton(
            onPressed: sending || busy ? null : () => _make(beside),
            child: Text(busy ? 'Pull request when the agents are done' : 'Make a pull request'),
          )
        : null;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Semantics(
          button: true,
          child: InkWell(onTap: beside?.followed ?? false ? () => openProject(context, desk) : null, child: RoomPartTitle(desk.name)),
        ),
        if (beside == null)
          _read.problem == null ? const Text('Asking GitHub', style: small) : Note(text: _read.problem!, action: 'Try again', onAction: _read.load)
        else ...[
          // What is below may be old. While the PC is off, the page says so already.
          if (_read.problem != null && widget.pc.link == Link.connected)
            Padding(
              padding: const EdgeInsets.only(bottom: 12),
              child: Note(text: _read.problem!, action: 'Try again', onAction: _read.load),
            ),
          Group([
            if (!beside.followed)
              FormRow(
                lead: sending ? const Ring(size: 18) : rowGlyph(Icons.add_rounded),
                title: 'Follow this project',
                about: 'Then its issues and pull requests are here too',
                end: chevron,
                onTap: sending ? null : _follow,
              ),
            if (issue != null)
              FormRow(
                lead: Icon(issue.open ? Icons.adjust_rounded : Icons.check_circle_outline_rounded, size: 22, color: issue.open ? liveColor : muted),
                title: issue.title,
                about: 'Issue ${issue.number}${issue.open ? ' by ${issue.by}' : ', closed'}',
                end: chevron,
                onTap: () => openIssue(context, desk, issue.number),
              ),
            if (beside.followed && beside.open.isNotEmpty)
              FormRow(
                lead: sending ? const Ring(size: 18) : rowGlyph(issue == null ? Icons.adjust_rounded : Icons.swap_horiz_rounded),
                title: issue == null ? 'Choose an issue' : 'Message about an issue',
                about: count(beside.open.length, 'open issue'),
                end: chevron,
                onTap: sending ? null : () => _choose(beside),
              ),
            if (branch != null)
              FormRow(
                lead: rowGlyph(Icons.call_split_rounded),
                title: branch,
                about: beside.uncommitted == 0
                    ? 'The branch of this work'
                    : '${count(beside.uncommitted, 'file')} ${beside.uncommitted == 1 ? 'isn\'t' : 'aren\'t'} committed yet',
              ),
            if (pull != null)
              FormRow(
                lead: Icon(Icons.merge_rounded, size: 22, color: pull.open && !pull.draft ? liveColor : muted),
                title: pull.title,
                about: _about(pull),
                end: chevron,
                onTap: () => openPull(context, desk, pull.number),
              ),
            if (beside.followed && issue == null && branch == null && pull == null)
              FormRow(
                lead: rowGlyph(Icons.code_rounded),
                title: 'Open ${desk.name}',
                about: beside.empty ? 'It is still empty' : 'Its issues, pull requests and releases',
                end: chevron,
                onTap: () => openProject(context, desk),
              ),
            if (beside.byHand)
              FormRow(
                lead: sending ? const Ring(size: 18) : rowGlyph(Icons.link_off_rounded),
                title: 'Disconnect this room',
                about: 'Nothing changes on GitHub',
                onTap: sending ? null : _disconnect,
              ),
          ]),
        ],
        if (button != null) ...[const SizedBox(height: 12), button],
      ],
    );
  }

  static String _about(Pull pull) => [
    'Pull request ${pull.number}',
    if (pull.merged)
      'merged'
    else if (!pull.open)
      'closed'
    else ...[
      ?switch (pull.checks) {
        'passed' => 'checks passed',
        'failed' => 'a check failed',
        'running' => 'checks are running',
        _ => null,
      },
      if (pull.fit == 'conflicts') 'conflicts with ${pull.base}',
      if (pull.fit == 'clean') 'no conflicts',
    ],
  ].join(', ');
}
