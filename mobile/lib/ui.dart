import 'dart:async';
import 'dart:math' show pi;

import 'package:material_ui/material_ui.dart';

// The PC app's look: two greys carry the layout, and text is near white.
const canvas = Color(0xFF111113);
const card = Color(0xFF1B1B1E);
const raised = Color(0xFF27272C);
const well = Color(0xFF0C0C0E);
const line = Color(0xFF232327);
const edge = Color(0xFF2E2E34);
const textColor = Color(0xFFECECEF);
const soft = Color(0xFFB9B9C0);
const muted = Color(0xFF93939C);
const faint = Color(0xFF66666F);
const paper = Color(0xFFF2F2F4);
const ink = Color(0xFF111113);
// Color only marks what is live, what needs you and what went wrong.
const liveColor = Color(0xFF4FD6A1);
const askColor = Color(0xFFF5B84F);
const danger = Color(0xFFF08377);

const tabular = [FontFeature.tabularFigures()];

ThemeData appTheme() {
  final scheme = ColorScheme.fromSeed(seedColor: paper, brightness: Brightness.dark).copyWith(
    primary: paper,
    onPrimary: ink,
    secondaryContainer: raised,
    onSecondaryContainer: textColor,
    surface: canvas,
    onSurface: textColor,
    onSurfaceVariant: muted,
    outline: edge,
    outlineVariant: line,
    surfaceTint: Colors.transparent,
    error: danger,
  );
  const plain = TextStyle(letterSpacing: 0);
  final rounded = RoundedRectangleBorder(borderRadius: BorderRadius.circular(14));
  const label = TextStyle(fontFamily: 'Inter', letterSpacing: -0.1, fontSize: 15.5, fontWeight: FontWeight.w600);
  return ThemeData(
    colorScheme: scheme,
    fontFamily: 'Inter',
    scaffoldBackgroundColor: canvas,
    textTheme: const TextTheme(
      headlineSmall: plain,
      titleLarge: plain,
      titleMedium: plain,
      titleSmall: plain,
      bodyLarge: plain,
      bodyMedium: plain,
      bodySmall: plain,
      labelLarge: label,
      labelMedium: plain,
      labelSmall: plain,
    ),
    appBarTheme: const AppBarTheme(
      backgroundColor: canvas,
      foregroundColor: textColor,
      elevation: 0,
      scrolledUnderElevation: 0,
      iconTheme: IconThemeData(color: soft, size: 24),
      titleTextStyle: TextStyle(fontFamily: 'Inter', color: textColor, fontSize: 18, fontWeight: FontWeight.w600, letterSpacing: -0.3),
    ),
    dividerColor: line,
    progressIndicatorTheme: const ProgressIndicatorThemeData(color: liveColor),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        backgroundColor: paper,
        foregroundColor: ink,
        disabledBackgroundColor: raised,
        disabledForegroundColor: muted,
        minimumSize: const Size(0, 48),
        padding: const EdgeInsets.symmetric(horizontal: 16),
        textStyle: label,
        shape: rounded,
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: TextButton.styleFrom(foregroundColor: textColor, textStyle: label, shape: rounded),
    ),
    inputDecorationTheme: const InputDecorationTheme(
      filled: true,
      fillColor: card,
      floatingLabelBehavior: FloatingLabelBehavior.always,
      contentPadding: EdgeInsets.fromLTRB(16, 12, 16, 13),
      border: FieldBorder(borderSide: BorderSide(color: Colors.transparent)),
      enabledBorder: FieldBorder(borderSide: BorderSide(color: Colors.transparent)),
      focusedBorder: FieldBorder(borderSide: BorderSide(color: muted, width: 1.5)),
      hintStyle: TextStyle(color: muted),
      labelStyle: TextStyle(color: muted),
      floatingLabelStyle: TextStyle(color: muted),
      helperStyle: TextStyle(color: muted, fontSize: 13),
    ),
    textSelectionTheme: TextSelectionThemeData(cursorColor: paper, selectionColor: liveColor.withValues(alpha: 0.3), selectionHandleColor: liveColor),
    popupMenuTheme: PopupMenuThemeData(
      color: raised,
      surfaceTintColor: Colors.transparent,
      textStyle: const TextStyle(fontFamily: 'Inter', color: textColor, fontSize: 15.5),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(16)),
    ),
    switchTheme: SwitchThemeData(
      thumbColor: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.selected) ? ink : soft),
      trackColor: WidgetStateProperty.resolveWith((s) => s.contains(WidgetState.selected) ? paper : raised),
      trackOutlineColor: const WidgetStatePropertyAll(Colors.transparent),
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: raised,
      contentTextStyle: const TextStyle(fontFamily: 'Inter', color: textColor, fontSize: 14.5, height: 1.4),
      behavior: SnackBarBehavior.floating,
      shape: rounded,
    ),
  );
}

