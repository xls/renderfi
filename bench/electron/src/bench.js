// Shared by every scenario: modes, first-frame time, the scripted frame loop.
// A page builds its UI, then calls bench.run(defaultFrames, step).
(function () {
  'use strict';

  const params = new URLSearchParams(location.search);
  const mode = params.get('mode') || 'script';

  // The hash from SCENARIOS.md.
  function hash(i) {
    return Math.imul(i, 2654435761) >>> 0;
  }

  function finish(stamps) {
    const out = [];
    for (let i = 1; i < stamps.length; i++) out.push((stamps[i] - stamps[i - 1]).toFixed(3));
    window.rfbench.line('frames ' + out.length + ' ' + out.join(' '));
    window.rfbench.line('done');
    window.rfbench.quit();
  }

  // Frame k applies step(k), then asks for the next frame.
  // The rAF time stamps give the frame intervals.
  function script(frames, step) {
    const stamps = [];
    let k = 0;
    function frame(ts) {
      stamps.push(ts);
      if (k < frames) {
        step(k++);
        requestAnimationFrame(frame);
      } else {
        finish(stamps);
      }
    }
    requestAnimationFrame(frame);
  }

  function run(defaultFrames, step) {
    const frames = Number(params.get('frames')) || defaultFrames;
    const go = () => {
      // Two nested rAFs: the second runs after the first frame was made.
      requestAnimationFrame(() =>
        requestAnimationFrame(() => {
          const epoch = performance.timeOrigin + performance.now();
          window.rfbench.line('first_frame ' + epoch.toFixed(3));
          if (mode === 'start') window.rfbench.quit();
          else if (mode === 'script') setTimeout(() => script(frames, step), 500);
          // idle: nothing runs here; the main process quits after BENCH_IDLE_S.
        })
      );
    };
    if (document.readyState === 'complete') go();
    else window.addEventListener('load', go, { once: true });
  }

  window.bench = { run, hash, mode };
})();
