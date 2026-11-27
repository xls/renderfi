// Modes, timing and output for the benchmark (see bench/SCENARIOS.md).

import 'dart:async';
import 'dart:io' show Platform, exit, stdout;
import 'dart:math' as math;
import 'dart:ui' show FramePhase, FrameTiming;

import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';

// The colors of the contract.
const Color kBg = Color(0xFF1D1F23);
const Color kText = Color(0xFFD8DBE0);
const Color kPanel = Color(0xFF26282D);
const Color kLine = Color(0xFF3A3D44);
const Color kAccent = Color(0xFF4A8CFF);
const Color kError = Color(0xFFE5534B);

const TextStyle kInputStyle = TextStyle(fontSize: 13, color: kText);

/// hash(i) = (i * 2654435761) mod 2^32.
int benchHash(int i) => (i * 2654435761) & 0xFFFFFFFF;

/// A small one-line input look, used by the form and the app.
InputDecoration benchInputDecoration({bool error = false}) {
  return InputDecoration(
    isDense: true,
    contentPadding: const EdgeInsets.symmetric(horizontal: 6, vertical: 5),
    enabledBorder: OutlineInputBorder(
      borderSide: BorderSide(color: error ? kError : kLine),
    ),
    focusedBorder: OutlineInputBorder(
      borderSide: BorderSide(color: error ? kError : kAccent),
    ),
  );
}

class Bench {
  Bench._();

  static String mode = 'script';
  static int frames = 0;
  static double idleSeconds = 15;

  /// Read but not used: Flutter desktop cannot turn vsync off.
  static bool vsync = false;

  /// The scenario sets this in initState. Frame k of the script calls it
  /// with k, in the frame's begin phase (like an animation).
  static void Function(int k)? onStep;

  static final List<FrameTiming> _timings = <FrameTiming>[];

  /// The raw frame time stamp (microseconds) of each script frame.
  static final List<int> _tickStamps = <int>[];

  static bool _firstFramePrinted = false;
  static Future<void> _output = Future<void>.value();

  static void run(String scenario, Widget home, int defaultFrames) {
    final Map<String, String> env = Platform.environment;
    mode = env['BENCH_MODE'] ?? 'script';
    frames = int.tryParse(env['BENCH_FRAMES'] ?? '') ?? defaultFrames;
    idleSeconds = double.tryParse(env['BENCH_IDLE_S'] ?? '') ?? 15;
    vsync = env['BENCH_VSYNC'] == '1';

    final WidgetsBinding binding = WidgetsFlutterBinding.ensureInitialized();
    binding.addTimingsCallback(_onTimings);
    // The first FrameTiming normally prints first_frame. If timings never
    // come, print it 2 s after the first frame was built.
    binding.addPostFrameCallback((Duration _) {
      Timer(const Duration(seconds: 2), () {
        if (!_firstFramePrinted) _onFirstFrame();
      });
    });
    runApp(BenchApp(title: 'bench $scenario', home: home));
  }

  static void _onTimings(List<FrameTiming> timings) {
    _timings.addAll(timings);
    if (!_firstFramePrinted) _onFirstFrame(timings.isEmpty ? null : timings.first);
  }

  static void _onFirstFrame([FrameTiming? first]) {
    _firstFramePrinted = true;
    // The wall-clock raster finish of the first frame (epoch microseconds).
    // If the engine gives none, or a value far from now, use the wall
    // clock at the moment the first timing reaches Dart.
    final int nowUs = DateTime.now().microsecondsSinceEpoch;
    int us = nowUs;
    if (first != null) {
      final int wall = first.timestampInMicroseconds(FramePhase.rasterFinishWallTime);
      if (wall > 0 && (nowUs - wall).abs() < 60 * 1000 * 1000) us = wall;
    }
    _print('first_frame ${(us / 1000.0).toStringAsFixed(3)}');
    switch (mode) {
      case 'start':
        _quit();
      case 'idle':
        Timer(Duration(milliseconds: (idleSeconds * 1000).round()), _quit);
      default:
        Timer(const Duration(milliseconds: 500), _runScript);
    }
  }