// The second choice next to a white or amber button.
final quietButton = FilledButton.styleFrom(backgroundColor: raised, foregroundColor: textColor);

// The space at both sides of every page.
const side = 18.0;

const headline = TextStyle(color: textColor, fontSize: 29, height: 1.14, fontWeight: FontWeight.w600, letterSpacing: -0.9);
const sectionTitle = TextStyle(color: textColor, fontSize: 17, height: 1.3, fontWeight: FontWeight.w600, letterSpacing: -0.3);

// Two buttons side by side, or one above the other when large text would break their words.
class Choices extends StatelessWidget {
  const Choices({super.key, required this.no, required this.yes});
  final Widget no;
  final Widget yes;
  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, box) {
      if (box.maxWidth / MediaQuery.textScalerOf(context).scale(1) < 250) {
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [yes, const SizedBox(height: 8), no]);
      }
      return Row(
        children: [
          Expanded(flex: 4, child: no),
          const SizedBox(width: 10),
          Expanded(flex: 5, child: yes),
        ],
      );
    },
  );
}

// A box with the label inside, above the value.
class FieldBorder extends OutlineInputBorder {
  const FieldBorder({super.borderSide}) : super(borderRadius: const BorderRadius.all(Radius.circular(16)));
  @override
  bool get isOutline => false;
  @override
  FieldBorder copyWith({BorderSide? borderSide, BorderRadius? borderRadius, double? gapPadding}) => FieldBorder(borderSide: borderSide ?? this.borderSide);
  @override
  FieldBorder scale(double t) => FieldBorder(borderSide: borderSide.scale(t));
  @override
  ShapeBorder? lerpFrom(ShapeBorder? a, double t) =>
      a is FieldBorder ? FieldBorder(borderSide: BorderSide.lerp(a.borderSide, borderSide, t)) : super.lerpFrom(a, t);
  @override
  ShapeBorder? lerpTo(ShapeBorder? b, double t) =>
      b is FieldBorder ? FieldBorder(borderSide: BorderSide.lerp(borderSide, b.borderSide, t)) : super.lerpTo(b, t);
  // The label is inside the box, so the line has no gap for it.
  @override
  void paint(Canvas canvas, Rect rect, {double? gapStart, double gapExtent = 0, double gapPercentage = 0, TextDirection? textDirection}) =>
      super.paint(canvas, rect, textDirection: textDirection);
}

// Asks before something that can't be taken back.
Future<bool> confirm(BuildContext context, {required String title, required String body, required String yes, required String no}) async {
  final sure = await showDialog<bool>(
    context: context,
    builder: (context) => Dialog(
      backgroundColor: card,
      insetPadding: const EdgeInsets.symmetric(horizontal: 26, vertical: 24),
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(24)),
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(22),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Semantics(
              header: true,
              child: Text(
                title,
                style: const TextStyle(color: textColor, fontSize: 20, fontWeight: FontWeight.w600, letterSpacing: -0.4),
              ),
            ),
            const SizedBox(height: 10),
            Text(body, style: const TextStyle(color: soft, fontSize: 15.5, height: 1.5)),
            const SizedBox(height: 22),
            Choices(
              no: FilledButton(style: quietButton, onPressed: () => Navigator.pop(context, false), child: Text(no)),
              yes: FilledButton(onPressed: () => Navigator.pop(context, true), child: Text(yes)),
            ),
          ],
        ),
      ),
    ),
  );
  return sure == true;
}

