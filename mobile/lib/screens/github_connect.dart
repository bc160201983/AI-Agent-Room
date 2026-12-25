import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../desk.dart';
import '../form.dart';
import '../github.dart';
import '../models.dart';
import '../state.dart';
import '../ui.dart';
import '../widgets.dart';
import 'github.dart';
import 'github_parts.dart';

String roomPath(RoomDetail room, String what) => '/rooms/${Uri.encodeComponent(room.id)}/github/$what';

// The GitHub part of a room that has no project there yet.
class RoomConnect extends StatelessWidget {
  const RoomConnect({super.key, required this.pc, required this.room, required this.onChanged});
  final Pc pc;
  final RoomDetail room;
  // Reads the room again, which then has a project.
  final Future<void> Function() onChanged;

  Future<void> _connect(BuildContext context) async {
    final repo = await showSheet<String>(context, (_) => ProjectSheet(pcs: [pc], room: room));
    if (repo != null) await onChanged();
  }

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      const RoomPartTitle('Not connected'),
      Group([
        FormRow(
          lead: rowGlyph(Icons.link_rounded),
          title: 'Connect to a project',
          about: 'Then its issues show here',
          end: chevron,
          onTap: () => _connect(context),
        ),
        FormRow(
          lead: rowGlyph(Icons.add_rounded),
          title: 'Create a new repository',
          about: 'If it isn\'t on GitHub yet',
          end: chevron,
          onTap: () => openCreate(context, pc, room: room, onMade: onChanged),
        ),
      ]),
    ],
  );
}

// The line over the GitHub part of a room.
class RoomPartTitle extends StatelessWidget {
  const RoomPartTitle(this.about, {super.key});
  final String about;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 30, bottom: 10),
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.baseline,
      textBaseline: TextBaseline.alphabetic,
      children: [
        Semantics(header: true, child: const Text('GitHub', style: sectionTitle)),
        const SizedBox(width: 12),
        Expanded(
          child: Text(about, textAlign: TextAlign.right, maxLines: 1, overflow: TextOverflow.ellipsis, style: small),
        ),
      ],
    ),
  );
}

void openCreate(BuildContext context, Pc pc, {RoomDetail? room, String? into, Future<void> Function()? onMade}) => Navigator.of(context).push(
  MaterialPageRoute<void>(
    builder: (_) => CreateScreen(pc: pc, room: room, into: into, onMade: onMade),
  ),
);

// A new project on GitHub, for the folder of a room or on its own. Before anything is sent, it says what would go there
// and what stays on the PC.
class CreateScreen extends StatefulWidget {
  const CreateScreen({super.key, required this.pc, this.room, this.into, this.onMade});
  final Pc pc;
  final RoomDetail? room;
  // The project is there already, but still empty, and only gets the folder of the room.
  final String? into;
  final Future<void> Function()? onMade;
  @override
  State<CreateScreen> createState() => _CreateScreenState();
}

class _CreateScreenState extends State<CreateScreen> {
  // More of what stays on the PC is shown when asked for.
  static const _few = 5;

  final _name = TextEditingController();
  final _about = TextEditingController();
  final _requests = Requests();
  late final _first = Read<First>(() async {
    final room = widget.room;
    final found = await widget.pc.line.github(room == null ? '/github/first' : roomPath(room, 'first'));
    return First.fromJson(Map<String, dynamic>.from(found as Map));
  })..addListener(_read);
  bool _public = false;
  bool _all = false;
  bool _making = false;
  String? _problem;

  Pc get _pc => widget.pc;

  @override
  void initState() {
    super.initState();
    _first.load();
  }

  @override
  void dispose() {
    _first.dispose();
    _name.dispose();
    _about.dispose();
    super.dispose();
  }

  void _read() => setState(() {
    if (_name.text.isEmpty) _name.text = _first.value?.name ?? '';
  });

