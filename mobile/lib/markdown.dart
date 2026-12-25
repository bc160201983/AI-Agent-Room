import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'ui.dart';

// Agents write Markdown. This reads the parts they use: headings, lists, tables, quotes, code, bold, italics and links.

sealed class Block {
  const Block();
}

class Paragraph extends Block {
  const Paragraph(this.text);
  final String text;
}

class Heading extends Block {
  const Heading(this.level, this.text);
  final int level;
  final String text;
}

class Code extends Block {
  const Code(this.text, this.language);
  final String text;
  final String language;
}

class Item extends Block {
  const Item(this.depth, this.mark, this.text, {this.done});
  final int depth;
  // "•", or a number with its dot.
  final String mark;
  final String text;
  // Set for a checklist.
  final bool? done;
}

class Quote extends Block {
  const Quote(this.blocks);
  final List<Block> blocks;
}

class Grid extends Block {
  const Grid(this.rows);
  // The first row is the heading.
  final List<List<String>> rows;
}

class Rule extends Block {
  const Rule();
}

final _fence = RegExp(r'^\s*(```+|~~~+)\s*([^`]*)$');
final _heading = RegExp(r'^ {0,3}(#{1,6})\s+(.*?)\s*#*\s*$');
final _rule = RegExp(r'^ {0,3}([-*_])(\s*\1){2,}\s*$');
final _item = RegExp(r'^(\s*)([-*+]|\d{1,4}[.)])\s+(.*)$');
final _check = RegExp(r'^\[([ xX])\]\s+(.*)$');
final _quote = RegExp(r'^ {0,3}>\s?(.*)$');
final _divider = RegExp(r'^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$');

List<Block> parseMarkdown(String source) => _blocks(source.replaceAll('\r\n', '\n').split('\n'), 0);

List<Block> _blocks(List<String> lines, int depth) {
  final out = <Block>[];
  final text = <String>[];
  void flush() {
    final joined = text.join('\n').trim();
    text.clear();
    if (joined.isNotEmpty) out.add(Paragraph(joined));
  }

  for (var i = 0; i < lines.length; i++) {
    final line = lines[i];
    final fence = _fence.firstMatch(line);
    if (fence != null) {
      flush();
      final mark = fence[1]!;
      final end = RegExp('^\\s*${RegExp.escape(mark[0])}{${mark.length},}\\s*\$');
      final code = <String>[];
      // A block that never closes runs to the end of the message.
      while (++i < lines.length && !end.hasMatch(lines[i])) {
        code.add(lines[i]);
      }
      out.add(Code(code.join('\n').trimRight(), fence[2]!.trim().split(RegExp(r'\s')).first));
      continue;
    }
    if (line.trim().isEmpty) {
      flush();
      continue;
    }
    final heading = _heading.firstMatch(line);
    if (heading != null) {
      flush();
      out.add(Heading(heading[1]!.length, heading[2]!));
      continue;
    }
    if (_rule.hasMatch(line)) {
      flush();
      out.add(const Rule());
      continue;
    }
    if (line.contains('|') && i + 1 < lines.length && lines[i + 1].contains('-') && _divider.hasMatch(lines[i + 1])) {
      final head = _cells(line);
      if (head.length == _cells(lines[i + 1]).length) {
        flush();
        final rows = [head];
        i++;
        while (i + 1 < lines.length && lines[i + 1].contains('|') && lines[i + 1].trim().isNotEmpty) {
          final cells = _cells(lines[++i]);
          // Short rows are filled, long ones cut, so every row has the same columns.
          rows.add([for (var c = 0; c < head.length; c++) c < cells.length ? cells[c] : '']);
        }
        out.add(Grid(rows));
        continue;
      }
    }
    if (_quote.hasMatch(line) && depth < 4) {
      flush();
      final inside = <String>[];
      for (; i < lines.length && _quote.hasMatch(lines[i]); i++) {
        inside.add(_quote.firstMatch(lines[i])![1]!);
      }
      i--;
      out.add(Quote(_blocks(inside, depth + 1)));
      continue;
    }
    final item = _item.firstMatch(line);
    if (item != null) {
      flush();
      final bullet = item[2]!;
      final check = _check.firstMatch(item[3]!);
      final indent = item[1]!.replaceAll('\t', '    ').length;
      final words = [check?[2] ?? item[3]!];
      // Lines that carry on the item, until a blank line or something new starts.
      while (i + 1 < lines.length &&
          lines[i + 1].startsWith(RegExp(r'\s{2,}')) &&
          lines[i + 1].trim().isNotEmpty &&
          !_item.hasMatch(lines[i + 1]) &&
          !_fence.hasMatch(lines[i + 1])) {
        words.add(lines[++i].trim());
      }
      out.add(
        Item(
          (indent / 2).floor().clamp(0, 4),
          bullet.length == 1 ? '•' : bullet.replaceAll(')', '.'),
          words.join('\n'),
          done: check == null ? null : check[1] != ' ',
        ),
      );
      continue;
    }
    text.add(line.trimRight());
  }
  flush();
  return out;
}

