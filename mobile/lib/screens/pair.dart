import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../markdown.dart';
import '../state.dart';
import '../ui.dart';
import '../widgets.dart';

// Pairs the first PC, or adds another one.
class PairScreen extends StatefulWidget {
  const PairScreen({super.key, required this.app, this.address});
  final AppState app;
  // The address of a PC being paired again.
  final String? address;
  @override
  State<PairScreen> createState() => _PairScreenState();
}

class _PairScreenState extends State<PairScreen> {
  late final _address = TextEditingController(text: widget.address);
  final _code = TextEditingController();
  late final _name = TextEditingController(text: widget.app.phoneName);
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _address.dispose();
    _code.dispose();
    _name.dispose();
    super.dispose();
  }

  Future<void> _pair() async {
    FocusScope.of(context).unfocus();
    setState(() {
      _busy = true;
      _error = null;
    });
    final nav = Navigator.of(context);
    final messages = ScaffoldMessenger.of(context);
    final added = widget.app.pcs.isNotEmpty;
    try {
      final name = _name.text.trim().isEmpty ? 'Phone' : _name.text.trim();
      final pc = await widget.app.paired(await pair(_address.text, _code.text, name), as: name);
      // The user may have gone on to another page meanwhile, which stays.
      if (added && mounted && (ModalRoute.of(context)?.isCurrent ?? false)) nav.pop();
      messages.showSnackBar(SnackBar(content: Text('${pc.name} is paired')));
    } catch (err) {
      if (mounted) setState(() => _error = '$err');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final first = widget.app.pcs.isEmpty;
    final again = widget.address != null;
    final notice = first ? widget.app.notice : null;
    final steps = [
      if (first)
        'Install **Tailscale** on this phone and on the PC, and sign in to both with the same account.'
      else if (!again)
        'Install **Tailscale** on that PC too, with the same account as this phone.',
      'On the PC, open **Settings**, then **General**, and turn on **Let phones and other PCs connect**.',
      'Choose **Pair a phone or PC**, then type the address and code it shows.',
    ];
    return Scaffold(
      appBar: first ? null : AppBar(),
      body: SafeArea(
        child: ListView(
          padding: EdgeInsets.fromLTRB(side, first ? 36 : 0, side, 28),
          children: [
            if (first) ...[const Screens(), const SizedBox(height: 30)],
            Semantics(
              header: true,
              child: Text(
                first
                    ? 'See your agents work,\nfrom anywhere'
                    : again
                    ? 'Pair again'
                    : 'Add a PC',
                style: headline,
              ),
            ),
            const SizedBox(height: 10),
            Text(
              first
                  ? 'Pair the PCs that run AI Agent Room. Follow every room, approve commands, and send messages.'
                  : 'Its rooms join the others on this phone.',
              style: const TextStyle(color: muted, fontSize: 16, height: 1.5),
            ),
            if (notice != null) ...[const SizedBox(height: 18), Note(text: notice, color: askColor)],
            const SizedBox(height: 26),
            for (final (i, text) in steps.indexed) _StepLine(n: i + 1, text: text),
            const SizedBox(height: 12),
            TextField(
              controller: _address,
              keyboardType: TextInputType.url,
              textInputAction: TextInputAction.next,
              autocorrect: false,
              style: const TextStyle(fontSize: 17),
              decoration: const InputDecoration(labelText: 'PC address', hintText: '100.101.5.7:47821'),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _code,
              autocorrect: false,
              enableSuggestions: false,
              textCapitalization: TextCapitalization.characters,
              textInputAction: first ? TextInputAction.next : TextInputAction.done,
              onSubmitted: first ? null : (_) => _pair(),
              inputFormatters: const [CodeFormatter()],
              style: const TextStyle(fontSize: 17, letterSpacing: 2.5, fontFeatures: tabular),
              decoration: const InputDecoration(labelText: 'Pairing code', hintText: 'ABCD-EFGH'),
            ),
            if (first) ...[
              const SizedBox(height: 12),
              TextField(
                controller: _name,
                textInputAction: TextInputAction.done,
                style: const TextStyle(fontSize: 17),
                decoration: const InputDecoration(labelText: 'Name for this phone', helperText: 'Shown in the PC\'s list of paired phones.', helperMaxLines: 3),
              ),
            ],
            if (_error != null) ...[
              const SizedBox(height: 16),
              Semantics(
                liveRegion: true,
                child: Note(text: _error!, color: danger),
              ),
            ],
            const SizedBox(height: 22),
            FilledButton(
              onPressed: _busy ? null : _pair,
              style: FilledButton.styleFrom(minimumSize: const Size.fromHeight(54)),
              child: _busy ? const Ring(size: 18) : const Text('Pair'),
            ),
          ],
        ),
      ),
    );
  }
}

// "abcdefgh" reads ABCD-EFGH while it is typed, as the PC shows it.
class CodeFormatter extends TextInputFormatter {
  const CodeFormatter();
  @override
  TextEditingValue formatEditUpdate(TextEditingValue old, TextEditingValue next) {
    String clean(String text) => text.toUpperCase().replaceAll(RegExp('[^A-Z0-9]'), '');
    final all = clean(next.text);
    final code = all.length > 8 ? all.substring(0, 8) : all;
    final before = clean(next.text.substring(0, next.selection.end.clamp(0, next.text.length))).length.clamp(0, code.length);
    final text = code.length > 4 ? '${code.substring(0, 4)}-${code.substring(4)}' : code;
    return TextEditingValue(
      text: text,
      selection: TextSelection.collapsed(offset: before > 4 ? before + 1 : before),
    );
  }
}

class _StepLine extends StatelessWidget {
  const _StepLine({required this.n, required this.text});
  final int n;
  final String text;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: 14),
    child: Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        SizedBox(
          width: 26,
          child: Text(
            '$n',
            style: const TextStyle(color: muted, fontSize: 15.5, height: 1.5, fontWeight: FontWeight.w600),
          ),
        ),
        Expanded(
          child: Text.rich(
            TextSpan(
              children: [
                for (final piece in parseInline(text))
                  TextSpan(
                    text: piece.text,
                    style: piece.bold ? const TextStyle(color: textColor, fontWeight: FontWeight.w600) : null,
                  ),
              ],
            ),
            style: const TextStyle(color: soft, fontSize: 15.5, height: 1.5),
          ),
        ),
      ],
    ),
  );
}
