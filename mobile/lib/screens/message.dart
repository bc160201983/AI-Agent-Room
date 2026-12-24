import 'package:material_ui/material_ui.dart' hide Step;

import '../markdown.dart';
import '../models.dart';
import '../ui.dart';

// Your messages sit in a bubble on the right. Agents write across the whole width, under their name.
class MessageView extends StatefulWidget {
  const MessageView({super.key, required this.message, this.live, this.latest = false});
  final Message message;
  // What the agent is writing into this message now.
  final String? live;
  final bool latest;
  @override
  State<MessageView> createState() => _MessageViewState();
}

class _MessageViewState extends State<MessageView> {
  bool _whole = false;

  // Long replies fold, except the latest one.
  static const _long = 1800;

  @override
  Widget build(BuildContext context) {
    final message = widget.message;
    final text = message.content.trim();
    if (message.role == 'user') {
      return Align(
        alignment: Alignment.centerRight,
        child: Container(
          constraints: BoxConstraints(maxWidth: MediaQuery.sizeOf(context).width * 0.84),
          padding: const EdgeInsets.fromLTRB(16, 11, 16, 12),
          decoration: const BoxDecoration(
            color: Color(0xFF2C2C32),
            borderRadius: BorderRadius.only(
              topLeft: Radius.circular(20),
              topRight: Radius.circular(20),
              bottomLeft: Radius.circular(20),
              bottomRight: Radius.circular(6),
            ),
          ),
          child: _folding(text, textColor),
        ),
      );
    }
    final system = message.role == 'system';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        _From(agent: system ? null : message.agent, about: message.task, time: message.time),
        if (text.isNotEmpty) Padding(padding: const EdgeInsets.only(top: 10), child: _folding(text, system ? soft : textColor)),
        if (message.shortened)
          const Padding(
            padding: EdgeInsets.only(top: 8),
            child: Text('Shortened. The full reply is on the PC.', style: TextStyle(color: muted, fontSize: 13.5)),
          ),
        if (text.isEmpty && widget.live != null) Padding(padding: const EdgeInsets.only(top: 10), child: _Live(widget.live!)),
        if (message.steps.isNotEmpty) Padding(padding: const EdgeInsets.only(top: 8), child: _Steps(message.steps)),
        for (final note in message.notes) Padding(padding: const EdgeInsets.only(top: 10), child: _YourNote(note)),
      ],
    );
  }

  Widget _folding(String text, Color color) {
    if (text.length <= _long || widget.latest || _whole) return SelectionArea(child: MarkdownText(text, color: color));
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ShaderMask(
          blendMode: BlendMode.dstIn,
          shaderCallback: (box) => const LinearGradient(
            begin: Alignment.topCenter,
            end: Alignment.bottomCenter,
            colors: [Colors.white, Colors.white, Color(0x00FFFFFF)],
            stops: [0, 0.7, 1],
          ).createShader(box),
          child: ClipRect(
            child: SizedBox(
              height: 320,
              child: SingleChildScrollView(
                physics: const NeverScrollableScrollPhysics(),
                child: MarkdownText(text, color: color),
              ),
            ),
          ),
        ),
        TextButton(
          style: TextButton.styleFrom(padding: const EdgeInsets.symmetric(horizontal: 4)),
          onPressed: () => setState(() => _whole = true),
          child: const Text('Show it all'),
        ),
      ],
    );
  }
}

// A reply that has no message on the PC yet.
class Writing extends StatelessWidget {
  const Writing({super.key, required this.agent, required this.text});
  final String agent;
  final String text;
  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      _From(agent: agent),
      Padding(padding: const EdgeInsets.only(top: 10), child: _Live(text)),
    ],
  );
}

// The last lines of a reply while it is written.
class _Live extends StatelessWidget {
  const _Live(this.text);
  final String text;
  @override
  Widget build(BuildContext context) => Text(text.trim(), style: const TextStyle(color: soft, fontSize: 16, height: 1.5, letterSpacing: -0.1));
}

