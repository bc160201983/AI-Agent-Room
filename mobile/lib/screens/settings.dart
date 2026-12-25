import 'package:material_ui/material_ui.dart';

import '../state.dart';
import '../ui.dart';
import '../widgets.dart';
import 'home.dart';

class SettingsScreen extends StatelessWidget {
  const SettingsScreen({super.key, required this.app});
  final AppState app;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: app,
    builder: (context, _) => Scaffold(
      appBar: AppBar(),
      body: ListView(
        padding: EdgeInsets.fromLTRB(side, 0, side, 28 + MediaQuery.paddingOf(context).bottom),
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(0, 0, 0, 24),
            child: Semantics(header: true, child: const Text('Settings', style: headline)),
          ),
          const Padding(
            padding: EdgeInsets.fromLTRB(0, 0, 0, 10),
            child: Text('Your PCs', style: sectionTitle),
          ),
          _Group(
            children: [
              for (final pc in app.pcs)
                _Line(
                  leading: ExcludeSemantics(child: PcScreen(pc, width: 58, words: false)),
                  title: pc.name,
                  about: '${PcScreen.about(pc)}\n${pc.connection.host}',
                  trailing: const Icon(Icons.chevron_right_rounded, color: muted),
                  onTap: () => openPcScreen(context, app, pc),
                ),
              _Line(leading: const NewScreen(width: 58), title: 'Add a PC', onTap: () => openPairScreen(context, app)),
            ],
          ),
          const SizedBox(height: 26),
          const Padding(
            padding: EdgeInsets.fromLTRB(0, 0, 0, 10),
            child: Text('Alerts', style: sectionTitle),
          ),
          _Group(
            children: [
              MergeSemantics(
                child: _Line(
                  title: 'Stay connected in the background',
                  about: 'Get alerts when a command needs your OK or work ends, from every PC, while the app is not on screen. Uses more battery.',
                  trailing: Switch(value: app.keepConnected, onChanged: app.setKeepConnected),
                  onTap: () => app.setKeepConnected(!app.keepConnected),
                ),
              ),
            ],
          ),
          if (!app.alerts)
            Padding(
              padding: const EdgeInsets.only(top: 12),
              child: Note(
                text: 'Android keeps back this app\'s alerts, so you won\'t hear when a command needs your OK. Allow them here, or in Android\'s settings for this app.',
                action: 'Allow',
                onAction: app.askForAlerts,
              ),
            ),
          const Padding(
            padding: EdgeInsets.fromLTRB(0, 14, 0, 0),
            child: Text('This phone reaches your PCs through your Tailscale network only.', style: TextStyle(color: muted, fontSize: 13.5, height: 1.45)),
          ),
        ],
      ),
    ),
  );
}

class _Group extends StatelessWidget {
  const _Group({required this.children});
  final List<Widget> children;
  @override
  Widget build(BuildContext context) => Material(
    color: card,
    borderRadius: BorderRadius.circular(22),
    clipBehavior: Clip.antiAlias,
    child: Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Column(children: children),
    ),
  );
}

class _Line extends StatelessWidget {
  const _Line({required this.title, this.about, this.leading, this.trailing, this.onTap});
  final String title;
  final String? about;
  final Widget? leading;
  final Widget? trailing;
  final VoidCallback? onTap;
  @override
  Widget build(BuildContext context) => InkWell(
    onTap: onTap,
    child: Padding(
      padding: const EdgeInsets.fromLTRB(16, 11, 14, 11),
      child: Row(
        children: [
          if (leading != null) ...[leading!, const SizedBox(width: 16)],
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  style: const TextStyle(color: textColor, fontSize: 16, fontWeight: FontWeight.w500, height: 1.35, letterSpacing: -0.2),
                ),
                if (about != null)
                  Padding(
                    padding: const EdgeInsets.only(top: 2),
                    child: Text(about!, style: const TextStyle(color: muted, fontSize: 14, height: 1.45)),
                  ),
              ],
            ),
          ),
          if (trailing != null) ...[const SizedBox(width: 12), trailing!],
        ],
      ),
    ),
  );
}