// What to do with a room.
enum Away { archive, delete }

Future<Away?> askDelete(BuildContext context, {required String room, required String pc, required bool workstream, required bool busy}) => showDialog<Away>(
  context: context,
  builder: (context) => Dialog(
    backgroundColor: card,
    insetPadding: const EdgeInsets.symmetric(horizontal: 26, vertical: 24),
    shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(24)),
    child: SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(22, 22, 22, 12),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Semantics(
            header: true,
            child: Text(
              workstream ? 'Delete this workstream?' : 'Delete this room?',
              style: const TextStyle(color: textColor, fontSize: 20, fontWeight: FontWeight.w600, letterSpacing: -0.4),
            ),
          ),
          const SizedBox(height: 10),
          Text(
            '${busy ? 'Agents are working there, and they are stopped first. ' : ''}$room is deleted for good on $pc, with its chat${workstream ? ', board' : ''} and history. '
            'Project files stay. If you may need it again, archive it instead.',
            style: const TextStyle(color: soft, fontSize: 15.5, height: 1.5),
          ),
          const SizedBox(height: 22),
          FilledButton(
            style: FilledButton.styleFrom(backgroundColor: danger, foregroundColor: ink),
            onPressed: () => Navigator.pop(context, Away.delete),
            child: const Text('Delete'),
          ),
          const SizedBox(height: 8),
          FilledButton(style: quietButton, onPressed: () => Navigator.pop(context, Away.archive), child: const Text('Archive instead')),
          const SizedBox(height: 4),
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
        ],
      ),
    ),
  ),
);

const _names = {'claude': 'Claude', 'chatgpt': 'ChatGPT', 'gemini': 'Gemini', 'ollama': 'Ollama', 'openrouter': 'OpenRouter'};
String agentName(String? id) => _names[id] ?? (id == null || id.isEmpty ? 'Agent' : id);

const _verbs = {
  'search': ['Searching for', 'Searched for'],
  'read': ['Reading', 'Read'],
  'list': ['Listing', 'Listed'],
  'edit': ['Preparing edit', 'Proposed edit'],
  'review': ['Reviewing', 'Reviewed'],
  'command': ['Running', 'Ran'],
  'consult': ['Asking', 'Asked'],
  'handoff': ['Handing off to', 'Handed off to'],
  'memory': ['Updating', 'Updated'],
  'plan': ['Planning', 'Planned'],
};

String stepVerb(String kind, String state) {
  final verbs = _verbs[kind] ?? ['Working on', 'Worked on'];
  return switch (state) {
    'running' => verbs[0],
    'done' => verbs[1],
    // "Ran (failed)". It is over, so it isn't running.
    _ => '${verbs[1]} ($state)',
  };
}

// What the PC says an agent is doing while a command waits for an answer.
bool waiting(String doing) => doing == 'Waiting for your approval';

// How long something has taken, the way the PC app says it.
String elapsed(Duration gap) {
  final ms = gap.inMilliseconds;
  if (ms < 1000) return '<1s';
  if (ms < 60000) return '${gap.inSeconds}s';
  if (gap.inHours > 0) return '${gap.inHours}h ${gap.inMinutes % 60}m';
  return '${gap.inMinutes}m ${gap.inSeconds % 60}s';
}

// 950, 12.4K, 1.31M
String short(int n) => n < 1000
    ? '$n'
    : n < 100000
    ? '${(n / 1000).toStringAsFixed(1)}K'
    : n < 1000000
    ? '${(n / 1000).round()}K'
    : '${(n / 1000000).toStringAsFixed(n < 10000000 ? 2 : 1)}M';