List<String> _cells(String line) {
  var row = line.trim();
  if (row.startsWith('|')) row = row.substring(1);
  if (row.endsWith('|') && !row.endsWith(r'\|')) row = row.substring(0, row.length - 1);
  return row.split(RegExp(r'(?<!\\)\|')).map((cell) => cell.trim().replaceAll(r'\|', '|')).toList();
}

// The words alone, for a card that only has room for the start of a text. Headings give way to what they are about.
String plainText(String source) {
  final lines = <String>[], headings = <String>[];
  String words(String text) => parseInline(text).map((piece) => piece.text).join().replaceAll(RegExp(r'\s+'), ' ').trim();
  void read(List<Block> blocks) {
    for (final block in blocks) {
      switch (block) {
        case Heading(:final text):
          headings.add(words(text));
        case Paragraph(:final text) || Item(:final text):
          lines.add(words(text));
        case Quote(:final blocks):
          read(blocks);
        case Code() || Grid() || Rule():
          break;
      }
    }
  }

  // A long report is not read to its end for two lines.
  read(parseMarkdown(source.length > 1500 ? source.substring(0, 1500) : source));
  final said = (lines.any((line) => line.isNotEmpty) ? lines : headings).where((line) => line.isNotEmpty);
  return said.isEmpty ? source.trim() : said.join('\n');
}

// A stretch of text and how it looks.
class Piece {
  const Piece(this.text, {this.bold = false, this.italic = false, this.struck = false, this.code = false, this.link});
  final String text;
  final bool bold;
  final bool italic;
  final bool struck;
  final bool code;
  final String? link;
  @override
  String toString() => '${bold ? 'b' : ''}${italic ? 'i' : ''}${struck ? 's' : ''}${code ? 'c' : ''}${link == null ? '' : '<$link>'}[$text]';
}

final _inline = RegExp(
  r'\\([\\`*_{}\[\]()#+\-.!|~>])' // an escaped sign
  r'|(`+)(.+?)\2(?!`)' // code
  r'|!?\[([^\[\]]*)\]\(\s*<?([^()\s<>]*(?:\([^()\s]*\)[^()\s]*)*)>?(?:\s+"[^"]*")?\s*\)' // a link or a picture
  r'|\*\*(?=\S)(.+?)(?<=\S)\*\*(?!\*)|(?<![\w_])__(?=\S)(.+?)(?<=\S)__(?![\w_])' // bold
  r'|~~(?=\S)(.+?)(?<=\S)~~' // struck out
  r'|\*(?=[^\s*])(.+?)(?<=[^\s*])\*(?!\*)|(?<![\w_])_(?=[^\s_])(.+?)(?<=[^\s_])_(?![\w_])' // italics
  r'|(https?://[^\s<>()]+[^\s<>().,:;!?"'
  "'"
  r'])', // an address on its own
  dotAll: true,
);

