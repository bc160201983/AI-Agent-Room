import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'ui.dart';

const rowName = TextStyle(color: textColor, fontSize: 16, height: 1.35, fontWeight: FontWeight.w500, letterSpacing: -0.2);
const rowAbout = TextStyle(color: muted, fontSize: 14, height: 1.4);
const chevron = Icon(Icons.chevron_right_rounded, color: muted, size: 22);
const chosenMark = Icon(Icons.check_rounded, color: paper, size: 22);
// The color of a group of rows on a sheet, which is lighter than the page.
const onSheet = Color(0xFF242428);

Widget rowGlyph(IconData icon) => Icon(icon, color: soft, size: 22);

// A few choices side by side, one of them chosen.
class Segments extends StatelessWidget {
  const Segments(this.names, this.at, this.onPick, {super.key, this.sheet = false});
  final List<String> names;
  final int at;
  final ValueChanged<int> onPick;
  final bool sheet;
  @override
  Widget build(BuildContext context) => Container(
    height: 42,
    padding: const EdgeInsets.all(3),
    decoration: BoxDecoration(color: sheet ? onSheet : card, borderRadius: BorderRadius.circular(14)),
    child: Row(
      children: [
        for (final (i, name) in names.indexed)
          Expanded(
            child: Semantics(
              button: true,
              selected: i == at,
              inMutuallyExclusiveGroup: true,
              child: GestureDetector(
                behavior: HitTestBehavior.opaque,
                onTap: () => onPick(i),
                child: AnimatedContainer(
                  duration: const Duration(milliseconds: 160),
                  alignment: Alignment.center,
                  padding: const EdgeInsets.symmetric(horizontal: 4),
                  decoration: BoxDecoration(
                    color: i != at
                        ? Colors.transparent
                        : sheet
                        ? const Color(0xFF3D3D45)
                        : const Color(0xFF33333A),
                    borderRadius: BorderRadius.circular(11),
                  ),
                  child: FittedBox(
                    fit: BoxFit.scaleDown,
                    child: Text(
                      name,
                      style: TextStyle(
                        color: i == at ? textColor : muted,
                        fontSize: names.length > 5 ? 13.5 : 14.5,
                        fontWeight: i == at ? FontWeight.w600 : FontWeight.w500,
                        letterSpacing: -0.1,
                      ),
                    ),
                  ),
                ),
              ),
            ),
          ),
      ],
    ),
  );
}

// Rows that belong together, on one card.
class Group extends StatelessWidget {
  const Group(this.children, {super.key, this.sheet = false});
  final List<Widget> children;
  final bool sheet;
  @override
  Widget build(BuildContext context) => Material(
    color: sheet ? onSheet : card,
    borderRadius: BorderRadius.circular(20),
    clipBehavior: Clip.antiAlias,
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final (i, child) in children.indexed) ...[if (i > 0) const RowLine(), child],
      ],
    ),
  );
}

class RowLine extends StatelessWidget {
  const RowLine({super.key});
  @override
  Widget build(BuildContext context) => Container(height: 1, margin: const EdgeInsets.only(left: 60), color: edge);
}

// One row: what it is, what is chosen, and what a tap does.
class FormRow extends StatelessWidget {
  const FormRow({super.key, required this.lead, required this.title, this.about = '', this.warn = '', this.end, this.onTap, this.lines = 2, this.off = false});
  final Widget lead;
  final String title;
  final String about;
  final String warn;
  final Widget? end;
  final VoidCallback? onTap;
  // How many lines the smaller text may take.
  final int lines;
  // It can't be chosen here.
  final bool off;
  @override
  Widget build(BuildContext context) {
    final row = ConstrainedBox(
      constraints: const BoxConstraints(minHeight: 62),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(14, 10, 12, 10),
        child: Row(
          children: [
            SizedBox(width: 32, child: Center(child: lead)),
            const SizedBox(width: 14),
            Expanded(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    title,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: off ? rowName.copyWith(color: faint) : rowName,
                  ),
                  if (about.isNotEmpty) Text(about, maxLines: lines, overflow: TextOverflow.ellipsis, style: rowAbout),
                  if (warn.isNotEmpty) Text(warn, style: rowAbout.copyWith(color: askColor)),
                ],
              ),
            ),
            if (end != null) ...[const SizedBox(width: 8), end!],
          ],
        ),
      ),
    );
    return onTap == null
        ? row
        : Semantics(
            button: true,
            child: InkWell(onTap: onTap, child: row),
          );
  }
}

