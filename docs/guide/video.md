# Video

`rf-video` plays video in the `video` element. It is an optional crate: an app that does not use it does not carry it, and its `<video>` stays a placeholder that shows the poster.

```toml
[dependencies]
rf-video = { path = "path/to/renderfi/crates/rf-video" }
```

Install the type once per `Ui`, before the HTML preset is turned on and before markup that uses it: `rf_video::install(&mut ui)`. The preset keeps a `video` type that is there, so the `<video>` of a ported web page is the player.

This is phase 1. It plays pictures without sound: every video plays as if it had `muted`. The table says what plays where.

| platform | what plays | how |
|---|---|---|
| every platform and the web | AVI files with uncompressed RGB frames or Motion JPEG frames | the built-in decoder (`rf_video::avi`) |
| Linux | what GStreamer plays (MP4 with H.264, WebM, ...), from a file or a URL | GStreamer, opened at run time. A build needs no GStreamer. A machine without it (or without the plug-in for a format) shows the poster and sends `error` with the reason |
| Windows | only the built-in format | Media Foundation is designed, not written: other files send `error` |
| macOS | only the built-in format | AVFoundation is designed, not written: other files send `error` |
| web | only the built-in format, from bytes the app fetched (`Video::add_source`) | the browser's own video element is designed, not written |

## An example

A clip plays by itself behind a title, as the hero of a web page does. The markup is the web's: `autoplay loop muted playsinline`, and the picture is placed with `object-fit` and `object-position`.

```rust
// from: crates/rf-video/examples/guide_video.rs#page
/// The markup of a web page works as it is: the attributes are HTML's.
/// The events are handler properties, like `on-click`.
pub const PAGE: &str = r##"
<box class="hero">
  <video id="clip" src="intro" autoplay loop muted playsinline
         on-loadedmetadata="clip.ready" on-timeupdate="clip.time" on-error="clip.error"/>
  <text class="title">Welcome</text>
  <box class="bar">
    <text id="toggle" class="button" on-click="clip.toggle">Pause</text>
    <text id="time">0.0 s</text>
  </box>
</box>"##;

/// The video fills the box behind the text, cut like a background
/// picture: `object-fit` and `object-position` work as for an image.
pub const CSS: &str = r#"
.hero { position: relative; width: 100%; height: 100%; background-color: #101820; flex-direction: column; align-items: center; justify-content: center; gap: 12px; }
.hero video { position: absolute; left: 0; top: 0; width: 100%; height: 100%; object-fit: cover; object-position: 50% 30%; }
.title { color: white; font-size: 40px; font-weight: bold; }
.bar { flex-direction: row; gap: 12px; align-items: center; color: white; }
.button { padding: 4px 12px; border-radius: 4px; background-color: #ffffff30; cursor: pointer; }
"#;
```

Install the player before the markup is loaded. A clip in memory gets a name that `src` uses; a path or a URL needs no such call.

```rust
// from: crates/rf-video/examples/guide_video.rs#install
/// Install the player, give it the clip and build the page.
pub fn build(ui: &mut Ui, clip: Vec<u8>) -> NodeId {
    // once per Ui, before the HTML preset and before the markup
    let video = rf_video::install(ui).expect("the video type");
    // a clip in memory gets a name: `<video src="intro">` plays it.
    // A path or a URL in `src` needs no such call.
    video.add_source("intro", clip);
    ui.set_stylesheet("demo", CSS).expect("demo.css");
    let root = ui.load_markup(PAGE).expect("the page");
    ui.set_root(root).expect("root");
    ui.find("clip").expect("#clip")
}
```

The events of the video are actions, and the app plays and pauses by setting a property:

```rust
// from: crates/rf-video/examples/guide_video.rs#actions
/// The app's side. The events of the video come as actions, and the app
/// plays and pauses by setting a property.
pub fn handle(ui: &mut Ui, clip: NodeId, a: &Action) {
    let seconds = match a.payload {
        Value::Float(s) => s,
        _ => 0.0,
    };
    match &*a.name {
        // the size and the length are known
        "clip.ready" => println!("the clip is {seconds} s long"),
        // at most 4 times a second while it plays
        "clip.time" => {
            let label = ui.find("time").expect("#time");
            ui.set(label, "text", format!("{seconds:.1} s")).expect("text");
        }
        "clip.toggle" => {
            // `paused` is the DOM property of the same name
            let paused = ui.get(clip, "paused") == Ok(Value::Bool(true));
            ui.set(clip, "paused", !paused).expect("paused");
            let button = ui.find("toggle").expect("#toggle");
            ui.set(button, "text", if paused { "Pause" } else { "Play" }).expect("text");
        }
        // no decoder, a broken file: the payload says why
        "clip.error" => eprintln!("the clip cannot play: {:?}", a.payload),
        _ => {}
    }
}
```

