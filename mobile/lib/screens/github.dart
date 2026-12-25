import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../desk.dart';
import '../form.dart';
import '../github.dart';
import '../models.dart';
import '../state.dart';
import '../ui.dart';
import '../widgets.dart';
import 'github_connect.dart';
import 'github_find.dart';
import 'github_issue.dart';
import 'github_parts.dart';
import 'github_pull.dart';
import 'github_release.dart';
import 'github_sort.dart';

// What an alert about GitHub opens.
Widget gitScreen(AppState app, Desk desk, {int? number, bool pull = false}) => number == null
    ? ProjectScreen(desk: desk)
    : pull
    ? PullScreen(desk: desk, number: number)
    : IssueScreen(desk: desk, number: number);

void openProject(BuildContext context, Desk desk) => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => ProjectScreen(desk: desk)));

// How much is open in a project, in a few words.
String projectAbout(Pc pc, ProjectLine project) {
  if (pc.state == Link.offline) return '${pc.name} is offline';
  final issues = project.issues;
  if (issues == null) return project.problem ?? 'Asking GitHub';
  final pulls = project.pulls ?? 0;
  return [issues == 0 ? 'No open issues' : count(issues, 'open issue'), if (pulls > 0) count(pulls, 'pull request')].join(', ');
}

// A project on the first page.
class ProjectRow extends StatelessWidget {
  const ProjectRow(this.pc, this.project, {super.key});
  final Pc pc;
  final ProjectLine project;
  @override
  Widget build(BuildContext context) => _Row(
    icon: Icons.code_rounded,
    title: project.name,
    about: projectAbout(pc, project),
    end: project.news == 0
        ? null
        : Text(
            '${project.news} new',
            style: const TextStyle(color: textColor, fontSize: 13.5, fontWeight: FontWeight.w600),
          ),
    onTap: () => openProject(context, pc.desk(project.repo)),
  );
}

class AddProjectRow extends StatelessWidget {
  const AddProjectRow(this.app, {super.key});
  final AppState app;
  @override
  Widget build(BuildContext context) => _Row(
    icon: Icons.add_rounded,
    title: 'Add a project',
    about: 'Its issues, pull requests and releases',
    onTap: () => showSheet<void>(context, (_) => ProjectSheet(pcs: app.gitPcs)),
  );
}

class _Row extends StatelessWidget {
  const _Row({required this.icon, required this.title, required this.about, this.end, required this.onTap});
  final IconData icon;
  final String title;
  final String about;
  final Widget? end;
  final VoidCallback onTap;
  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    child: InkWell(
      onTap: onTap,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: side, vertical: 11),
        child: Row(
          children: [
            Container(
              width: 36,
              height: 36,
              alignment: Alignment.center,
              decoration: const BoxDecoration(color: card, shape: BoxShape.circle),
              child: Icon(icon, size: 18, color: muted),
            ),
            const SizedBox(width: 14),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(color: textColor, fontWeight: FontWeight.w500, fontSize: 16, letterSpacing: -0.2),
                  ),
                  const SizedBox(height: 2),
                  Text(
                    about,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(color: muted, fontSize: 14, height: 1.4),
                  ),
                ],
              ),
            ),
            if (end != null) ...[const SizedBox(width: 12), end!],
          ],
        ),
      ),
    ),
  );
}

// All projects of all PCs, and a way to add another.
class GitHubScreen extends StatelessWidget {
  const GitHubScreen({super.key, required this.app});
  final AppState app;
  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: app,
    builder: (context, _) => Scaffold(
      appBar: gitBar(context, 'GitHub', sub: count(app.projects.length, 'project')),
      body: RefreshIndicator(
        color: ink,
        backgroundColor: paper,
        onRefresh: app.refresh,
        child: ListView(
          physics: const AlwaysScrollableScrollPhysics(),
          padding: EdgeInsets.only(top: 6, bottom: 28 + MediaQuery.paddingOf(context).bottom),
          children: [
            for (final (pc, project) in app.projects) ProjectRow(pc, project),
            if (app.gitPcs.isNotEmpty) AddProjectRow(app) else quietLine('To add a project, a PC that is connected needs GitHub\'s program, gh.'),
          ],
        ),
      ),
    ),
  );
}

// Adds a project: one of the user's own, or any other by its name or address. With a room it is the project that the room
// works on, and the ones that are here already come first.
class ProjectSheet extends StatefulWidget {
  const ProjectSheet({super.key, required this.pcs, this.room});
  final List<Pc> pcs;
  final RoomDetail? room;
  @override
  State<ProjectSheet> createState() => _ProjectSheetState();
}

