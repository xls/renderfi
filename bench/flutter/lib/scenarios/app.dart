// G. app: an editor-like shell with menus, a toolbar, a tree, views and
// properties, made of plain widgets.

import 'package:flutter/material.dart';

import '../bench.dart';

const int _nodeCount = 300;
const int _propertyCount = 100;
const List<String> _menus = <String>['File', 'Edit', 'View', 'Object', 'Window', 'Help'];
const List<String> _tabs = <String>['Scene', 'Graph', 'Script', 'Render'];

class AppScenario extends StatefulWidget {
  const AppScenario({super.key});

  @override
  State<AppScenario> createState() => _AppState();
}

class _AppState extends State<AppScenario> {
  /// The selected tree row. Only the tree listens to it.
  final ValueNotifier<int> _selected = ValueNotifier<int>(-1);

  final List<TextEditingController> _properties =
      List<TextEditingController>.generate(
    _propertyCount,
    (int i) => TextEditingController(text: (i * 1.5).toStringAsFixed(1)),
  );

  @override
  void initState() {
    super.initState();
    Bench.onStep = (int k) {
      _selected.value = k % _nodeCount;
      _properties[k % _propertyCount].text = '$k';
    };
  }

  @override
  void dispose() {
    _selected.dispose();
    for (final TextEditingController c in _properties) {
      c.dispose();
    }
    super.dispose();
  }

  Widget _menuBar() {
    return Container(
      height: 26,
      color: kPanel,
      child: Row(
        children: <Widget>[
          for (final String m in _menus)
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 10),
              child: Text(m),
            ),
        ],
      ),
    );
  }

  Widget _toolbar() {
    return Container(
      height: 36,
      padding: const EdgeInsets.symmetric(horizontal: 4),
      decoration: const BoxDecoration(
        color: kPanel,
        border: Border(top: BorderSide(color: kLine), bottom: BorderSide(color: kLine)),
      ),
      child: Row(
        children: <Widget>[
          for (int i = 1; i <= 24; i++)
            Padding(
              padding: const EdgeInsets.only(right: 4),
              child: SizedBox(
                width: 28,
                height: 28,
                child: TextButton(
                  onPressed: () {},
                  style: TextButton.styleFrom(
                    minimumSize: const Size(28, 28),
                    padding: EdgeInsets.zero,
                    tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                    foregroundColor: kText,
                    backgroundColor: kBg,
                    shape: RoundedRectangleBorder(
                      borderRadius: BorderRadius.circular(4),
                    ),
                  ),
                  child: Text('T$i', style: const TextStyle(fontSize: 11)),
                ),
              ),
            ),
        ],
      ),
    );
  }

  Widget _tree() {
    return Container(
      width: 260,
      color: kPanel,
      child: SingleChildScrollView(
        child: ValueListenableBuilder<int>(
          valueListenable: _selected,
          builder: (BuildContext context, int selected, Widget? _) {
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                for (int i = 0; i < _nodeCount; i++)
                  _TreeRow(i: i, selected: i == selected),
              ],
            );
          },
        ),
      ),
    );
  }

  Widget _center() {
    return Expanded(
      child: Column(
        children: <Widget>[
          Container(
            height: 30,
            color: kPanel,
            child: Row(
              children: <Widget>[
                for (int t = 0; t < _tabs.length; t++)
                  Container(
                    padding: const EdgeInsets.symmetric(horizontal: 16),
                    alignment: Alignment.center,
                    color: t == 0 ? kBg : null,
                    child: Text(_tabs[t]),
                  ),
              ],
            ),
          ),
          Expanded(
            child: Padding(
              padding: const EdgeInsets.all(6),
              child: Column(
                children: <Widget>[
                  Expanded(child: Row(children: <Widget>[_view(1), _view(2)])),
                  Expanded(child: Row(children: <Widget>[_view(3), _view(4)])),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }

  Widget _view(int n) {
    return Expanded(
      child: Container(
        margin: const EdgeInsets.all(6),
        padding: const EdgeInsets.all(8),
        alignment: Alignment.topLeft,
        decoration: BoxDecoration(
          color: const Color(0xFF15171A),
          border: Border.all(color: kLine),
        ),
        child: Text('View $n'),
      ),
    );
  }

  Widget _propertyPanel() {
    return Container(
      width: 300,
      color: kPanel,
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(8),
        child: Column(
          children: <Widget>[
            for (int i = 0; i < _propertyCount; i++)
              Padding(
                padding: const EdgeInsets.only(bottom: 4),
                child: Row(
                  children: <Widget>[
                    SizedBox(width: 110, child: Text('Property $i')),
                    Expanded(
                      child: SizedBox(
                        height: 24,
                        child: TextField(
                          controller: _properties[i],
                          style: kInputStyle,
                          decoration: benchInputDecoration(),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }

  Widget _statusBar() {
    return Container(
      height: 24,
      color: kPanel,
      padding: const EdgeInsets.symmetric(horizontal: 8),
      child: const Row(
        children: <Widget>[
          Text('Ready'),
          SizedBox(width: 24),
          Text('300 nodes'),
          SizedBox(width: 24),
          Text('100 properties'),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        _menuBar(),
        _toolbar(),
        Expanded(
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[_tree(), _center(), _propertyPanel()],
          ),
        ),
        _statusBar(),
      ],
    );
  }
}

class _TreeRow extends StatelessWidget {
  const _TreeRow({required this.i, required this.selected});

  final int i;
  final bool selected;

  @override
  Widget build(BuildContext context) {
    return Container(
      height: 22,
      color: selected ? kAccent : null,
      padding: EdgeInsets.only(left: 8.0 + (i % 4) * 16),
      alignment: Alignment.centerLeft,
      child: Text('Node $i'),
    );
  }
}