// A row with a switch. A tap anywhere on it turns the switch.
class SwitchRow extends StatelessWidget {
  const SwitchRow({super.key, required this.icon, required this.title, required this.about, required this.on, required this.onChanged});
  final IconData icon;
  final String title;
  final String about;
  final bool on;
  final ValueChanged<bool> onChanged;
  @override
  Widget build(BuildContext context) => MergeSemantics(
    child: InkWell(
      onTap: () => onChanged(!on),
      child: FormRow(
        lead: rowGlyph(icon),
        title: title,
        about: about,
        lines: 4,
        end: Switch(value: on, onChanged: onChanged),
      ),
    ),
  );
}

// A number with a button at each side. Below one stands for leaving it to the orchestrator.
class Steps extends StatelessWidget {
  const Steps(this.n, {super.key, required this.most, required this.onChanged});
  final int n;
  final int most;
  final ValueChanged<int> onChanged;
  @override
  Widget build(BuildContext context) {
    Widget key(IconData icon, String name, int next) => IconButton(
      tooltip: name,
      style: IconButton.styleFrom(
        backgroundColor: raised,
        disabledBackgroundColor: raised.withValues(alpha: 0.5),
        foregroundColor: textColor,
        disabledForegroundColor: faint,
        fixedSize: const Size.square(40),
        minimumSize: const Size.square(40),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        padding: EdgeInsets.zero,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
      ),
      icon: Icon(icon, size: 20),
      onPressed: next < 0 || next > most ? null : () => onChanged(next),
    );
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        key(Icons.remove_rounded, 'Fewer', n - 1),
        SizedBox(
          width: 36,
          child: Text(
            n == 0 ? 'Auto' : '$n',
            maxLines: 1,
            softWrap: false,
            overflow: TextOverflow.visible,
            textAlign: TextAlign.center,
            textScaler: MediaQuery.textScalerOf(context).clamp(maxScaleFactor: 1.4),
            style: rowName.copyWith(fontWeight: FontWeight.w600, fontFeatures: tabular),
          ),
        ),
        key(Icons.add_rounded, 'More', n + 1),
      ],
    );
  }
}

// A box to write in, with its name above the words.
class WordsBox extends StatelessWidget {
  const WordsBox({
    super.key,
    required this.name,
    required this.text,
    this.focus,
    this.hint = '',
    this.before = '',
    this.problem = '',
    this.lines = 1,
    this.most = 1,
    this.code = false,
    this.sheet = false,
    this.format,
    this.onChanged,
    this.onDone,
  });
  final String name;
  final TextEditingController text;
  final FocusNode? focus;
  final String hint;
  // Stands before the words and can't be changed.
  final String before;
  final String problem;
  final int lines;
  final int most;
  // For names and commands, which a phone shouldn't correct.
  final bool code;
  final bool sheet;
  final List<TextInputFormatter>? format;
  final ValueChanged<String>? onChanged;
  final VoidCallback? onDone;
  @override
  Widget build(BuildContext context) => _WordsFrame(
    focus: focus,
    builder: (context, focus) => MergeSemantics(
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: focus.requestFocus,
        child: Container(
          // The field itself keeps 4 at both sides.
          padding: const EdgeInsets.fromLTRB(12, 13, 12, 14),
          decoration: BoxDecoration(
            color: sheet ? onSheet : card,
            borderRadius: BorderRadius.circular(20),
            border: Border.all(
              color: problem.isNotEmpty
                  ? danger
                  : focus.hasFocus
                  ? muted
                  : Colors.transparent,
              width: 1.5,
              strokeAlign: BorderSide.strokeAlignOutside,
            ),
          ),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 4),
                child: Text(name, style: const TextStyle(color: muted, fontSize: 13, height: 1.3)),
              ),
              const SizedBox(height: 5),
              Row(
                children: [
                  if (before.isNotEmpty)
                    ConstrainedBox(
                      constraints: const BoxConstraints(maxWidth: 190),
                      child: Padding(
                        padding: const EdgeInsets.only(left: 0.5),
                        // The field starts a little after its edge, so this comes closer to it.
                        child: Transform.translate(
                          offset: const Offset(3.5, 0),
                          child: Text(
                            before,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(color: muted, fontSize: 16.5, height: 1.45),
                          ),
                        ),
                      ),
                    ),
                  Expanded(
                    child: TextField(
                      controller: text,
                      focusNode: focus,
                      minLines: lines,
                      maxLines: most,
                      autocorrect: !code,
                      enableSuggestions: !code,
                      textCapitalization: code ? TextCapitalization.none : TextCapitalization.sentences,
                      textInputAction: most > 1 ? TextInputAction.newline : TextInputAction.done,
                      inputFormatters: format,
                      onChanged: onChanged,
                      onSubmitted: onDone == null ? null : (_) => onDone!(),
                      style: TextStyle(color: textColor, fontSize: 16.5, height: 1.45, letterSpacing: code ? 0 : -0.1),
                      decoration: InputDecoration.collapsed(
                        hintText: hint,
                        hintStyle: const TextStyle(color: muted),
                      ).copyWith(filled: false),
                    ),
                  ),
                ],
              ),
              if (problem.isNotEmpty) ...[
                const SizedBox(height: 6),
                Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 4),
                  child: Text(problem, style: const TextStyle(color: danger, fontSize: 13.5, height: 1.35)),
                ),
              ],
            ],
          ),
        ),
      ),
    ),
  );
}

