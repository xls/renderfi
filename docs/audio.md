# Audio (`rf-audio`)

`rf-audio` is an optional crate for sound: devices, a real-time mixer
graph, meters, a clip player and file decoders. The goal is a base that
is good enough for a DAW (a digital audio workstation). The renderfi core
does not depend on it, and it depends on nothing of renderfi. An app joins
the two through their public APIs; `examples/mixer` shows how.

There are no crates.io dependencies. System libraries are opened at run
time (`dlopen`, through `rf-syslib`) or linked, as with the rest of
renderfi.

## The parts

| Module | What it does |
|---|---|
| `device` | Hosts (sound systems), device lists, change events, output and input streams |
| `Mixer` and `Processor` (`engine/`) | The mixer graph: the app's half and the audio thread's half |
| `dsp::simd` | Mixing kernels in AVX2, SSE2 or NEON, picked at run time, with plain code as a fallback |
| `dsp::param` | Parameters with smoothing, timed events and automation lanes |
| `dsp::pan` | Pan laws |
| `dsp::meter` | Peak, RMS and loudness (LUFS-lite) meters, and meter ballistics for the UI |
| `dsp::interp` | Interpolation for varispeed playback (linear, cubic, sinc) |
| `dsp::tone` | A test-tone generator |
| `Clip`, `decode` | PCM in memory; WAV and FLAC decoders |
| `rt` | Lock-free single-producer single-consumer queues |

## Devices

A `Host` is one sound system. Every host has the same public types:
`DeviceInfo`, `StreamConfig`, `StreamInfo` and `DeviceEvent`. The OS code
lives in one module per OS behind one `cfg`, as in `rf-platform`
(DESIGN.md §6.1).

| Host | OS | How | Status |
|---|---|---|---|
| PipeWire | Linux | `libpipewire-0.3` with `dlopen`; feature `pipewire-linked` links it instead | Unit-tested on Linux: the struct layouts, the format POD (1, 2, 3 and 6 channels) and the process code (with a fake buffer) are compared with the PipeWire 1.6 C headers. The device list and the default device were checked against `wpctl status` and `pw-metadata` on a real PipeWire 1.6 daemon. The mixer plays through it. Streams are not run by the tests. |
| ALSA | Linux | `libasound` with `dlopen`; feature `alsa-linked` links it instead | Type-checked. Not run by the tests. On a PipeWire system, its `default` PCM goes to PipeWire (the pipewire-alsa plugin): `mixer --backend alsa`. |
| WASAPI | Windows | COM by hand; shared mode and exclusive mode | Type-checked and linted for `x86_64-pc-windows-msvc`. Not run on Windows yet. |
| CoreAudio | macOS | AUHAL (the HAL output unit) and the default output unit; public APIs only, safe in the App Store sandbox | Type-checked and linted for both Apple targets. Not run on a Mac yet. |
| CoreAudio | iOS | The RemoteIO unit; the rate, the buffer and the category come from `AVAudioSession`. One default output and one default input (the route the system picks). The stream code is shared with macOS | Unit-tested logic (category, buffer duration, route changes) on every OS; linted for `aarch64-apple-ios` and `aarch64-apple-ios-sim`, linked for the simulator. Not run on a device yet. |
| AAudio | Android | `libaaudio.so` of the NDK, linked (API 26 functions, and the usage and content type of API 28; the apps need API 30). Low-latency streams of `f32`, one default output and one default input (the route the system picks), as on iOS. A stream whose device goes away is opened again on the new route | Unit-tested logic (buffer sizes, frame times, xruns, what to do after an error, the reopen tries) on every OS; linted for `aarch64-linux-android`, linked into the mixer's APK. Not run on a device or an emulator yet. |
| Web Audio | the web (wasm32) | One `AudioContext` per page and an `AudioWorklet` per stream, through the loader `web/renderfi.js`; no crates. The worklet plays from a queue that the page's main thread fills (see "The web" below). One output, no input yet | A headless Chromium test (`web/tests/audio.mjs`) checks that the context waits for the first gesture and that the worklet then plays the probe's tone; the buffer and latency logic is unit-tested on every OS. Linted for `wasm32-unknown-unknown`. |
| Null | every OS | A clock in the program | Tested. All tests use it. |

