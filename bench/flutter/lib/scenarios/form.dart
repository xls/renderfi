// C. form: 50 TextFields with validation on change.

import 'package:flutter/material.dart';

import '../bench.dart';

const int _fieldCount = 50;
const List<String> _initial = <String>['Alice', 'a@b.co', '42', 'abcd', 'short'];
const List<String> _invalid = <String>[
  '',
  'nope',
  '500',
  'ab',
  'this is far too long',
];
final RegExp _digits = RegExp(r'^[0-9]+$');

/// The error text for field j, or null when the value is valid.
String? _validate(int j, String v) {
  switch (j % 5) {
    case 0:
      return v.isEmpty ? 'Required' : null;
    case 1:
      final int at = v.indexOf('@');
      return (at >= 0 && v.indexOf('.', at + 1) >= 0) ? null : 'Invalid email';
    case 2:
      final int? n = _digits.hasMatch(v) ? int.tryParse(v) : null;
      return (n != null && n <= 120) ? null : '0 to 120';
    case 3:
      return v.length >= 3 ? null : 'At least 3 characters';
    default:
      return v.length <= 10 ? null : 'At most 10 characters';
  }
}

class FormScenario extends StatefulWidget {
  const FormScenario({super.key});

  @override
  State<FormScenario> createState() => _FormState();
}

class _FormState extends State<FormScenario> {
  late final List<TextEditingController> _controllers =
      List<TextEditingController>.generate(
    _fieldCount,
    (int j) => TextEditingController(text: _initial[j % 5]),
  );
  final List<String?> _errors = List<String?>.filled(_fieldCount, null);
  int _invalidCount = 0;

  @override
  void initState() {
    super.initState();
    Bench.onStep = (int k) {
      final int j = k % _fieldCount;
      final String value = (k ~/ _fieldCount).isEven ? _invalid[j % 5] : _initial[j % 5];
      _controllers[j].text = value;
      // Setting the text from code does not call onChanged, so call the
      // handler as the input would.
      _onChanged(j, value);
    };
  }

  @override
  void dispose() {
    for (final TextEditingController c in _controllers) {
      c.dispose();
    }
    super.dispose();
  }

  void _onChanged(int j, String value) {
    final String? error = _validate(j, value);
    if (error == _errors[j]) return;
    setState(() {
      if (_errors[j] == null) _invalidCount++;
      if (error == null) _invalidCount--;
      _errors[j] = error;
    });
  }

  Widget _field(int j) {
    final String? error = _errors[j];
    return Padding(
      padding: const EdgeInsets.only(bottom: 3),
      child: Row(
        children: <Widget>[
          SizedBox(width: 90, child: Text('Field ${j + 1}')),
          SizedBox(
            width: 200,
            height: 24,
            child: TextField(
              controller: _controllers[j],
              style: kInputStyle,
              decoration: benchInputDecoration(error: error != null),
              onChanged: (String v) => _onChanged(j, v),
            ),
          ),
          const SizedBox(width: 8),
          SizedBox(
            width: 150,
            child: Text(error ?? '', style: const TextStyle(color: kError)),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.all(12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          const Text(
            'Form',
            style: TextStyle(fontSize: 20, fontWeight: FontWeight.bold),
          ),
          const SizedBox(height: 8),
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Column(children: <Widget>[for (int j = 0; j < 25; j++) _field(j)]),
              const SizedBox(width: 24),
              Column(children: <Widget>[for (int j = 25; j < 50; j++) _field(j)]),
            ],
          ),
          const SizedBox(height: 8),
          ElevatedButton(
            onPressed: _invalidCount == 0 ? () {} : null,
            child: const Text('Submit'),
          ),
        ],
      ),
    );
  }
}