class _ProjectSheetState extends State<ProjectSheet> {
  final _text = TextEditingController();
  late Pc _pc = widget.pcs.first;
  final Map<Pc, Read<List<ProjectChoice>>> _all = {};
  String? _adding;
  String? _problem;

  Read<List<ProjectChoice>> get _choices => _all.putIfAbsent(_pc, () {
    final pc = _pc;
    return Read(() async {
        final rows = await pc.line.github('/github/choices');
        return [
          for (final row in rows is List ? rows : const <dynamic>[])
            if (row is Map) ProjectChoice.fromJson(Map<String, dynamic>.from(row)),
        ];
      })
      ..addListener(() => setState(() {}))
      ..load();
  });

  @override
  void dispose() {
    for (final read in _all.values) {
      read.dispose();
    }
    _text.dispose();
    super.dispose();
  }

  Future<void> _add(String repo) async {
    if (_adding != null) return;
    final nav = Navigator.of(context);
    final (pc, room) = (_pc, widget.room);
    setState(() {
      _adding = repo;
      _problem = null;
    });
    try {
      final answer = await pc.line.github(room == null ? '/github/follow' : roomPath(room, 'connect'), {'repo': repo});
      await pc.askProjects();
      if (!mounted) return;
      if (room != null) return nav.pop(repo);
      nav.pop();
      nav.push(MaterialPageRoute<void>(builder: (_) => ProjectScreen(desk: pc.desk(answer is Map ? '${answer['repo']}' : repo))));
    } on ApiError catch (err) {
      if (mounted) setState(() => _problem = err.message);
    } finally {
      if (mounted) setState(() => _adding = null);
    }
  }

  @override
  Widget build(BuildContext context) {
    final (pcs, room) = (widget.pcs, widget.room);
    final read = _choices;
    final words = _text.text.trim();
    final here = [
      if (room != null)
        for (final project in _pc.projects)
          if (project.repo.toLowerCase().contains(words.toLowerCase())) project,
    ];
    final known = {for (final project in room == null ? _pc.app.projects.map((one) => one.$2) : _pc.projects) project.repo.toLowerCase()};
    final shown = [
      for (final choice in read.value ?? const <ProjectChoice>[])
        if (!known.contains(choice.repo.toLowerCase()) && choice.repo.toLowerCase().contains(words.toLowerCase())) choice,
    ];
    // A name with its owner, or an address, needn't be in the list.
    final typed = words.contains('/') && ![...shown.map((one) => one.repo), ...here.map((one) => one.repo)].any((repo) => sameRepo(repo, words));
    FormRow row(String repo, String title, String about, IconData icon) =>
        FormRow(lead: _adding == repo ? const Ring(size: 18) : rowGlyph(icon), title: title, about: about, onTap: _adding == null ? () => _add(repo) : null);
    final rows = [
      for (final project in here) row(project.repo, project.name, projectAbout(_pc, project), Icons.code_rounded),
      for (final choice in shown.take(60))
        row(
          choice.repo,
          shortRepo(choice.repo),
          choice.about.isEmpty ? choice.repo : choice.about,
          choice.private ? Icons.lock_outline_rounded : Icons.code_rounded,
        ),
    ];
    return Sheet(
      title: room == null ? 'Add a project' : 'Connect to GitHub',
      about: room == null
          ? 'Its issues, pull requests and releases come here through ${_pc.name}.'
          : 'Choose the project that ${room.name} works on. Nothing changes on GitHub.',
      slivers: [
        if (pcs.length > 1) ...[
          Sheet.part(
            Segments(
              [for (final pc in pcs) pc.name],
              pcs.indexOf(_pc),
              (i) => setState(() {
                _pc = pcs[i];
                _problem = null;
              }),
              sheet: true,
            ),
          ),
          Sheet.part(const SizedBox(height: 12)),
        ],
        Sheet.part(
          WordsBox(
            name: 'Find or type',
            hint: 'owner/project or its address',
            problem: _problem ?? '',
            text: _text,
            code: true,
            sheet: true,
            onChanged: (_) => setState(() => _problem = null),
            onDone: typed ? () => _add(words) : null,
          ),
        ),
        Sheet.part(const SizedBox(height: 12)),
        if (typed) ...[
          Sheet.part(
            Group([
              row(words, room == null ? 'Add $words' : 'Connect to $words', 'Any project on GitHub that ${_pc.name} can see', Icons.add_rounded),
            ], sheet: true),
          ),
          Sheet.part(const SizedBox(height: 12)),
        ],
        if (room == null && words.isEmpty && _pc.creates) ...[
          Sheet.part(
            Group([
              FormRow(
                lead: rowGlyph(Icons.add_rounded),
                title: 'Create a new repository',
                about: 'It starts with a README',
                end: chevron,
                onTap: () {
                  final (nav, pc) = (Navigator.of(context), _pc);
                  nav.pop();
                  openCreate(nav.context, pc);
                },
              ),
            ], sheet: true),
          ),
          Sheet.part(const SizedBox(height: 12)),
        ],
        if (rows.isNotEmpty) Sheet.part(Group(rows, sheet: true)),
        if (read.value == null)
          Sheet.part(Nothing(problem: read.problem, onAgain: read.load))
        else if (rows.isEmpty && !typed)
          Sheet.part(
            Text(words.isEmpty ? 'All your projects are here already. Type the name of another one.' : 'None of your projects has this name.', style: small),
          ),
      ],
    );
  }
}

