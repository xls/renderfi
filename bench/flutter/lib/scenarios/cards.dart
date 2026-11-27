// F. cards: 500 cards with shadows, moved with Transform.translate.

import 'dart:math' as math;

import 'package:flutter/material.dart';

import '../bench.dart';

const int _count = 500;
const double _w = 1280;
const double _h = 800;
const double _cardW = 120;
const double _cardH = 64;

Offset _place(int i, double t) {
  const double ax = (_w - _cardW) / 2;
  const double ay = (_h - _cardH) / 2;
  final double x = ax + ax * math.sin(t * (0.5 + (i % 7) * 0.1) + i);
  final double y = ay + ay * math.cos(t * (0.4 + (i % 5) * 0.1) + i * 1.3);
  return Offset(x, y);
}

Widget _card(int i) {
  return Container(
    width: _cardW,
    height: _cardH,
    alignment: Alignment.center,
    decoration: BoxDecoration(
      color: HSLColor.fromAHSL(1, ((i * 37) % 360).toDouble(), 0.55, 0.45)
          .toColor(),
      borderRadius: BorderRadius.circular(8),
      boxShadow: const <BoxShadow>[
        BoxShadow(color: Color(0x66000000), offset: Offset(0, 4), blurRadius: 12),
      ],
    ),
    child: Text(
      'Card $i',
      style: const TextStyle(color: Color(0xFFFFFFFF), fontSize: 13),
    ),
  );
}

class CardsScenario extends StatefulWidget {
  const CardsScenario({super.key});

  @override
  State<CardsScenario> createState() => _CardsState();
}

class _CardsState extends State<CardsScenario> {
  // The cards never change, so the same widgets are kept. Only the
  // Transform around each one is new each frame (paint only, no layout).
  final List<Widget> _cards = List<Widget>.generate(_count, _card);
  int _frame = 0;

  @override
  void initState() {
    super.initState();
    Bench.onStep = (int k) => setState(() => _frame = k);
  }

  @override
  Widget build(BuildContext context) {
    final double t = _frame / 60.0;
    return SizedBox.expand(
      child: Stack(
        clipBehavior: Clip.none,
        children: <Widget>[
          for (int i = 0; i < _count; i++)
            Transform.translate(offset: _place(i, t), child: _cards[i]),
        ],
      ),
    );
  }
}
