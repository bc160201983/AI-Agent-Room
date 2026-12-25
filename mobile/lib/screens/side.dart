import 'package:material_ui/material_ui.dart';

import '../models.dart';
import '../ui.dart';
import 'message.dart';

// Questions beside the chat, answered while the work goes on. Where there is an orchestrator, it answers them.
class SideView extends StatefulWidget {
  const SideView({super.key, required this.chat, required this.orchestrated, required this.onAsk});
  final SideChat chat;
  final bool orchestrated;
  final void Function(String question) onAsk;
  @override
  State<SideView> createState() => _SideViewState();
}

class _SideViewState extends State<SideView> with AutomaticKeepAliveClientMixin {
  @override
  bool get wantKeepAlive => true;

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final chat = widget.chat;
    if (chat.messages.isEmpty && !chat.answering) return _Ideas(orchestrated: widget.orchestrated, onAsk: widget.onAsk);
    final rows = [
      for (final (i, said) in chat.messages.indexed)
        Padding(
          key: ValueKey(said.id),
          padding: EdgeInsets.only(top: i == 0 ? 0 : 24),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              MessageView(
                latest: true,
                message: Message.fromJson({
                  'id': said.id,
                  'role': said.mine ? 'user' : 'assistant',
                  'agent': chat.agent,
                  if (widget.orchestrated) 'task': 'Orchestrator',
                  'content': said.content,
                  'timestamp': said.timestamp,
                }),
              ),
              if (said.passed != null) _Passed(started: said.passed == 'started'),
            ],
          ),
        ),
      if (chat.answering)
        Padding(
          padding: const EdgeInsets.only(top: 24),
          child: Row(
            children: [
              MarkTile(chat.agent, size: 28),
              const SizedBox(width: 11),
              const Ring(size: 15),
              const SizedBox(width: 9),
              const Text('Answering', style: TextStyle(color: soft, fontSize: 15)),
            ],
          ),
        ),
    ];
    return ListView(reverse: true, padding: const EdgeInsets.fromLTRB(side, 16, side, 22), children: rows.reversed.toList());
  }
}

// Under a message that went on to the orchestrator running the work.
class _Passed extends StatelessWidget {
  const _Passed({required this.started});
  final bool started;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 7),
    child: Row(
      mainAxisAlignment: MainAxisAlignment.end,
      children: [
        const Icon(Icons.check_rounded, size: 16, color: liveColor),
        const SizedBox(width: 6),
        Flexible(
          child: Text(
            started ? 'Sent to the orchestrator. It started the work' : 'Passed to the orchestrator',
            style: const TextStyle(color: liveColor, fontSize: 13.5, height: 1.4),
          ),
        ),
      ],
    ),
  );
}

// An empty side chat says what it is for, and offers three questions.
class _Ideas extends StatelessWidget {
  const _Ideas({required this.orchestrated, required this.onAsk});
  final bool orchestrated;
  final void Function(String question) onAsk;
  @override
  Widget build(BuildContext context) => ListView(
    padding: const EdgeInsets.fromLTRB(side, 22, side, 24),
    children: [
      Text(orchestrated ? 'Ask the orchestrator' : 'Ask on the side', style: sectionTitle.copyWith(fontSize: 20)),
      const SizedBox(height: 8),
      Text(
        orchestrated
            ? 'The work goes on while you talk. Questions are answered here. When you ask for a change, the orchestrator acts on it at its next step.'
            : 'Ask about this conversation without adding to it. Nothing here changes files.',
        style: const TextStyle(color: muted, fontSize: 15.5, height: 1.5),
      ),
      const SizedBox(height: 18),
      for (final idea in [
        orchestrated ? 'What has changed so far?' : 'Summarize this conversation',
        'What is left to do?',
        orchestrated ? 'Is anything stuck or risky?' : 'Is anything risky in these changes?',
      ])
        InkWell(
          onTap: () => onAsk(idea),
          child: Container(
            constraints: const BoxConstraints(minHeight: 52),
            decoration: const BoxDecoration(
              border: Border(top: BorderSide(color: line)),
            ),
            child: Row(
              children: [
                Expanded(
                  child: Text(idea, style: const TextStyle(color: textColor, fontSize: 16)),
                ),
                const Icon(Icons.arrow_upward_rounded, size: 19, color: muted),
              ],
            ),
          ),
        ),
    ],
  );
}
