import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../form.dart';
import '../models.dart';
import '../state.dart';
import '../ui.dart';

const _efforts = {'default': 'Auto', 'low': 'Low', 'medium': 'Medium', 'high': 'High', 'xhigh': 'Extra', 'max': 'Max'};

// Claude Code also takes short names such as "opus".
String modelWords(ModelOffer model) => switch (model.name) {
  'default' => 'Default model',
  'opus' || 'sonnet' || 'haiku' || 'fable' => model.name[0].toUpperCase() + model.name.substring(1),
  final name => modelNames(name),
};

// An agent, the model it uses here and how hard it thinks.
class Pick {
  const Pick(this.agent, this.model, this.effort);
  final String agent;
  final ModelOffer model;
  final String effort;

  // The way the PC uses this agent.
  factory Pick.usual(AgentOffer offer) => Pick.fit(offer.agent, offer.models.first, offer.effort);
  // Not every model takes every effort.
  factory Pick.fit(String agent, ModelOffer model, String effort) =>
      Pick(agent, model, model.efforts.contains(effort) && !(effort == 'default' && model.own != null) ? effort : model.own ?? 'default');

  String get words => model.efforts.length < 2
      ? modelWords(model)
      : '${modelWords(model)}, ${effort == 'xhigh' ? 'extra high' : _efforts[effort]?.toLowerCase() ?? effort} effort';
  Map<String, dynamic> toJson() => {'agent': agent, 'model': model.id, 'effort': effort};
}

String folderName(String path) {
  final parts = path.split(RegExp(r'[\\/]')).where((part) => part.isNotEmpty).toList();
  return parts.length < 2 ? path : parts.last;
}

Widget _done(BuildContext context, [String words = 'Done', VoidCallback? onTap]) => Padding(
  padding: const EdgeInsets.only(top: 18),
  child: FilledButton(
    onPressed: onTap ?? () => Navigator.pop(context),
    child: Text(words, maxLines: 1, overflow: TextOverflow.ellipsis),
  ),
);

// Which model an agent uses, and its effort. Every tap counts at once.
class ModelSheet extends StatefulWidget {
  const ModelSheet({super.key, required this.title, required this.about, required this.agents, required this.pick, required this.onPick});
  final String title;
  final String about;
  final List<AgentOffer> agents;
  final Pick pick;
  final ValueChanged<Pick> onPick;
  @override
  State<ModelSheet> createState() => _ModelSheetState();
}

class _ModelSheetState extends State<ModelSheet> {
  late Pick _pick = widget.pick;

  void _set(Pick pick) {
    setState(() => _pick = pick);
    widget.onPick(pick);
  }

  Widget _model(String agent, ModelOffer model) {
    final on = _pick.agent == agent && _pick.model.id == model.id;
    return Semantics(
      button: true,
      selected: on,
      child: InkWell(
        onTap: () => _set(Pick.fit(agent, model, _pick.effort)),
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: 46),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(14, 8, 12, 8),
            child: Row(
              children: [
                SizedBox(width: 32, child: Center(child: AgentMark(agent, size: 19))),
                const SizedBox(width: 14),
                Expanded(
                  child: Text(
                    modelWords(model),
                    style: rowName.copyWith(fontWeight: on ? FontWeight.w600 : FontWeight.w400, color: on ? textColor : soft),
                  ),
                ),
                if (on) chosenMark,
              ],
            ),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final efforts = _pick.model.efforts;
    return Sheet(
      title: widget.title,
      about: widget.about,
      slivers: [
        Sheet.part(
          Group([
            for (final offer in widget.agents) Column(children: [for (final model in offer.models) _model(offer.agent, model)]),
          ], sheet: true),
        ),
      ],
      below: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (efforts.length > 1) ...[
            const Padding(
              padding: EdgeInsets.fromLTRB(2, 22, 2, 10),
              child: Text('Effort', style: sectionTitle),
            ),
            Segments(
              [for (final effort in efforts) _efforts[effort] ?? effort],
              efforts.indexOf(_pick.effort),
              (i) => _set(Pick(_pick.agent, _pick.model, efforts[i])),
              sheet: true,
            ),
          ],
          _done(context),
        ],
      ),
    );
  }
}

// Which agent leads a room, or judges its answers.
class AgentSheet extends StatelessWidget {
  const AgentSheet({super.key, required this.title, required this.about, required this.agents, required this.chosen, required this.onPick});
  final String title;
  final String about;
  final List<AgentOffer> agents;
  final String chosen;
  final ValueChanged<String> onPick;
  @override
  Widget build(BuildContext context) => Sheet(
    title: title,
    about: about,
    slivers: [
      Sheet.part(
        Group([
          for (final offer in agents)
            FormRow(
              lead: MarkTile(offer.agent),
              title: agentName(offer.agent),
              about: Pick.usual(offer).words,
              end: offer.agent == chosen ? chosenMark : null,
              onTap: () {
                onPick(offer.agent);
                Navigator.pop(context);
              },
            ),
        ], sheet: true),
      ),
    ],
  );
}

