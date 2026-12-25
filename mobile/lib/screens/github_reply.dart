import 'package:material_ui/material_ui.dart';

import '../desk.dart';
import '../form.dart';
import '../github.dart';
import '../ui.dart';
import 'github_parts.dart';

// What was said about an issue or a pull request, oldest first.
class Conversation extends StatelessWidget {
  const Conversation({super.key, required this.said, required this.earlier, required this.url});
  final List<Said> said;
  final int earlier;
  final String url;
  static String _did(Said said) => said is! Review
      ? ''
      : switch (said.state) {
          'approved' => 'Approved',
          'changes_requested' => 'Asks for changes',
          _ => '',
        };
  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      if (earlier > 0)
        Align(
          alignment: Alignment.centerLeft,
          child: TextButton(
            onPressed: () => openLink(context, url),
            child: Text(earlier == 1 ? '1 earlier comment is on GitHub' : '$earlier earlier comments are on GitHub'),
          ),
        ),
      for (final one in said)
        Padding(
          padding: const EdgeInsets.only(top: 24),
          child: SaidView(by: one.by, at: one.at, body: one.body, about: _did(one)),
        ),
    ],
  );
}

// A reply that an agent wrote or is writing. It is posted only when the user says so.
class WaitingReply extends StatefulWidget {
  const WaitingReply({super.key, required this.desk, required this.number, required this.hint, required this.onPosted});
  final Desk desk;
  final int number;
  // What the last reply should have said, to try again with.
  final String hint;
  final VoidCallback onPosted;
  @override
  State<WaitingReply> createState() => _WaitingReplyState();
}

class _WaitingReplyState extends State<WaitingReply> with Sending {
  Desk get _desk => widget.desk;
  int get _number => widget.number;

  Future<void> _post(String text) async {
    if (await send(() => _desk.act({'do': 'comment', 'number': _number, 'text': text}))) {
      say('Posted on GitHub.');
      widget.onPosted();
    }
  }

  Future<void> _edit(Draft draft) async {
    final (drafts, key) = (_desk.pc.app.drafts, '${_desk.pc.id}/github/${_desk.repo}#$_number reply');
    final next = await showSheet<String>(
      context,
      (_) => WriteSheet(
        title: 'Your reply',
        text: drafts.edited(key, draft.text),
        no: 'Discard',
        yes: 'Save',
        onChanged: (text) => drafts.edit(key, draft.text, text),
      ),
    );
    if (next == null) return;
    if (next == draft.text) return drafts.editDone(key);
    final act = next.isEmpty ? {'do': 'dropReply', 'number': _number} : {'do': 'keepReply', 'number': _number, 'text': next};
    if (await send(() => _desk.act(act))) drafts.editDone(key);
  }