// Follows the cursor into the box, so its line can show it.
class _WordsFrame extends StatefulWidget {
  const _WordsFrame({this.focus, required this.builder});
  final FocusNode? focus;
  final Widget Function(BuildContext context, FocusNode focus) builder;
  @override
  State<_WordsFrame> createState() => _WordsFrameState();
}

class _WordsFrameState extends State<_WordsFrame> {
  late final _own = FocusNode();
  @override
  void dispose() {
    _own.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final focus = widget.focus ?? _own;
    return ListenableBuilder(listenable: focus, builder: (context, _) => widget.builder(context, focus));
  }
}

Future<T?> showSheet<T>(BuildContext context, WidgetBuilder builder) {
  // The keyboard would come back over the page when the sheet closes.
  FocusManager.instance.primaryFocus?.unfocus();
  return showModalBottomSheet<T>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    backgroundColor: const Color(0xFF19191C),
    barrierColor: Colors.black.withValues(alpha: 0.6),
    shape: const RoundedRectangleBorder(borderRadius: BorderRadius.vertical(top: Radius.circular(26))),
    builder: builder,
  );
}

// What opens over the page to choose something. A long list scrolls, and what is below it stays in view.
class Sheet extends StatelessWidget {
  const Sheet({super.key, required this.title, this.about = '', required this.slivers, this.below});
  final String title;
  final String about;
  final List<Widget> slivers;
  final Widget? below;

  static Widget part(Widget child) => SliverToBoxAdapter(child: child);

  @override
  Widget build(BuildContext context) {
    final below = this.below;
    return Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
      child: SafeArea(
        top: false,
        child: LayoutBuilder(
          builder: (context, box) {
            // On a phone that lies on its side, or with large text, everything scrolls together.
            final pinned = below != null && box.maxHeight / MediaQuery.textScalerOf(context).scale(1) > 460;
            return Padding(
              padding: const EdgeInsets.fromLTRB(side, 10, side, 0),
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Center(
                    child: Container(
                      width: 38,
                      height: 4,
                      decoration: BoxDecoration(color: const Color(0xFF45454D), borderRadius: BorderRadius.circular(2)),
                    ),
                  ),
                  Flexible(
                    child: CustomScrollView(
                      shrinkWrap: true,
                      slivers: [
                        part(
                          Padding(
                            padding: const EdgeInsets.only(top: 18, bottom: 18),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.start,
                              children: [
                                Semantics(
                                  header: true,
                                  child: Text(
                                    title,
                                    style: const TextStyle(color: textColor, fontSize: 21, fontWeight: FontWeight.w600, letterSpacing: -0.5),
                                  ),
                                ),
                                if (about.isNotEmpty) ...[
                                  const SizedBox(height: 4),
                                  Text(about, style: const TextStyle(color: muted, fontSize: 14.5, height: 1.45)),
                                ],
                              ],
                            ),
                          ),
                        ),
                        ...slivers,
                        if (below != null && !pinned) part(below),
                        part(SizedBox(height: pinned ? 0 : 16)),
                      ],
                    ),
                  ),
                  if (pinned) Padding(padding: const EdgeInsets.only(bottom: 16), child: below),
                ],
              ),
            );
          },
        ),
      ),
    );
  }
}
