import 'dart:convert';
import 'dart:math' show max, min;

import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../drafts.dart';
import '../form.dart';
import '../github.dart';
import '../models.dart';
import '../state.dart';
import '../ui.dart';
import '../widgets.dart';
import 'new_sheets.dart';
import 'room.dart';

void openNewScreen(BuildContext context, AppState app) =>
    Navigator.of(context).push(MaterialPageRoute<void>(fullscreenDialog: true, builder: (_) => NewPage(app: app)));

const _short = {
  'low': 'Asks you before every command.',
  'medium': 'Runs your tests and builds by itself.',
  'high': 'Asks only before risky commands.',
  'full': 'Runs every command without asking.',
};

// "Fix the cart total" becomes "workstream/fix-the-cart-total", the way the PC names it.
String suggestedBranch(String goal) {
  var slug = goal.trim().split('\n').first.toLowerCase().replaceAll(RegExp('[^a-z0-9]+'), '-').replaceAll(RegExp(r'^-+|-+$'), '');
  if (slug.length > 40) {
    slug = slug.substring(0, 40);
    // Only whole words.
    final end = slug.lastIndexOf('-');
    if (end > 0) slug = slug.substring(0, end);
  }
  return 'workstream/${slug.isEmpty ? 'work' : slug}';
}

// What is said about an agent whose plan is nearly used up.
String planWarning(Limits? limits, String agent) {
  final close = [
    for (final limit in limits?.list ?? const <PlanLimit>[])
      if (limit.agent == agent && limit.percent >= 80) limit,
  ]..sort((a, b) => b.percent - a.percent);
  if (close.isEmpty) return '';
  final limit = close.first;
  final part = switch (limit.name) {
    'Week' => 'its week',
    '5 hours' => 'its 5 hours',
    final name => 'its plan ($name)',
  };
  return limit.percent >= 100 ? 'All of $part is used' : '${limit.percent}% of $part is used';
}

// What was chosen for one PC. Another PC has other folders and agents.
class _Form {
  bool asked = false;
  NewChoices? choices;
  // Why this PC can't say what it has.
  String? problem;
  bool old = false;

  String? folder;
  FolderInfo? git;
  String? folderProblem;

  Pick? orchestrator;
  final Map<String, Pick> picks = {};
  final Set<String> on = {};
  // Until the agents are touched, the orchestrator's own agent does the tasks, with the same model.
  bool agentsChosen = false;
  // None means that the orchestrator decides.
  int atOnce = 0;
  String branch = 'current';
  // The name follows the goal until another is written.
  String? branchName;
  String level = 'low';
  String check = '';

  String lead = '';
  String judge = '';

  bool get together => (git?.committed ?? false) && (branch != 'current' || git?.branch != null);

  void fill(NewChoices found) {
    choices = found;
    problem = null;
    folder = found.projects.firstOrNull;
    for (final offer in found.agents) {
      picks[offer.agent] = Pick.usual(offer);
    }
    String known(String agent) => picks.containsKey(agent) ? agent : found.agents.firstOrNull?.agent ?? '';
    lead = known(found.lead);
    judge = known(found.judge);
    orchestrator = picks[lead];
    if (lead.isNotEmpty) on.add(lead);
  }

  void setOrchestrator(Pick pick) {
    orchestrator = pick;
    if (agentsChosen) return;
    picks[pick.agent] = pick;
    on
      ..clear()
      ..add(pick.agent);
  }
}

// Starts a workstream or a room on one of the PCs.
class NewPage extends StatefulWidget {
  const NewPage({super.key, required this.app, this.pc, this.brief});
  final AppState app;
  // The issue on GitHub it is for, and the PC that has the project.
  final Pc? pc;
  final Brief? brief;
  @override
  State<NewPage> createState() => _NewPageState();
}

