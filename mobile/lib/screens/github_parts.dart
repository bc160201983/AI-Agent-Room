import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../desk.dart';
import '../form.dart';
import '../github.dart';
import '../markdown.dart';
import '../state.dart';
import '../ui.dart';
import 'room.dart';

// What the pages about GitHub are made of.

const openMark = Icon(Icons.adjust_rounded, size: 20, color: liveColor);
const small = TextStyle(color: muted, fontSize: 14, height: 1.4);
const wordsColor = Color(0xFFDCDCE0);
const bigTitle = TextStyle(color: textColor, fontSize: 23, height: 1.25, fontWeight: FontWeight.w600, letterSpacing: -0.6);
// The second button on a sheet, which is lighter than the page.
final sheetButton = FilledButton.styleFrom(backgroundColor: const Color(0xFF33333A), foregroundColor: textColor);

const _months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

// 15 Dec, and the year when it is another one.
String day(DateTime time) => '${time.day} ${_months[time.month - 1]}${time.year == DateTime.now().year ? '' : ' ${time.year}'}';

// 4h, 9d, and the day after a month.
String when(DateTime time) {
  final gap = DateTime.now().difference(time);
  if (gap.inMinutes < 1) return 'now';
  if (gap.inHours < 1) return '${gap.inMinutes}m';
  if (gap.inDays < 1) return '${gap.inHours}h';
  return gap.inDays < 31 ? '${gap.inDays}d' : day(time);
}

// 3,725
String grouped(int n) => '$n'.replaceAllMapped(RegExp(r'\B(?=(\d{3})+$)'), (_) => ',');

String fileSize(int bytes) {
  if (bytes < 1024) return '$bytes bytes';
  var (size, unit) = (bytes / 1024, 'KB');
  for (final next in const ['MB', 'GB']) {
    if (size < 1000) break;
    (size, unit) = (size / 1024, next);
  }
  return '${size.toStringAsFixed(size < 10 ? 1 : 0)} $unit';
}

Color labelColor(String hex) => Color(0xFF000000 | (hex.length == 6 ? int.tryParse(hex, radix: 16) ?? 0x93939C : 0x93939C));

const _links = MethodChannel('agent_room/links');

// Opens a web page in the phone's browser. Nothing else can be opened, whatever stands in the text of an issue.
Future<void> openLink(BuildContext context, String address) async {
  final page = Uri.tryParse(address);
  if (page == null || !const {'http', 'https'}.contains(page.scheme) || page.host.isEmpty) return showProblem(context, 'This link can\'t be opened.');
  var opened = false;
  try {
    opened = await _links.invokeMethod<bool>('open', address) ?? false;
  } on PlatformException {
    // Told below.
  } on MissingPluginException {
    // Not on Android.
  }
  if (opened || !context.mounted) return;
  await Clipboard.setData(ClipboardData(text: address));
  if (context.mounted) showProblem(context, 'No browser opened it, so the link is copied.');
}

// The bar at the top: what the page is about, and which project or PC it belongs to.
AppBar gitBar(BuildContext context, String title, {String sub = '', Widget? field, Widget? below, List<Widget> actions = const []}) => AppBar(
  toolbarHeight: 60,
  titleSpacing: 2,
  leading: IconButton(
    tooltip: 'Back',
    icon: const Icon(Icons.arrow_back_rounded, color: soft),
    onPressed: () => Navigator.maybePop(context),
  ),
  title:
      field ??
      Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(title, maxLines: 1, overflow: TextOverflow.ellipsis),
          if (sub.isNotEmpty)
            Text(
              sub,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(color: muted, fontSize: 13.5, fontWeight: FontWeight.w400, letterSpacing: 0),
            ),
        ],
      ),
  actions: [...actions, const SizedBox(width: 6)],
  bottom: below == null
      ? null
      : PreferredSize(
          preferredSize: const Size.fromHeight(54),
          child: Padding(padding: const EdgeInsets.fromLTRB(side, 2, side, 10), child: below),
        ),
);

