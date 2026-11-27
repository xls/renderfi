// E. editor: 100,000 lines in one multi-line TextField, typing at the caret.

import 'package:flutter/material.dart';

import '../bench.dart';

const int _lineCount = 100000;
const int _caretLine = 50000; // 1-based
const String _sentence =
    'The quick brown fox jumps over the lazy dog. Pack my box with five dozen liquor jugs.';
const String _typed = 'hello world ';

const TextStyle _mono = TextStyle(
  fontFamily: 'monospace',
  fontFamilyFallback: <String>['DejaVu Sans Mono', 'Consolas', 'Menlo', 'Courier New'],
  fontSize: 13,
  color: kText,
);

class EditorScenario extends StatefulWidget {
  const EditorScenario({super.key});

  @override
  State<EditorScenario> createState() => _EditorState();
}

class _EditorState extends State<EditorScenario> {
  late final TextEditingController _controller;

  @override
  void initState() {
    super.initState();
    final StringBuffer text = StringBuffer();
    for (int i = 1; i <= _lineCount; i++) {
      if (i > 1) text.write('\n');
      text.write(i.toString().padLeft(6, '0'));
      text.write('  ');
      text.write(_sentence);
    }
    // Every line has the same length (6 digits + 2 spaces + the sentence).
    const int lineLength = 6 + 2 + _sentence.length;
    const int caret = (_caretLine - 1) * (lineLength + 1);
    _controller = TextEditingController.fromValue(TextEditingValue(
      text: text.toString(),
      selection: const TextSelection.collapsed(offset: caret),
    ));

    Bench.onStep = (int k) {
      final String ch = k % 40 == 39 ? '\n' : _typed[k % _typed.length];
      // Insert at the caret and move the caret after it. Dart strings
      // cannot change, so this copies the whole text (about 9 MB).
      final TextEditingValue value = _controller.value;
      final int at = value.selection.isValid
          ? value.selection.baseOffset
          : value.text.length;
      _controller.value = TextEditingValue(
        text: value.text.replaceRange(at, at, ch),
        selection: TextSelection.collapsed(offset: at + 1),
      );
    };
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.all(4),
      child: TextField(
        controller: _controller,
        autofocus: true,
        maxLines: null,
        expands: true,
        keyboardType: TextInputType.multiline,
        style: _mono,
        decoration: const InputDecoration.collapsed(hintText: null),
      ),
    );
  }
}