`Host::new()` picks the best host that works: PipeWire, then ALSA on Linux,
WASAPI on Windows, CoreAudio on macOS and iOS, AAudio on Android, Web
Audio in a browser. Tests
never open a real device; they use `Host::null()`.

### Opening a stream

Opening is done in two steps, so the callback can be made for the real
format and never allocates later:

1. The host agrees on a format with the device.
2. It calls `make(&StreamInfo)` on the opening thread. The app builds its
   processor there, for the real rate and the largest buffer
   (`max_frames`).
3. Only then does the audio thread start.

Callbacks always see interleaved `f32`. Hosts convert to and from the
device's format (`device::convert`: 16-bit, 24-bit, 24-in-32 and 32-bit
integers). `StreamInfo` reports the rate, the buffer size, the largest
callback and the latency in frames (from the callback to the speaker,
including the device's delay where the host reports it).

### Sounds of a UI: the audio category

`StreamConfig::category` says what kind of sound an output stream plays.
It matters on iOS and Android; desktop systems ignore it.

| `AudioCategory` | iOS (`AVAudioSession`) | Android (AAudio) | Use it for |
|---|---|---|---|
| `Playback` (the default) | `Playback`: plays with the silent switch on, stops the music of other apps | usage `MEDIA`, content `MUSIC` | music, a podcast, the sound of a video |
| `Ambient` | `Ambient`: mixes with the music of other apps; the silent switch and the screen lock mute it | usage `ASSISTANCE_SONIFICATION`, content `SONIFICATION` | the sounds of a UI: taps, clicks, a short tune when a task worked |
| `SoloAmbient` | `SoloAmbient`: as `Ambient`, but the music of other apps stops | as `Ambient` | a game's sound that the silent switch mutes |

For the sounds of a UI, use `Ambient`. A web page's sounds behave this
way in Safari, so a port of a web app sounds the same:

```rust
let config = StreamConfig { category: AudioCategory::Ambient, ..Default::default() };
```

On iOS the category belongs to the whole app. The strongest one of the
open streams wins (`Ambient`, `SoloAmbient`, `Playback`, then
`PlayAndRecord` once an input stream opens), and it does not get weaker
while streams are open.

### Device changes

`Host::events()` returns `DevicesChanged`, `DefaultChanged(direction)` and
`StreamLost { device, reason }`. `Host::set_waker` sets a function the
host calls after it adds an event, so the app's loop can wake up.

- PipeWire listens to the registry and to the `default` metadata.
- WASAPI uses an `IMMNotificationClient` written by hand.
- CoreAudio on macOS uses property listeners on the system object and on
  the open device.
- CoreAudio on iOS observes the session's notifications. A route change
  (headphones in or out, Bluetooth) gives `DevicesChanged` and
  `DefaultChanged`; the streams follow the route by themselves. An
  interruption (a call, an alarm, the app being suspended) ends every
  stream with `StreamLost`. Open the stream again at once; when that fails
  with `Busy` (a call goes on), try again at the next `DevicesChanged`,
  which comes when an interruption ends. iOS does not always say that an
  interruption ended (not after a suspension).
  The session's category is set when the first stream opens (the stream's
  `StreamConfig::category`, `Playback` by default, or `PlayAndRecord`
  once an input opens), and the session is made
  inactive when the last stream closes. To record, the app's Info.plist
  needs `NSMicrophoneUsageDescription`.
- AAudio on Android has no device events in the NDK (before API 37).
  When a stream's device goes away (headphones out, a Bluetooth or USB
  device comes or goes), AAudio disconnects the stream and calls its
  error callback. That callback only wakes the stream's watcher thread;
  the watcher stops and closes the stream and opens a new one with the
  same rate, channels and app callback, so the stream follows the route
  as on iOS. Then the host sends `DevicesChanged` and
  `DefaultChanged(direction)`. When no new stream opens (four tries in
  about 1.4 seconds) or it has another format, or after any other error,
  the stream ends with `StreamLost`. AAudio has no interruption event: the
  host does not end a stream for a call, and audio focus (a Java API) is
  not asked for. To record, the app's
  manifest needs `android.permission.RECORD_AUDIO`, and the app must ask
  the user for it at run time (through Java).