  // Anyone may copy what is public, and that can't be taken back, so it is asked once more.
  Future<bool> _sure(First first) async => sure(
    context,
    title: 'Let everyone read it?',
    about: '${first.me}/${repoName(_name.text)} will be public. Anyone can copy it, and a copy stays theirs even if you make it private later.',
    yes: 'Create as public',
    rows: [
      if (first.folder != null) ...[
        _goes(first, 'All that goes there now'),
        FormRow(
          lead: rowGlyph(Icons.person_outline_rounded),
          title: first.commits > 0 ? 'Names and email addresses' : 'Your name and email address',
          about: first.commits > 0 ? 'As they are in the commits' : 'As Git on ${_pc.name} knows them',
        ),
      ],
    ],
  );

  Future<void> _make(First first) async {
    if (_making) return;
    final into = widget.into;
    if (into == null && _public && !await _sure(first)) return;
    if (!mounted) return;
    FocusManager.instance.primaryFocus?.unfocus();
    // The user may leave the page while the PC works, and is told on the page that is open then.
    final (nav, says, room, pc) = (Navigator.of(context), ScaffoldMessenger.of(context), widget.room, _pc);
    final what = {
      if (into == null) ...{'name': _name.text, 'about': _about.text, 'public': _public},
    };
    final path = room == null ? '/github/create' : roomPath(room, into == null ? 'create' : 'send');
    setState(() {
      _making = true;
      _problem = null;
    });
    try {
      final answer = await _requests.once(path, what, (request) => askPatiently(pc, path, {'request': request, ...what}));
      final repo = into ?? '${(answer as Map)['repo']}';
      final problem = into == null ? (answer as Map)['problem'] : null;
      await Future.wait([pc.askProjects(), ?widget.onMade?.call()]);
      if (mounted) {
        room != null ? nav.pop() : nav.pushReplacement(MaterialPageRoute<void>(builder: (_) => ProjectScreen(desk: pc.desk(repo))));
      }
      says.showSnackBar(
        problem is String
            ? SnackBar(content: Text('$repo is on GitHub, but not everything worked. $problem'), duration: const Duration(seconds: 12))
            : SnackBar(content: Text(into == null ? 'Made $repo on GitHub.' : 'Sent to $repo.')),
      );
    } on ApiError catch (err) {
      if (!mounted) {
        says.showSnackBar(SnackBar(content: Text(err.message)));
        return;
      }
      setState(() => _problem = err.message);
    } finally {
      if (mounted) setState(() => _making = false);
    }
  }

  static FormRow _goes(First first, String about) => FormRow(
    lead: rowGlyph(first.folder == null || first.commits == 0 && first.files == 0 ? Icons.description_outlined : Icons.folder_outlined),
    title: switch (first) {
      First(folder: null) || First(commits: 0, files: 0) => 'A README',
      First(commits: 0) => '${count(first.files, 'file')}, ${fileSize(first.bytes)}',
      _ => '${count(first.commits, 'commit')} on ${first.branch}',
    },
    about: about,
    lines: 3,
  );

  static Widget _stays(({String name, String why}) one) => FormRow(
    lead: rowGlyph(switch (one.why) {
      'private' => Icons.key_rounded,
      'large' => Icons.sd_storage_outlined,
      'ownProject' => Icons.account_tree_outlined,
      _ => Icons.inventory_2_outlined,
    }),
    title: one.name,
    about: switch (one.why) {
      'private' => 'Looks like passwords or keys',
      'large' => 'Over 100 MB',
      'ownProject' => 'A Git project of its own',
      _ => 'Can be made again',
    },
  );

  Widget _seen(bool public, IconData icon, String title, String about) => MergeSemantics(
    child: Semantics(
      inMutuallyExclusiveGroup: true,
      selected: _public == public,
      child: FormRow(
        lead: rowGlyph(icon),
        title: title,
        about: about,
        lines: 4,
        end: _public == public ? chosenMark : null,
        onTap: () => setState(() => _public = public),
      ),
    ),
  );

  static Widget _heading(String text) => Padding(
    padding: const EdgeInsets.fromLTRB(2, 26, 2, 12),
    child: Semantics(header: true, child: Text(text, style: sectionTitle)),
  );

  static Widget _said(String text) => Padding(
    padding: const EdgeInsets.fromLTRB(2, 10, 2, 0),
    child: Text(text, style: small),
  );

