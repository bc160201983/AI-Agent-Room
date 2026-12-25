// Words that weren't sent yet, and which of them stay.
import 'package:agent_room_remote/drafts.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('keeps words until those words are sent', () {
    final drafts = Drafts();
    drafts['room'] = '  ';
    expect((drafts.isEmpty, drafts.changed), (true, false));
    drafts['room'] = 'Use blue\n';
    expect((drafts['room'], drafts.changed), ('Use blue\n', true));
    drafts.sent('room', 'Use red');
    expect(drafts['room'], 'Use blue\n');
    drafts.sent('room', 'Use blue');
    expect(drafts, isEmpty);
  });

  test('changes to a text belong to that text, so they never hide a newer one', () {
    final drafts = Drafts();
    expect(drafts.edited('reply', 'First'), 'First');
    drafts.edit('reply', 'First', 'First, and more');
    expect(drafts.edited('reply', 'First'), 'First, and more');
    expect(drafts.edited('reply', 'Written again'), 'Written again');
    // Back to how it was is no change.
    drafts.edit('reply', 'First', 'First');
    expect(drafts, isEmpty);
    // Where nothing stood before.
    drafts.edit('reply', '', 'Mine');
    expect(drafts.edited('reply', ''), 'Mine');
    drafts.editDone('reply');
    expect(drafts, isEmpty);
  });

  test('a field writes only changed words down, and can hear late that they were sent', () {
    final drafts = Drafts();
    final page = KeptText(drafts, 'pull', first: 'The title of the PC');
    expect(page.text, 'The title of the PC');
    page.selection = const TextSelection.collapsed(offset: 3);
    expect(drafts, isEmpty);
    page.text = 'My title';
    expect(KeptText(drafts, 'pull', first: 'The title of the PC').text, 'My title');
    // The same field on a page above has newer words. Tapping into this one doesn't bring the old ones back.
    KeptText(drafts, 'pull').text = 'A better title';
    page.selection = const TextSelection.collapsed(offset: 1);
    expect(drafts['pull'], 'A better title');
    page
      ..dispose()
      ..sent('A better title');
    expect(drafts, isEmpty);
  });
}