// Models as people know them. The PC sends the names its agents' programs use.
String modelNames(String text) => text
    .replaceAllMapped(RegExp(r'\bclaude-([a-z]+)-(\d+)(?:-(\d{1,2}))?(?:-\d{8})?\b'), (m) => '${_capital(m[1]!)} ${m[2]}${m[3] == null ? '' : '.${m[3]}'}')
    .replaceAllMapped(RegExp(r'\bgemini-([\d.]+)((?:-[a-z]+)*)\b'), (m) => 'Gemini ${m[1]}${m[2]!.split('-').map(_capital).join(' ')}')
    .replaceAllMapped(RegExp(r'\bgpt-(\d[\d.]*)((?:-[a-z]+)*)\b'), (m) => 'GPT-${m[1]}${m[2]!.split('-').map(_capital).join(' ')}');

String _capital(String word) => word.isEmpty ? word : word[0].toUpperCase() + word.substring(1);

String money(double usd) => usd > 0 && usd < 0.01 ? 'under \$0.01' : '\$${usd.toStringAsFixed(2)}';

// "3", "3 and 4", "3, 4 and 5"
String listed(List<Object> all) => all.length < 2 ? all.join() : '${all.take(all.length - 1).join(', ')} and ${all.last}';

String since(DateTime now, DateTime? time) {
  if (time == null) return '';
  final gap = now.difference(time);
  return elapsed(gap.isNegative ? Duration.zero : gap);
}

// Rebuilds every second, for timers that count up.
class Ticking extends StatefulWidget {
  const Ticking({super.key, required this.builder});
  final Widget Function(BuildContext context, DateTime now) builder;
  @override
  State<Ticking> createState() => _TickingState();
}

class _TickingState extends State<Ticking> {
  late final Timer _timer;
  @override
  void initState() {
    super.initState();
    _timer = Timer.periodic(const Duration(seconds: 1), (_) => setState(() {}));
  }

  @override
  void dispose() {
    _timer.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.builder(context, DateTime.now());
}

const _months = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

// 15 Dec, and the year when it is another one.
String day(DateTime time) => '${time.day} ${_months[time.month - 1]}${time.year == DateTime.now().year ? '' : ' ${time.year}'}';

// 25 min, 4 h, 6 d, and the day after a week.
String ago(DateTime time) {
  final gap = DateTime.now().difference(time);
  if (gap.inSeconds < 60) return 'now';
  if (gap.inMinutes < 60) return '${gap.inMinutes} min';
  if (gap.inHours < 24) return '${gap.inHours} h';
  if (gap.inDays < 7) return '${gap.inDays} d';
  return day(time);
}

// The app's mark: a white tile with an A.
class Logo extends StatelessWidget {
  const Logo({super.key, this.size = 40});
  final double size;
  @override
  Widget build(BuildContext context) => CustomPaint(size: Size.square(size), painter: const _LogoPainter());
}

class _LogoPainter extends CustomPainter {
  const _LogoPainter();
  @override
  void paint(Canvas canvas, Size size) {
    canvas.scale(size.width / 24);
    canvas.drawRRect(RRect.fromRectAndRadius(const Rect.fromLTWH(0, 0, 24, 24), const Radius.circular(7)), Paint()..color = const Color(0xFFF4F4F5));
    canvas.drawPath(
      Path()
        ..moveTo(6.5, 17)
        ..lineTo(12, 6.5)
        ..lineTo(17.5, 17)
        ..moveTo(8.7, 13.3)
        ..lineTo(15.3, 13.3),
      Paint()
        ..color = ink
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.2
        ..strokeCap = StrokeCap.round
        ..strokeJoin = StrokeJoin.round,
    );
  }

