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
const muted = Color(0xFF8F8F98);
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
  final rounded = RoundedRectangleBorder(borderRadius: BorderRadius.circular(12));
  return ThemeData(
    colorScheme: scheme,
    scaffoldBackgroundColor: canvas,
    textTheme: const TextTheme(
      headlineSmall: plain, titleLarge: plain, titleMedium: plain, titleSmall: plain, bodyLarge: plain, bodyMedium: plain,
      bodySmall: plain, labelLarge: TextStyle(letterSpacing: 0, fontSize: 15, fontWeight: FontWeight.w500), labelMedium: plain, labelSmall: plain,
    ),
    appBarTheme: const AppBarTheme(backgroundColor: canvas, foregroundColor: textColor, elevation: 0, scrolledUnderElevation: 0),
    dividerColor: line,
    progressIndicatorTheme: const ProgressIndicatorThemeData(color: liveColor),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        backgroundColor: paper,
        foregroundColor: ink,
        disabledBackgroundColor: raised,
        disabledForegroundColor: muted,
        minimumSize: const Size(0, 46),
        padding: const EdgeInsets.symmetric(horizontal: 14),
        shape: rounded,
      ),
    ),
    inputDecorationTheme: const InputDecorationTheme(
      filled: true,
      fillColor: card,
      floatingLabelBehavior: FloatingLabelBehavior.always,
      contentPadding: EdgeInsets.fromLTRB(16, 11, 16, 12),
      border: FieldBorder(borderSide: BorderSide(color: edge)),
      enabledBorder: FieldBorder(borderSide: BorderSide(color: edge)),
      focusedBorder: FieldBorder(borderSide: BorderSide(color: muted)),
      hintStyle: TextStyle(color: muted),
      labelStyle: TextStyle(color: muted),
      floatingLabelStyle: TextStyle(color: muted),
      helperStyle: TextStyle(color: muted, fontSize: 12.5),
    ),
    textSelectionTheme: TextSelectionThemeData(cursorColor: paper, selectionColor: liveColor.withValues(alpha: 0.3), selectionHandleColor: liveColor),
    popupMenuTheme: PopupMenuThemeData(
      color: card,
      surfaceTintColor: Colors.transparent,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14), side: const BorderSide(color: edge)),
    ),
    snackBarTheme: SnackBarThemeData(
      backgroundColor: raised,
      contentTextStyle: const TextStyle(color: textColor, fontSize: 14),
      behavior: SnackBarBehavior.floating,
      shape: rounded,
    ),
  );
}

// The second choice next to a white or amber button.
final quietButton = FilledButton.styleFrom(backgroundColor: raised, foregroundColor: textColor);

// Two buttons side by side, or one above the other when large text would break their words.
class Choices extends StatelessWidget {
  const Choices({super.key, required this.no, required this.yes});
  final Widget no;
  final Widget yes;
  @override
  Widget build(BuildContext context) => LayoutBuilder(builder: (context, box) {
        if (box.maxWidth / MediaQuery.textScalerOf(context).scale(1) < 250) {
          return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [yes, const SizedBox(height: 8), no]);
        }
        return Row(children: [Expanded(flex: 4, child: no), const SizedBox(width: 10), Expanded(flex: 5, child: yes)]);
      });
}

// A box with the label inside, above the value.
class FieldBorder extends OutlineInputBorder {
  const FieldBorder({super.borderSide}) : super(borderRadius: const BorderRadius.all(Radius.circular(14)));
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
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(20), side: const BorderSide(color: edge)),
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(20),
        child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.start, children: [
          Semantics(header: true, child: Text(title, style: const TextStyle(color: textColor, fontSize: 19, fontWeight: FontWeight.w500))),
          const SizedBox(height: 10),
          Text(body, style: const TextStyle(color: soft, fontSize: 15, height: 1.45)),
          const SizedBox(height: 20),
          Choices(
            no: FilledButton(style: quietButton, onPressed: () => Navigator.pop(context, false), child: Text(no)),
            yes: FilledButton(onPressed: () => Navigator.pop(context, true), child: Text(yes)),
          ),
        ]),
      ),
    ),
  );
  return sure == true;
}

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
  return state == 'running' ? verbs[0] : state == 'done' ? verbs[1] : '${verbs[0]} ($state)';
}