class _NewPageState extends State<NewPage> {
  // The words are kept until they are sent, also when the page closes.
  late final String _draft = _brief == null ? 'new' : 'new ${_brief.repo}#${_brief.number}';
  late final _text = KeptText(widget.app.drafts, _draft, first: _brief?.goal ?? '');
  final _focus = FocusNode();
  final _scroll = ScrollController();
  final Map<String, _Form> _forms = {};
  late final Brief? _brief = widget.brief;
  late Pc? _pc = widget.pc;
  bool _stream = true;
  bool _readOnly = false;
  bool _runCommands = false;
  String _mode = 'lead';
  bool _noGoal = false;
  bool _starting = false;
  // What was asked for last and its name, so that asking again can't make a second room.
  (String, String)? _asked;

  AppState get app => widget.app;
  _Form get _form => _forms[_pc?.id] ?? _Form();

  @override
  void initState() {
    super.initState();
    app.addListener(_look);
    _look();
  }

  @override
  void dispose() {
    app.removeListener(_look);
    _text.dispose();
    _focus.dispose();
    _scroll.dispose();
    super.dispose();
  }

  // Follows the PCs: one can come back, go away or be removed while the page is open.
  void _look() {
    if (!app.pcs.contains(_pc)) {
      _pc =
          app.pcs.where((pc) => pc.state == Link.connected).firstOrNull ??
          app.pcs.where((pc) => pc.state == Link.connecting).firstOrNull ??
          app.pcs.firstOrNull;
    }
    final pc = _pc;
    if (mounted) setState(() {});
    if (pc != null && pc.state == Link.connected && !_forms.putIfAbsent(pc.id, _Form.new).asked) _ask(pc);
  }

  Future<void> _ask(Pc pc) async {
    final form = _forms.putIfAbsent(pc.id, _Form.new);
    setState(() {
      form
        ..asked = true
        ..old = false
        ..problem = null;
    });
    // The same as on the PC's own page: an agent near the end of its plan is marked.
    if (pc.limits == null) pc.askLimits();
    try {
      final found = await pc.remote?.choices();
      if (!mounted) return;
      if (found == null) {
        form.asked = false;
        return;
      }
      setState(() {
        form.fill(found);
        // Another folder than the project's own would be the wrong one.
        if (_brief case final brief?) form.folder = pc == widget.pc ? brief.folder : null;
      });
      _about(pc, form);
    } on ApiError catch (err) {
      if (!mounted) return;
      setState(() {
        form
          ..old = err.status == 404
          ..problem = err.message;
      });
    }
  }

  // Asks what Git says about the chosen folder.
  Future<void> _about(Pc pc, _Form form) async {
    final path = form.folder;
    setState(() {
      form
        ..git = null
        ..folderProblem = null
        ..branch = 'current'
        ..atOnce = 0;
    });
    if (path == null) return;
    try {
      final git = await pc.remote?.folder(path);
      if (!mounted || form.folder != path) return;
      setState(() {
        form.git = git;
        if (_brief != null && (git?.committed ?? false)) {
          form
            ..branch = 'local'
            ..branchName ??= _brief.branch;
        }
      });
    } on ApiError catch (err) {
      if (mounted && form.folder == path) setState(() => form.folderProblem = err.message);
    }
  }

  void _choose(Pc pc) {
    _pc = pc;
    _look();
  }

  void _set(VoidCallback change) => setState(change);

  Map<String, dynamic> _wanted(_Form form, String text) => {
    'workstream': _stream,
    'text': text,
    'folder': ?form.folder,
    if (_brief case final brief?) 'github': {'repo': brief.repo, 'issue': brief.number},
    'readOnly': _readOnly,
    if (_stream) ...{
      'orchestrator': form.orchestrator!.toJson(),
      'agents': [
        for (final offer in form.choices!.agents)
          if (form.on.contains(offer.agent)) form.picks[offer.agent]!.toJson(),
      ],
      // What the page hides for a read only project isn't asked for either.
      if (!_readOnly) ...{
        // A PC with an older version reads this as one at a time.
        'parallel': max(form.atOnce, 1),
        if (form.atOnce > 0) 'fixed': true,
        'check': form.check,
        'autonomy': form.level,
        'branch': {'mode': form.branch, if (form.branch != 'current') 'name': form.branchName ?? suggestedBranch(text)},
      },
    } else ...{
      'mode': _mode,
      'lead': _mode == 'council' ? form.judge : form.lead,
      'runCommands': _runCommands && !_readOnly,
    },
  };

