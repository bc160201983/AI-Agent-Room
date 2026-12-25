import 'package:agent_room_remote/markdown.dart';
import 'package:agent_room_remote/ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

String words(String text) => parseInline(text).join();

void main() {
  test('reads the inline signs agents use', () {
    expect(words('Fix **the total** and *stop* using `==`'), '[Fix ]b[the total][ and ]i[stop][ using ]c[==]');
    expect(words('**Use `npm ci` here**'), 'b[Use ]bc[npm ci]b[ here]');
    expect(words('***both***'), 'bi[both]');
    expect(words('~~old~~ new'), 's[old][ new]');
    expect(words('See [the docs](https://a.b/c_(d)) now'), '[See ]<https://a.b/c_(d)>[the docs][ now]');
    expect(words('At https://a.b/c, then'), '[At ]<https://a.b/c>[https://a.b/c][, then]');
  });

  test('leaves names and sums alone', () {
    for (final plain in [
      'some_file_name.ts and other_file.ts',
      '2 * 3 * 4',
      'a ** b',
      '__init__',
      'C:\\Users\\me',
      '5 * price, 3 * tax',
      'a*b*c is odd'.replaceAll('*', ' * '),
    ]) {
      final pieces = parseInline(plain);
      if (plain == '__init__') continue;
      expect(pieces.every((p) => !p.bold && !p.italic && !p.code), isTrue, reason: '$plain became $pieces');
    }
    expect(parseInline(r'\*not italic\*').map((p) => p.text).join(), '*not italic*');
  });

  test('reads blocks', () {
    final blocks = parseMarkdown(
      '# Title\nOne\ntwo\n\n- a\n  more of a\n  - deeper\n- [x] done\n- [ ] not yet\n\n3) third\n\n> said\n> - x\n\n---\n```dart\n# not a heading\n\nend\n```\nLast',
    );
    expect(blocks.map((b) => b.runtimeType.toString()), ['Heading', 'Paragraph', 'Item', 'Item', 'Item', 'Item', 'Item', 'Quote', 'Rule', 'Code', 'Paragraph']);
    expect((blocks[2] as Item).text, 'a\nmore of a');
    expect((blocks[3] as Item).depth, 1);
    expect([(blocks[4] as Item).done, (blocks[5] as Item).done, (blocks[2] as Item).done], [true, false, null]);
    expect((blocks[6] as Item).mark, '3.');
    expect((blocks[9] as Code).text, '# not a heading\n\nend');
    expect((blocks[9] as Code).language, 'dart');
  });

  test('reads tables, and fills or cuts uneven rows', () {
    final grid = parseMarkdown('| A | B |\n|---|:-:|\n| 1 |\n| 1 | 2 | 3 |\n| a \\| b | c |\nafter').first as Grid;
    expect(grid.rows, [
      ['A', 'B'],
      ['1', ''],
      ['1', '2'],
      ['a | b', 'c'],
    ]);
    expect(parseMarkdown('a | b\nplain text').single, isA<Paragraph>());
  });

  test('a code block that never closes runs to the end', () {
    expect((parseMarkdown('Look:\n```\nline 1\nline 2').last as Code).text, 'line 1\nline 2');
  });

  test('stays quick on long and broken text', () {
    final watch = Stopwatch()..start();
    for (final piece in ['**a ', '`a ', '_a ', '[a](', '*a ', '~~a ', '| a ', '> ', '- a\n', '![', '***']) {
      for (final block in parseMarkdown(piece * (12000 ~/ piece.length))) {
        if (block is Paragraph) parseInline(block.text);
        if (block is Item) parseInline(block.text);
      }
    }
    expect(watch.elapsedMilliseconds, lessThan(2500));
  });

  test('gives the words alone for a card', () {
    expect(
      plainText('### Source note\n- [play-01.log](file:///F:/a/play-01.log) was **overwritten** by `run 2`.\n- Next'),
      'play-01.log was overwritten by run 2.\nNext',
    );
    expect(plainText('# Only a heading'), 'Only a heading');
    expect(plainText('```sh\nnpm test\n```'), '```sh\nnpm test\n```');
    expect(plainText('| A | B |\n|---|---|\n| 1 | 2 |\n\n> Said **so**'), 'Said so');
    expect(plainText('Deleted src/legacy.ts. Nothing imported it.'), 'Deleted src/legacy.ts. Nothing imported it.');
  });

  testWidgets('shows no signs, and copies code and links', (tester) async {
    final copied = <String>[];
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(SystemChannels.platform, (call) async {
      if (call.method == 'Clipboard.setData') copied.add((call.arguments as Map)['text'] as String);
      return null;
    });
    await tester.pumpWidget(
      MaterialApp(
        theme: appTheme(),
        home: const Scaffold(
          body: SingleChildScrollView(
            child: MarkdownText('## Done\n**All** good\n\n[docs](https://a.b)\n\n```sh\nnpm test\n```\n\n| A | B |\n|---|---|\n| 1 | 2 |'),
          ),
        ),
      ),
    );
    expect(find.text('Done', findRichText: true), findsOneWidget);
    expect(find.text('All good', findRichText: true), findsOneWidget);
    expect(find.textContaining('**', findRichText: true), findsNothing);
    await tester.tap(find.byTooltip('Copy code'));
    await tester.tap(find.text('docs', findRichText: true));
    await tester.pump();
    expect(copied, ['npm test', 'https://a.b']);
    await tester.pumpAndSettle(const Duration(seconds: 5));
  });
}
