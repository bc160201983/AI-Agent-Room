import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../desk.dart';
import '../form.dart';
import '../github.dart';
import '../ui.dart';
import 'github_issue.dart';
import 'github_parts.dart';
import 'github_pull.dart';

const _which = ['open', 'closed', 'all'];

// Finds issues or pull requests by their words. The open ones are here already. GitHub is asked for the others.
class FindScreen extends StatefulWidget {
  const FindScreen({super.key, required this.desk, required this.pulls, this.which = 0});
  final Desk desk;
  final bool pulls;
  final int which;
  @override
  State<FindScreen> createState() => _FindScreenState();
}

class _FindScreenState extends State<FindScreen> with Follows {
  @override
  Desk get desk => widget.desk;
  final _text = TextEditingController();
  late int _at = widget.which;
  Timer? _soon;
  // What GitHub was asked for last, and what it found.
  int _asked = 0;
  List<IssueLine>? _issues;
  List<PullLine>? _pulls;
  String? _problem;

  String get _words => _text.text.trim();

  // All open ones are in the project's page, unless there are very many.
  bool get _here {
    final view = page?.overview;
    if (_at > 0 || view == null) return false;
    return widget.pulls ? view.pullCount <= view.pulls.length : view.issueCount <= view.issues.length;
  }

  @override
  void initState() {
    super.initState();
    _ask();
  }

  @override
  void dispose() {
    _soon?.cancel();
    _text.dispose();
    super.dispose();
  }

  Future<void> _ask() async {
    _soon?.cancel();
    final asked = ++_asked;
    setState(() {
      _issues = _pulls = null;
      _problem = null;
    });
    if (_here) return;
    try {
      final (issues, pulls) = widget.pulls ? (null, await desk.findPulls(_words, _which[_at])) : (await desk.findIssues(_words, _which[_at]), null);
      if (mounted && asked == _asked) {
        setState(() {
          _issues = issues;
          _pulls = pulls;
        });
      }
    } catch (err) {
      if (mounted && asked == _asked) setState(() => _problem = '$err');
    }
  }

  // GitHub isn't asked for every letter.
  void _typed() {
    _soon?.cancel();
    if (_here) return setState(() {});
    _soon = Timer(const Duration(milliseconds: 700), _ask);
  }

  @override
  Widget build(BuildContext context) {
    final view = page?.overview;
    final words = _words.toLowerCase().split(RegExp(r'\s+'));
    bool fits(int number, String title, String by) => words.every((word) => '#$number $title $by'.toLowerCase().contains(word));
    final rows = widget.pulls
        ? [
            for (final pull in _here ? view!.pulls : _pulls ?? const <PullLine>[])
              if (!_here || fits(pull.number, pull.title, pull.by)) pullRow(pull, () => openPull(context, desk, pull.number)),
          ]
        : [
            for (final issue in _here ? view!.issues : _issues ?? const <IssueLine>[])
              if (!_here || fits(issue.number, issue.title, issue.by)) issueRow(issue, () => openIssue(context, desk, issue.number)),
          ];
    final done = _here || _issues != null || _pulls != null;
    return Scaffold(
      appBar: gitBar(
        context,
        '',
        field: TextField(
          controller: _text,
          autofocus: true,
          textInputAction: TextInputAction.search,
          onChanged: (_) => _typed(),
          onSubmitted: (_) => _ask(),
          style: const TextStyle(color: textColor, fontSize: 17, letterSpacing: -0.2),
          decoration: InputDecoration(
            hintText: widget.pulls ? 'Find a pull request' : 'Find an issue',
            hintStyle: const TextStyle(color: muted, fontSize: 17),
            isCollapsed: true,
            filled: false,
            border: InputBorder.none,
            enabledBorder: InputBorder.none,
            focusedBorder: InputBorder.none,
          ),
        ),
        actions: [
          BarButton(Icons.close_rounded, 'Clear', () {
            _text.clear();
            _ask();
          }, size: 22),
        ],
        below: Segments(const ['Open', 'Closed', 'All'], _at, (at) {
          _at = at;
          _ask();
        }),
      ),
      body: ListView(
        keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
        padding: EdgeInsets.only(top: 4, bottom: 40 + MediaQuery.paddingOf(context).bottom),
        children: [
          if (!done)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: side),
              child: Nothing(problem: _problem, onAgain: _ask),
            ),
          ...rows,
          if (done && rows.isEmpty) quietLine(_words.isEmpty ? 'There are none.' : 'Nothing found.'),
        ],
      ),
    );
  }
}
