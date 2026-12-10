// Sound on the web in a real browser: headless Chromium, driven through
// the DevTools protocol (chromium.mjs), with the probe
// examples/web_hello/src/audio.rs (a 440 Hz tone through rf-audio's mixer).
//
//   deno run --allow-all web/tests/audio.mjs <folder of the build> [chromium]
//
// rf-audio's web host (crates/rf-audio/src/device/web.rs) plays through an
// AudioWorklet that the page's main thread fills. The test puts an
// AnalyserNode after every AudioWorkletNode of the page (a script that
// runs before the loader), and checks:
// 1. The stream opens with the context's rate and says so.
// 2. Before any gesture the context is suspended and nothing plays.
// 3. A click on the canvas resumes it, and the worklet then plays the
//    tone: samples that are not silent, for a second, with no break.
//
// It fails on an error in the console, and stops the server and Chromium.

import { findChromium, mouseOf, openPage, sleep, until } from "./chromium.mjs";

const [folder, chromiumArg] = Deno.args;
if (!folder) {
  console.error("usage: audio.mjs <build folder> [chromium]");
  Deno.exit(2);
}
const chromium = findChromium(chromiumArg);
if (!chromium) {
  console.log("audio test: SKIPPED (no Chromium found)");
  Deno.exit(0);
}

let failed = false;
function fail(why) {
  console.error(`audio test: ${why}`);
  failed = true;
}
function check(ok, why) {
  if (!ok) fail(why);
}

// Runs in the page before the loader: every AudioContext is kept, and
// every AudioWorkletNode also feeds an AnalyserNode.
const SPY = `(() => {
  const spy = { contexts: [], analysers: [] };
  window.rfAudioSpy = spy;
  const C = window.AudioContext;
  window.AudioContext = class extends C {
    constructor(o) {
      super(o);
      spy.contexts.push(this);
    }
  };
  const N = window.AudioWorkletNode;
  window.AudioWorkletNode = class extends N {
    constructor(ctx, name, o) {
      super(ctx, name, o);
      const a = ctx.createAnalyser();
      a.fftSize = 2048;
      this.connect(a);
      spy.analysers.push(a);
    }
  };
  /** The largest sample of the last 2048 of every worklet. */
  spy.peak = () => {
    let m = 0;
    for (const a of spy.analysers) {
      const d = new Float32Array(a.fftSize);
      a.getFloatTimeDomainData(d);
      for (const x of d) m = Math.max(m, Math.abs(x));
    }
    return m;
  };
})()`;

let session = null;
try {
  session = await openPage({
    folder,
    chromium,
    W: 640,
    H: 400,
    before: (s) => s.page("Page.addScriptToEvaluateOnNewDocument", { source: SPY }),
  });
  const { evaluate } = session;
  const lines = session.console;
  const { click } = mouseOf(session);

  const opened = await until("the probe's 'audio' line", () => lines.find((l) => l.text.startsWith("audio ")), 10000);
  const m = /^audio host=WebAudio rate=(\d+) buffer=(\d+) latency=(\d+)$/.exec(opened.text);
  check(m, `the probe wrote: ${opened.text}`);
  if (m) {
    const [rate, buffer, latency] = [+m[1], +m[2], +m[3]];
    const context = await evaluate("window.rfAudioSpy.contexts[0]?.sampleRate");
    check(rate === context, `the stream's rate ${rate} is not the AudioContext's ${context}`);
    check(buffer === 256, `the buffer is ${buffer} frames, not 256`);
    check(latency >= rate * 0.04 && latency < rate * 0.2, `the latency is ${latency} frames at ${rate} Hz`);
    console.log(`audio test: rate ${rate} Hz, buffer ${buffer}, latency ${latency} frames (${((latency / rate) * 1000).toFixed(1)} ms)`);
  }
  check((await evaluate("window.rfAudioSpy.contexts.length")) === 1, "the page made more or less than one AudioContext");

  // no gesture yet: the browser keeps the context suspended
  await sleep(500);
  const before = await evaluate("window.rfAudioSpy.contexts[0]?.state");
  check(before === "suspended", `before a gesture the context is ${before}, not suspended`);
  const quiet = await evaluate("window.rfAudioSpy.peak()");
  check(quiet === 0, `before a gesture the worklet played (peak ${quiet})`);

  // the first click starts the sound
  await click(320, 200);
  await until("the context runs", async () => (await evaluate("window.rfAudioSpy.contexts[0]?.state")) === "running", 5000).catch(() => fail("the context does not run after a click"));
  await until("the tone", async () => (await evaluate("window.rfAudioSpy.peak()")) > 0.03, 5000).catch(() => fail("no sound came out of the worklet after the click"));
  // a second of sound with no break: every window of 2048 samples has the tone
  const peaks = [];
  for (let i = 0; i < 10; i++) {
    peaks.push(await evaluate("window.rfAudioSpy.peak()"));
    await sleep(100);
  }
  check(peaks.every((p) => p > 0.03 && p < 0.2), `the tone's peaks over a second: ${peaks.map((p) => p.toFixed(3)).join(" ")}`);

  for (const e of lines.filter((c) => c.type === "error" || c.type === "warning")) fail(`console: ${e.text}`);
  if (failed) {
    console.error("the console:");
    for (const c of lines) console.error(`  ${c.type}: ${c.text}`);
  }
} catch (e) {
  fail(e.message);
} finally {
  await session?.stop();
}
console.log(failed ? "audio test: FAILED" : "audio test: passed");
Deno.exit(failed ? 1 : 0);