// One project: its issues, pull requests and releases.
class ProjectScreen extends StatefulWidget {
  const ProjectScreen({super.key, required this.desk, this.part = 0});
  final Desk desk;
  final int part;
  @override
  State<ProjectScreen> createState() => _ProjectScreenState();
}

class _ProjectScreenState extends State<ProjectScreen> with Follows, Sending {
  @override
  Desk get desk => widget.desk;
  late int _part = widget.part;
  bool _telling = false;

  @override
  void initState() {
    super.initState();
    _seen();
  }

  @override
  void dispose() {
    // What came in while an issue was open over the page.
    if ((page?.news ?? 0) > 0 && desk.pc.remote != null) desk.tell({'do': 'seen'});
    super.dispose();
  }

  // Tells the PC that the user looked, so its news are no news any more.
  Future<void> _seen() async {
    if (_telling || desk.pc.remote == null) return;
    _telling = true;
    await desk.tell({'do': 'seen'});
    _telling = false;
  }

  @override
  void changed() {
    super.changed();
    // More came in while the page was open.
    if ((page?.news ?? 0) > 0 && mounted && (ModalRoute.of(context)?.isCurrent ?? false)) _seen();
  }

  Future<void> _refresh() async {
    try {
      await desk.refresh();
    } catch (err) {
      if (mounted) showProblem(context, err);
    }
  }