  @override
  bool shouldRepaint(_LogoPainter old) => false;
}

// The color of each agent's mark. Everything else about an agent stays grey.
Color agentColor(String? agent) => switch (agent) {
  'claude' => const Color(0xFFF08A64),
  'chatgpt' => const Color(0xFF4FD6A1),
  'gemini' => const Color(0xFF7DA7FF),
  'openrouter' => const Color(0xFFB79CFF),
  _ => soft,
};

// Each agent's own mark, the same shapes as on the PC. Screen readers hear its name.
class AgentMark extends StatelessWidget {
  const AgentMark(this.agent, {super.key, this.size = 15, this.quiet = false});
  final String? agent;
  final double size;
  // Grey, for work that is over.
  final bool quiet;
  @override
  Widget build(BuildContext context) => Semantics(
    label: agentName(agent),
    child: switch (agent) {
      'claude' || 'chatgpt' || 'gemini' => CustomPaint(size: Size.square(size), painter: _MarkPainter(agent!, quiet)),
      'ollama' => Icon(Icons.view_in_ar_outlined, size: size, color: quiet ? muted : agentColor(agent)),
      'openrouter' => Icon(Icons.hub_outlined, size: size, color: quiet ? muted : agentColor(agent)),
      _ => Icon(Icons.circle_outlined, size: size, color: muted),
    },
  );
}

class _MarkPainter extends CustomPainter {
  const _MarkPainter(this.agent, this.quiet);
  final String agent;
  final bool quiet;
  @override
  void paint(Canvas canvas, Size size) {
    canvas.scale(size.width / 36);
    final paint = Paint()..color = quiet ? muted : agentColor(agent);
    void turned(int count, void Function(int i) draw) {
      for (var i = 0; i < count; i++) {
        canvas.save();
        canvas.translate(18, 18);
        canvas.rotate(i * 2 * pi / count);
        canvas.translate(-18, -18);
        draw(i);
        canvas.restore();
      }
    }

    if (agent == 'claude') {
      turned(13, (i) {
        final ray = i.isOdd
            ? const [Offset(16.1, 18), Offset(16, 2), Offset(19, 1.5), Offset(19.8, 18)]
            : const [Offset(16.1, 18), Offset(16.6, 3), Offset(20, 3.4), Offset(19.8, 18)];
        canvas.drawPath(Path()..addPolygon(ray, true), paint);
      });
    } else if (agent == 'chatgpt') {
      paint
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.05
        ..strokeJoin = StrokeJoin.round;
      final petal = Path()
        ..moveTo(13.2, 20.77)
        ..lineTo(13.2, 10.6)
        ..lineTo(21.6, 5.75)
        ..arcToPoint(const Offset(31.85, 14.6), radius: const Radius.circular(7.2));
      turned(6, (_) => canvas.drawPath(petal, paint));
    } else {
      canvas.drawPath(
        Path()
          ..moveTo(18, 0)
          ..quadraticBezierTo(20, 15.6, 36, 18)
          ..quadraticBezierTo(20.5, 20.2, 18, 36)
          ..quadraticBezierTo(15.8, 20.5, 0, 18)
          ..quadraticBezierTo(15.5, 15.6, 18, 0),
        paint,
      );
    }
  }

  @override
  bool shouldRepaint(_MarkPainter old) => old.agent != agent || old.quiet != quiet;
}

// An agent's mark on a tile in a dark shade of its own color.
class MarkTile extends StatelessWidget {
  const MarkTile(this.agent, {super.key, this.size = 32, this.quiet = false});
  final String? agent;
  final double size;
  final bool quiet;
  @override
  Widget build(BuildContext context) => Container(
    width: size,
    height: size,
    alignment: Alignment.center,
    decoration: BoxDecoration(
      color: quiet ? raised : Color.alphaBlend(agentColor(agent).withValues(alpha: 0.17), card),
      borderRadius: BorderRadius.circular(size * 0.32),
    ),
    child: AgentMark(agent, size: size * 0.58, quiet: quiet),
  );
}

// Shown wherever an agent is working.
class Ring extends StatelessWidget {
  const Ring({super.key, this.size = 13});
  final double size;
  @override
  Widget build(BuildContext context) => SizedBox(
    width: size,
    height: size,
    child: CircularProgressIndicator(strokeWidth: 1.8, color: liveColor, backgroundColor: liveColor.withValues(alpha: 0.22)),
  );
}

// One piece for each task, filled as they are done. Many tasks share one line.
class TaskBar extends StatelessWidget {
  const TaskBar({super.key, required this.done, required this.total, this.color = paper, this.height = 5});
  final int done;
  final int total;
  final Color color;
  final double height;
  @override
  Widget build(BuildContext context) => CustomPaint(size: Size(double.infinity, height), painter: _TaskBarPainter(done, total, color));
}

class _TaskBarPainter extends CustomPainter {
  const _TaskBarPainter(this.done, this.total, this.color);
  final int done;
  final int total;
  final Color color;
  @override
  void paint(Canvas canvas, Size size) {
    final round = Radius.circular(size.height / 2);
    void piece(double from, double to, Color color) => canvas.drawRRect(RRect.fromLTRBR(from, 0, to, size.height, round), Paint()..color = color);
    const gap = 4.0;
    if (total <= 0) return;
    final width = (size.width - gap * (total - 1)) / total;
    if (width < size.height * 1.6) {
      piece(0, size.width, edge);
      if (done > 0) piece(0, size.width * done / total, color);
      return;
    }
    for (var i = 0; i < total; i++) {
      piece(i * (width + gap), i * (width + gap) + width, i < done ? color : edge);
    }
  }

