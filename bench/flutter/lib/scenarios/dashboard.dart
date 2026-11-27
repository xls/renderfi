// D. dashboard: 4 tiles and 4 live line charts, one CustomPainter each.

import 'dart:math' as math;
import 'dart:typed_data';

import 'package:flutter/material.dart';

import '../bench.dart';

const int _seriesCount = 4;
const int _window = 200;

double _sample(int s, int n) =>
    50 + 30 * math.sin(0.05 * n * (s + 1)) + 10 * math.sin(0.31 * n + s);

class DashboardScenario extends StatefulWidget {
  const DashboardScenario({super.key});

  @override
  State<DashboardScenario> createState() => _DashboardState();
}

class _DashboardState extends State<DashboardScenario> {
  /// One ring buffer of the last 200 samples per series.
  final List<Float64List> _data = List<Float64List>.generate(
    _seriesCount,
    (int s) => Float64List.fromList(
        List<double>.generate(_window, (int n) => _sample(s, n))),
  );

  /// The index of the next sample. Samples next-200 .. next-1 are shown.
  int _next = _window;

  @override
  void initState() {
    super.initState();
    Bench.onStep = (int k) {
      setState(() {
        final int n = _window + k;
        for (int s = 0; s < _seriesCount; s++) {
          _data[s][n % _window] = _sample(s, n);
        }
        _next = n + 1;
      });
    };
  }

  double _latest(int s) => _data[s][(_next - 1) % _window];

  Widget _tile(int s) {
    return Expanded(
      child: Container(
        margin: EdgeInsets.only(right: s < _seriesCount - 1 ? 12 : 0),
        padding: const EdgeInsets.all(12),
        color: kPanel,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text('Series ${s + 1}'),
            const SizedBox(height: 4),
            Text(
              _latest(s).toStringAsFixed(1),
              style: const TextStyle(fontSize: 24),
            ),
          ],
        ),
      ),
    );
  }

  Widget _chart(int s) {
    return Expanded(
      child: CustomPaint(
        painter: _ChartPainter(_data[s], _next),
        child: const SizedBox.expand(),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.all(12),
      child: Column(
        children: <Widget>[
          Row(children: <Widget>[for (int s = 0; s < _seriesCount; s++) _tile(s)]),
          const SizedBox(height: 12),
          Expanded(
            child: Row(children: <Widget>[
              _chart(0),
              const SizedBox(width: 12),
              _chart(1),
            ]),
          ),
          const SizedBox(height: 12),
          Expanded(
            child: Row(children: <Widget>[
              _chart(2),
              const SizedBox(width: 12),
              _chart(3),
            ]),
          ),
        ],
      ),
    );
  }
}

class _ChartPainter extends CustomPainter {
  _ChartPainter(this.ring, this.next);

  /// The ring buffer; the oldest shown sample is at next % 200.
  final Float64List ring;
  final int next;

  static final Paint _background = Paint()..color = kPanel;
  static final Paint _grid = Paint()
    ..color = kLine
    ..strokeWidth = 1;
  static final Paint _line = Paint()
    ..color = kAccent
    ..strokeWidth = 2
    ..style = PaintingStyle.stroke
    ..isAntiAlias = true;

  @override
  void paint(Canvas canvas, Size size) {
    final double w = size.width;
    final double h = size.height;
    canvas.drawRect(Offset.zero & size, _background);
    for (final double g in const <double>[25, 50, 75]) {
      final double y = h - g / 100 * h;
      canvas.drawLine(Offset(0, y), Offset(w, y), _grid);
    }
    final Path path = Path();
    final double dx = w / (_window - 1);
    for (int i = 0; i < _window; i++) {
      final double v = ring[(next + i) % _window];
      final double x = i * dx;
      final double y = h - v / 100 * h;
      if (i == 0) {
        path.moveTo(x, y);
      } else {
        path.lineTo(x, y);
      }
    }
    canvas.drawPath(path, _line);
  }

  @override
  bool shouldRepaint(_ChartPainter old) =>
      old.next != next || !identical(old.ring, ring);
}