  void _add() {
    if (_part == 2) {
      if (page?.release != null) return openReleaseForm(context, desk);
      send(() async {
        await desk.act({'do': 'keepRelease', 'release': null});
        if (mounted) openReleaseForm(context, desk);
      });
      return;
    }
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (_) => _part == 0 ? IssueForm(desk: desk) : PullForm(desk: desk),
      ),
    );
  }

  Future<void> _remove() async {
    final nav = Navigator.of(context);
    final yes = await sure(
      context,
      title: 'Remove ${desk.name} from the app?',
      about: 'Nothing on GitHub changes. Replies and a release that wait on ${desk.pc.name} go away. You can add the project again.',
      yes: 'Remove',
    );
    if (!yes || !mounted) return;
    if (await send(() async {
      await desk.act({'do': 'unfollow'});
      await desk.pc.askProjects();
    })) {
      nav.pop();
    }
  }

  Future<void> _sort() async {
    if (page!.writers.isEmpty) return showProblem(context, noWriter(desk.pc));
    final agent = await askSort(context, desk);
    if (agent != null && mounted) await send(() => desk.act({'do': 'sort', 'agent': agent}));
  }

  @override
  Widget build(BuildContext context) {
    final page = this.page;
    final view = page?.overview;
    final issues = page?.issues;
    final pulls = page?.pulls;
    const width = 42.0;
    return Scaffold(
      appBar: gitBar(
        context,
        page?.name ?? desk.name,
        sub: desk.pc.state == Link.offline ? '${desk.pc.name} is offline' : 'Through ${desk.pc.name}',
        actions: [
          if (_part < 2)
            BarButton(
              Icons.search_rounded,
              'Search',
              view == null
                  ? null
                  : () => Navigator.of(context).push(
                      MaterialPageRoute<void>(
                        builder: (_) => FindScreen(desk: desk, pulls: _part == 1),
                      ),
                    ),
              width: width,
            ),
          // Anyone may report an issue. The rest is for those who may write in the project.
          if (view != null && (_part == 0 || view.mayWrite))
            BarButton(Icons.add_rounded, const ['New issue', 'New pull request', 'New release'][_part], sending ? null : _add, width: width),
          BarMenu(
            {if (view != null && view.url.isNotEmpty) 'Open on GitHub': () => openLink(context, view.url), if (page != null) 'Remove from the app': _remove},
            on: !sending,
            width: width,
          ),
        ],
        below: Segments(
          ['Issues${issues == null ? '' : ' $issues'}', 'Pull requests${pulls == null ? '' : ' $pulls'}', 'Releases'],
          _part,
          (part) => setState(() => _part = part),
        ),
      ),
      body: RefreshIndicator(
        color: ink,
        backgroundColor: paper,
        onRefresh: _refresh,
        child: ListView(
          key: PageStorageKey(_part),
          physics: const AlwaysScrollableScrollPhysics(),
          padding: EdgeInsets.only(top: 4, bottom: 40 + MediaQuery.paddingOf(context).bottom),
          children: [
            if (desk.problem != null || page?.problem != null)
              Padding(
                padding: const EdgeInsets.fromLTRB(side, 0, side, 10),
                child: Note(text: desk.problem ?? page!.problem!, action: 'Try again', onAction: desk.problem != null ? desk.load : _refresh),
              ),
            if (view != null)
              ...switch (_part) {
                0 => _issues(page!, view),
                1 => _pulls(view),
                _ => _releases(page!, view),
              }
            else if (desk.problem == null && page?.problem == null)
              const Padding(
                padding: EdgeInsets.all(36),
                child: Center(child: Ring(size: 24)),
              ),
          ],
        ),
      ),
    );
  }

  Widget _padded(Widget child, [double bottom = 8]) => Padding(padding: EdgeInsets.fromLTRB(side, 0, side, bottom), child: child);

  Widget _more(String text, {required bool pulls}) => Align(
    alignment: Alignment.centerLeft,
    child: Padding(
      padding: const EdgeInsets.only(left: 6, top: 4),
      child: TextButton(
        onPressed: () => Navigator.of(context).push(
          MaterialPageRoute<void>(
            builder: (_) => FindScreen(desk: desk, pulls: pulls, which: 1),
          ),
        ),
        child: Text(text),
      ),
    ),
  );

  List<Widget> _issues(Project page, RepoView view) => [
    if (page.mayWrite && (view.issues.isNotEmpty || page.sort != null)) _padded(Group([_sorting(page)])),
    for (final issue in view.issues) issueRow(issue, () => openIssue(context, desk, issue.number)),
    if (view.issues.isEmpty) quietLine('No open issues.'),
    if (view.issueCount > view.issues.length) quietLine('These are the newest ${view.issues.length} of ${view.issueCount}. Search finds the others.'),
    _more('Closed issues', pulls: false),
  ];

  // The row above the issues: an agent can sort them, is doing it, or did it.
  Widget _sorting(Project page) {
    final sort = page.sort;
    final writer = page.writers.firstOrNull;
    if (desk.job('sort')) {
      return FormRow(
        lead: const Ring(size: 20),
        title: 'An agent is reading the issues',
        about: 'It takes a few minutes. You can close the app.',
        end: TextButton(onPressed: sending ? null : () => send(() => desk.act({'do': 'stop', 'job': 'sort'})), child: const Text('Stop')),
      );
    }
    if (sort != null) {
      final ticked = sort.rows.where((guess) => guess.on).length;
      return FormRow(
        lead: desk.job('apply') ? const Ring(size: 20) : MarkTile(sort.by),
        title: '${agentName(sort.by)} read ${count(sort.read, 'issue')}',
        about: desk.job('apply') ? 'Changing GitHub now, $ticked to go' : 'Its labels, duplicates and replies wait for you',
        warn: page.failed['apply'] ?? '',
        end: chevron,
        onTap: () => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => SortScreen(desk: desk))),
      );
    }
    return FormRow(
      lead: writer == null ? rowGlyph(Icons.auto_awesome_outlined) : MarkTile(writer),
      title: 'Sort with an agent',
      about: writer == null ? noWriter(desk.pc) : 'Labels, duplicates and replies for you to check',
      warn: page.failed['sort'] ?? '',
      end: chevron,
      onTap: sending ? null : _sort,
    );
  }

  List<Widget> _pulls(RepoView view) => [
    for (final pull in view.pulls) pullRow(pull, () => openPull(context, desk, pull.number)),
    if (view.pulls.isEmpty) quietLine('No open pull requests.'),
    if (view.pullCount > view.pulls.length) quietLine('These are the newest ${view.pulls.length} of ${view.pullCount}. Search finds the others.'),
    _more('Closed pull requests', pulls: true),
  ];

  List<Widget> _releases(Project page, RepoView view) => [
    if (page.release != null) _padded(WaitingRelease(desk: desk), 10),
    for (final release in view.releases) releaseRow(release, () => openRelease(context, desk, release)),
    if (view.releases.isEmpty) quietLine('No releases yet.'),
  ];
}