String stepText(String kind, String state, String target) => '${stepVerb(kind, state)} $target';

// What the PC says an agent is doing while a command waits for an answer.
bool waiting(String doing) => doing == 'Waiting for your approval';

// How long something has taken, the way the PC app says it.
String elapsed(Duration gap) {
  final ms = gap.inMilliseconds;
  if (ms < 1000) return '<1s';
  if (ms < 60000) return '${gap.inSeconds}s';
  return '${gap.inMinutes}m ${gap.inSeconds % 60}s';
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

String ago(DateTime time) {
  final gap = DateTime.now().difference(time);
  if (gap.inSeconds < 60) return 'now';
  if (gap.inMinutes < 60) return '${gap.inMinutes} min';
  if (gap.inHours < 24) return '${gap.inHours} h';
  if (gap.inDays < 7) return '${gap.inDays} d';
  return '${time.day}/${time.month}/${time.year}';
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
          'ollama' => Icon(Icons.view_in_ar_outlined, size: size, color: muted),
          'openrouter' => Icon(Icons.hub_outlined, size: size, color: muted),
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
    final paint = Paint()
      ..color = quiet
          ? muted
          : switch (agent) {
              'claude' => const Color(0xFFF08A64),
              'chatgpt' => const Color(0xFF4FD6A1),
              _ => const Color(0xFF7DA7FF),
            };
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
        final ray = i.isOdd ? const [Offset(16.1, 18), Offset(16, 2), Offset(19, 1.5), Offset(19.8, 18)] : const [Offset(16.1, 18), Offset(16.6, 3), Offset(20, 3.4), Offset(19.8, 18)];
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

// An agent's mark on a small tile, beside its messages.
class MarkTile extends StatelessWidget {
  const MarkTile(this.agent, {super.key, this.size = 32});
  final String? agent;
  final double size;
  @override
  Widget build(BuildContext context) => Container(
        width: size,
        height: size,
        alignment: Alignment.center,
        decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(size * 0.28), border: Border.all(color: edge)),
        child: AgentMark(agent, size: size * 0.55),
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

// A white line that fills as tasks are done.
class TaskBar extends StatelessWidget {
  const TaskBar({super.key, required this.done, required this.total});
  final int done;
  final int total;
  @override
  Widget build(BuildContext context) => ClipRRect(
        borderRadius: BorderRadius.circular(2),
        child: LinearProgressIndicator(value: total > 0 ? done / total : 0, minHeight: 3, backgroundColor: edge, color: paper),
      );
}

// Message text: code fences in a monospace box, the rest as selectable text.
class MessageText extends StatelessWidget {
  const MessageText(this.text, {super.key, this.color = textColor});
  final String text;
  final Color color;
  @override
  Widget build(BuildContext context) {
    final parts = text.split('```');
    final children = <Widget>[];
    for (var i = 0; i < parts.length; i++) {
      var part = parts[i];
      if (i.isOdd) {
        final newline = part.indexOf('\n');
        if (newline >= 0 && !part.substring(0, newline).contains(' ')) part = part.substring(newline + 1);
        children.add(Container(
          width: double.infinity,
          margin: const EdgeInsets.symmetric(vertical: 8),
          padding: const EdgeInsets.all(12),
          decoration: BoxDecoration(color: well, borderRadius: BorderRadius.circular(10)),
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: SelectableText(part.trimRight(), style: const TextStyle(fontFamily: 'monospace', fontSize: 12.5, color: soft, height: 1.45)),
          ),
        ));
      } else if (part.trim().isNotEmpty) {
        children.add(SelectableText(part.trim(), style: TextStyle(color: color, fontSize: 15, height: 1.45)));
      }
    }
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: children);
  }
}

void showProblem(BuildContext context, Object err) {
  ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$err')));
}
