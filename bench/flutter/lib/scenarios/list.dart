// B. list: 10,000 rows in a ListView.builder.

import 'package:flutter/material.dart';

import '../bench.dart';

const List<String> _statuses = <String>['Open', 'Closed', 'Pending', 'Review'];

class ListScenario extends StatefulWidget {
  const ListScenario({super.key});

  @override
  State<ListScenario> createState() => _ListState();
}

class _ListState extends State<ListScenario> {
  final ScrollController _controller = ScrollController();

  @override
  void initState() {
    super.initState();
    Bench.onStep = (int k) {
      if (_controller.hasClients) _controller.jumpTo(k * 40.0);
    };
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        const Padding(
          padding: EdgeInsets.all(8),
          child: Text(
            '10,000 rows',
            style: TextStyle(fontSize: 20, fontWeight: FontWeight.bold),
          ),
        ),
        Expanded(
          child: ListView.builder(
            controller: _controller,
            itemExtent: 24,
            itemCount: 10000,
            itemBuilder: (BuildContext context, int i) => _Row(i),
          ),
        ),
      ],
    );
  }
}

class _Row extends StatelessWidget {
  const _Row(this.i);

  final int i;

  @override
  Widget build(BuildContext context) {
    final int h = benchHash(i);
    return Container(
      color: i.isOdd ? kPanel : null,
      padding: const EdgeInsets.symmetric(horizontal: 8),
      child: Row(
        children: <Widget>[
          SizedBox(width: 60, child: Text((i + 1).toString().padLeft(5, '0'))),
          SizedBox(width: 200, child: Text('Item ${i + 1}')),
          SizedBox(
            width: 100,
            child: Text(((h % 100000) / 100).toStringAsFixed(2)),
          ),
          Text(_statuses[h % 4]),
        ],
      ),
    );
  }
}