- ALSA has no device monitor (that needs udev). A stream whose device
  goes away ends with `StreamLost`.
- Web Audio has no device events: the browser picks the device and moves
  the sound itself. A stream whose worklet cannot start ends with
  `StreamLost`.

### The default device

- **PipeWire**: the node named by the `default.audio.sink` key (or
  `default.audio.source`) of the "default" metadata object. The session
  manager (WirePlumber) writes it; `wpctl status` marks the same device
  with `*`. When the key is missing or names a node that is not there:
  the `default.configured.audio.sink` key, then the node with the highest
  `priority.session`. Never the first node of the list.
- A stream opened with no device has no `target.object`: the session
  manager links it to the default device, and moves it when the default
  changes (for example when a USB device is plugged in). A stream opened
  with a device sets `target.object` to its node name; a name PipeWire
  does not have is an error (`NoDevice`), not a silent fallback.
- **ALSA**: the PCM named `default`.
- `Host::default_reason(direction)` says, in words, which device is the
  default and how the host found it. `Host::find_device(direction, text)`
  finds a device by id, by name, or by a part only one device has.

### Diagnostics: `RF_AUDIO_LOG=1`

With `RF_AUDIO_LOG=1` (any value but empty, `0`, `false`, `off`, `no`),
every host prints lines that start with `rf-audio:` to stderr:

- the host picked, and why the hosts before it failed;
- the devices (id, name, default flag) and how the default was found;
- for each stream: the format asked for and the format agreed (rate,
  channels, sample format, buffer and latency);
- PipeWire: the metadata values, `target.object` (or "no target"), each
  stream state change (connecting, paused, streaming, error with its
  message), the stream's node id, and the device node it is linked to;
  errors from the daemon and from `pw_*` calls;
- ALSA: the PCM opened and the hardware parameters it got;
- once a second: callbacks per second, frames per callback, the peak
  level given to the device (or "silence"), and xruns. When there are no
  callbacks at all, it says so.

Nothing is printed on the audio thread. The audio thread only adds to
counters in `StreamStatus` (the peak is measured only when the log is
on), and a small thread prints them.

### Real-time priority

Some threads are made by the sound system, and they already run at
real-time priority:

- PipeWire's data thread (`PW_STREAM_FLAG_RT_PROCESS`; PipeWire gets the
  priority itself, through rtkit or its own limits);
- CoreAudio's IO thread;
- AAudio's callback thread (Android).

On the web the callback runs on the page's main thread (see "The web").

Our own audio threads (ALSA and WASAPI) call
`device::priority::promote_current_thread`:

- **Linux**: `SCHED_FIFO` when `RLIMIT_RTPRIO` allows it, else rtkit over
  the system D-Bus (feature `rtkit`, using `rf-dbus`).
- **Windows**: MMCSS, the "Pro Audio" task.
- **macOS and iOS**: the Mach time-constraint policy, with the buffer's
  period.

Helper threads on macOS should join the device's IO workgroup
(`kAudioDevicePropertyIOThreadOSWorkgroup`, `os_workgroup_join`). That is
not needed until the mixer renders on more than one thread.

### The web

The web host (`device/web.rs`, and `audioImports` in `web/renderfi.js`)
uses Web Audio. The page has one `AudioContext`, made when the first
stream opens. Each output stream has one `AudioWorkletNode`.

The worklet runs on the browser's audio thread, but it cannot call the
program. The program has no threads, and the worklet cannot share its
memory: that needs a `SharedArrayBuffer`, and a page gets one only with
the headers `Cross-Origin-Opener-Policy` and
`Cross-Origin-Embedder-Policy`. GitHub Pages cannot send them. So the
design is a queue that the main thread fills:

1. The worklet plays from a queue of samples, 128 frames per call.
2. When the queue holds less than the lead, the worklet asks the main
   thread for whole buffers (a message).
