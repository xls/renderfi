import 'dart:io' show Platform, exit, stderr;

import 'package:flutter/widgets.dart';

import 'bench.dart';
import 'scenarios/app.dart';
import 'scenarios/cards.dart';
import 'scenarios/dashboard.dart';
import 'scenarios/editor.dart';
import 'scenarios/form.dart';
import 'scenarios/hello.dart';
import 'scenarios/list.dart';

void main(List<String> args) {
  // The scenario is the first argument, else BENCH_SCENARIO.
  String? scenario;
  for (final String a in args) {
    if (!a.startsWith('-')) {
      scenario = a;
      break;
    }
  }
  scenario ??= Platform.environment['BENCH_SCENARIO'] ?? 'hello';

  final Widget home;
  final int frames;
  switch (scenario) {
    case 'hello':
      home = const HelloScenario();
      frames = 300;
    case 'list':
      home = const ListScenario();
      frames = 600;
    case 'form':
      home = const FormScenario();
      frames = 600;
    case 'dashboard':
      home = const DashboardScenario();
      frames = 600;
    case 'editor':
      home = const EditorScenario();
      frames = 600;
    case 'cards':
      home = const CardsScenario();
      frames = 600;
    case 'app':
      home = const AppScenario();
      frames = 300;
    default:
      stderr.writeln('unknown scenario: $scenario');
      exit(2);
  }

  Bench.run(scenario, home, frames);
}
