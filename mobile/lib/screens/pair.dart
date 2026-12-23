import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../state.dart';
import '../ui.dart';

class PairScreen extends StatefulWidget {
  const PairScreen({super.key, required this.app});
  final AppState app;
  @override
  State<PairScreen> createState() => _PairScreenState();
}

class _PairScreenState extends State<PairScreen> {
  final _address = TextEditingController();
  final _code = TextEditingController();
  final _name = TextEditingController(text: 'My phone');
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
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final connection = await pair(_address.text, _code.text, _name.text.trim().isEmpty ? 'Phone' : _name.text.trim());
      await widget.app.paired(connection);
    } catch (err) {
      if (mounted) setState(() => _error = '$err');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final why = widget.app.unpairedBecause;
    return Scaffold(
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.fromLTRB(24, 24, 24, 28),
          children: [
            const Align(alignment: Alignment.centerLeft, child: Logo(size: 38)),
            const SizedBox(height: 22),
            Semantics(header: true, child: const Text('Pair with your PC', style: TextStyle(color: textColor, fontSize: 27, fontWeight: FontWeight.w500, letterSpacing: -0.5))),
            const SizedBox(height: 10),
            const Text('Follow your rooms, send messages, approve commands, and stop or continue work.',
                style: TextStyle(color: muted, fontSize: 15, height: 1.45)),
            if (why != null) ...[
              const SizedBox(height: 16),
              _Note(text: why, color: askColor),
            ],
            const SizedBox(height: 22),
            const _StepLine(n: 1, text: 'Install Tailscale on this phone and on the PC, and sign in to both with the same account.'),
            const _StepLine(n: 2, text: 'On the PC, open Settings, then General, and turn on Let phones and other PCs connect.'),
            const _StepLine(n: 3, text: 'Choose Pair a phone or PC, then enter the address and code it shows.'),
            const SizedBox(height: 10),
            TextField(
              controller: _address,
              keyboardType: TextInputType.url,
              autocorrect: false,
              decoration: const InputDecoration(labelText: 'PC address', hintText: '100.101.5.7:47821'),
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _code,
              autocorrect: false,
              textCapitalization: TextCapitalization.characters,
              style: const TextStyle(letterSpacing: 3, fontFamily: 'monospace'),
              decoration: const InputDecoration(labelText: 'Pairing code', hintText: 'ABCD-EFGH'),
            ),
            const SizedBox(height: 12),
            TextField(controller: _name, decoration: const InputDecoration(labelText: 'Name for this phone', helperText: 'Shown in the PC\'s list of paired phones.')),
            if (_error != null) ...[
              const SizedBox(height: 14),
              _Note(text: _error!, color: danger),
            ],
            const SizedBox(height: 20),
            FilledButton(
              onPressed: _busy ? null : _pair,
              style: FilledButton.styleFrom(minimumSize: const Size.fromHeight(48)),
              child: _busy ? const Ring(size: 18) : const Text('Pair'),
            ),
            const SizedBox(height: 16),
            Text('The default port is $defaultPort. The connection goes only through your Tailscale network.',
                textAlign: TextAlign.center, style: const TextStyle(color: muted, fontSize: 12.5, height: 1.4)),
          ],
        ),
      ),
    );
  }
}

class _StepLine extends StatelessWidget {
  const _StepLine({required this.n, required this.text});
  final int n;
  final String text;
  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.only(bottom: 12),
        child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Container(
            width: 22,
            height: 22,
            alignment: Alignment.center,
            decoration: BoxDecoration(border: Border.all(color: edge), shape: BoxShape.circle),
            child: Text('$n', textScaler: TextScaler.noScaling, style: const TextStyle(color: textColor, fontSize: 12, height: 1)),
          ),
          const SizedBox(width: 12),
          Expanded(child: Text(text, style: const TextStyle(color: soft, height: 1.45))),
        ]),
      );
}

class _Note extends StatelessWidget {
  const _Note({required this.text, required this.color});
  final String text;
  final Color color;
  @override
  Widget build(BuildContext context) => Container(
        padding: const EdgeInsets.all(14),
        decoration: BoxDecoration(color: color.withValues(alpha: 0.1), borderRadius: BorderRadius.circular(12)),
        child: Text(text, style: TextStyle(color: color, height: 1.35)),
      );
}
