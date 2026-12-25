import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../desk.dart';
import '../form.dart';
import '../github.dart';
import '../ui.dart';
import '../widgets.dart';
import 'github_parts.dart';

void openRelease(BuildContext context, Desk desk, Release release) => Navigator.of(context).push(
  MaterialPageRoute<void>(
    builder: (_) => ReleaseScreen(desk: desk, release: release),
  ),
);

void openReleaseForm(BuildContext context, Desk desk) => Navigator.of(context).push(MaterialPageRoute<void>(builder: (_) => ReleaseForm(desk: desk)));

Widget releaseRow(Release release, VoidCallback onTap) => GitRow(
  mark: const Icon(Icons.sell_outlined, size: 20, color: muted),
  title: '${release.tag}  ${release.about}'.trim(),
  about: release.downloads > 0 ? '${day(release.at)}, ${_downloads(release.downloads)}' : day(release.at),
  end: releaseKind(release),
  onTap: onTap,
);

Widget? releaseKind(Release release) => release.draft
    ? const Tag('Draft', color: askColor)
    : release.latest
    ? const Tag('Latest', color: liveColor)
    : release.pre
    ? const Tag('Pre-release')
    : null;

String _downloads(int n) => '${grouped(n)} ${n == 1 ? 'download' : 'downloads'}';

// The last part of a path on the PC.
String fileName(String path) => path.split(RegExp(r'[\\/]')).last;

String _files(Project page) {
  final sizes = page.sizes.nonNulls;
  final all = count(page.release!.files.length, 'file');
  return sizes.isEmpty ? all : '$all, ${fileSize(sizes.fold(0, (sum, size) => sum + size))}';
}

// What is known about the notes, such as "Notes by Claude".
String _notes(NewRelease release) => release.notes.trim().isEmpty
    ? 'No notes yet'
    : release.by == null
    ? 'Notes by you'
    : 'Notes by ${agentName(release.by)}';

bool _ready(NewRelease release) => release.tag.trim().isNotEmpty && release.notes.trim().isNotEmpty;

// The release that waits on the PC, on top of the list.
class WaitingRelease extends StatefulWidget {
  const WaitingRelease({super.key, required this.desk});
  final Desk desk;
  @override
  State<WaitingRelease> createState() => _WaitingReleaseState();
}

class _WaitingReleaseState extends State<WaitingRelease> with Sending {
  Desk get _desk => widget.desk;

  Future<void> _open() async {
    final release = _desk.page!.release!;
    // What isn't finished is written first.
    if (!_ready(release)) return openReleaseForm(context, _desk);
    final pre = await publishSheet(context, _desk, release, onForm: () => openReleaseForm(context, _desk));
    if (pre == null || !mounted) return;
    await send(() async {
      if (pre != release.pre) await _desk.act({'do': 'keepRelease', 'release': release.changed(pre: pre).toJson()});
      await _desk.act({'do': 'release', 'draft': false});
    });
  }

  @override
  Widget build(BuildContext context) {
    final page = _desk.page!;
    final release = page.release!;
    if (_desk.job('release')) return Uploading(_desk);
    final files = release.files.isEmpty ? 'no files' : '${count(release.files.length, 'file')} on ${_desk.pc.name}';
    return Group([
      FormRow(
        lead: const Icon(Icons.edit_outlined, color: askColor, size: 22),
        title: release.tag.isEmpty
            ? 'You started a release'
            : _ready(release)
            ? '${release.tag} is ready to publish'
            : 'You started ${release.tag}',
        about: _desk.job('notes') ? 'The notes are being written' : '${_notes(release)}, $files',
        warn: page.failed['release'] ?? page.failed['notes'] ?? '',
        end: chevron,
        onTap: sending ? null : _open,
      ),
    ]);
  }
}

// Shown while the PC sends the files of a release to GitHub.
class Uploading extends StatefulWidget {
  const Uploading(this.desk, {super.key});
  final Desk desk;
  @override
  State<Uploading> createState() => _UploadingState();
}

class _UploadingState extends State<Uploading> with Sending {
  @override
  Widget build(BuildContext context) {
    final page = widget.desk.page!;
    final files = page.release?.files ?? const <String>[];
    return Group([
      FormRow(
        lead: const Ring(size: 20),
        title: files.isEmpty ? 'Making ${page.release?.tag ?? 'the release'}' : '${widget.desk.pc.name} is sending the files',
        about: files.isEmpty ? 'It takes a moment' : '${_files(page)}. You can close the app.',
        end: TextButton(onPressed: sending ? null : () => send(() => widget.desk.act({'do': 'stop', 'job': 'release'})), child: const Text('Stop')),
      ),
    ]);
  }
}