  Future<void> _start(Pc pc, _Form form) async {
    final text = _text.text.trim();
    if (_stream && text.isEmpty) {
      setState(() => _noGoal = true);
      if (_scroll.hasClients) _scroll.animateTo(0, duration: const Duration(milliseconds: 240), curve: Curves.easeOut);
      _focus.requestFocus();
      return;
    }
    if (_stream && form.folder == null) return _pickFolder(pc, form);
    if (_stream && form.on.isEmpty) return showProblem(context, 'Allow at least one agent to take tasks.');
    final wanted = _wanted(form, text);
    final same = jsonEncode([pc.id, wanted]);
    if (_asked?.$1 != same) _asked = (same, newId());
    setState(() => _starting = true);
    final nav = Navigator.of(context);
    final messages = ScaffoldMessenger.of(context);
    try {
      final made = await pc.remote!.make({...wanted, 'request': _asked!.$2});
      _text.sent(text);
      pc.refreshRooms();
      // The next issue starts in the same folder.
      if (_brief != null && _brief.folder == null && form.folder != null) pc.desk(_brief.repo).tell({'do': 'folder', 'path': form.folder});
      if (!mounted) return;
      nav.pushReplacement(
        MaterialPageRoute<void>(
          builder: (_) => RoomScreen(app: app, pc: pc, roomId: made.id, name: made.name),
        ),
      );
      if (made.problem != null) messages.showSnackBar(SnackBar(content: Text(made.problem!)));
    } on ApiError catch (err) {
      if (mounted) showProblem(context, err);
    } finally {
      if (mounted) setState(() => _starting = false);
    }
  }

  void _pickFolder(Pc pc, _Form form) => showSheet(
    context,
    (_) => FolderSheet(
      pc: pc,
      projects: form.choices!.projects,
      chosen: form.folder,
      canSkip: !_stream,
      onPick: (path) {
        if (path == form.folder) return;
        form.folder = path;
        _about(pc, form);
      },
    ),
  );