3. The main thread runs the app's callback once per buffer (the export
   `rf_audio_render`) and posts the samples back.

This works on any page, with no special headers. The callback runs on
the main thread, between the page's other tasks (events, frames). It
still must not allocate, as on every host. The mixer's `Processor` does
not.

| | at 48 kHz, default buffer |
|---|---|
| frames per callback (`buffer_frames`, `max_frames`) | 256 (`StreamConfig::buffer_frames` in whole steps of 128, from 128 to 4096) |
| the lead (the queue) | about 40 ms in whole buffers, at least two: 2048 frames |
| `latency_frames` | the lead, one quantum (128) and the browser's `baseLatency` and `outputLatency`: 2176 frames and the browser's part. In headless Chromium on Linux: 2688 frames, 56 ms |

With a lead of 40 ms the main thread can be busy for about 37 ms (two
frames at 60 fps, or a frame that drops) before the queue runs dry. A
queue that runs dry plays silence for the rest of that quantum and counts
an xrun in `StreamStatus`. A smaller `buffer_frames` lowers the latency a
little; the lead stays at about 40 ms.

The rules of the browser:

- **The first gesture.** Browsers play no sound before the user did
  something in the page. The context starts suspended. The loader
  resumes it at a pointer down, a pointer up, a key down or a touch end
  anywhere in the page, the events that let a page start its sound.
  Until the context first runs, a timer of the main thread runs the
  callback at the speed of the clock and drops the samples. So a sound
  asked for before the first gesture plays silently and is not kept for
  later, and the app gets no error. Opening a stream before the gesture
  works: `StreamInfo` already has the real rate.
- **The rate.** The stream runs at the context's rate (the device's,
  often 48000 or 44100 Hz). `StreamConfig::sample_rate` is not asked of
  the browser; the stream reports the real rate and the engine resamples
  clips, as on the other hosts. The worklet has the stream's channels;
  the browser mixes them to the device's.
- **A hidden tab.** The host does what the browser does and never
  resumes the context by itself. While the context runs, the worklet asks
  and the main thread answers (desktop browsers go on playing in a
  hidden tab). When the browser suspends the context (a phone puts the
  page away), the worklet stops asking and the callback stops. The next
  gesture resumes it.
- **A secure page.** `AudioWorklet` needs `https://` or `localhost`.
  Without it `Host::new` fails with `Unavailable`.
- **Devices.** One output, `web-output`. The browser picks the device.
  No input yet (`getUserMedia`).

## The mixer graph

`Mixer::new(config)` returns two halves:

- **`Mixer`** stays on the app's thread. It keeps the mixer as a model.
  Every change is checked there: a routing change that would make a loop
  is refused with `MixError::Cycle`. Changes are sent at `commit()`, once
  per UI frame.
- **`Processor`** goes to the audio thread (it is an `OutputCallback`).
  It never allocates, locks, frees, makes a system call or waits.

Two lock-free queues sit between the halves:

- **Commands**, from the app to the audio thread: parameter events, play
  and stop, a new graph, a loudness reset. When the queue is full, the
  commands wait in the `Mixer` and go at the next `commit`. The audio
  thread reads at most 1024 commands per callback, so a flood of changes
  cannot make one callback late.
- **Garbage**, from the audio thread back to the app: old graphs. They
  are freed on the app's thread. If the app stops calling `commit` and
  this queue fills up, the audio thread leaks the graph rather than free
  it, and counts it in `EngineStats::leaked`.

Meters and timing come back through atomics. A meter peak is "the largest
since the app last read it". The app resets it when it reads (`swap`),
and the audio thread raises it with an atomic maximum (`fetch_max` on the
bits, which order the same way as positive floats).

### Changes to the shape of the graph

Adding a track, routing to another bus, changing a clip and similar
changes do not edit the running graph. At `commit` the `Mixer` compiles
the whole model into a new `Compiled` graph on the app's thread:

- tracks in a list;
- buses in feed order, so a bus only feeds buses after it, and the master
  comes last;
- sends grouped by the node they leave;
- every buffer allocated.