// The projects of a PC's rooms, or any other folder there.
class FolderSheet extends StatefulWidget {
  const FolderSheet({super.key, required this.pc, required this.projects, required this.chosen, required this.canSkip, required this.onPick});
  final Pc pc;
  final List<String> projects;
  final String? chosen;
  // A room works without a folder too.
  final bool canSkip;
  final ValueChanged<String?> onPick;
  @override
  State<FolderSheet> createState() => _FolderSheetState();
}

class _FolderSheetState extends State<FolderSheet> {
  late bool _looking = widget.projects.isEmpty && !widget.canSkip;
  FolderList? _here;
  String? _problem;
  // The folder asked for last. An answer about an earlier one comes too late.
  String _asked = '';

  @override
  void initState() {
    super.initState();
    if (_looking) _open('');
  }

  Future<void> _open(String path) async {
    setState(() {
      _looking = true;
      _asked = path;
      _problem = null;
    });
    try {
      final found = await widget.pc.remote?.folders(path);
      if (mounted && _asked == path) setState(() => _here = found);
    } on ApiError catch (err) {
      if (mounted && _asked == path) setState(() => _problem = err.message);
    }
  }

  void _take(String? path) {
    widget.onPick(path);
    Navigator.pop(context);
  }

  @override
  Widget build(BuildContext context) => _looking ? _browse(context) : _known(context);

  Widget _known(BuildContext context) => Sheet(
    title: 'Project on ${widget.pc.name}',
    about: widget.projects.isEmpty ? '' : 'Folders its rooms used, newest first.',
    slivers: [
      if (widget.projects.isNotEmpty || widget.canSkip) ...[
        Sheet.part(
          Group([
            for (final path in widget.projects)
              FormRow(
                lead: rowGlyph(path == widget.chosen ? Icons.folder_rounded : Icons.folder_outlined),
                title: folderName(path),
                about: path,
                end: path == widget.chosen ? chosenMark : null,
                onTap: () => _take(path),
              ),
            if (widget.canSkip)
              FormRow(
                lead: rowGlyph(Icons.chat_bubble_outline_rounded),
                title: 'No folder',
                about: 'Only talk. Agents see no files.',
                end: widget.chosen == null ? chosenMark : null,
                onTap: () => _take(null),
              ),
          ], sheet: true),
        ),
        Sheet.part(const SizedBox(height: 12)),
      ],
      Sheet.part(
        Group([
          FormRow(
            lead: rowGlyph(Icons.search_rounded),
            title: 'Another folder',
            about: 'Look through the folders on this PC',
            end: chevron,
            onTap: () => _open(''),
          ),
        ], sheet: true),
      ),
    ],
  );

  Widget _browse(BuildContext context) {
    final here = _here;
    final path = here?.path ?? '';
    final folders = here?.folders ?? const <Folder>[];
    // From a drive, up leads back to where the list starts.
    final up = path.isEmpty ? (widget.projects.isEmpty && !widget.canSkip ? null : () => setState(() => _looking = false)) : () => _open(here?.parent ?? '');
    return Sheet(
      title: path.isEmpty ? 'Folders on ${widget.pc.name}' : folderName(path),
      about: path.isEmpty ? '' : path,
      slivers: [
        if (_problem != null)
          Sheet.part(
            Padding(
              padding: const EdgeInsets.fromLTRB(2, 0, 2, 16),
              child: Text(_problem!, style: const TextStyle(color: danger, fontSize: 14.5, height: 1.45)),
            ),
          ),
        if (up != null) ...[
          Sheet.part(
            Group([
              FormRow(
                lead: rowGlyph(Icons.arrow_upward_rounded),
                title: path.isEmpty
                    ? 'Back to its projects'
                    : here?.parent == null
                    ? 'All places'
                    : 'Up to ${folderName(here!.parent!)}',
                onTap: up,
              ),
            ], sheet: true),
          ),
          Sheet.part(const SizedBox(height: 12)),
        ],
        if (here == null && _problem == null) Sheet.part(const Text('Loading its folders', style: rowAbout)),
        if (here != null && folders.isEmpty)
          Sheet.part(
            const Padding(
              padding: EdgeInsets.fromLTRB(2, 4, 2, 4),
              child: Text('No folders in here.', style: rowAbout),
            ),
          ),
        if (folders.isNotEmpty)
          DecoratedSliver(
            decoration: BoxDecoration(color: onSheet, borderRadius: BorderRadius.circular(20)),
            sliver: SliverList.separated(
              itemCount: folders.length,
              separatorBuilder: (_, _) => const RowLine(),
              itemBuilder: (context, i) => Material(
                type: MaterialType.transparency,
                child: FormRow(
                  lead: rowGlyph(Icons.folder_outlined),
                  title: folders[i].name,
                  about: path.isEmpty && folders[i].name != folders[i].path ? folders[i].path : '',
                  end: chevron,
                  onTap: () => _open(folders[i].path),
                ),
              ),
            ),
          ),
        if ((here?.more ?? 0) > 0)
          Sheet.part(
            Padding(
              padding: const EdgeInsets.fromLTRB(2, 12, 2, 0),
              child: Text('${here!.more} more folders aren\'t shown.', style: rowAbout),
            ),
          ),
      ],
      below: path.isEmpty ? null : _done(context, 'Use ${folderName(path)}', () => _take(path)),
    );
  }
}

