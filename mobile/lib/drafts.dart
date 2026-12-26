import 'dart:collection';

import 'package:flutter/widgets.dart';

// Words written but not sent yet, by where they belong. They stay when a page closes and when the app does.
class Drafts extends MapBase<String, String> {
  final Map<String, String> _all = {};
  // Something is different since they were last saved.
  bool changed = false;

  @override
  Iterable<String> get keys => _all.keys;
  @override
  String? operator [](Object? key) => _all[key];

  // Nothing but spaces isn't worth keeping.
  @override
  void operator []=(String key, String text) {
    if (text.trim().isEmpty) {
      remove(key);
    } else if (_all[key] != text) {
      _all[key] = text;
      changed = true;
    }
  }

  @override
  String? remove(Object? key) {
    if (_all.containsKey(key)) changed = true;
    return _all.remove(key);
  }

  @override
  void clear() {
    if (_all.isNotEmpty) changed = true;
    _all.clear();
  }

  // These words went out. What was written after them stays.
  void sent(String key, String words) {
    if (_all[key]?.trim() == words.trim()) remove(key);
    onSent?.call();
  }

  // The app may be in the background by now, where Android can end it at any time.
  void Function()? onSent;

  // A text that the user is changing, as they left it. The changes belong to the text they began with, so they never
  // hide a newer one.
  String edited(String key, String first) => (_all['$key of'] ?? '') == first ? _all[key] ?? first : first;

  void edit(String key, String first, String text) {
    final same = text == first;
    this['$key of'] = same ? '' : first;
    this[key] = same ? '' : text;
  }

  void editDone(String key) {
    remove('$key of');
    remove(key);
  }
}

// A text field that keeps every word in the drafts until it is sent.
class KeptText extends TextEditingController {
  KeptText(this._drafts, this._key, {this.first = ''}) : super(text: _drafts[_key] ?? first) {
    _last = text;
    addListener(_keep);
  }
  final Drafts _drafts;
  final String _key;
  // What stands there before the user writes anything.
  final String first;
  String _last = '';
  bool _gone = false;

  // Moving the cursor changes no words. The same field may be open on another page, with newer ones.
  void _keep() {
    if (text == _last) return;
    _last = text;
    _drafts[_key] = text == first ? '' : text;
  }

  // These words went out, perhaps after the page closed. What was written meanwhile stays.
  void sent(String words) {
    _drafts.sent(_key, words);
    if (!_gone && text.trim() == words.trim()) clear();
  }

  @override
  void dispose() {
    _gone = true;
    super.dispose();
  }
}