  @override
  Widget build(BuildContext context) {
    final pc = _pc;
    final form = _form;
    final ready = pc != null && pc.state == Link.connected && (form.choices?.agents.isNotEmpty ?? false);
    final where = pc?.name ?? 'the PC';
    return Scaffold(
      appBar: AppBar(
        toolbarHeight: 60,
        titleSpacing: 2,
        leading: IconButton(
          tooltip: 'Close',
          icon: const Icon(Icons.close_rounded, color: soft),
          onPressed: () => Navigator.maybePop(context),
        ),
        title: _brief == null
            ? const Text('New')
            : Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  const Text('New'),
                  Text(
                    'For issue ${_brief.number} of ${shortRepo(_brief.repo)}',
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(color: muted, fontSize: 13.5, fontWeight: FontWeight.w400, letterSpacing: 0),
                  ),
                ],
              ),
        bottom: PreferredSize(
          preferredSize: const Size.fromHeight(52),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(side, 0, side, 10),
            child: Segments(const ['Workstream', 'Room'], _stream ? 0 : 1, (i) => _set(() => _stream = i == 0)),
          ),
        ),
      ),
      body: ListView(
        controller: _scroll,
        keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
        padding: const EdgeInsets.fromLTRB(side, 8, side, 30),
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(2, 0, 2, 16),
            child: Text(
              _stream ? 'An orchestrator plans the tasks, hands them to your agents and checks the results.' : 'You write to the agents yourself.',
              style: const TextStyle(color: muted, fontSize: 14.5, height: 1.45),
            ),
          ),
          WordsBox(
            name: _stream ? 'Goal' : 'First message',
            hint: _stream ? 'What should be finished, and how will you know it works?' : 'Ask something, or write it later',
            problem: _stream && _noGoal ? 'Write what should be finished first.' : '',
            text: _text,
            focus: _focus,
            lines: _stream ? 3 : 2,
            most: 9,
            onChanged: (text) => _set(() {
              if (text.trim().isNotEmpty) _noGoal = false;
            }),
          ),
          const _Heading('Where it runs'),
          if (app.pcs.length > 1) ...[_Pcs(app.pcs, pc, _choose), const SizedBox(height: 12)],
          if (pc == null)
            const Note(text: 'Pair a PC first.')
          else if (pc.state != Link.connected)
            pc.state == Link.connecting
                ? Text('Connecting to $where', style: rowAbout)
                : Note(
                    text: '$where can\'t be reached now. ${app.pcs.length > 1 ? 'Choose another PC, or turn it on.' : 'Check that it is on.'}',
                    action: 'Try again',
                    onAction: pc.reconnectNow,
                  )
          else if (form.old)
            Note(
              text: 'AI Agent Room on $where is too old for this. Update it there, then start work from here.',
              action: 'Try again',
              onAction: () => _ask(pc),
            )
          else if (form.problem != null)
            Note(text: form.problem!, action: 'Try again', onAction: () => _ask(pc))
          else if (form.choices == null)
            Text('Loading its folders and agents', style: rowAbout)
          else if (form.choices!.agents.isEmpty)
            Note(text: 'No agent is connected on $where. Connect one there, in Settings.', action: 'Try again', onAction: () => _ask(pc))
          else ...[
            Group([
              FormRow(
                lead: rowGlyph(Icons.folder_outlined),
                title: form.folder == null ? (_stream ? 'Choose a folder' : 'No folder') : folderName(form.folder!),
                about: form.folder ?? (_stream ? 'The project the agents work on' : 'Only talk. Agents see no files.'),
                warn: form.folderProblem ?? '',
                end: chevron,
                onTap: () => _pickFolder(pc, form),
              ),
              if (_stream && !_readOnly && form.folder != null && form.folderProblem == null) _branch(form),
            ]),
            ..._stream ? _workstream(pc, form) : _room(pc, form),
          ],
        ],
      ),
      bottomNavigationBar: Container(
        padding: EdgeInsets.fromLTRB(12, 12, 12, 12 + MediaQuery.paddingOf(context).bottom),
        decoration: const BoxDecoration(
          color: card,
          borderRadius: BorderRadius.vertical(top: Radius.circular(26)),
        ),
        child: FilledButton(
          style: FilledButton.styleFrom(
            minimumSize: const Size.fromHeight(54),
            shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(18)),
            textStyle: const TextStyle(fontFamily: 'Inter', fontSize: 16.5, fontWeight: FontWeight.w600, letterSpacing: -0.2),
          ),
          onPressed: ready && !_starting ? () => _start(pc, form) : null,
          child: Text(
            _starting
                ? 'Starting on $where'
                : _stream || _text.text.trim().isNotEmpty
                ? 'Start on $where'
                : 'Make the room on $where',
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
      ),
    );
  }

  Widget _branch(_Form form) {
    final git = form.git;
    final icon = rowGlyph(Icons.call_split_rounded);
    if (git == null) return FormRow(lead: icon, title: 'Branch', about: 'Looking at the folder');
    if (!git.committed) {
      return FormRow(
        lead: icon,
        title: 'No branch',
        about: git.repo ? 'Commit once on the PC to use branches.' : 'This folder isn\'t a Git project, so the work goes straight into it.',
        lines: 4,
      );
    }
    final here = git.branch;
    final name = form.branchName ?? suggestedBranch(_text.text);
    return FormRow(
      lead: icon,
      title: switch (form.branch) {
        'local' => 'New branch',
        'github' => 'New branch on GitHub',
        _ => 'Current branch',
      },
      about: form.branch == 'current' ? here ?? 'What is checked out now' : '$name, from ${here ?? 'what is checked out'}',
      end: chevron,
      onTap: () => showSheet(
        context,
        (_) => BranchSheet(
          git: git,
          mode: form.branch,
          name: name,
          onPick: (mode, written) => _set(() {
            form.branch = mode;
            if (written != name) form.branchName = written;
            if (!form.together) form.atOnce = 0;
          }),
        ),
      ),
    );
  }

  List<Widget> _workstream(Pc pc, _Form form) {
    final choices = form.choices!;
    final orchestrator = form.orchestrator!;
    void models({required String title, required String about, required List<AgentOffer> agents, required Pick pick, required ValueChanged<Pick> onPick}) =>
        showSheet(context, (_) => ModelSheet(title: title, about: about, agents: agents, pick: pick, onPick: (next) => _set(() => onPick(next))));
    return [
      const _Heading('Orchestrator'),
      Group([
        FormRow(
          lead: MarkTile(orchestrator.agent),
          title: agentName(orchestrator.agent),
          about: orchestrator.words,
          warn: planWarning(pc.limits, orchestrator.agent),
          end: chevron,
          onTap: () => models(
            title: 'Orchestrator',
            about: 'Plans the work and checks the results.',
            agents: choices.agents,
            pick: orchestrator,
            onPick: form.setOrchestrator,
          ),
        ),
      ]),
      const _Heading('Agents that can take tasks'),
      Group([
        for (final offer in choices.agents)
          FormRow(
            lead: MarkTile(offer.agent, quiet: !form.on.contains(offer.agent)),
            title: agentName(offer.agent),
            about: form.picks[offer.agent]!.words,
            warn: planWarning(pc.limits, offer.agent),
            end: Semantics(
              label: '${agentName(offer.agent)} can take tasks',
              child: Switch(
                value: form.on.contains(offer.agent),
                onChanged: (on) => _set(() {
                  form.agentsChosen = true;
                  on ? form.on.add(offer.agent) : form.on.remove(offer.agent);
                }),
              ),
            ),
            onTap: () => models(
              title: agentName(offer.agent),
              about: 'Does the tasks it is given.',
              agents: [offer],
              pick: form.picks[offer.agent]!,
              onPick: (next) {
                form
                  ..agentsChosen = true
                  ..picks[offer.agent] = next;
              },
            ),
          ),
        if (!_readOnly)
          FormRow(
            lead: rowGlyph(Icons.groups_outlined),
            title: 'At once',
            about: !form.together
                ? 'One at a time. More needs a Git project with a commit.'
                : form.atOnce == 0
                ? 'The orchestrator decides, up to ${choices.most}'
                : form.atOnce == 1
                ? 'One task after another'
                : 'Each in its own copy',
            lines: 4,
            end: form.together ? Steps(form.atOnce, most: choices.most, onChanged: (n) => _set(() => form.atOnce = n)) : null,
          ),
      ]),
      const _Heading('What they may do'),
      Group([
        _lock(),
        if (!_readOnly) ...[
          FormRow(
            lead: rowGlyph(levelIcon(form.level)),
            title: choices.levels.where((level) => level.id == form.level).firstOrNull?.title ?? 'Autonomy',
            about: _short[form.level] ?? choices.levels.where((level) => level.id == form.level).firstOrNull?.about ?? '',
            end: chevron,
            onTap: () => showSheet(context, (_) => LevelSheet(levels: choices.levels, chosen: form.level, onPick: (level) => _set(() => form.level = level))),
          ),
          FormRow(
            lead: rowGlyph(Icons.fact_check_outlined),
            title: 'Check before work goes in',
            about: form.check.isEmpty ? 'None' : form.check,
            end: chevron,
            onTap: () => showSheet(
              context,
              (_) => CheckSheet(check: form.check, apart: form.git?.committed ?? false, onPick: (check) => _set(() => form.check = check)),
            ),
          ),
        ],
      ]),
    ];
  }

  Widget _lock() => SwitchRow(
    icon: _readOnly ? Icons.lock_outline_rounded : Icons.lock_open_rounded,
    title: 'Read only',
    about: _readOnly ? 'On. Agents can look, but they can\'t change files or run commands.' : 'Off. Agents can change files.',
    on: _readOnly,
    onChanged: (on) => _set(() => _readOnly = on),
  );

  List<Widget> _room(Pc pc, _Form form) {
    final choices = form.choices!;
    String words(String agent) => form.choices!.agents.where((offer) => offer.agent == agent).map((offer) => Pick.usual(offer).words).firstOrNull ?? '';
    FormRow one(String agent, String title, {VoidCallback? onTap}) => FormRow(
      lead: MarkTile(agent),
      title: title,
      about: words(agent),
      warn: planWarning(pc.limits, agent),
      end: onTap == null ? null : chevron,
      onTap: onTap,
    );
    void pick(String title, String chosen, ValueChanged<String> onPick) => showSheet(
      context,
      (_) => AgentSheet(
        title: title,
        about: 'The model of each agent is set on ${pc.name}, in Settings.',
        agents: choices.agents,
        chosen: chosen,
        onPick: (agent) => _set(() => onPick(agent)),
      ),
    );
    const modes = ['lead', 'council', 'pipeline'];
    return [
      const _Heading('Agents'),
      Group([
        if (_mode == 'pipeline')
          for (final (i, agent) in choices.pipeline.take(3).indexed) one(agent, '${agentName(agent)} ${const ['plans', 'builds', 'reviews'][i]}')
        else if (_mode == 'council')
          one(form.judge, '${agentName(form.judge)} is the judge', onTap: () => pick('Who is the judge', form.judge, (agent) => form.judge = agent))
        else
          one(form.lead, '${agentName(form.lead)} leads', onTap: () => pick('Who leads', form.lead, (agent) => form.lead = agent)),
      ]),
      const SizedBox(height: 12),
      Segments(const ['Lead', 'Council', 'Pipeline'], modes.indexOf(_mode), (i) => _set(() => _mode = modes[i])),
      Padding(
        padding: const EdgeInsets.fromLTRB(2, 10, 2, 0),
        child: Text(switch (_mode) {
          'council' => 'Every agent answers, then the judge combines the answers.',
          'pipeline' => 'One agent plans, the next builds, and the last reviews.',
          _ => 'One agent answers, and can ask the others for help.',
        }, style: const TextStyle(color: muted, fontSize: 14, height: 1.45)),
      ),
      const _Heading('What they may do'),
      Group([
        _lock(),
        if (!_readOnly)
          SwitchRow(
            icon: Icons.terminal_rounded,
            title: 'Run commands without asking',
            about: _runCommands ? 'On. Commands start by themselves.' : 'Off. They ask you before every command.',
            on: _runCommands,
            onChanged: (on) => _set(() => _runCommands = on),
          ),
      ]),
    ];
  }
}