The new graph goes through the command queue, ahead of the other changes
of that commit. The audio thread swaps it in whole and copies the running
state of every node that was in the old graph (parameter values and
ramps, play positions, oscillator phases, RMS and loudness state). It
finds them through `prev` indices that the compiler wrote. So a change of
shape makes no click, and a tone keeps its phase (a test checks this to
the bit).

A slot freed by `remove` is reused only after the next commit, so a
queued command for the old node never reaches a new one.

### The signal path

Each track does these steps in order:

1. Its source makes a signal: silence, a test tone, the clip player, or
   device input.
2. Pre-fader sends take their share.
3. Gain, mute and pan are applied.
4. The meter measures the result.
5. Post-fader sends take their share.
6. The signal goes to its output bus.

A bus does the same with what comes into it. The master writes the
device's buffer (mono: the mean of both sides; more than two channels:
silence on the others).

The mixer is stereo inside. Tracks share one scratch buffer, because they
run one after another, so it stays in the L1 cache. Only buses keep
buffers of their own.

Solo is solved on the app's side. While any track is soloed, the other
tracks get a smoothed mute. Buses stay open, so the returns of soloed
tracks are still heard.

### Parameters

Gain, pan, mute, the tone's frequency and level, the clip player's speed
and send gains are `ParamState`s. A `ParamState` is plain data (no heap),
so it is copied as is when a graph is swapped.

- `Mixer::set` sends a **glide**. It starts at once and moves over
  `MixerConfig::smoothing_ms` (10 ms by default), so a fader makes no
  zipper noise.
- `Mixer::schedule` sends **timed events**, exact to the sample:
  - `Set` jumps at a frame;
  - `Ramp` moves between two frames along a curve: `Linear`,
    `Exponential` (even steps in dB), `SCurve`, `Power(k)` or `Hold`.

  At most 8 events wait per parameter. If more come, they are dropped and
  counted in `EngineStats::dropped_events`.
- `Mixer::set_lane` gives a parameter an **automation lane**: any number
  of points with a curve per segment. While a lane is set, it gives the
  values. A cursor remembers the segment, so a lane that plays forward
  costs no search.

`ParamState::render` returns one number when the value does not move in
the block. That is the usual case, and the kernels then take one scalar.
Otherwise it fills one value per sample, and the kernels take a buffer.
Timed events split a block at their frame. A test checks that the same
ramps cut into blocks of other sizes (1, 3, 37, 500 frames) give the same
samples, bit for bit.

### Pan laws

`ConstantPower` (-3 dB in the middle; the default for mono sources),
`Compromise` (-4.5 dB), `Linear` (-6 dB) and `Balance` (0 dB). Stereo
sources and buses always use `Balance`, so a stereo signal in the middle
passes through unchanged.

### SIMD

`dsp::simd::kernels()` detects the CPU once and picks AVX2 (8 lanes), SSE2
(4 lanes), NEON (4 lanes) or plain code. The kernels are:

| Kernel | Does |
|---|---|
| `add` | adds one buffer to another |
| `add_scaled` | adds a buffer times one gain |
| `add_mul` | adds a buffer times a gain per sample |
| `scale` | multiplies a buffer by one gain |
| `mul` | multiplies a buffer by a gain per sample |
| `copy_scaled` | copies a buffer times one gain |
| `copy_mul` | copies a buffer times a gain per sample |
| `peak` | the largest absolute value |
| `sum_sq` | the sum of squares (for RMS) |

Every level does a multiply and then an add, with no fused multiply-add.
So all levels give the same bits. A test runs a whole mix on every level
the CPU has and compares the output bit for bit. Only `sum_sq` adds in
another order, and it is used for meters only. `MixerConfig::simd`
forces a level, for tests and benchmarks.

### Meters

Every node has a meter slot (an atomic, on its own cache line) with:

- the peak of each side;
- the RMS of each side (300 ms time constant);
- a count of blocks that went over full scale.

The master also measures **loudness** (ITU-R BS.1770, "lite"):

- K-weighting (two biquad filters);
- momentary loudness (400 ms) and short-term loudness (3 s), in steps of
  100 ms;