List<Piece> parseInline(String text, [Piece look = const Piece(''), int depth = 0]) {
  Piece plain(String t, {bool code = false, String? link}) =>
      Piece(t, bold: look.bold, italic: look.italic, struck: look.struck, code: code, link: link ?? look.link);
  if (depth > 6) return [plain(text)];
  final out = <Piece>[];
  var at = 0;
  for (final match in _inline.allMatches(text)) {
    if (match.start > at) out.add(plain(text.substring(at, match.start)));
    at = match.end;
    List<Piece> inside(String t, {bool? bold, bool? italic, bool? struck, String? link}) =>
        parseInline(t, Piece('', bold: bold ?? look.bold, italic: italic ?? look.italic, struck: struck ?? look.struck, link: link ?? look.link), depth + 1);
    if (match[1] != null) {
      out.add(plain(match[1]!));
    } else if (match[2] != null) {
      final code = match[3]!;
      out.add(plain(code.startsWith(' ') && code.endsWith(' ') && code.trim().isNotEmpty ? code.substring(1, code.length - 1) : code, code: true));
    } else if (match[4] != null) {
      out.addAll(inside(match[4]!.isEmpty ? match[5]! : match[4]!, link: match[5]));
    } else if ((match[6] ?? match[7]) != null) {
      out.addAll(inside((match[6] ?? match[7])!, bold: true));
    } else if (match[8] != null) {
      out.addAll(inside(match[8]!, struck: true));
    } else if ((match[9] ?? match[10]) != null) {
      out.addAll(inside((match[9] ?? match[10])!, italic: true));
    } else {
      out.add(plain(match[11]!, link: match[11]));
    }
  }
  if (at < text.length) out.add(plain(text.substring(at)));
  return out;
}

// A message, laid out for a narrow screen.
class MarkdownText extends StatefulWidget {
  const MarkdownText(this.text, {super.key, this.color = textColor, this.size = 16, this.onLink});
  final String text;
  final Color color;
  final double size;
  // What a tap on a link does. Without it the address is copied.
  final ValueChanged<String>? onLink;
  @override
  State<MarkdownText> createState() => _MarkdownTextState();
}

class _MarkdownTextState extends State<MarkdownText> {
  late List<Block> _parsed = parseMarkdown(widget.text);
  final List<TapGestureRecognizer> _taps = [];

  @override
  void didUpdateWidget(MarkdownText old) {
    super.didUpdateWidget(old);
    if (old.text != widget.text) _parsed = parseMarkdown(widget.text);
  }

  void _clear() {
    for (final tap in _taps) {
      tap.dispose();
    }
    _taps.clear();
  }

  @override
  void dispose() {
    _clear();
    super.dispose();
  }

  TapGestureRecognizer _follows(String address) {
    final tap = TapGestureRecognizer()..onTap = () => widget.onLink == null ? _copy(address, 'Link copied') : widget.onLink!(address);
    _taps.add(tap);
    return tap;
  }