class _Heading extends StatelessWidget {
  const _Heading(this.text);
  final String text;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(2, 28, 2, 12),
    child: Semantics(header: true, child: Text(text, style: sectionTitle)),
  );
}

// The PCs side by side. One that can't be reached can't be chosen.
class _Pcs extends StatelessWidget {
  const _Pcs(this.pcs, this.chosen, this.onPick);
  final List<Pc> pcs;
  final Pc? chosen;
  final ValueChanged<Pc> onPick;
  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      const gap = 10.0;
      // Three PCs fit side by side on a phone. More of them scroll.
      final shown = min(pcs.length, 3);
      final width = (box.maxWidth - gap * (shown - 1)) / shown - (pcs.length > 3 ? 8 : 0);
      final row = Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          for (final (i, pc) in pcs.indexed) ...[if (i > 0) const SizedBox(width: gap), SizedBox(width: width, child: _tile(context, pc, width))],
        ],
      );
      return pcs.length > 3 ? SingleChildScrollView(scrollDirection: Axis.horizontal, child: row) : row;
    },
  );

  Widget _tile(BuildContext context, Pc pc, double width) {
    final on = pc == chosen;
    final off = pc.state == Link.offline;
    return Semantics(
      button: true,
      enabled: !off,
      selected: on,
      label: '${pc.name}, ${PcScreen.about(pc)}',
      excludeSemantics: true,
      onTap: off ? null : () => onPick(pc),
      child: Material(
        color: on ? card : Colors.transparent,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(20),
          side: BorderSide(color: on ? paper : edge, width: on ? 1.6 : 1),
        ),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: off ? null : () => onPick(pc),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(10, 12, 10, 10),
            child: Column(
              children: [
                PcScreen(pc, width: min(84, width - 20)),
                const SizedBox(height: 9),
                Text(
                  pc.name,
                  textScaler: MediaQuery.textScalerOf(context).clamp(maxScaleFactor: 1.25),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(color: on ? textColor : muted, fontSize: 14, fontWeight: on ? FontWeight.w600 : FontWeight.w500),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