- integrated loudness with the absolute gate (-70 LUFS) and the relative
  gate (-10 LU). It uses a histogram with 0.1 LU steps, so it is exact to
  about 0.05 LU.

A test checks that a 997 Hz sine at -20 dBFS on both sides reads
-20 LUFS. `Ballistics` gives the UI a bar that rises at once and falls at
a set speed, and a peak mark that holds.

### The clip player

A `Clip` holds one or two channels of `f32`, with 16 zero samples of
padding at each end so the interpolators never need bounds checks. The
player supports:

- start and stop at a set frame (`play(track, PlayInfo { at, from, speed,
  gain })`, `stop(at)`). Each
  start makes a **voice**: the clip plays once (or in its loop) from that
  frame. A start never takes the place of another start that waits, and
  the voices of a player mix. So one track can play a short UI sound many
  times, with overlaps, and many starts can be sent at once for later
  frames. `stop(at)` stops every voice at that frame and cancels the
  starts at that frame or later;
- a speed and a gain for each voice (`PlayInfo::speed`, `PlayInfo::gain`,
  1.0 by default). A voice keeps them for its whole life, so a cue at
  another pitch or level does not bend the tail of the cue before it.
  What is heard is the product: the voice's gain times the track's gain,
  mute and pan; the voice's speed times the track's `Param::Speed` and
  the ratio of the clip's rate to the engine's;
- `ClipPlayer` (`Source::clip_player`) sets how many voices can play at
  once (`max_voices`, 16 by default) and how many starts can wait
  (`max_starts`, 64). When every voice plays, `steal` decides:
  `Steal::Oldest` (the default) stops the voice that started first at the
  new start's frame, `Steal::Skip` does not play the new start. A start
  that finds the queue full is not played. `EngineStats` counts each
  case (`starts_stolen`, `starts_skipped`, `starts_dropped`) and the
  voices (`voices`, `peak_voices`), so no start is lost without a trace.
  With `max_voices: 1` a start plays the clip from its start again: a
  looped clip or a transport;
- looping between two frames. The taps of the filter wrap around the
  loop, so the loop is seamless;
- a speed parameter (varispeed, 0 to 16x). The step includes the ratio of
  the clip's rate to the engine's rate.

The position is fixed point: 32 bits of frames and 32 bits of fraction.
So playback is the same on every machine.

The voices and the queue of starts are allocated when the graph is
compiled, on the app's thread. The audio thread only fills and empties
them: no allocation, no lock. A track whose player has no voice and no
start waiting does no work for its clip. All voices of a player share the
track's gain, pan and speed.

