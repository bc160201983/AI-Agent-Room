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
          padding: const EdgeInsets.fromLTRB(22, 28, 22, 28),
          children: [
            Row(children: [
              Container(
                width: 42,
                height: 42,
                decoration: BoxDecoration(color: accent, borderRadius: BorderRadius.circular(12)),
                child: const Icon(Icons.hub_outlined, color: Color(0xFF0C2E25)),
              ),
              const SizedBox(width: 12),
              const Text('AI Agent Room', style: TextStyle(fontSize: 22, fontWeight: FontWeight.w600, color: textColor)),
            ]),
            const SizedBox(height: 14),
            const Text('Follow your rooms, send messages, approve commands, and stop or continue work on your PC.',
                style: TextStyle(color: muted, fontSize: 14.5, height: 1.4)),
            if (why != null) ...[
              const SizedBox(height: 16),
              _Note(text: why, color: warn),
            ],
            const SizedBox(height: 22),
            Card(
              child: Padding(
                padding: const EdgeInsets.all(16),
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: const [
                  Text('Before you pair', style: TextStyle(color: textColor, fontWeight: FontWeight.w600, fontSize: 15)),
                  SizedBox(height: 10),
                  _StepLine(n: 1, text: 'Install Tailscale on this phone and on the PC, and sign in to both with the same account.'),
                  _StepLine(n: 2, text: 'On the PC, open AI Agent Room → Settings → General, and turn on Let phones and other PCs connect.'),
                  _StepLine(n: 3, text: 'Choose Pair a phone or PC. Enter the address and code it shows below.'),
                ]),
              ),
            ),
            const SizedBox(height: 20),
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
              style: FilledButton.styleFrom(minimumSize: const Size.fromHeight(48), shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12))),
              child: _busy
                  ? const SizedBox(width: 20, height: 20, child: CircularProgressIndicator(strokeWidth: 2))
                  : const Text('Pair', style: TextStyle(fontWeight: FontWeight.w600, fontSize: 15)),
            ),
            const SizedBox(height: 16),
            Text('The default port is $defaultPort. The connection goes only through your Tailscale network.',
                style: const TextStyle(color: muted, fontSize: 12.5)),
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
        padding: const EdgeInsets.only(bottom: 8),
        child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Container(
            width: 20,
            height: 20,
            alignment: Alignment.center,
            decoration: BoxDecoration(border: Border.all(color: line), borderRadius: BorderRadius.circular(10)),
            child: Text('$n', style: const TextStyle(color: accent, fontSize: 11.5)),
          ),
          const SizedBox(width: 10),
          Expanded(child: Text(text, style: const TextStyle(color: muted, height: 1.4))),
        ]),
      );
}

class _Note extends StatelessWidget {
  const _Note({required this.text, required this.color});
  final String text;
  final Color color;
  @override
  Widget build(BuildContext context) => Container(
        padding: const EdgeInsets.all(12),
        decoration: BoxDecoration(
          color: color.withValues(alpha: 0.08),
          borderRadius: BorderRadius.circular(10),
          border: Border.all(color: color.withValues(alpha: 0.4)),
        ),
        child: Text(text, style: TextStyle(color: color, height: 1.35)),
      );
}
