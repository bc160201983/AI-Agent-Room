import 'dart:async';

import 'package:material_ui/material_ui.dart';

// The PC app's colors: a near-black canvas and a mint accent.
const canvas = Color(0xFF101214);
const rail = Color(0xFF151719);
const surface = Color(0xFF1C2023);
const line = Color(0xFF2A2E31);
const muted = Color(0xFF929B9F);
const accent = Color(0xFF78E7C4);
const textColor = Color(0xFFF3F6F6);
const warn = Color(0xFFF2C46D);
const danger = Color(0xFFF08A8A);

ThemeData appTheme() {
  final scheme = ColorScheme.fromSeed(seedColor: accent, brightness: Brightness.dark).copyWith(
    primary: accent,
    onPrimary: const Color(0xFF0C2E25),
    surface: canvas,
    onSurface: textColor,
    error: danger,
  );
  return ThemeData(
    colorScheme: scheme,
    scaffoldBackgroundColor: canvas,
    appBarTheme: const AppBarTheme(backgroundColor: canvas, foregroundColor: textColor, elevation: 0, scrolledUnderElevation: 0),
    cardTheme: CardThemeData(
      color: surface,
      elevation: 0,
      margin: EdgeInsets.zero,
      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14), side: const BorderSide(color: line)),
    ),
    dividerColor: line,
    inputDecorationTheme: InputDecorationTheme(
      filled: true,
      fillColor: rail,
      border: OutlineInputBorder(borderRadius: BorderRadius.circular(12), borderSide: const BorderSide(color: line)),
      enabledBorder: OutlineInputBorder(borderRadius: BorderRadius.circular(12), borderSide: const BorderSide(color: line)),
      focusedBorder: OutlineInputBorder(borderRadius: BorderRadius.circular(12), borderSide: const BorderSide(color: accent)),
      hintStyle: const TextStyle(color: muted),
      labelStyle: const TextStyle(color: muted),
    ),
    snackBarTheme: const SnackBarThemeData(backgroundColor: surface, contentTextStyle: TextStyle(color: textColor), behavior: SnackBarBehavior.floating),
  );
}

const _names = {'claude': 'Claude', 'chatgpt': 'ChatGPT', 'gemini': 'Gemini', 'ollama': 'Ollama', 'openrouter': 'OpenRouter'};
const _colors = {
  'claude': Color(0xFFE39B72),
  'chatgpt': Color(0xFF78E7C4),
  'gemini': Color(0xFF8AB4F8),
  'ollama': Color(0xFFC3CBCD),
  'openrouter': Color(0xFFB79CF2),
};

String agentName(String? id) => _names[id] ?? (id == null || id.isEmpty ? 'Agent' : id);
Color agentColor(String? id) => _colors[id] ?? muted;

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

String stepText(String kind, String state, String target) {
  final verbs = _verbs[kind] ?? ['Working on', 'Worked on'];
  final verb = state == 'running' ? verbs[0] : state == 'done' ? verbs[1] : '${verbs[0]} ($state)';
  return '$verb $target';
}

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

class AgentDot extends StatelessWidget {
  const AgentDot(this.agent, {super.key, this.size = 8});
  final String? agent;
  final double size;
  @override
  Widget build(BuildContext context) =>
      Container(width: size, height: size, decoration: BoxDecoration(color: agentColor(agent), shape: BoxShape.circle));
}

// A pulsing dot for rooms where agents are working.
class Pulse extends StatefulWidget {
  const Pulse({super.key, this.color = accent});
  final Color color;
  @override
  State<Pulse> createState() => _PulseState();
}

class _PulseState extends State<Pulse> with SingleTickerProviderStateMixin {
  late final _controller = AnimationController(vsync: this, duration: const Duration(milliseconds: 1100))..repeat(reverse: true);
  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => FadeTransition(
        opacity: Tween(begin: 0.35, end: 1.0).animate(_controller),
        child: Container(width: 9, height: 9, decoration: BoxDecoration(color: widget.color, shape: BoxShape.circle)),
      );
}

// Message text: code fences in a monospace box, the rest as selectable text.
class MessageText extends StatelessWidget {
  const MessageText(this.text, {super.key});
  final String text;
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
          margin: const EdgeInsets.symmetric(vertical: 6),
          padding: const EdgeInsets.all(10),
          decoration: BoxDecoration(color: rail, borderRadius: BorderRadius.circular(8), border: Border.all(color: line)),
          child: SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: SelectableText(part.trimRight(), style: const TextStyle(fontFamily: 'monospace', fontSize: 12.5, color: textColor, height: 1.35)),
          ),
        ));
      } else if (part.trim().isNotEmpty) {
        children.add(SelectableText(part.trim(), style: const TextStyle(color: textColor, fontSize: 14.5, height: 1.4)));
      }
    }
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: children);
  }
}

void showProblem(BuildContext context, Object err) {
  ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$err')));
}