`Mixer::instant_of(frame)` says when an engine frame reaches the speaker,
on the app's clock (`rf_util::time::Instant`): the time of the last
callback, plus the frames between, plus
`MixerConfig::output_latency_frames` (`MixerConfig::for_stream` takes it
from the stream). An app uses it to do something else at the moment a
sound is heard, for example a haptic at the frame of a click (see
"Haptics" in [guide/app-loop.md](guide/app-loop.md#haptics)).

Interpolation qualities:

- `Linear`: 2 taps;
- `Cubic`: 4 taps, Catmull-Rom; the default;
- `Sinc`: 16 taps, a Kaiser-windowed sinc from a table of 512 phases with
  linear interpolation between phases.

The sinc cutoff is fixed at 0.95 of the source's Nyquist frequency.
Playing much faster than the source rate therefore still aliases. A
cutoff that follows the speed is a next step.

### Device input

`Mixer::input_feed()` gives an `InputCallback` for an input stream. It
pushes samples into a lock-free queue. Tracks with `Source::input(channel,
stereo)` read from it. When too much input waits (more than 8 blocks), the
oldest is dropped, so the delay stays short.

Input and output devices can run on different clocks. The queue then
fills or empties slowly; underruns are counted in
`EngineStats::input_underruns`. A drift corrector (a small resampler that
follows the fill level) is a next step.

## Proof: no allocation on the audio thread

`tests/alloc.rs` installs a counting global allocator. It counts every
allocation, reallocation and free made while a thread-local flag is on.
The flag is on only inside the audio callback.

While the callback runs, the app's thread changes everything: gains, pans,
speeds, ramps, mutes, solos, new tracks with sends and automation lanes
(graph swaps), removals, new clips, loudness resets. This runs on the test
clock, with callback sizes of 1, 77, 128, 256 and 512 frames, and on a
real thread (the null host's thread device) at the same time as the app's
changes.

The count stays 0. The test first checks that the counter does count: an
allocation with the flag on gives 2 (one allocation and one free).

## Benchmarks

`cargo run --release -p rf-audio --example audio_bench` runs the processor on
the calling thread. There is no device and no sound. It uses 48 kHz,
128-frame callbacks (a budget of 2667 µs) and three scenes:

- **tones**: one sine per track, panned, into the master;
- **clips**: one stereo clip per track, cubic varispeed at 0.93, looping,
  with two post-fader sends to four buses;
- **busy**: clips with sinc interpolation, gain and pan ramps that never
  stop (one value per sample), sends, and eight group buses.

The numbers in the table come from one run on the development machine
(x86-64, AVX2), with 20,000 callbacks after 500 warm-up callbacks:

| scene | tracks | mean µs | p99 µs | worst µs | of budget |
|---|---|---|---|---|---|
| tones | 64 | 13.6 | 17.2 | 66.0 | 0.5% |
| tones | 256 | 48.2 | 53.7 | 102.6 | 1.8% |
| clips | 64 | 43.4 | 46.0 | 57.5 | 1.6% |
| clips | 256 | 168.2 | 184.4 | 362.9 | 6.3% |
| busy | 64 | 101.6 | 108.7 | 166.2 | 3.8% |
| busy | 256 | 408.8 | 717.3 | 832.3 | 15.3% |

The machine was building other code during the run, so the worst-case
column is noisy (the bench thread had normal priority). In the clips scene
with 256 tracks, the SIMD level changes the mean from 210 µs (plain code)
to 184 µs (SSE2) to 172 µs (AVX2). Most of that scene's time is the cubic
interpolation, which is plain code per sample. A 128-sample `add` takes
9.1 ns in plain code, 7.4 ns with SSE2 and 4.9 ns with AVX2; `peak` takes
17.1, 6.2 and 4.4 ns.

Where the time goes, and what comes next: the busy scene spends most of
its time in sinc interpolation (16 taps per sample per side) and in
per-sample pan laws (a sine and a cosine per sample while pan moves). Next
steps are SIMD interpolation across frames and a pan law table.

Each callback also measures its own time. `EngineStats` reports the last
and the worst callback, the load (callback time divided by the audio
time) and the overruns (callbacks that took longer than the audio they
made). It also counts the clip player voices that play and their peak, and
the starts that were stolen, skipped or dropped (see "The clip player").

## Decoders

- **WAV**: RIFF and RF64; PCM at 8, 16, 24 and 32 bits; float at 32 and
  64 bits; the extensible header. A `data` size that runs past the end of
  the file is cut at the end. The writer makes 16-bit, 24-bit and 32-bit
  float files.
- **FLAC**: our own decoder, about 800 lines plus its tests. It covers
  the whole format:
  - every block size, sample rate and sample size code;
  - all four channel modes;
  - constant, verbatim, fixed and LPC subframes (LPC up to order 32);
  - wasted bits; Rice coding with escape codes;
  - 4 to 32 bits per sample, including 33-bit side channels;
  - the CRC-8 and CRC-16 checks.

  `FlacReader` decodes frame by frame, ready for streaming. Its tests are
  a test encoder (all subframe kinds) and a check against the real `flac`
  program when it is installed. The test signals are made in code. It
  decodes at about 270 MB/s of FLAC, about 2000 times real time for CD
  audio.

Next steps for decoders:

1. Ogg (the container) with Vorbis, then Opus. Opus also needs CELT and
   SILK.
2. MP3 (MPEG-1/2 Layer III).
3. Streaming from disk for long files. A reader thread fills a lock-free
   ring per clip, and the player reads from the ring instead of a whole
   `Clip`.
4. Sample-rate conversion at load time, so clips match the engine's rate.

## MIDI (design note, not done)

MIDI input and output go in a `midi` module of `rf-audio`, with one module
per OS, like `device`:

| OS | API |
|---|---|
| Linux | the ALSA sequencer (`snd_seq_*` from libasound, through the same `syslib!` table) |
| macOS | CoreMIDI (`MIDIClientCreate`, `MIDIInputPortCreateWithProtocol`, `MIDISourceCreate`); public API only |
| Windows | WinMM (`midiInOpen`, `midiOutShortMsg`) first, then Windows MIDI Services when it ships |

- **Ports**: a list of ports and port change events, the same as the
  device list.
- **Messages**: a `MidiEvent { time: u64, data: [u8; 3] }` for short
  messages, and a separate path for SysEx.
- **Time**: each OS stamps incoming events with its own clock. A helper
  maps that clock to engine frames, using the `host_time_ns` of the last
  callback.
- **Into the engine**: events go to the audio thread in a lock-free queue,
  ordered by time. A track with a MIDI source (an instrument plugin later)
  splits its block at each event's frame. This is the same splitting that
  parameter events use already.
- **Out of the engine**: events from the audio thread go out through
  another queue to a MIDI thread that sends them, so the audio thread
  never makes a system call.

## CLAP plugin hosting (design note, a later milestone)

CLAP is a C ABI with no SDK needed. The `clap.h` structs are written by
hand, like the PipeWire and CoreAudio ones. The host would live in an
optional crate (`rf-audio-clap`), so `rf-audio` stays lean.

- **Loading**: open the `.clap` file (`dlopen`, `LoadLibraryW`, or the
  bundle on macOS) and read `clap_entry`. Then call `init`, read the
  factory, and list the plugin descriptors. A scanner process can do this
  for unknown plugins, so a crashing plugin cannot take the app down.
- **Threads**: CLAP's thread rules map onto ours:
  - the main thread is the app's thread (`Mixer`);
  - the audio thread is the `Processor`;
  - `clap_host_thread_check` answers from a thread-local flag that the
    processor sets.

  `activate` (with the rate and the largest block) happens at compile
  time on the app's thread; `start_processing` happens on the audio
  thread at the first block.
- **In the graph**: an insert node per plugin, in a list on each track and
  bus, between the source and the fader. A plugin with latency reports it
  (`clap_plugin_latency`); the compiler adds delay compensation buffers on
  the other paths, so every path reaches each bus with the same delay.
- **Parameters**: plugin parameters become `ParamState`s like ours. Their
  events go to the plugin as `clap_event_param_value` and
  `clap_event_param_mod`, with sample offsets inside the block. Automation
  lanes work unchanged. Parameter changes from the plugin's UI come back
  through a lock-free queue.
- **Notes**: MIDI and note events go into the plugin's input event list,
  from the MIDI queue above.
- **State and UI**: save and load state (`clap_plugin_state`) on the main
  thread. The plugin's window (`clap_plugin_gui`) is embedded in a
  renderfi window with `rf-platform`'s native window handle, or floats.
- **Safety**: the audio thread calls plugin code, so a slow plugin can
  make a callback late. `EngineStats` shows the time per callback. Time
  per plugin is a next step.

## Next steps (after this milestone)

1. Run the PipeWire, ALSA, WASAPI, CoreAudio and AAudio hosts on real machines,
   with a manual test list (devices plugged in and out, default changes,
   exclusive mode, xruns under load).
2. A transport: a timeline position separate from engine frames, tempo,
   loops, and clips placed on the timeline. Lanes would then be in
   timeline time.
3. Inserts: built-in effects (EQ, compressor, delay, reverb for the
   return) as nodes, then CLAP.
4. Delay compensation in the compiler.
5. Rendering in parallel: tracks of independent buses on worker threads
   that join the IO workgroup on macOS, with a lock-free task graph.
6. Recording: input to disk through a lock-free ring and a writer thread.
7. Drift correction between an input and an output device.
8. More than two channels in the mixer (surround buses).
9. Dither (TPDF) for 16-bit output.