Run it without a window: `cargo run --release -p rf-video --example guide_video`.

## In markup

The attributes are HTML's.

| attribute | what it does |
|---|---|
| `src` | a file path, a `file://`, `http://` or `https://` URL, or the name of bytes the app gave with `Video::add_source`. Without it, the `src` of the first `<source>` child. A path starts at the folder the app runs in, or at `Video::set_root` |
| `poster` | a picture that shows until the video plays or is moved, and when the video cannot play. With the HTML preset the video has an `img` child for it, which shows what `poster` names: a literal, a binding (`poster={item.poster}`), or a value the app sets or changes later. In RFML write an `img` child. It is placed like the pictures of the video (`object-fit`) |
| `autoplay` | play as soon as the first frame is there |
| `loop` | start again at the end, without a gap and without `ended` |
| `muted` | kept; phase 1 has no sound either way |
| `controls` | kept; no controls are drawn yet. Build them from buttons and the properties below |
| `preload` | how much is decoded before the video plays. `none`: the file is opened only when the video plays. `metadata`: it is opened, and its size, length and first frame are there (`ready-state` 4, as browsers show). `auto` (also an empty or no `preload`): up to a second of frames is decoded and held (at most 8 MiB of pixels), so the video starts with no wait. `VideoState::buffered` counts the held frames. A remote file is not fetched ahead: its decoder (GStreamer) buffers it in its own way. To hold a whole clip in memory, fetch it and give it with `Video::add_source` |
| `playsinline` | kept (a video is always inline) |
| `width`, `height` | the size, as hints that CSS wins over (HTML preset) |

The DOM properties of a video element are node properties. Set them from bindings in markup, from code (`ui.set`) or from any language binding.