  void _copy(String text, String told) {
    Clipboard.setData(ClipboardData(text: text));
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(told), duration: const Duration(seconds: 2)));
  }

  Widget _words(String text, TextStyle style) => Text.rich(
    TextSpan(
      style: style,
      children: [
        for (final piece in parseInline(text))
          TextSpan(
            text: piece.text,
            recognizer: piece.link != null && piece.link!.startsWith('http') ? _follows(piece.link!) : null,
            style: TextStyle(
              fontWeight: piece.bold ? FontWeight.w600 : null,
              fontStyle: piece.italic ? FontStyle.italic : null,
              decoration: piece.struck
                  ? TextDecoration.lineThrough
                  : piece.link != null && piece.link!.startsWith('http')
                  ? TextDecoration.underline
                  : null,
              decorationColor: piece.struck ? null : muted,
              fontFamily: piece.code ? 'monospace' : null,
              fontSize: piece.code ? style.fontSize! * 0.88 : null,
              backgroundColor: piece.code ? raised : null,
            ),
          ),
      ],
    ),
  );

  List<Widget> _build(List<Block> blocks, Color color) {
    final size = widget.size;
    final body = TextStyle(color: color, fontSize: size, height: 1.5, letterSpacing: -0.1);
    final out = <Widget>[];
    for (final (i, block) in blocks.indexed) {
      final close = i > 0 && block is Item && blocks[i - 1] is Item;
      final gap = i == 0
          ? 0.0
          : close
          ? 6.0
          : block is Heading
          ? 20.0
          : i > 0 && blocks[i - 1] is Heading
          ? 6.0
          : 12.0;
      out.add(
        Padding(
          padding: EdgeInsets.only(top: gap),
          child: _block(block, body),
        ),
      );
    }
    return out;
  }

  Widget _block(Block block, TextStyle body) {
    switch (block) {
      case Paragraph(:final text):
        return _words(text, body);
      case Heading(:final level, :final text):
        return Semantics(
          header: true,
          child: _words(
            text,
            body.copyWith(
              fontSize:
                  widget.size +
                  (level == 1
                      ? 4
                      : level == 2
                      ? 2.5
                      : 1),
              height: 1.35,
              fontWeight: FontWeight.w600,
              letterSpacing: -0.3,
            ),
          ),
        );
      case Item(:final depth, :final mark, :final text, :final done):
        return Padding(
          padding: EdgeInsets.only(left: depth * 18.0),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(
                width: mark == '•'
                    ? 20
                    : mark.length > 2
                    ? 36
                    : 27,
                child: done != null
                    ? Padding(
                        padding: const EdgeInsets.only(top: 4),
                        child: Icon(
                          done ? Icons.check_circle_rounded : Icons.circle_outlined,
                          size: 15,
                          color: done ? soft : muted,
                          semanticLabel: done ? 'Done' : 'To do',
                        ),
                      )
                    : Text(
                        mark,
                        style: body.copyWith(color: muted, fontFeatures: tabular),
                      ),
              ),
              Expanded(child: _words(text, body)),
            ],
          ),
        );
      case Quote(:final blocks):
        return Container(
          padding: const EdgeInsets.only(left: 14),
          decoration: const BoxDecoration(
            border: Border(left: BorderSide(color: edge, width: 3)),
          ),
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: _build(blocks, soft)),
        );
      case Rule():
        return const Padding(
          padding: EdgeInsets.symmetric(vertical: 6),
          child: Divider(height: 1, color: edge),
        );
      case Code(:final text, :final language):
        return Container(
          width: double.infinity,
          decoration: BoxDecoration(color: well, borderRadius: BorderRadius.circular(14)),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(
                height: 40,
                child: Row(
                  children: [
                    const SizedBox(width: 14),
                    Expanded(
                      child: Text(
                        language,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(color: muted, fontSize: 13),
                      ),
                    ),
                    IconButton(
                      tooltip: 'Copy code',
                      icon: const Icon(Icons.content_copy_rounded, size: 17, color: muted),
                      onPressed: () => _copy(text, 'Code copied'),
                    ),
                  ],
                ),
              ),
              SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                padding: const EdgeInsets.fromLTRB(14, 0, 14, 14),
                child: Text(
                  text,
                  style: const TextStyle(fontFamily: 'monospace', fontSize: 13, height: 1.5, color: soft),
                ),
              ),
            ],
          ),
        );
      case Grid(:final rows):
        return SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: Table(
            defaultColumnWidth: const _CellWidth(),
            border: const TableBorder(horizontalInside: BorderSide(color: edge)),
            children: [
              for (final (i, row) in rows.indexed)
                TableRow(
                  children: [
                    for (final (c, cell) in row.indexed)
                      Padding(
                        padding: EdgeInsets.fromLTRB(c == 0 ? 0 : 10, 8, 10, 8),
                        child: _words(
                          cell,
                          body.copyWith(
                            fontSize: widget.size - 1.5,
                            height: 1.4,
                            fontWeight: i == 0 ? FontWeight.w600 : null,
                            color: i == 0 ? textColor : soft,
                          ),
                        ),
                      ),
                  ],
                ),
            ],
          ),
        );
    }
  }

  @override
  Widget build(BuildContext context) {
    _clear();
    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: _build(_parsed, widget.color));
  }
}

// As wide as its text, up to a comfortable line.
class _CellWidth extends IntrinsicColumnWidth {
  const _CellWidth();
  @override
  double maxIntrinsicWidth(Iterable<RenderBox> cells, double containerWidth) => super.maxIntrinsicWidth(cells, containerWidth).clamp(0, 230);
  @override
  double minIntrinsicWidth(Iterable<RenderBox> cells, double containerWidth) => maxIntrinsicWidth(cells, containerWidth);
}
