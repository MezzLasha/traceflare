import 'dart:developer' as developer;

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:jank_lab/ext.dart';
import 'package:jank_lab/main.dart';
import 'package:jank_lab/scenarios/leaks.dart';

/// Uses the app's own binding rather than the test one, whose clock is fake.
void main() {
  test('a screen closes when a frame is stamped before the last one', () async {
    final binding = JankLabBinding();
    final errors = <FlutterErrorDetails>[];
    FlutterError.onError = errors.add;

    Future<void> pump() async {
      pumpFrames();
      await Future<void>.delayed(const Duration(milliseconds: 600));
    }

    Future<void> pumpUntilMounted(int want) async {
      for (var i = 0; i < 6 && leakyScreensMounted != want; i++) {
        await pump();
      }
    }

    runApp(const JankLabApp());
    await pump();
    navKey.currentState!.pushNamed('/leaks');
    await pumpUntilMounted(1);
    expect(leakyScreensMounted, 1);
    // Let the opening transition finish.
    await pump();
    await pump();
    expect(errors.map((e) => e.exceptionAsString()), isEmpty);

    // The engine stamps a frame with its target time, which is ahead of now,
    // so the pumped frame after it carries an earlier time.
    navKey.currentState!.popUntil((route) => route.isFirst);
    binding.handleBeginFrame(
      Duration(microseconds: developer.Timeline.now + 100000),
    );
    binding.handleDrawFrame();
    await pumpUntilMounted(0);

    expect(leakyScreensMounted, 0);
    expect(errors.map((e) => e.exceptionAsString()), isEmpty);
  });
}