// Whether the work goes onto the branch that is checked out, or onto its own.
class BranchSheet extends StatefulWidget {
  const BranchSheet({super.key, required this.git, required this.mode, required this.name, required this.onPick});
  final FolderInfo git;
  final String mode;
  final String name;
  final void Function(String mode, String name) onPick;
  @override
  State<BranchSheet> createState() => _BranchSheetState();
}

class _BranchSheetState extends State<BranchSheet> {
  late String _mode = widget.mode;
  late final _name = TextEditingController(text: widget.name);

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  void _set(String mode) {
    setState(() => _mode = mode);
    widget.onPick(mode, _name.text);
  }

  @override
  Widget build(BuildContext context) {
    final here = widget.git.branch;
    Widget row(String mode, IconData icon, String title, String about, {bool off = false}) =>
        FormRow(lead: rowGlyph(icon), title: title, about: about, off: off, end: _mode == mode ? chosenMark : null, onTap: off ? null : () => _set(mode));
    return Sheet(
      title: 'Where the work goes',
      slivers: [
        Sheet.part(
          Group([
            row('current', Icons.commit_rounded, 'Current branch', here == null ? 'Straight onto what is checked out' : 'Straight onto $here'),
            row('local', Icons.call_split_rounded, 'New branch', '${here ?? 'Your branch'} stays as it is until you merge it'),
            row(
              'github',
              Icons.cloud_upload_outlined,
              'New branch on GitHub',
              widget.git.github ? 'Each task is pushed there once it goes in' : 'This project isn\'t on GitHub',
              off: !widget.git.github,
            ),
          ], sheet: true),
        ),
        if (_mode != 'current')
          Sheet.part(
            Padding(
              padding: const EdgeInsets.only(top: 12),
              child: WordsBox(
                name: 'Branch name',
                text: _name,
                code: true,
                sheet: true,
                // Git allows no spaces in a name.
                format: [FilteringTextInputFormatter.deny(' ', replacementString: '-')],
                onChanged: (_) => _set(_mode),
                onDone: () => Navigator.pop(context),
              ),
            ),
          ),
      ],
      below: _done(context),
    );
  }
}

class LevelSheet extends StatelessWidget {
  const LevelSheet({super.key, required this.levels, required this.chosen, required this.onPick});
  final List<Level> levels;
  final String chosen;
  final ValueChanged<String> onPick;
  @override
  Widget build(BuildContext context) => Sheet(
    title: 'Autonomy',
    about: 'What the agents do without asking you.',
    slivers: [
      Sheet.part(
        Group([
          for (final level in levels)
            FormRow(
              lead: rowGlyph(levelIcon(level.id)),
              title: level.title,
              about: level.about,
              lines: 8,
              end: level.id == chosen ? chosenMark : null,
              onTap: () {
                onPick(level.id);
                Navigator.pop(context);
              },
            ),
        ], sheet: true),
      ),
    ],
  );
}

IconData levelIcon(String id) => switch (id) {
  'medium' => Icons.play_circle_outline_rounded,
  'high' => Icons.bolt_rounded,
  'full' => Icons.warning_amber_rounded,
  _ => Icons.terminal_rounded,
};

class CheckSheet extends StatefulWidget {
  const CheckSheet({super.key, required this.check, required this.apart, required this.onPick});
  final String check;
  // Each task is worked on in its own copy, so work that fails the check stays out.
  final bool apart;
  final ValueChanged<String> onPick;
  @override
  State<CheckSheet> createState() => _CheckSheetState();
}

class _CheckSheetState extends State<CheckSheet> {
  late final _text = TextEditingController(text: widget.check);

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Sheet(
    title: 'Check before work goes in',
    about: widget.apart
        ? 'The PC runs this command after each task, without asking. The work goes in only if it passes.'
        : 'The PC runs this command after each task, without asking. Without Git, work that fails is already in the folder.',
    slivers: [
      Sheet.part(
        WordsBox(
          name: 'Command',
          hint: 'npm test',
          text: _text,
          code: true,
          sheet: true,
          onChanged: (text) => widget.onPick(text.trim()),
          onDone: () => Navigator.pop(context),
        ),
      ),
    ],
    below: _done(context),
  );
}