  @override
  bool shouldRepaint(_TaskBarPainter old) => old.done != done || old.total != total || old.color != color;
}

// How many of a workstream's tasks are done, as a ring that closes.
class TaskRing extends StatelessWidget {
  const TaskRing({super.key, required this.done, required this.total, this.size = 34});
  final int done;
  final int total;
  final double size;
  @override
  Widget build(BuildContext context) => CustomPaint(size: Size.square(size), painter: _TaskRingPainter(total > 0 ? done / total : 0));
}

class _TaskRingPainter extends CustomPainter {
  const _TaskRingPainter(this.share);
  final double share;
  @override
  void paint(Canvas canvas, Size size) {
    final stroke = size.width * 0.1;
    final box = (Offset.zero & size).deflate(stroke / 2);
    final paint = Paint()
      ..style = PaintingStyle.stroke
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round
      ..strokeWidth = stroke;
    canvas.drawOval(box, paint..color = edge);
    if (share > 0) canvas.drawArc(box, -pi / 2, 2 * pi * share, false, paint..color = share >= 1 ? soft : paper);
    if (share >= 1) {
      final w = size.width;
      canvas.drawPath(Path()..addPolygon([Offset(w * .32, w * .52), Offset(w * .45, w * .64), Offset(w * .69, w * .38)], false), paint..color = soft);
    }
  }

  @override
  bool shouldRepaint(_TaskRingPainter old) => old.share != share;
}

// Fades in and out while the line to a PC is being opened, unless the phone asks for less motion.
class Breathing extends StatefulWidget {
  const Breathing({super.key, required this.child});
  final Widget child;
  @override
  State<Breathing> createState() => _BreathingState();
}

class _BreathingState extends State<Breathing> with SingleTickerProviderStateMixin {
  late final _beat = AnimationController(vsync: this, duration: const Duration(milliseconds: 1100), lowerBound: 0.45);

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (MediaQuery.disableAnimationsOf(context)) {
      _beat.value = 1;
    } else if (!_beat.isAnimating) {
      _beat.repeat(reverse: true);
    }
  }

  @override
  void dispose() {
    _beat.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => FadeTransition(opacity: _beat, child: widget.child);
}

// A plain note in the page: what is wrong, and what to do about it.
class Note extends StatelessWidget {
  const Note({super.key, required this.text, this.color = soft, this.action, this.onAction});
  final String text;
  final Color color;
  final String? action;
  final VoidCallback? onAction;
  @override
  Widget build(BuildContext context) {
    final words = Text(text, style: TextStyle(color: color, fontSize: 14.5, height: 1.45));
    final button = action == null ? null : TextButton(onPressed: onAction, child: Text(action!));
    // With large text the button goes below, so the words keep the full width.
    final below = button != null && MediaQuery.textScalerOf(context).scale(1) > 1.5;
    return Container(
      width: double.infinity,
      padding: EdgeInsets.fromLTRB(16, 14, button == null || below ? 16 : 6, below ? 6 : 14),
      decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(18)),
      child: button == null
          ? words
          : below
          ? Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                words,
                Transform.translate(offset: const Offset(-12, 0), child: button),
              ],
            )
          : Row(
              children: [
                Expanded(child: words),
                button,
              ],
            ),
    );
  }
}

void showProblem(BuildContext context, Object err) {
  ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$err')));
}