// Asks before everyone can see a release. It gives back whether it is a pre-release, and nothing when it stays here.
Future<bool?> publishSheet(BuildContext context, Desk desk, NewRelease release, {VoidCallback? onForm}) {
  var pre = release.pre;
  final page = desk.page!;
  final latest = page.overview?.releases.where((one) => one.latest).firstOrNull?.tag;
  final name = Release.fromJson({'tag': release.tag, 'name': release.title}).about;
  void look(BuildContext context) {
    Navigator.pop(context);
    onForm?.call();
  }

  return showSheet<bool>(
    context,
    (context) => StatefulBuilder(
      builder: (context, set) => Sheet(
        title: 'Publish ${release.tag}?',
        about: 'Everyone can see and download it on GitHub.',
        slivers: [
          Sheet.part(
            Group([
              FormRow(
                lead: rowGlyph(Icons.notes_rounded),
                title: name.isEmpty ? release.tag : name,
                about: release.by == null ? _notes(release) : '${_notes(release)}, checked by you',
                end: chevron,
                onTap: () => look(context),
              ),
              if (release.files.isEmpty)
                FormRow(lead: rowGlyph(Icons.folder_zip_outlined), title: 'No files', about: 'Add files on ${desk.pc.name}')
              else
                FormRow(
                  lead: rowGlyph(Icons.folder_zip_outlined),
                  title: _files(page),
                  about: 'Uploaded by ${desk.pc.name}, not by this phone',
                  end: chevron,
                  onTap: () => look(context),
                ),
              SwitchRow(
                icon: Icons.science_outlined,
                title: 'Pre-release',
                about: !pre
                    ? 'It becomes the latest version'
                    : latest == null
                    ? 'It is marked as not finished'
                    : '$latest stays the latest version',
                on: pre,
                onChanged: (on) => set(() => pre = on),
              ),
            ], sheet: true),
          ),
          Sheet.part(const SizedBox(height: 18)),
        ],
        below: Choices(
          no: FilledButton(style: sheetButton, onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          yes: FilledButton(onPressed: () => Navigator.pop(context, pre), child: const Text('Publish')),
        ),
      ),
    ),
  );
}

// One release on GitHub: its notes and its files.
class ReleaseScreen extends StatefulWidget {
  const ReleaseScreen({super.key, required this.desk, required this.release});
  final Desk desk;
  final Release release;
  @override
  State<ReleaseScreen> createState() => _ReleaseScreenState();
}

class _ReleaseScreenState extends State<ReleaseScreen> with Follows, Sending {
  @override
  Desk get desk => widget.desk;
  // As the list has it now, or as it was when the page opened.
  Release get _release => page?.overview?.releases.where((one) => one.tag == widget.release.tag).firstOrNull ?? widget.release;

  Future<void> _publish() async {
    final release = _release;
    final yes = await sure(
      context,
      title: 'Publish ${release.tag}?',
      about: 'Everyone can see and download it on GitHub.',
      yes: 'Publish',
      rows: [
        FormRow(
          lead: rowGlyph(Icons.folder_zip_outlined),
          title: release.files.isEmpty
              ? 'No files'
              : '${count(release.files.length, 'file')}, ${fileSize(release.files.fold(0, (sum, file) => sum + file.size))}',
          about: release.files.isEmpty ? '' : 'They are on GitHub already',
        ),
      ],
    );
    if (yes && mounted && await send(() => desk.act({'do': 'publish', 'tag': release.tag}))) say('${release.tag} is published.');
  }

  @override
  Widget build(BuildContext context) {
    final release = _release;
    return Scaffold(
      appBar: gitBar(
        context,
        release.tag,
        sub: desk.name,
        actions: [BarButton(Icons.open_in_new_rounded, 'Open on GitHub', () => openLink(context, release.url), size: 22)],
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(side, 6, side, 28),
        children: [
          Semantics(header: true, child: Text(release.about.isEmpty ? release.tag : release.about, style: bigTitle)),
          const SizedBox(height: 8),
          tags([?releaseKind(release), Tag(day(release.at)), if (release.downloads > 0) Tag(_downloads(release.downloads))]),
          const SizedBox(height: 14),
          if (release.body.trim().isEmpty) const Text('It has no notes.', style: small) else GitWords(release.body),
          if (release.files.isNotEmpty) ...[
            const SizedBox(height: 22),
            Group([
              for (final file in release.files)
                FormRow(
                  lead: rowGlyph(Icons.folder_zip_outlined),
                  title: file.name,
                  about: [fileSize(file.size), if (file.downloads > 0) _downloads(file.downloads)].join(', '),
                ),
            ]),
          ],
        ],
      ),
      bottomNavigationBar: release.draft && (page?.mayWrite ?? false)
          ? Foot(FilledButton(onPressed: sending ? null : _publish, child: Text(sending ? 'Publishing' : 'Publish')))
          : null,
    );
  }
}

// The release that is being written. The PC keeps every change, so it can be finished there too.
class ReleaseForm extends StatefulWidget {
  const ReleaseForm({super.key, required this.desk});
  final Desk desk;
  @override
  State<ReleaseForm> createState() => _ReleaseFormState();
}

class _ReleaseFormState extends State<ReleaseForm> with Follows, Sending {
  @override
  Desk get desk => widget.desk;
  final _tag = TextEditingController();
  final _title = TextEditingController();
  final _notes = TextEditingController();
  // What the PC has, as far as this page knows, and what it is here.
  NewRelease? _kept;
  NewRelease? _here;
  Timer? _soon;
  // Its files were on their way while this page was open.
  bool _sent = false;

  @override
  void initState() {
    super.initState();
    _take();
  }

  @override
  void dispose() {
    _soon?.cancel();
    if (_different) unawaited(desk.tell(_keeping));
    for (final field in [_tag, _title, _notes]) {
      field.dispose();
    }
    super.dispose();
  }

  bool get _different => _here != null && _kept != null && '${_here!.toJson()}' != '${_kept!.toJson()}';
  Map<String, dynamic> get _keeping => {'do': 'keepRelease', 'release': _here!.toJson()};

  @override
  void changed() {
    if (!mounted) return;
    _take();
    super.changed();
    if (desk.job('release')) _sent = true;
    if (page?.release != null || page == null || _kept == null) return;
    // It is on GitHub now, or somebody dropped it on the PC.
    _here = null;
    if (_sent) say('${_kept!.tag} is on GitHub.');
    _kept = null;
    if (ModalRoute.of(context)?.isCurrent ?? false) Navigator.of(context).pop();
  }

  // Takes over what changed on the PC, such as notes that an agent wrote. What was changed here stays.
  void _take() {
    final next = page?.release;
    if (next == null) return;
    final before = _kept;
    final here = _here;
    T pick<T>(T Function(NewRelease) of) => before == null || here == null || '${of(here)}' == '${of(before)}' ? of(next) : of(here);
    _here = NewRelease(
      tag: pick((r) => r.tag),
      title: pick((r) => r.title),
      from: pick((r) => r.from),
      notes: pick((r) => r.notes),
      files: pick((r) => r.files),
      pre: pick((r) => r.pre),
      by: next.by,
      since: next.since,
    );
    _kept = next;
    for (final (field, text) in [(_tag, _here!.tag), (_title, _here!.title), (_notes, _here!.notes)]) {
      if (field.text != text) field.text = text;
    }
  }

  void _change(NewRelease next) {
    setState(() => _here = next);
    _soon?.cancel();
    _soon = Timer(const Duration(milliseconds: 900), () async {
      try {
        await _keep();
      } on ApiError {
        // It goes with the next change, or when the page closes.
      }
    });
  }

  Future<void> _keep() async {
    _soon?.cancel();
    if (!_different) return;
    final sending = _here!;
    await desk.act(_keeping);
    // The answer has what was sent. What was written since then goes next.
    _kept = page?.release ?? sending;
  }

  // The PC works with what it has, so it gets the last changes first.
  Future<bool> _after(Map<String, dynamic> act) => send(() async {
    await _keep();
    await desk.act(act);
  });

  Future<void> _publish() async {
    if (!await send(_keep) || !mounted) return;
    final pre = await publishSheet(context, desk, _here!);
    if (pre == null || !mounted) return;
    if (pre != _here!.pre) _change(_here!.changed(pre: pre));
    await _after({'do': 'release', 'draft': false});
  }

  Future<void> _save() async {
    final yes = await sure(
      context,
      title: 'Save ${_here!.tag} on GitHub?',
      about: 'It goes there as a draft with its files. Only people who can write in the project see it, until you publish it.',
      yes: 'Save draft',
    );
    if (yes && mounted) await _after({'do': 'release', 'draft': true});
  }

  Future<void> _drop() async {
    final yes = await sure(
      context,
      title: 'Discard ${_here?.tag}?',
      about: 'The notes and the list of files go. The files stay on ${desk.pc.name}, and nothing changes on GitHub.',
      no: 'Keep it',
      yes: 'Discard',
    );
    if (!yes || !mounted) return;
    _soon?.cancel();
    await send(() => desk.act({'do': 'dropRelease'}));
  }

  @override
  Widget build(BuildContext context) {
    final here = _here;
    final writing = desk.job('notes');
    final uploading = desk.job('release');
    final failed = page?.failed['release'];
    final noNotes = page?.failed['notes'];
    final ready = here != null && here.tag.trim().isNotEmpty && !sending && !writing;
    return Scaffold(
      appBar: gitBar(
        context,
        'New release',
        sub: desk.name,
        actions: [
          BarMenu({if (here != null && !uploading) 'Discard': _drop}),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(side, 8, side, 24),
        children: here == null
            ? [Nothing(problem: desk.problem ?? (page == null ? null : 'This release is no longer on ${desk.pc.name}.'), onAgain: desk.load)]
            : [
                if (uploading) ...[Uploading(desk), const SizedBox(height: 12)],
                if (failed != null) ...[Note(text: failed, color: danger), const SizedBox(height: 12)],
                WordsBox(
                  name: 'Version',
                  hint: 'v1.0.0',
                  text: _tag,
                  code: true,
                  onChanged: (text) => _change(_here!.changed(tag: text.trim())),
                ),
                const SizedBox(height: 12),
                WordsBox(
                  name: 'Title',
                  hint: 'What is new, in a few words',
                  text: _title,
                  most: 3,
                  onChanged: (text) => _change(_here!.changed(title: text)),
                ),
                const SizedBox(height: 12),
                WordsBox(
                  name: here.by == null ? 'Notes' : 'Notes by ${agentName(here.by)}${here.since == null ? '' : ', from ${here.since}'}',
                  hint: 'What is different for the people who use it',
                  text: _notes,
                  lines: 7,
                  most: 22,
                  onChanged: (text) => _change(_here!.changed(notes: text)),
                ),
                const SizedBox(height: 12),
                Group([
                  if (writing)
                    FormRow(
                      lead: const Ring(size: 20),
                      title: '${agentName(page?.writers.firstOrNull)} is writing the notes',
                      about: 'From what was merged since the last release',
                      end: TextButton(onPressed: sending ? null : () => send(() => desk.act({'do': 'stop', 'job': 'notes'})), child: const Text('Stop')),
                    )
                  else
                    FormRow(
                      lead: rowGlyph(Icons.auto_awesome_outlined),
                      title: 'Let an agent write the notes',
                      about: here.notes.trim().isEmpty ? 'From what was merged since the last release' : 'They replace the ones above',
                      warn: noNotes ?? '',
                      end: chevron,
                      onTap: sending || uploading
                          ? null
                          : page?.writers.isEmpty ?? true
                          ? () => showProblem(context, noWriter(desk.pc))
                          : () => _after({'do': 'notes'}),
                    ),
                  FormRow(
                    lead: rowGlyph(Icons.call_split_rounded),
                    title: 'From ${here.from}',
                    about: 'The branch it is made from',
                    end: chevron,
                    onTap: () async {
                      final next = await showSheet<String>(
                        context,
                        (_) => PickSheet(title: 'The branch it is made from', options: page?.overview?.branches ?? const [], chosen: here.from),
                      );
                      if (next != null && mounted) _change(_here!.changed(from: next));
                    },
                  ),
                  SwitchRow(
                    icon: Icons.science_outlined,
                    title: 'Pre-release',
                    about: here.pre ? 'On. People see that it isn\'t finished.' : 'Off. It becomes the latest version.',
                    on: here.pre,
                    onChanged: (on) => _change(_here!.changed(pre: on)),
                  ),
                ]),
                const SizedBox(height: 12),
                Group([
                  for (final (i, file) in here.files.indexed)
                    FormRow(
                      lead: rowGlyph(Icons.folder_zip_outlined),
                      title: fileName(file),
                      about: switch (page?.release?.files.indexOf(file) ?? -1) {
                        final at when at >= 0 && at < (page?.sizes.length ?? 0) => page!.sizes[at] == null ? '' : fileSize(page!.sizes[at]!),
                        _ => '',
                      },
                      warn: page?.release?.files.indexOf(file) == i && i < (page?.sizes.length ?? 0) && page!.sizes[i] == null
                          ? 'It is no longer in its folder'
                          : '',
                      end: IconButton(
                        tooltip: 'Take ${fileName(file)} off',
                        icon: const Icon(Icons.close_rounded, color: muted, size: 21),
                        onPressed: uploading ? null : () => _change(_here!.changed(files: [...here.files]..removeAt(i))),
                      ),
                    ),
                  FormRow(
                    lead: rowGlyph(Icons.computer_rounded),
                    title: here.files.isEmpty ? 'No files yet' : 'More files',
                    about: 'Add them on ${desk.pc.name}, in the same release there',
                  ),
                ]),
              ],
      ),
      bottomNavigationBar: here == null || uploading
          ? null
          : Foot(
              Choices(
                no: FilledButton(
                  style: quietButton,
                  onPressed: ready ? _save : null,
                  child: const Text('Save as draft', maxLines: 1, overflow: TextOverflow.ellipsis),
                ),
                yes: FilledButton(onPressed: ready ? _publish : null, child: Text(sending ? 'One moment' : 'Publish')),
              ),
            ),
    );
  }
}