class BarButton extends StatelessWidget {
  const BarButton(this.icon, this.name, this.onTap, {super.key, this.size = 24, this.width = 48});
  final IconData icon;
  final String name;
  final VoidCallback? onTap;
  final double size;
  final double width;
  @override
  Widget build(BuildContext context) => IconButton(
    tooltip: name,
    padding: EdgeInsets.zero,
    constraints: BoxConstraints.tightFor(width: width, height: 48),
    style: IconButton.styleFrom(tapTargetSize: MaterialTapTargetSize.shrinkWrap),
    icon: Icon(icon, color: soft, size: size),
    onPressed: onTap,
  );
}

// What else can be done here, behind three dots.
class BarMenu extends StatelessWidget {
  const BarMenu(this.choices, {super.key, this.on = true, this.width = 48});
  final Map<String, VoidCallback> choices;
  // Off while something is on its way to GitHub.
  final bool on;
  final double width;
  @override
  Widget build(BuildContext context) => choices.isEmpty
      ? const SizedBox()
      : SizedBox(
          width: width,
          child: PopupMenuButton<String>(
            tooltip: 'More',
            enabled: on,
            padding: EdgeInsets.zero,
            icon: const Icon(Icons.more_vert_rounded, color: soft),
            onSelected: (name) => choices[name]?.call(),
            itemBuilder: (_) => [for (final name in choices.keys) PopupMenuItem(value: name, child: Text(name))],
          ),
        );
}

// A small word on a tile, such as a label. It keeps 4 above and below for a finger.
class Tag extends StatelessWidget {
  const Tag(this.text, {super.key, this.dot, this.icon, this.color = soft, this.onTap});
  final String text;
  final Color? dot;
  final IconData? icon;
  final Color color;
  final VoidCallback? onTap;
  @override
  Widget build(BuildContext context) {
    final tile = Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Container(
        constraints: const BoxConstraints(minHeight: 28),
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
        decoration: BoxDecoration(color: raised, borderRadius: BorderRadius.circular(9)),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (dot != null) ...[
              Container(
                width: 8,
                height: 8,
                decoration: BoxDecoration(color: dot, shape: BoxShape.circle),
              ),
              const SizedBox(width: 7),
            ],
            if (icon != null) ...[Icon(icon, size: 15, color: color), const SizedBox(width: 6)],
            Flexible(
              child: Text(
                text,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(color: color, fontSize: 13.5, fontWeight: FontWeight.w500),
              ),
            ),
          ],
        ),
      ),
    );
    return onTap == null
        ? tile
        : Semantics(
            button: true,
            child: GestureDetector(behavior: HitTestBehavior.opaque, onTap: onTap, child: tile),
          );
  }
}

Widget tags(List<Widget> all) => Wrap(spacing: 8, children: all);

// One issue, pull request or release in a list.
class GitRow extends StatelessWidget {
  const GitRow({super.key, required this.mark, required this.title, required this.about, this.end, required this.onTap});
  final Widget mark;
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
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Padding(padding: const EdgeInsets.only(top: 1), child: mark),
            const SizedBox(width: 13),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(title, maxLines: 2, overflow: TextOverflow.ellipsis, style: rowName),
                  Text(about, maxLines: 1, overflow: TextOverflow.ellipsis, style: small),
                ],
              ),
            ),
            if (end != null) ...[const SizedBox(width: 10), end!],
          ],
        ),
      ),
    ),
  );
}