  @override
  Widget build(BuildContext context) {
    final page = _desk.page;
    final draft = page?.replies[_number];
    final job = 'reply-$_number';
    final failed = page?.failed[job];
    if (_desk.job(job)) {
      final writer = page!.writers.firstOrNull;
      return Padding(
        padding: const EdgeInsets.only(top: 22),
        child: Group([
          FormRow(
            lead: writer == null ? const Ring(size: 20) : MarkTile(writer),
            title: '${agentName(writer)} is writing a reply',
            about: 'You read it before it is posted',
            end: TextButton(onPressed: sending ? null : () => send(() => _desk.act({'do': 'stop', 'job': job})), child: const Text('Stop')),
          ),
        ]),
      );
    }
    if (draft == null && failed == null) return const SizedBox();
    return Padding(
      padding: const EdgeInsets.only(top: 22),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (failed != null)
            Note(
              text: failed,
              action: 'Try again',
              onAction: sending ? null : () => send(() => _desk.act({'do': 'write', 'number': _number, 'hint': widget.hint})),
            ),
          if (failed != null && draft != null) const SizedBox(height: 12),
          if (draft != null)
            Container(
              padding: const EdgeInsets.all(14),
              decoration: BoxDecoration(color: card, borderRadius: BorderRadius.circular(20)),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(
                    children: [
                      draft.by == null ? const SizedBox(width: 32, height: 32, child: Icon(Icons.edit_outlined, color: soft, size: 22)) : MarkTile(draft.by),
                      const SizedBox(width: 12),
                      Expanded(child: Text(draft.by == null ? 'Your reply' : 'A reply for you', style: rowName)),
                      const Text('Not sent', style: small),
                    ],
                  ),
                  const SizedBox(height: 10),
                  GitWords(draft.text),
                  const SizedBox(height: 14),
                  Choices(
                    no: FilledButton(style: quietButton, onPressed: sending ? null : () => _edit(draft), child: const Text('Edit')),
                    yes: FilledButton(onPressed: sending ? null : () => _post(draft.text), child: Text(sending ? 'Posting' : 'Post reply')),
                  ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}

// Words to change or to write. It gives them back trimmed, and nothing at all for the button at the left.
class WriteSheet extends StatefulWidget {
  const WriteSheet({
    super.key,
    required this.title,
    this.about = '',
    this.name = 'Text',
    this.hint = '',
    this.text = '',
    required this.no,
    required this.yes,
    this.more,
    this.onChanged,
  });
  final String title;
  final String about;
  final String name;
  final String hint;
  final String text;
  final String no;
  final String yes;
  // Something else that can be done with the words.
  final Widget Function(TextEditingController text)? more;
  final ValueChanged<String>? onChanged;
  @override
  State<WriteSheet> createState() => _WriteSheetState();
}

class _WriteSheetState extends State<WriteSheet> {
  late final _text = TextEditingController(text: widget.text);

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Sheet(
    title: widget.title,
    about: widget.about,
    slivers: [
      Sheet.part(WordsBox(name: widget.name, hint: widget.hint, text: _text, lines: 4, most: 12, sheet: true, onChanged: widget.onChanged)),
      if (widget.more != null) ...[Sheet.part(const SizedBox(height: 12)), Sheet.part(widget.more!(_text))],
      Sheet.part(const SizedBox(height: 18)),
    ],
    below: ListenableBuilder(
      listenable: _text,
      builder: (context, _) => Choices(
        no: FilledButton(style: sheetButton, onPressed: () => Navigator.pop(context, widget.no == 'Cancel' ? null : ''), child: Text(widget.no)),
        yes: FilledButton(onPressed: _text.text.trim().isEmpty ? null : () => Navigator.pop(context, _text.text.trim()), child: Text(widget.yes)),
      ),
    ),
  );
}

// Where the user answers on GitHub, or lets an agent write the answer first.
class ReplyBar extends StatelessWidget {
  const ReplyBar({super.key, required this.text, required this.sending, required this.onSend, required this.onWrite});
  final TextEditingController text;
  final bool sending;
  final VoidCallback onSend;
  // Null while an agent is writing already.
  final VoidCallback? onWrite;
  @override
  Widget build(BuildContext context) => SafeArea(
    top: false,
    child: Padding(
      // It stays above the keyboard.
      padding: EdgeInsets.fromLTRB(12, 8, 12, 10 + MediaQuery.viewInsetsOf(context).bottom),
      child: Container(
        padding: const EdgeInsets.all(5),
        decoration: BoxDecoration(color: const Color(0xFF2A2A30), borderRadius: BorderRadius.circular(26)),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.end,
          children: [
            Expanded(
              child: TextField(
                controller: text,
                minLines: 1,
                maxLines: 6,
                textCapitalization: TextCapitalization.sentences,
                style: const TextStyle(color: textColor, fontSize: 16, height: 1.35),
                decoration: const InputDecoration(
                  hintText: 'Reply as you on GitHub',
                  hintStyle: TextStyle(color: muted, fontSize: 16),
                  isDense: true,
                  filled: false,
                  border: InputBorder.none,
                  enabledBorder: InputBorder.none,
                  focusedBorder: InputBorder.none,
                  contentPadding: EdgeInsets.fromLTRB(14, 11, 8, 11),
                ),
              ),
            ),
            IconButton(
              tooltip: 'Let an agent write the reply',
              padding: EdgeInsets.zero,
              constraints: const BoxConstraints.tightFor(width: 42, height: 42),
              icon: const Icon(Icons.auto_awesome_outlined, size: 21),
              color: soft,
              disabledColor: faint,
              onPressed: sending ? null : onWrite,
            ),
            ListenableBuilder(
              listenable: text,
              builder: (context, _) => IconButton.filled(
                tooltip: 'Post on GitHub',
                onPressed: sending || text.text.trim().isEmpty ? null : onSend,
                style: IconButton.styleFrom(
                  backgroundColor: paper,
                  foregroundColor: ink,
                  disabledBackgroundColor: const Color(0xFF3A3A41),
                  disabledForegroundColor: muted,
                  fixedSize: const Size.square(42),
                  shape: const CircleBorder(),
                ),
                icon: sending ? const Ring(size: 16) : const Icon(Icons.arrow_upward_rounded, size: 21),
              ),
            ),
          ],
        ),
      ),
    ),
  );
}