  static void _runScript() {
    if (frames <= 0) {
      _report(<FrameTiming>[]);
      return;
    }
    int k = 0;
    late final Ticker ticker;
    ticker = Ticker((Duration elapsed) {
      _tickStamps.add(
          SchedulerBinding.instance.currentSystemFrameTimeStamp.inMicroseconds);
      onStep?.call(k);
      k++;
      if (k >= frames) {
        ticker.stop();
        _waitForTimings();
      }
    });
    ticker.start();
  }

  /// The engine sends FrameTimings in batches (about once a second in
  /// release builds), so wait until all script frames are in.
  static void _waitForTimings() {
    final Stopwatch waited = Stopwatch()..start();
    Timer.periodic(const Duration(milliseconds: 100), (Timer timer) {
      final List<FrameTiming> picked = _scriptTimings();
      if (picked.length >= frames || waited.elapsedMilliseconds > 3000) {
        timer.cancel();
        _report(picked);
      }
    });
  }

  static int _vsyncStart(FrameTiming t) =>
      t.timestampInMicroseconds(FramePhase.vsyncStart);

  /// The timings of the script frames. The frame time stamp Dart gets and
  /// the FrameTiming stamps come from the same engine clock. The Dart stamp
  /// is the vsync target, so vsyncStart can be up to one display period
  /// earlier; 25 ms covers 40 Hz and up.
  static List<FrameTiming> _scriptTimings() {
    if (_tickStamps.isEmpty) return <FrameTiming>[];
    final int from = _tickStamps.first - 25000;
    final int to = _tickStamps.last + 1000;
    final List<FrameTiming> picked = _timings.where((FrameTiming t) {
      final int v = _vsyncStart(t);
      return v >= from && v <= to;
    }).toList()
      ..sort((FrameTiming a, FrameTiming b) =>
          _vsyncStart(a).compareTo(_vsyncStart(b)));
    if (picked.length > frames) {
      return picked.sublist(picked.length - frames);
    }
    return picked;
  }

  static void _report(List<FrameTiming> picked) {
    List<FrameTiming> list = picked;
    if (list.length < frames ~/ 2) {
      // The stamps did not match: take the newest frames instead.
      final int n = math.min(frames, _timings.length);
      list = _timings.sublist(_timings.length - n);
    }

    final StringBuffer f =
        StringBuffer('frames ${math.max(0, list.length - 1)}');
    for (int i = 1; i < list.length; i++) {
      final int us = list[i].timestampInMicroseconds(FramePhase.rasterFinish) -
          list[i - 1].timestampInMicroseconds(FramePhase.rasterFinish);
      f.write(' ${_ms(us)}');
    }

    final StringBuffer w = StringBuffer('work ${list.length}');
    for (final FrameTiming t in list) {
      w.write(' ${_ms((t.buildDuration + t.rasterDuration).inMicroseconds)}');
    }

    _print(f.toString());
    _print(w.toString());
    _print('done');
    _quit();
  }

  static String _ms(int us) => (us / 1000.0).toStringAsFixed(3);

  /// Writes one RFBENCH line and flushes it. The writes are chained, since
  /// stdout does not allow a write while a flush is running.
  static void _print(String line) {
    _output = _output.then((_) {
      stdout.writeln('RFBENCH $line');
      return stdout.flush();
    });
  }

  static void _quit() {
    _output.then((_) => exit(0));
  }
}

final ThemeData _theme = ThemeData(
  brightness: Brightness.dark,
  scaffoldBackgroundColor: kBg,
  canvasColor: kBg,
  colorScheme: const ColorScheme.dark(
    primary: kAccent,
    surface: kPanel,
    onSurface: kText,
    error: kError,
  ),
  textTheme: const TextTheme(
    bodyMedium: TextStyle(fontSize: 13, color: kText),
    bodyLarge: TextStyle(fontSize: 13, color: kText),
    titleMedium: TextStyle(fontSize: 13, color: kText),
    labelLarge: TextStyle(fontSize: 13),
  ),
);

/// The root of every scenario: a dark Material app with the scenario as
/// the body.
class BenchApp extends StatelessWidget {
  const BenchApp({super.key, required this.title, required this.home});

  final String title;
  final Widget home;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: title,
      debugShowCheckedModeBanner: false,
      theme: _theme,
      home: Scaffold(backgroundColor: kBg, body: home),
    );
  }
}