// How much was said, and when last.
class Talk extends StatelessWidget {
  const Talk(this.comments, this.last, {super.key, this.checks = ''});
  final int comments;
  final DateTime last;
  final String checks;
  @override
  Widget build(BuildContext context) => Row(
    mainAxisSize: MainAxisSize.min,
    children: [
      if (checks == 'passed' || checks == 'failed') ...[
        Icon(
          checks == 'passed' ? Icons.check_circle_outline_rounded : Icons.error_outline_rounded,
          size: 15,
          color: checks == 'passed' ? liveColor : danger,
          semanticLabel: checks == 'passed' ? 'Checks passed' : 'A check failed',
        ),
        const SizedBox(width: 10),
      ] else if (checks == 'running') ...[
        const Ring(size: 12),
        const SizedBox(width: 10),
      ],
      if (comments > 0) ...[
        const Icon(Icons.chat_bubble_outline_rounded, size: 14, color: muted, semanticLabel: 'Comments'),
        const SizedBox(width: 4),
        Text('$comments', style: small),
        const SizedBox(width: 10),
      ],
      Text(when(last), style: small),
    ],
  );
}

Widget issueRow(IssueLine issue, VoidCallback onTap) => GitRow(
  mark: issue.open
      ? openMark
      : Icon(issue.reason == null || issue.reason == 'completed' ? Icons.check_circle_outline_rounded : Icons.block_rounded, size: 20, color: muted),
  title: issue.title,
  about: '#${issue.number} by ${issue.by}',
  end: Talk(issue.comments, issue.last),
  onTap: onTap,
);

Widget pullRow(PullLine pull, VoidCallback onTap) => GitRow(
  mark: Icon(Icons.merge_rounded, size: 20, color: pull.open && !pull.draft ? liveColor : muted),
  title: pull.title,
  about: ['#${pull.number} by ${pull.by}', if (pull.merged) 'merged' else if (!pull.open) 'closed' else if (pull.draft) 'draft'].join(', '),
  end: Talk(pull.comments, pull.last, checks: pull.open ? pull.checks : ''),
  onTap: onTap,
);

// Text from GitHub. Links open in the browser.
class GitWords extends StatelessWidget {
  const GitWords(this.text, {super.key});
  final String text;
  @override
  Widget build(BuildContext context) => MarkdownText(text, color: wordsColor, onLink: (address) => openLink(context, address));
}

// What somebody wrote, under their name.
class SaidView extends StatelessWidget {
  const SaidView({super.key, required this.by, required this.at, required this.body, this.about = ''});
  final String by;
  final DateTime at;
  final String body;
  // What they did besides, such as approving the work.
  final String about;
  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      Row(
        children: [
          ExcludeSemantics(
            child: Container(
              width: 32,
              height: 32,
              alignment: Alignment.center,
              decoration: BoxDecoration(color: raised, borderRadius: BorderRadius.circular(10)),
              child: Text(
                by.isEmpty ? '?' : by[0].toUpperCase(),
                textScaler: TextScaler.noScaling,
                style: const TextStyle(color: soft, fontSize: 14, fontWeight: FontWeight.w600),
              ),
            ),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(by, maxLines: 1, overflow: TextOverflow.ellipsis, style: rowName),
                if (about.isNotEmpty) Text(about, style: small),
              ],
            ),
          ),
          const SizedBox(width: 10),
          Text(DateTime.now().difference(at).inHours < 24 ? when(at) : day(at), style: small),
        ],
      ),
      if (body.trim().isNotEmpty) ...[const SizedBox(height: 10), GitWords(body)],
    ],
  );
}

// One press at a time. What went wrong is said at the bottom of the page.
mixin Sending<T extends StatefulWidget> on State<T> {
  bool sending = false;

  Future<bool> send(Future<void> Function() work) async {
    if (sending) return false;
    setState(() => sending = true);
    try {
      await work();
      return true;
    } catch (err) {
      if (mounted) showProblem(context, err);
      return false;
    } finally {
      if (mounted) setState(() => sending = false);
    }
  }

  void say(String text) {
    if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(text)));
  }
}