class _From extends StatelessWidget {
  const _From({required this.agent, this.about, this.time});
  // Without an agent, the room itself speaks.
  final String? agent;
  final String? about;
  final DateTime? time;
  @override
  Widget build(BuildContext context) => Row(
    children: [
      agent == null
          ? Container(
              width: 28,
              height: 28,
              alignment: Alignment.center,
              decoration: BoxDecoration(color: raised, borderRadius: BorderRadius.circular(9)),
              child: const Logo(size: 15),
            )
          : ExcludeSemantics(child: MarkTile(agent, size: 28)),
      const SizedBox(width: 10),
      Expanded(
        child: Text.rich(
          TextSpan(
            children: [
              TextSpan(
                text: agent == null ? 'Room' : agentName(agent),
                style: const TextStyle(color: textColor, fontWeight: FontWeight.w600, fontSize: 15.5, letterSpacing: -0.2),
              ),
              if (about != null) TextSpan(text: '  $about'),
            ],
          ),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: const TextStyle(color: muted, fontSize: 14),
        ),
      ),
      if (time != null) ...[const SizedBox(width: 8), Text(ago(time!), style: const TextStyle(color: muted, fontSize: 13))],
    ],
  );
}

// What you told the agents while they worked.
class _YourNote extends StatelessWidget {
  const _YourNote(this.text);
  final String text;
  @override
  Widget build(BuildContext context) => Row(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      const Padding(
        padding: EdgeInsets.only(top: 3),
        child: Icon(Icons.bolt_rounded, size: 17, color: muted),
      ),
      const SizedBox(width: 8),
      Expanded(
        child: Text.rich(
          TextSpan(
            children: [
              const TextSpan(
                text: 'You said  ',
                style: TextStyle(color: muted),
              ),
              TextSpan(text: text),
            ],
          ),
          style: const TextStyle(color: soft, fontSize: 14.5, height: 1.45),
        ),
      ),
    ],
  );
}

// What the agent did: the latest thing on one line, the others behind a tap. A step that runs is always in view.
class _Steps extends StatefulWidget {
  const _Steps(this.steps);
  final List<Step> steps;
  @override
  State<_Steps> createState() => _StepsState();
}

class _StepsState extends State<_Steps> {
  bool _open = false;
  @override
  Widget build(BuildContext context) {
    final steps = widget.steps;
    final running = steps.where((s) => s.state == 'running').toList();
    final shown = _open
        ? steps
        : running.isNotEmpty
        ? running
        : [steps.last];
    final hides = steps.length > shown.length;
    return Semantics(
      button: _open || hides,
      expanded: _open || hides ? _open : null,
      child: InkWell(
        borderRadius: BorderRadius.circular(10),
        onTap: _open || hides ? () => setState(() => _open = !_open) : null,
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 4),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(
                child: Column(
                  children: [
                    for (final (i, step) in shown.indexed)
                      Padding(
                        padding: EdgeInsets.only(top: i == 0 ? 0 : 7),
                        child: _StepRow(step),
                      ),
                  ],
                ),
              ),
              if (_open || hides) ...[
                const SizedBox(width: 6),
                Icon(
                  _open ? Icons.expand_less_rounded : Icons.expand_more_rounded,
                  size: 20,
                  color: muted,
                  semanticLabel: _open ? 'Show less' : 'Show the latest steps',
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

// One thing an agent did or is doing: read a file, ran a command, prepared an edit.
class _StepRow extends StatelessWidget {
  const _StepRow(this.step);
  final Step step;
  @override
  Widget build(BuildContext context) {
    final running = step.state == 'running';
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SizedBox(
          width: 15,
          height: MediaQuery.textScalerOf(context).scale(14.5) * 1.4,
          child: Center(
            child: running
                ? const Ring(size: 14)
                : Icon(step.state == 'done' ? Icons.check_rounded : Icons.close_rounded, size: 15, color: step.state == 'failed' ? danger : muted),
          ),
        ),
        const SizedBox(width: 9),
        Expanded(
          child: Text.rich(
            TextSpan(
              text: '${stepVerb(step.kind, step.state)} ',
              children: [
                TextSpan(
                  text: step.target,
                  style: TextStyle(fontFamily: 'monospace', fontSize: 13, letterSpacing: 0, color: running ? textColor : soft),
                ),
              ],
            ),
            maxLines: 2,
            overflow: TextOverflow.ellipsis,
            style: TextStyle(color: running ? liveColor : muted, fontSize: 14.5, height: 1.4),
          ),
        ),
      ],
    );
  }
}