  List<Widget> _form(First first) {
    final (name, folder, into) = (repoName(_name.text), first.folder, widget.into);
    final left = _all ? first.left : first.left.take(_few).toList();
    final hidden = first.left.length - left.length;
    return [
      if (into != null)
        Text('$into is still empty. This sends the project there, for everyone who can see it.', style: small)
      else
        // Nothing changes here while the PC makes it.
        IgnorePointer(
          ignoring: _making,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              WordsBox(name: 'Name', before: '${first.me}/', hint: 'my-project', text: _name, code: true, onChanged: (_) => setState(() => _problem = null)),
              if (name.isNotEmpty && name != _name.text.trim()) _said('It becomes ${first.me}/$name.'),
              const SizedBox(height: 12),
              WordsBox(name: 'Description', hint: 'What it is, in a few words', text: _about, most: 3),
              _heading('Who can see it'),
              Group([
                _seen(false, Icons.lock_outline_rounded, 'Private', 'Only you, and the people you invite'),
                _seen(
                  true,
                  Icons.public_rounded,
                  'Public',
                  folder == null ? 'Everyone can read it' : 'Everyone can read it, also the name and email address in its commits',
                ),
              ]),
            ],
          ),
        ),
      _heading('What goes there'),
      Group([
        _goes(first, switch (folder) {
          null => 'Nothing goes there from ${_pc.name}',
          _ when first.commits > 0 => folder,
          _ when first.files == 0 => '$folder is empty',
          _ => '$folder, as the first version',
        }),
      ]),
      if (first.part) _said('This room\'s folder is only a part of the project. All of the project goes.'),
      if (first.waiting > 0)
        _said(
          first.waiting == 1
              ? '1 changed file isn\'t committed yet, so it stays on ${_pc.name} for now.'
              : '${first.waiting} changed files aren\'t committed yet, so they stay on ${_pc.name} for now.',
        ),
      if (left.isNotEmpty) ...[
        _heading('What stays on ${_pc.name}'),
        Group([
          for (final one in left) _stays(one),
          if (hidden > 0) FormRow(lead: rowGlyph(Icons.expand_more_rounded), title: 'Show $hidden more', onTap: () => setState(() => _all = true)),
        ]),
        if (hidden == 0 && first.more > 0) _said('And ${first.more} more.'),
      ],
      if (folder != null && (left.isNotEmpty || _public))
        _said(
          [
            if (left.isNotEmpty) 'The app adds these to .gitignore.',
            if (_public) '${left.isEmpty ? 'The app' : 'It'} knows files with passwords by their names, and doesn\'t look for passwords inside other files.',
          ].join(' '),
        ),
    ];
  }

  @override
  Widget build(BuildContext context) {
    final (first, room, into) = (_first.value, widget.room, widget.into);
    final problem = _problem;
    return Scaffold(
      appBar: gitBar(
        context,
        into == null ? 'New repository' : 'Send to GitHub',
        sub: room == null ? 'Through ${_pc.name}' : 'For ${room.name}, on ${_pc.name}',
      ),
      body: first == null
          ? ListView(
              padding: const EdgeInsets.fromLTRB(side, 8, side, 24),
              children: [Nothing(problem: _first.problem, onAgain: _first.load)],
            )
          : ListView(
              keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
              padding: const EdgeInsets.fromLTRB(side, 8, side, 24),
              children: _form(first),
            ),
      bottomNavigationBar: first == null
          ? null
          : Foot(
              Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  if (problem != null || _making)
                    Padding(
                      padding: const EdgeInsets.fromLTRB(2, 0, 2, 12),
                      child: Semantics(
                        liveRegion: true,
                        child: Text(
                          problem ?? 'This can take a few minutes. ${_pc.name} finishes it, even when you leave this page.',
                          style: problem == null ? small : const TextStyle(color: askColor, fontSize: 14, height: 1.45),
                        ),
                      ),
                    ),
                  FilledButton(
                    onPressed: _making || into == null && repoName(_name.text).isEmpty ? null : () => _make(first),
                    child: Text(
                      into != null
                          ? (_making ? 'Sending it' : 'Send')
                          : _making
                          ? 'Creating it'
                          : _public
                          ? 'Create public repository'
                          : 'Create private repository',
                    ),
                  ),
                ],
              ),
            ),
    );
  }
}