// Follows a project for as long as the page is open.
mixin Follows<T extends StatefulWidget> on State<T> {
  Desk get desk;
  Project? get page => desk.page;

  @override
  void initState() {
    super.initState();
    desk.pc.app.addListener(_moved);
    desk.addListener(changed);
    desk.load();
  }

  @override
  void dispose() {
    desk.pc.app.removeListener(_moved);
    desk.removeListener(changed);
    super.dispose();
  }

  // The PC came back or went away. When it was removed, its projects went with it.
  void _moved() {
    if (!mounted) return;
    if (desk.pc.app.pcs.contains(desk.pc)) {
      setState(() {});
    } else {
      Navigator.of(context).popUntil((route) => route.isFirst);
    }
  }

  void changed() {
    if (mounted) setState(() {});
  }
}

// Asks before something that others will see.
Future<bool> sure(
  BuildContext context, {
  required String title,
  required String about,
  required String yes,
  String no = 'Cancel',
  List<Widget> rows = const [],
}) async =>
    await showSheet<bool>(
      context,
      (context) => Sheet(
        title: title,
        about: about,
        slivers: [if (rows.isNotEmpty) Sheet.part(Group(rows, sheet: true)), if (rows.isNotEmpty) Sheet.part(const SizedBox(height: 18))],
        below: Choices(
          no: FilledButton(style: sheetButton, onPressed: () => Navigator.pop(context, false), child: Text(no)),
          yes: FilledButton(onPressed: () => Navigator.pop(context, true), child: Text(yes)),
        ),
      ),
    ) ??
    false;

// One of a few, chosen with a tap that closes the sheet.
class PickSheet extends StatefulWidget {
  const PickSheet({super.key, required this.title, this.about = '', required this.options, required this.chosen, this.icon = Icons.call_split_rounded});
  final String title;
  final String about;
  final List<String> options;
  final String chosen;
  final IconData icon;
  @override
  State<PickSheet> createState() => _PickSheetState();
}

class _PickSheetState extends State<PickSheet> {
  final _find = TextEditingController();

  @override
  void dispose() {
    _find.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final words = _find.text.trim().toLowerCase();
    final shown = [
      for (final option in widget.options)
        if (option.toLowerCase().contains(words)) option,
    ];
    return Sheet(
      title: widget.title,
      about: widget.about,
      slivers: [
        if (widget.options.length > 9)
          Sheet.part(
            Padding(
              padding: const EdgeInsets.only(bottom: 12),
              child: WordsBox(name: 'Find', text: _find, code: true, sheet: true, onChanged: (_) => setState(() {})),
            ),
          ),
        Sheet.part(
          Group([
            for (final option in shown)
              FormRow(
                lead: rowGlyph(widget.icon),
                title: option,
                end: option == widget.chosen ? chosenMark : null,
                onTap: () => Navigator.pop(context, option),
              ),
          ], sheet: true),
        ),
      ],
    );
  }
}

// The one big button of a page, at its foot.
class Foot extends StatelessWidget {
  const Foot(this.child, {super.key});
  final Widget child;
  @override
  Widget build(BuildContext context) => SafeArea(
    child: Padding(padding: const EdgeInsets.fromLTRB(side, 10, side, 10), child: child),
  );
}

void openWorker(BuildContext context, Desk desk, Worker worker) => Navigator.of(context).push(
  MaterialPageRoute<void>(
    builder: (_) => RoomScreen(app: desk.pc.app, pc: desk.pc, roomId: worker.room, name: worker.name),
  ),
);

// Why nothing can be written by an agent there.
String noWriter(Pc pc) => 'Connect Claude or ChatGPT on ${pc.name} first, in Settings.';

// What is shown instead of a page that isn't there yet.
class Nothing extends StatelessWidget {
  const Nothing({super.key, this.problem, required this.onAgain});
  final String? problem;
  final VoidCallback onAgain;
  @override
  Widget build(BuildContext context) => problem == null
      ? const Padding(
          padding: EdgeInsets.all(36),
          child: Center(child: Ring(size: 24)),
        )
      : Note(text: problem!, action: 'Try again', onAction: onAgain);
}

Widget quietLine(String text) => Padding(
  padding: const EdgeInsets.symmetric(horizontal: side, vertical: 8),
  child: Text(text, style: const TextStyle(color: muted, fontSize: 14.5, height: 1.45)),
);