| property | type | what it is |
|---|---|---|
| `paused` | bool | true: the video does not play. Set it to false to play (the web's `video.play()`), to true to pause |
| `current-time` | number | the position in seconds. The player writes it with each `timeupdate`. Set it to seek |
| `playback-rate` | number | 1 is normal speed, 2 is double, 0.5 is half. 0 holds the picture |
| `duration` | number | the length in seconds, known after `loadedmetadata` (0: not known) |
| `ended` | bool | the video reached its end and does not loop. The last frame stays |
| `video-width`, `video-height` | number | the size of the pictures |
| `ready-state` | number | 0: nothing, 1: the size and length are known, 4: a frame is there |

The picture is placed in the content box with `object-fit` (default `contain`) and `object-position`, like an image. A video that has no frame draws nothing: its background, the poster or the colour behind it shows. So does a video that cannot play.

Without the HTML preset a video has the size of its pictures once they are known, unless CSS sets one. With the preset it is 300 x 150 pixels unless CSS or the `width` and `height` attributes say otherwise, as in a browser before the video loads.

## Events

Each event is a handler property, as for clicks. A named handler sends an action whose `event` is the name below; a handler in braces runs at once.

| handler | event | when | payload |
|---|---|---|---|
| `on-loadedmetadata` | `loadedmetadata` | the size and the length are known | the length in seconds |
| `on-playing` | `playing` | playback starts: the first frame after `autoplay`, after `paused` went false, or after a new start at the end | the position |
| `on-pause` | `pause` | `paused` went true | the position |
| `on-timeupdate` | `timeupdate` | while it plays, at most 4 times a second; also after a seek, before `pause` and before `ended` | the position |
| `on-ended` | `ended` | the end was reached and `loop` is off | the position |
| `on-error` | `error` | the source cannot be opened or decoded | the reason, as text |

A video that ended is not paused (`paused` stays false), as on the web. To play it again, set `current-time` to 0 or use the function below.

## One function for code

`rf_video::video(ui, node, &VideoInfo)` does a command (`Query`, `Play`, `Pause`, `Seek`, `SetRate`) at once and gives back the state: the position at the UI's clock, the length, the size, the decoder that plays, the error, and how many frames were shown and skipped. `Play` after the end starts again at the start. `None`: the node is not a video.

```rust
// from: crates/rf-video/examples/guide_video.rs#function
/// One function for code: a command in, the state out. Here: go back to
/// the start, at double speed, and tell how long the clip is.
pub fn replay_fast(ui: &mut Ui, clip: NodeId) -> f64 {
    rf_video::video(ui, clip, &VideoInfo { command: VideoCommand::Seek, time: 0.0, ..Default::default() });
    rf_video::video(ui, clip, &VideoInfo { command: VideoCommand::SetRate, rate: 2.0, ..Default::default() });
    let state = rf_video::video(ui, clip, &VideoInfo::default()).expect("a video");
    state.duration
}
```

## Clips in the program, and clips made in code

`Video::add_source(name, bytes)` gives a whole file in memory a name. `rf_video::avi::Writer` writes a clip from pixels, with uncompressed frames (`Writer::new`: exact, large) or Motion JPEG (`Writer::motion_jpeg`: much smaller). Tests use it to play a known clip on every platform:

```rust
// from: crates/rf-video/examples/guide_video.rs#clip
/// A clip made in code: 2 seconds at 10 frames per second, 64 x 36
/// pixels, a light bar that moves over a blue ground. The built-in
/// decoder plays it on every platform.
pub fn test_clip() -> Vec<u8> {
    let (w, h, frames) = (64usize, 36usize, 20usize);
    let mut avi = rf_video::avi::Writer::new(w as u32, h as u32, 10.0);
    for n in 0..frames {
        let bar = n * w / frames;
        let pixels: Vec<u32> = (0..w * h).map(|i| if (i % w).abs_diff(bar) < 3 { 0xFFF0_E0A0 } else { 0xFF20_4060 }).collect();
        avi.frame(&pixels);
    }
    avi.finish()
}
```

`ffmpeg -i in.mp4 -an -c:v mjpeg -q:v 4 out.avi` turns any video into a file the built-in decoder plays.

## Decoders of your own

A decoder is a `Provider` that opens a `Source` (a file, a URL or bytes) and gives a `Decoder` with three functions: `info`, `seek(time)` and `next_frame(&mut Frame)`. It knows nothing of clocks: the player pulls frames from it on a worker thread, a few ahead of the time. `Video::add_provider` puts one in front of the others. `crates/rf-video/src/avi.rs` is a small one to read.

## Tests

The media clock is the UI clock, so a test steps a video like an animation: `ui.set_time` (rf-testkit's `advance`), an update, and the frame of that time is the one that is drawn. `Video::set_threads(false)` decodes inside the update, so each frame is there exactly when its time comes. A widget gets its frames only after a frame of the app was drawn: call `ui.display_list()` (or render) in each step, as an app loop does. `crates/rf-video/tests/video.rs` has the tests of the player; `tests/gstreamer.rs` decodes clips with GStreamer and skips on a machine without it. To try a file or URL of your own: `RF_VIDEO_TEST_SOURCE=clip.mp4 cargo test --release -p rf-video --test gstreamer a_source_of_the_user -- --nocapture`.

## What it costs

- A paused or ended video does no work: no timer, no decoding. (The timer that was set for the next frame still fires once.)
- A playing video wakes the app once per video frame (24 times a second for a 24 fps video), not once per display frame, and a few times a second for `timeupdate`.
- A playing video that cannot be seen (scrolled away, `display: none`) decodes nothing and wakes nothing. Its clock goes on: it shows the frame of the right time when it can be seen again. Only a video that does not loop wakes the app once, for its `ended`.
- A video has one worker thread while it is open, a queue of 3 decoded frames, and 4 or 5 frame buffers that go around: no allocation per frame.
- A frame goes to the GPU through the path for pictures that change every frame: no new texture per frame. It is copied and scaled on the CPU first; a direct path for YUV frames comes with phase 2.

## Limits

- No sound yet. No controls yet. No subtitles (`<track>`).
- No play backwards (`playback-rate` below 0 is 0).
- Windows, macOS and the web play only the built-in format yet.
- GStreamer plays files and URLs, not bytes in memory.
- The built-in format is for tests, samples and short clips: its files are large.
- From C and the other bindings there is no call to install the player yet. A video is controlled by properties and actions, so `rfEnableVideo` is all that is missing (phase 2).
