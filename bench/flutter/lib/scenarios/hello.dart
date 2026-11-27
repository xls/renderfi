// A. hello: a title, a button and a label.

import 'package:flutter/material.dart';

import '../bench.dart';

class HelloScenario extends StatefulWidget {
  const HelloScenario({super.key});

  @override
  State<HelloScenario> createState() => _HelloState();
}

class _HelloState extends State<HelloScenario> {
  int _clicks = 0;

  @override
  void initState() {
    super.initState();
    // As the button's handler would.
    Bench.onStep = (int k) => setState(() => _clicks = k);
  }

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.all(24),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          const Text(
            'Hello, world',
            style: TextStyle(fontSize: 24, fontWeight: FontWeight.bold),
          ),
          const SizedBox(height: 12),
          ElevatedButton(
            onPressed: () => setState(() => _clicks++),
            child: const Text('Click me'),
          ),
          const SizedBox(height: 12),
          Text('Clicked $_clicks times'),
        ],
      ),
    );
  }
}
