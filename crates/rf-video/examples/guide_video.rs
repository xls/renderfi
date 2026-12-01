//! The video element in an app (docs/guide/video.md): a clip that plays by
//! itself behind a title, as the hero of a web page does, a button that
//! pauses it, and the position as text.
//!
//! The clip is made in code (`test_clip`), so the example needs no file.
//! `main` runs two seconds of it without a window and prints what happens.
//! `crates/rf-video/tests/video.rs` runs the same code as a test.

use renderfi::{Action, NodeId, Ui, Value};
use rf_video::{VideoCommand, VideoInfo};

// region: page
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
// endregion

// region: install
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
// endregion

// region: actions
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
// endregion

// region: function
/// One function for code: a command in, the state out. Here: go back to
/// the start, at double speed, and tell how long the clip is.
pub fn replay_fast(ui: &mut Ui, clip: NodeId) -> f64 {
    rf_video::video(ui, clip, &VideoInfo { command: VideoCommand::Seek, time: 0.0, ..Default::default() });
    rf_video::video(ui, clip, &VideoInfo { command: VideoCommand::SetRate, rate: 2.0, ..Default::default() });
    let state = rf_video::video(ui, clip, &VideoInfo::default()).expect("a video");
    state.duration
}
// endregion

// region: clip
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
// endregion

#[allow(dead_code)]
fn main() {
    let mut ui = Ui::new();
    let clip = build(&mut ui, test_clip());
    // two seconds of the app, 20 frames a second, without a window
    for frame in 0..=40 {
        ui.set_time(frame as f64 * 0.05);
        ui.update(640.0, 360.0);
        for a in ui.take_actions() {
            handle(&mut ui, clip, &a);
        }
        ui.display_list();
    }
    let state = rf_video::video(&mut ui, clip, &VideoInfo::default()).expect("a video");
    println!("at {:.2} s of {} s, {} frames shown, decoder: {}", state.time, state.duration, state.frames_shown, state.backend);
}
