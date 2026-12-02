//! The `video` element without a window: which frame shows at which time
//! of the UI clock, the events and their order, seeking, the rate, `loop`,
//! the end, `object-fit`, the poster, errors, and that a video that is
//! paused or cannot be seen wakes nothing.
//!
//! The clips are made here with `rf_video::avi::Writer`: frame `n` has the
//! colour `n` in every pixel, so the picture on screen says which frame it
//! is. Most tests decode inside the update (`Video::set_threads(false)`):
//! each frame is then there exactly when its time comes.

use renderfi::{Cmd, NodeId, Rect, Ui, Value};
use rf_testkit::TestApp;
use rf_video::{Ready, Video, VideoCommand, VideoInfo, VideoState};

/// A clip of `frames` frames of 4 x 2 pixels at `rate` frames per second.
fn clip(frames: u32, rate: f64) -> Vec<u8> {
    let mut avi = rf_video::avi::Writer::new(4, 2, rate);
    for n in 0..frames {
        avi.frame(&[0xFF00_0000 | n; 8]);
    }
    avi.finish()
}

const HANDLERS: &str = r#"on-loadedmetadata="meta" on-playing="playing" on-pause="pause" on-ended="ended" on-timeupdate="time" on-error="error""#;

struct Stage {
    app: TestApp<()>,
    video: Video,
    v: NodeId,
}

/// A page with one video (`#v`, 200 x 100 pixels) that plays a clip of 5
/// frames at 10 frames per second ("clip"; "long" has 30 frames).
fn stage_with(attrs: &str, threads: bool) -> Stage {
    let mut ui = Ui::with_threads(1);
    let video = rf_video::install(&mut ui).unwrap();
    video.set_threads(threads);
    video.add_source("clip", clip(5, 10.0));
    video.add_source("long", clip(30, 10.0));
    let markup = format!(r#"<box><box id="page" style="width: 400px; height: 300px; background-color: #204060"><video id="v" {attrs} {HANDLERS} style="width: 200px; height: 100px"/></box></box>"#);
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    let app = TestApp::new(ui, (), (400.0, 300.0));
    let v = app.ui.find("v").unwrap();
    let mut s = Stage { app, video, v };
    // (the first frame of the app is drawn: a video can get its frames)
    s.picture();
    s
}

fn stage(attrs: &str) -> Stage {
    stage_with(attrs, false)
}

impl Stage {
    /// Draw: the number of the video frame on screen and where it is.
    fn drawn(&mut self) -> Option<(u32, Rect)> {
        let list = self.app.ui.display_list().flatten();
        list.cmds.iter().find_map(|c| match c {
            Cmd::Image { rect, image, .. } => Some((image.pixels[0] & 0xFF_FFFF, *rect)),
            _ => None,
        })
    }

    fn picture(&mut self) -> Option<u32> {
        self.drawn().map(|d| d.0)
    }

    /// Move the clock on, make a frame of the app and draw it.
    fn step(&mut self, seconds: f64) -> Option<u32> {
        self.app.advance(seconds);
        self.picture()
    }

    /// The events since the last call, with the payload of each: "time 0.3".
    fn events(&mut self) -> Vec<String> {
        self.app
            .take_log()
            .iter()
            .map(|a| match &a.payload {
                Value::Float(f) => format!("{} {}", a.name, (f * 1000.0).round() / 1000.0),
                Value::String(s) => format!("{} {s}", a.name),
                other => format!("{} {other:?}", a.name),
            })
            .collect()
    }

    /// The names of the events since the last call.
    fn names(&mut self) -> Vec<String> {
        self.app.take_log().iter().map(|a| format!("{}:{}", a.name, a.event)).collect()
    }

    fn state(&mut self) -> VideoState {
        rf_video::video(&mut self.app.ui, self.v, &VideoInfo::default()).unwrap()
    }

    fn command(&mut self, command: VideoCommand, value: f64) -> VideoState {
        let s = rf_video::video(&mut self.app.ui, self.v, &VideoInfo { command, time: value, rate: value }).unwrap();
        self.app.frame();
        s
    }

    fn set(&mut self, name: &str, value: impl Into<Value>) {
        self.app.ui.set(self.v, name, value).unwrap();
        self.app.frame();
    }

    fn get(&self, name: &str) -> Value {
        self.app.ui.get(self.v, name).unwrap()
    }

    /// True: nothing wakes the app (no timer, no animation).
    fn sleeps(&self) -> bool {
        self.app.ui.next_frame_in().is_none() && !self.app.ui.is_animating()
    }
}

/// The same time (timers are set a millionth of a second early).
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-5
}

fn number(v: Value) -> f64 {
    match v {
        Value::Float(f) => f,
        other => panic!("not a number: {other:?}"),
    }
}

#[test]
fn autoplay_shows_each_frame_at_its_time_and_holds_the_last() {
    let mut s = stage(r#"src="clip" autoplay muted"#);
    assert_eq!(s.events(), ["meta 0.5"], "the size and length are known at once");
    assert_eq!((s.get("duration"), s.get("video-width"), s.get("video-height")), (Value::Float(0.5), Value::Int(4), Value::Int(2)));
    assert_eq!(s.get("paused"), Value::Bool(false), "autoplay");
    // the first frame shows in the first frame of the app that is drawn
    assert_eq!(s.step(0.0), Some(0));
    assert_eq!(s.events(), ["playing 0"]);
    assert_eq!(s.get("ready-state"), Value::Int(4));
    // between two frames of the video nothing changes
    assert_eq!(s.step(0.05), Some(0));
    assert!(close(s.app.ui.next_frame_in().unwrap(), 0.05), "the timer is set for the next frame: {:?}", s.app.ui.next_frame_in());
    assert!(!s.app.ui.is_animating(), "no frame of the app is made in between");
    // each frame at its time: 0.1, 0.2, 0.3, 0.4
    let mut shown = Vec::new();
    for _ in 0..4 {
        shown.push(s.step(0.05));
        shown.push(s.step(0.05));
    }
    assert_eq!(shown, [Some(1), Some(1), Some(2), Some(2), Some(3), Some(3), Some(4), Some(4)]);
    assert_eq!(s.events(), ["time 0.25"], "one timeupdate in a quarter of a second");
    assert!(!s.state().ended);
    // the end: the last frame stays, `ended` comes after a last timeupdate
    assert_eq!(s.step(0.05), Some(4));
    assert_eq!(s.events(), ["time 0.5", "ended 0.5"]);
    assert_eq!((s.get("ended"), s.get("current-time"), s.get("paused")), (Value::Bool(true), Value::Float(0.5), Value::Bool(false)));
    assert!(s.sleeps(), "an ended video wakes nothing");
    assert_eq!(s.step(5.0), Some(4));
    assert!(s.events().is_empty());
    let state = s.state();
    assert_eq!((state.frames_shown, state.frames_dropped, state.backend, state.ready), (5, 0, "avi", Ready::Frame));
}

#[test]
fn a_paused_video_shows_its_first_frame_and_does_no_work() {
    let mut s = stage(r#"src="clip""#);
    assert_eq!(s.step(0.0), Some(0), "the first frame shows");
    assert_eq!(s.events(), ["meta 0.5"]);
    assert!(s.sleeps());
    assert_eq!(s.step(3.0), Some(0));
    assert!(close(s.state().time, 0.0) && s.state().paused);
    // play: `paused` goes false
    s.set("paused", false);
    assert_eq!(s.events(), ["playing 0"]);
    assert_eq!(s.step(0.1), Some(1));
    assert_eq!(s.step(0.05), Some(1));
    // pause in the middle of a frame: the time holds, nothing wakes
    s.set("paused", true);
    assert_eq!(s.events(), ["time 0.15", "pause 0.15"]);
    assert!(close(number(s.get("current-time")), 0.15));
    // (the timer that was set for the next frame fires once, for nothing)
    assert_eq!(s.step(2.0), Some(1));
    assert!(s.sleeps(), "a paused video wakes nothing");
    assert_eq!(s.step(2.0), Some(1));
    assert!(s.events().is_empty());
    // and on: the rest of the frame, then the next one
    s.set("paused", false);
    assert_eq!(s.events(), ["playing 0.15"]);
    assert_eq!(s.step(0.04), Some(1));
    assert_eq!(s.step(0.02), Some(2));
}

#[test]
fn preload_says_how_much_is_decoded_before_the_video_plays() {
    // auto (and no preload at all): a second of frames waits, the first shows
    for attrs in [r#"src="long" preload="auto""#, r#"src="long""#] {
        let mut s = stage(attrs);
        assert_eq!(s.step(0.0), Some(0), "{attrs}");
        let state = s.state();
        assert_eq!((state.ready, state.buffered), (Ready::Frame, 10), "{attrs}: the next 10 frames are held");
        assert!(s.sleeps(), "{attrs}: holding frames wakes nothing");
        // it plays from the frames it holds, with no wait
        s.set("paused", false);
        assert_eq!(s.events(), ["meta 3", "playing 0"]);
        assert_eq!(s.step(0.1), Some(1));
        assert_eq!(s.step(0.1), Some(2));
    }
    // metadata: the size, the length and the first frame; nothing more until it plays
    let mut s = stage(r#"src="long" preload="metadata""#);
    assert_eq!(s.step(0.0), Some(0));
    let state = s.state();
    assert_eq!((state.ready, state.width, state.duration, state.buffered), (Ready::Frame, 4, 3.0, 0));
    s.set("paused", false);
    assert_eq!(s.step(0.1), Some(1));
    assert!(s.state().buffered > 0, "playing decodes ahead");
    // none: nothing is opened until it plays
    let mut s = stage(r#"src="long" preload="none""#);
    assert_eq!(s.step(0.0), None);
    assert!(s.events().is_empty());
    assert_eq!((s.state().ready, s.state().buffered), (Ready::Nothing, 0));
    // with a decoder thread too
    let mut s = stage_with(r#"src="long" preload="auto""#, true);
    let started = renderfi::time::Instant::now();
    while s.state().buffered < 10 && started.elapsed().as_secs() < 20 {
        s.step(0.0);
        std::thread::yield_now();
    }
    assert_eq!(s.state().buffered, 10);
}

#[test]
fn current_time_seeks_paused_and_playing() {
    let mut s = stage(r#"src="clip""#);
    assert_eq!(s.step(0.0), Some(0));
    s.events();
    // paused: the frame of that time shows, the clock stands
    s.set("current-time", 0.32);
    assert_eq!(s.step(0.0), Some(3));
    assert_eq!(s.events(), ["time 0.32"]);
    assert!(s.sleeps());
    assert_eq!(s.step(1.0), Some(3));
    // playing from there: frame 4 is due 0.08 s later
    s.set("paused", false);
    assert_eq!(s.step(0.07), Some(3));
    assert_eq!(s.step(0.02), Some(4));
    // a seek back while it plays: it goes on from the new place
    s.events();
    s.set("current-time", 0.1);
    assert_eq!(s.step(0.0), Some(1));
    assert_eq!(s.step(0.1), Some(2));
    assert!(close(s.state().time, 0.2), "{}", s.state().time);
    // past the end: the last frame, and the end
    s.set("current-time", 9.0);
    assert_eq!(s.step(0.0), Some(4));
    assert!(close(s.state().time, 0.5));
    s.step(0.01);
    assert!(s.state().ended);
    assert!(s.names().contains(&"ended:ended".to_string()));
    // a seek back after the end plays again (the video is not paused)
    s.set("current-time", 0.2);
    assert_eq!(s.step(0.0), Some(2));
    assert_eq!(s.get("ended"), Value::Bool(false));
    assert_eq!(s.step(0.1), Some(3));
}

#[test]
fn the_rate_changes_the_speed_from_where_the_video_is() {
    let mut s = stage(r#"src="long" autoplay playback-rate="2""#);
    assert_eq!(s.step(0.0), Some(0));
    // double speed: a frame every 0.05 s
    assert_eq!(s.step(0.05), Some(1));
    assert_eq!(s.step(0.05), Some(2));
    assert!(close(s.state().time, 0.2));
    // half speed from here: frame 3 (at 0.3) is due 0.2 s later
    s.set("playback-rate", 0.5);
    assert_eq!(s.step(0.19), Some(2));
    assert_eq!(s.step(0.02), Some(3));
    // 0 holds the picture and wakes nothing
    s.set("playback-rate", 0.0);
    assert_eq!(s.step(4.0), Some(3));
    assert!(s.sleeps());
    assert_eq!(s.step(4.0), Some(3));
    s.set("playback-rate", 1.0);
    assert_eq!(s.step(0.1), Some(4));
    assert_eq!(s.state().frames_dropped, 0);
}

#[test]
fn a_loop_starts_again_without_a_gap_and_never_ends() {
    let mut s = stage(r#"src="clip" autoplay loop"#);
    assert_eq!(s.step(0.0), Some(0));
    let mut shown = Vec::new();
    for _ in 0..12 {
        shown.push(s.step(0.1).unwrap());
    }
    assert_eq!(shown, [1, 2, 3, 4, 0, 1, 2, 3, 4, 0, 1, 2]);
    assert!(close(s.state().time, 0.2), "the time starts again too: {}", s.state().time);
    let names = s.names();
    assert!(!names.iter().any(|n| n == "ended:ended"), "{names:?}");
    assert!(!s.state().ended && !s.sleeps());
    // `loop` off: this round is the last
    s.set("loop", false);
    assert_eq!(s.step(0.2), Some(4));
    assert_eq!(s.step(0.1), Some(4));
    assert!(s.state().ended);
}

#[test]
fn timeupdate_comes_at_most_four_times_a_second() {
    let mut s = stage(r#"src="long" autoplay"#);
    s.step(0.0);
    s.events();
    for _ in 0..100 {
        s.step(0.01);
    }
    let events = s.events();
    assert_eq!(events, ["time 0.25", "time 0.5", "time 0.75", "time 1"], "{events:?}");
}

#[test]
fn a_slow_app_skips_frames_and_keeps_the_time() {
    let mut s = stage(r#"src="long" autoplay"#);
    assert_eq!(s.step(0.0), Some(0));
    // the app makes a frame only every 0.35 s
    assert_eq!(s.step(0.35), Some(3));
    assert_eq!(s.step(0.35), Some(7));
    let state = s.state();
    assert!(close(state.time, 0.7));
    assert_eq!((state.frames_shown, state.frames_dropped), (3, 5));
}

#[test]
fn a_video_that_cannot_be_seen_wakes_nothing_and_is_at_the_right_place_after() {
    let mut s = stage(r#"src="long" autoplay loop"#);
    assert_eq!(s.step(0.0), Some(0));
    assert_eq!(s.step(0.1), Some(1));
    let page = s.app.ui.find("page").unwrap();
    s.app.ui.set(page, "display", "none").unwrap();
    assert_eq!(s.step(0.1), None, "nothing is drawn");
    // The timer that was set fires, the video asks for a frame, gets
    // none and sets no other timer. (In an update that changed the tree
    // the engine does not know yet what can be seen, so a frame or two
    // may still come.)
    for _ in 0..4 {
        s.step(0.1);
    }
    assert!(s.sleeps(), "a hidden video that loops wakes nothing: {:?}", s.app.ui.next_frame_in());
    let before = s.state().frames_shown;
    assert_eq!(s.step(10.0), None);
    assert_eq!(s.state().frames_shown, before, "and takes no frames");
    // 10.6 s on a clip of 3 s that loops: 1.6 s into the fourth round
    s.app.ui.set(page, "display", "flex").unwrap();
    s.app.frame();
    s.picture();
    assert_eq!(s.step(0.0), Some(16));
    assert!(close(s.state().time, 1.6), "{}", s.state().time);
    assert_eq!(s.step(0.1), Some(17));
}

#[test]
fn a_hidden_video_still_ends_and_shows_its_last_frame_after() {
    let mut s = stage(r#"src="long" autoplay"#);
    assert_eq!(s.step(0.0), Some(0));
    s.events();
    s.app.ui.set(s.v, "display", "none").unwrap();
    s.step(0.1);
    s.step(0.1);
    // only the end is waited for
    let wait = s.app.ui.next_frame_in().expect("the timer of the end");
    assert!(close(wait, 2.8), "{wait}");
    assert!(!s.app.ui.is_animating());
    s.step(2.0);
    assert!(!s.state().ended);
    s.step(0.8);
    assert!(s.state().ended);
    assert!(s.names().contains(&"ended:ended".to_string()));
    assert!(s.sleeps());
    s.app.ui.set(s.v, "display", "block").unwrap();
    s.app.frame();
    s.picture();
    s.step(0.0);
    assert_eq!(s.step(0.0), Some(29), "the last frame");
    assert!(s.sleeps());
}

#[test]
fn a_video_that_cannot_play_draws_nothing_and_says_why() {
    let mut s = stage(r#"src="no-such-file.avi" autoplay"#);
    let events = s.events();
    assert_eq!(events.len(), 1, "{events:?}");
    assert!(events[0].starts_with("error cannot open") && events[0].contains("no-such-file.avi"), "{events:?}");
    assert_eq!(s.step(0.1), None, "no picture: the colour behind shows");
    assert!(s.sleeps());
    let state = s.state();
    assert_eq!(state.ready, Ready::Nothing);
    assert!(state.error.is_some());
    // bytes that are no video
    s.video.add_source("text", b"this is not a video".to_vec());
    s.set("src", "text");
    let events = s.events();
    assert!(events.len() == 1 && events[0].contains("no decoder plays this video"), "{events:?}");
    // another src plays
    s.set("src", "clip");
    assert_eq!(s.step(0.0), Some(0));
    assert_eq!(s.events(), ["meta 0.5", "playing 0"]);
    assert_eq!(s.state().error, None);
}

#[test]
fn object_fit_and_object_position_place_the_picture() {
    // the pictures are 4 x 2, the box is 200 x 100 at (0, 0) and then 100 x 100
    let mut s = stage(r#"src="clip""#);
    s.step(0.0);
    let rect = |s: &mut Stage, css: &str| {
        s.app.ui.set_style(s.v, css).unwrap();
        s.app.frame();
        let r = s.drawn().expect("a picture").1;
        (r.x, r.y, r.width, r.height)
    };
    assert_eq!(rect(&mut s, "width: 200px; height: 100px"), (0.0, 0.0, 200.0, 100.0));
    assert_eq!(rect(&mut s, "width: 100px; height: 100px"), (0.0, 25.0, 100.0, 50.0), "contain is the default");
    assert_eq!(rect(&mut s, "width: 100px; height: 100px; object-fit: cover"), (-50.0, 0.0, 200.0, 100.0));
    assert_eq!(rect(&mut s, "width: 100px; height: 100px; object-fit: cover; object-position: 0 0"), (0.0, 0.0, 200.0, 100.0));
    assert_eq!(rect(&mut s, "width: 100px; height: 100px; object-fit: fill"), (0.0, 0.0, 100.0, 100.0));
    assert_eq!(rect(&mut s, "width: 100px; height: 100px; object-fit: none; object-position: 100% 100%"), (96.0, 98.0, 4.0, 2.0));
    assert_eq!(rect(&mut s, "width: 100px; height: 100px; object-fit: contain; object-position: left top"), (0.0, 0.0, 100.0, 50.0));
    // what is larger than the box is cut at the box
    s.app.ui.set_style(s.v, "width: 100px; height: 100px; object-fit: cover").unwrap();
    s.app.frame();
    let list = s.app.ui.display_list().flatten();
    let clip = list.cmds.iter().position(|c| matches!(c, Cmd::PushClip { rect, .. } if (rect.width, rect.height) == (100.0, 100.0)));
    let image = list.cmds.iter().position(|c| matches!(c, Cmd::Image { .. }));
    assert!(clip.is_some() && clip < image, "{:?}", list.cmds);
}

#[test]
fn the_one_function_plays_pauses_seeks_and_tells_the_state() {
    let mut s = stage(r#"src="clip" preload="none""#);
    assert!(s.events().is_empty(), "preload none: not opened");
    assert_eq!(s.state().ready, Ready::Nothing);
    let state = s.command(VideoCommand::Play, 0.0);
    assert!(!state.paused);
    assert_eq!(s.get("paused"), Value::Bool(false));
    s.picture();
    assert_eq!(s.step(0.0), Some(0));
    assert_eq!(s.events(), ["meta 0.5", "playing 0"]);
    s.command(VideoCommand::Seek, 0.3);
    assert_eq!(s.get("current-time"), Value::Float(0.3));
    assert_eq!(s.step(0.0), Some(3));
    s.command(VideoCommand::SetRate, 2.0);
    assert_eq!(s.get("playback-rate"), Value::Float(2.0));
    assert_eq!(s.step(0.05), Some(4));
    let state = s.command(VideoCommand::Pause, 0.0);
    assert!(state.paused && close(state.time, 0.4) && close(state.rate, 2.0) && close(state.duration, 0.5));
    assert_eq!((state.width, state.height, state.frame_rate), (4, 2, 10.0));
    s.step(1.0);
    assert!(s.sleeps());
    // after the end, play starts again at the start
    s.command(VideoCommand::Play, 0.0);
    s.step(0.2);
    assert!(s.state().ended);
    s.events();
    s.command(VideoCommand::Play, 0.0);
    assert_eq!(s.step(0.0), Some(0));
    assert!(!s.state().ended);
    assert_eq!(s.events(), ["time 0", "playing 0"]);
    assert_eq!(s.step(0.05), Some(1));
    // a node that is no video
    let page = s.app.ui.find("page").unwrap();
    assert_eq!(rf_video::video(&mut s.app.ui, page, &VideoInfo::default()), None);
}

#[test]
fn a_source_child_names_the_video_and_a_new_src_starts_a_new_one() {
    let mut ui = Ui::with_threads(1);
    let video = rf_video::install(&mut ui).unwrap();
    video.set_threads(false);
    video.add_source("a", clip(5, 10.0));
    video.add_source("b", clip(8, 20.0));
    ui.use_html_preset();
    let root = ui.load_markup(r#"<div><video id="v" autoplay loop muted playsinline width="64" height="32"><source src="a" type="video/x-msvideo"></video></div>"#).unwrap();
    ui.set_root(root).unwrap();
    assert!(ui.take_warnings().is_empty(), "the preset takes the player as its video");
    let app = TestApp::new(ui, (), (400.0, 300.0));
    let v = app.ui.find("v").unwrap();
    let mut s = Stage { app, video, v };
    s.picture();
    assert_eq!(s.step(0.0), Some(0));
    assert_eq!(s.step(0.1), Some(1));
    assert_eq!(s.drawn().unwrap().1.width, 64.0, "the width and height attributes size it");
    assert_eq!(s.state().duration, 0.5);
    s.set("src", "b");
    assert_eq!(s.step(0.0), Some(0));
    assert_eq!(s.step(0.05), Some(1));
    assert_eq!(s.state().duration, 0.4);
}

#[test]
fn the_poster_shows_until_the_video_plays_and_when_it_cannot() {
    let page = |attrs: &str| {
        let mut ui = Ui::with_threads(1);
        let video = rf_video::install(&mut ui).unwrap();
        video.set_threads(false);
        video.add_source("clip", clip(5, 10.0));
        ui.set_image("poster.png", 2, 2, vec![0xFF11_2233; 4]);
        ui.use_html_preset();
        let root = ui.load_markup(&format!(r#"<div><video id="v" poster="poster.png" {attrs} style="width: 200px; height: 100px; object-fit: cover"></video></div>"#)).unwrap();
        ui.set_root(root).unwrap();
        let app = TestApp::new(ui, (), (400.0, 300.0));
        let v = app.ui.find("v").unwrap();
        let mut s = Stage { app, video, v };
        s.picture();
        s
    };
    /// The pictures that are drawn, by their first pixel.
    fn drawn(s: &mut Stage) -> Vec<u32> {
        let list = s.app.ui.display_list().flatten();
        list.cmds
            .iter()
            .filter_map(|c| match c {
                Cmd::Image { image, .. } => Some(image.pixels[0] & 0xFF_FFFF),
                _ => None,
            })
            .collect()
    }
    // a paused video: its first frame is there, the poster is over it
    let mut s = page(r#"src="clip""#);
    s.step(0.0);
    assert_eq!(drawn(&mut s), [0, 0x11_2233]);
    // (the poster is placed like the pictures: `cover` of a 200 x 100 box)
    let list = s.app.ui.display_list().flatten();
    let poster = list.cmds.iter().rev().find_map(|c| match c {
        Cmd::Image { rect, .. } => Some((rect.width, rect.height)),
        _ => None,
    });
    assert_eq!(poster, Some((200.0, 200.0)));
    // it plays: the poster goes
    s.set("paused", false);
    s.step(0.1);
    assert_eq!(drawn(&mut s), [1]);
    // a video that cannot play: the poster, and nothing else
    let mut s = page(r#"src="missing.avi" autoplay"#);
    s.step(0.1);
    assert_eq!(drawn(&mut s), [0x11_2233]);
    // autoplay: the poster shows until the first frame does
    let mut s = page(r#"src="clip" autoplay"#);
    assert_eq!(drawn(&mut s), [0x11_2233]);
    s.step(0.0);
    s.step(0.0);
    assert_eq!(drawn(&mut s), [0]);
}

#[test]
fn without_a_picture_the_colour_behind_shows() {
    // the preset's placeholder is a dark box; the player draws nothing
    let background = |install: bool| {
        let mut ui = Ui::with_threads(1);
        if install {
            rf_video::install(&mut ui).unwrap();
        }
        ui.use_html_preset();
        let root = ui.load_markup(r#"<div><video id="v"></video></div>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(400.0, 300.0);
        let v = ui.find("v").unwrap();
        let warned = ui.take_warnings().iter().any(|w| w.contains("placeholder"));
        (ui.layout(v).unwrap().style.paint.background, warned)
    };
    assert_eq!(background(false), (0xFF00_0000, true));
    assert_eq!(background(true), (0, false));
}

#[test]
fn install_comes_once_and_before_the_preset() {
    let mut ui = Ui::with_threads(1);
    let video = rf_video::install(&mut ui).unwrap();
    assert_eq!(video.providers()[0], "avi");
    assert!(rf_video::install(&mut ui).is_err());
    let mut ui = Ui::with_threads(1);
    ui.use_html_preset();
    let why = rf_video::install(&mut ui).unwrap_err().to_string();
    assert!(why.contains("before the HTML preset"), "{why}");
}

#[test]
fn a_decoder_on_a_thread_plays_the_same_frames() {
    let mut s = stage_with(r#"src="clip" autoplay"#, true);
    let started = renderfi::time::Instant::now();
    let mut shown = Vec::new();
    // Small steps of the clock, and real time for the decoder. A frame
    // that is late holds the clock, so none is skipped.
    while !s.state().ended && started.elapsed().as_secs() < 30 {
        if let Some(n) = s.step(0.02)
            && shown.last() != Some(&n)
        {
            shown.push(n);
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(shown, [0, 1, 2, 3, 4]);
    assert!(s.state().ended);
    let names = s.names();
    assert_eq!(names.first().map(String::as_str), Some("meta:loadedmetadata"));
    assert_eq!(names.iter().filter(|n| *n == "playing:playing").count(), 1, "{names:?}");
    assert_eq!(names.last().map(String::as_str), Some("ended:ended"));
}

#[test]
fn video_keeps_the_rules_of_native_widgets() {
    let make = || {
        let mut ui = Ui::with_threads(1);
        let video = rf_video::install(&mut ui).unwrap();
        video.add_source("clip", clip(5, 10.0));
        Box::new(ui)
    };
    let problems = rf_testkit::check_native_widgets(&make, &[rf_testkit::NativeCase::new("video").markup(r#"<video id="w" src="clip" style="width: 100px; height: 50px"/>"#)]);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[path = "../examples/guide_video.rs"]
mod guide_video;

/// The example of the guide page (docs/guide/video.md), as an app would
/// run it: the decoder on its thread.
#[test]
fn the_example_of_the_guide_plays_pauses_and_tells_the_time() {
    let mut ui = Ui::with_threads(1);
    let clip = guide_video::build(&mut ui, guide_video::test_clip());
    ui.set_time(0.0);
    let frame = |ui: &mut Ui, seconds: f64| {
        ui.set_time(ui.now() + seconds);
        ui.update(640.0, 360.0);
        for a in ui.take_actions() {
            guide_video::handle(ui, clip, &a);
        }
        ui.display_list();
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    let state = |ui: &mut Ui| rf_video::video(ui, clip, &VideoInfo::default()).unwrap();
    let text = |ui: &Ui, id: &str| ui.get(ui.find(id).unwrap(), "text").unwrap();
    let started = renderfi::time::Instant::now();
    while state(&mut ui).time < 1.0 && started.elapsed().as_secs() < 30 {
        frame(&mut ui, 0.02);
    }
    let s = state(&mut ui);
    assert_eq!((s.width, s.height, s.duration, s.backend, s.looping), (64, 36, 2.0, "avi", true));
    assert!(s.frames_shown >= 10 && s.frames_dropped == 0, "{s:?}");
    assert_ne!(text(&ui, "time"), Value::from("0.0 s"), "timeupdate reached the label");
    // the video fills the hero box, cut by `object-fit: cover`
    let list = ui.display_list().flatten();
    let rect = list.cmds.iter().find_map(|c| match c {
        Cmd::Image { rect, .. } => Some((rect.x, rect.y, rect.width, rect.height)),
        _ => None,
    });
    assert_eq!(rect, Some((0.0, 0.0, 640.0, 360.0)));
    // the button pauses: `paused` goes true and the time holds
    guide_video::handle(&mut ui, clip, &renderfi::Action { name: "clip.toggle".into(), event: "click", ..Default::default() });
    frame(&mut ui, 0.0);
    assert!(state(&mut ui).paused);
    assert_eq!(text(&ui, "toggle"), Value::from("Play"));
    let at = state(&mut ui).time;
    frame(&mut ui, 1.0);
    assert_eq!(state(&mut ui).time, at);
    // the one function: back to the start, at double speed
    assert_eq!(guide_video::replay_fast(&mut ui, clip), 2.0);
    let s = state(&mut ui);
    assert_eq!((s.time, s.rate), (0.0, 2.0));
}

/// The attributes of a video as bindings, as a React port writes them
/// (`poster={item.poster}`): each one drives the player, and a poster or
/// a source that comes or changes later takes effect (gap 290).
#[test]
fn bound_attributes_drive_the_video_and_a_poster_can_come_later() {
    let mut ui = Ui::with_threads(1);
    let video = rf_video::install(&mut ui).unwrap();
    video.set_threads(false);
    video.add_source("a", clip(5, 10.0));
    video.add_source("b", clip(30, 10.0));
    ui.set_image("one.png", 2, 2, vec![0xFF11_2233; 4]);
    ui.set_image("two.png", 2, 2, vec![0xFF44_5566; 4]);
    ui.use_html_preset();
    ui.set_data("src", "a");
    ui.set_data("pic", "");
    ui.set_data("stopped", true);
    ui.set_data("again", false);
    ui.set_data("quiet", true);
    ui.set_data("rate", 1.0);
    ui.set_data("at", 0.0);
    ui.set_data("look", "width: 200px; height: 100px");
    let markup = r#"<div><video id="v" src={src} poster={pic} paused={stopped} loop={again} muted={quiet} playback-rate={rate} current-time={at} style={look}></video></div>"#;
    let root = ui.load_markup(markup).unwrap();
    ui.set_root(root).unwrap();
    let app = TestApp::new(ui, (), (400.0, 300.0));
    let v = app.ui.find("v").unwrap();
    let mut s = Stage { app, video, v };
    assert_eq!(s.app.ui.take_warnings(), Vec::<String>::new());
    /// The pictures that are drawn: the first pixel and the size of each.
    fn drawn(s: &mut Stage) -> Vec<(u32, f32, f32)> {
        let list = s.app.ui.display_list().flatten();
        list.cmds
            .iter()
            .filter_map(|c| match c {
                Cmd::Image { image, rect, .. } => Some((image.pixels[0] & 0xFF_FFFF, rect.width, rect.height)),
                _ => None,
            })
            .collect()
    }
    let data = |s: &mut Stage, name: &str, value: Value| {
        s.app.ui.set_data(name, value);
        s.app.frame();
    };
    s.picture();
    s.step(0.0);
    assert_eq!(s.get("muted"), Value::Bool(true));
    assert_eq!(drawn(&mut s), [(0, 200.0, 100.0)], "the first frame, and no poster yet");
    // the poster comes later, and changes
    data(&mut s, "pic", "one.png".into());
    assert_eq!(drawn(&mut s), [(0, 200.0, 100.0), (0x11_2233, 100.0, 100.0)]);
    data(&mut s, "pic", "two.png".into());
    assert_eq!(drawn(&mut s), [(0, 200.0, 100.0), (0x44_5566, 100.0, 100.0)]);
    // object-fit through a bound style: the frame and the poster follow
    data(&mut s, "look", "width: 100px; height: 100px; object-fit: cover".into());
    assert_eq!(drawn(&mut s), [(0, 200.0, 100.0), (0x44_5566, 100.0, 100.0)]);
    data(&mut s, "look", "width: 100px; height: 100px; object-fit: fill".into());
    assert_eq!(drawn(&mut s), [(0, 100.0, 100.0), (0x44_5566, 100.0, 100.0)]);
    // the rate, then play: the poster goes, the frames come at double speed
    data(&mut s, "rate", 2.0.into());
    data(&mut s, "stopped", false.into());
    assert_eq!(s.step(0.05), Some(1));
    assert_eq!(drawn(&mut s), [(1, 100.0, 100.0)]);
    assert!(close(s.state().rate, 2.0));
    // loop and the position
    data(&mut s, "again", true.into());
    assert!(s.state().looping);
    data(&mut s, "at", 0.3.into());
    assert_eq!(s.step(0.0), Some(3));
    // another source plays from its start
    data(&mut s, "src", "b".into());
    s.step(0.0);
    assert_eq!(s.state().duration, 3.0);
    assert_eq!(s.step(0.05), Some(1));
    // a poster set from code on a video that had none
    let mut ui = Ui::with_threads(1);
    rf_video::install(&mut ui).unwrap();
    ui.set_image("one.png", 2, 2, vec![0xFF11_2233; 4]);
    ui.use_html_preset();
    ui.set_data("auto", true);
    let root = ui.load_markup(r#"<div><video id="v" src="missing.avi" autoplay={auto} style="width: 80px; height: 80px"></video></div>"#).unwrap();
    ui.set_root(root).unwrap();
    let app = TestApp::new(ui, (), (400.0, 300.0));
    let v = app.ui.find("v").unwrap();
    let mut s = Stage { app, video: s.video.clone(), v };
    assert_eq!(s.get("paused"), Value::Bool(false), "a bound autoplay plays");
    assert_eq!(drawn(&mut s), []);
    s.set("poster", "one.png");
    assert_eq!(drawn(&mut s), [(0x11_2233, 80.0, 80.0)]);
}

/// Gap 533 of the Litty port (its probe 533-touch-drag-from-video): a
/// finger that starts a drag on a video scrolls the page around it, as
/// from any other box. The video is a native widget that does not use the
/// press, so it keeps no drag. Chromium scrolls 185 px for the same drag
/// from every box (its slop of 15 px is not scrolled); renderfi's slop is
/// 10 px.
#[test]
fn a_finger_drag_from_a_video_scrolls_the_page() {
    use renderfi::{Input, PointerEvent, PointerKind, PointerPhase};
    const PAGE: &str = r#"<link rel="preset" href="html">
<body style="margin: 0">
<div id="list" style="position: absolute; inset: 0; overflow-y: auto">
  <div id="plain" style="height: 150px; background: #ccc">plain</div>
  <button id="button" type="button" style="display: block; width: 100%; height: 150px" on-click="b.click">button</button>
  <video id="video" src="none.mp4" muted playsinline on-click="v.click" style="display: block; width: 100%; height: 150px; background: #333"/>
  <button id="button-video" type="button" style="display: block; width: 100%; height: 150px; padding: 0" on-click="bv.click"><video src="none.mp4" muted playsinline style="display: block; width: 100%; height: 150px; background: #333"/></button>
  <div id="rail" style="display: flex; gap: 20px; height: 150px; overflow-x: auto">
    <video id="card" src="none.mp4" muted playsinline style="flex: none; width: 300px; height: 150px"/>
    <video src="none.mp4" muted playsinline style="flex: none; width: 300px; height: 150px"/>
    <video src="none.mp4" muted playsinline style="flex: none; width: 300px; height: 150px"/>
  </div>
  <div style="height: 3000px; background: linear-gradient(#a33, #33a)"></div>
</div>
</body>"#;
    let mut ui = Ui::with_threads(1);
    rf_video::install(&mut ui).unwrap();
    let root = ui.load_markup(PAGE).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 800.0);
    let list = ui.find("list").unwrap();
    let rail = ui.find("rail").unwrap();
    // a finger goes down on the middle of `id`, moves by (dx, dy) in 12 moves 16 ms apart, rests and lifts
    let drag_from = |ui: &mut Ui, id: &str, (dx, dy): (f32, f32)| {
        ui.set_scroll_offset(list, 0.0, 0.0);
        ui.update(400.0, 800.0);
        let r = ui.screen_rect(ui.find(id).unwrap()).unwrap();
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        let mut acts = Vec::new();
        let mut step = |ui: &mut Ui, phase, x: f32, y: f32| {
            acts.extend(ui.input(Input::Pointer(PointerEvent { phase, x, y, kind: PointerKind::Touch, id: 1, ..Default::default() })));
            ui.set_time(ui.now() + 0.016);
            ui.update(400.0, 800.0);
        };
        step(ui, PointerPhase::Down, x, y);
        for i in 1..=12 {
            step(ui, PointerPhase::Move, x + dx * i as f32 / 12.0, y + dy * i as f32 / 12.0);
        }
        for _ in 0..10 {
            step(ui, PointerPhase::Move, x + dx, y + dy);
        }
        step(ui, PointerPhase::Up, x + dx, y + dy);
        acts
    };
    let dragged = 200.0 - renderfi::TOUCH_SLOP;
    for id in ["plain", "button", "video", "button-video", "card"] {
        let acts = drag_from(&mut ui, id, (0.0, -200.0));
        assert_eq!(ui.scroll_offset(list).1, dragged, "a finger drags up from #{id}");
        assert!(acts.iter().all(|a| a.event != "click"), "a scroll from #{id} is not a click");
    }
    // a card of a sideways list that is a video: the list scrolls sideways
    drag_from(&mut ui, "card", (-200.0, 0.0));
    assert_eq!((ui.scroll_offset(rail).0, ui.scroll_offset(list).1), (dragged, 0.0), "a finger drags a video card sideways");
    // a tap on the video is still a click
    ui.set_scroll_offset(rail, 0.0, 0.0);
    ui.update(400.0, 800.0);
    let r = ui.screen_rect(ui.find("video").unwrap()).unwrap();
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut acts = ui.input(Input::Pointer(PointerEvent { phase: PointerPhase::Down, x, y, kind: PointerKind::Touch, id: 1, ..Default::default() }));
    acts.extend(ui.input(Input::Pointer(PointerEvent { phase: PointerPhase::Up, x, y, kind: PointerKind::Touch, id: 1, ..Default::default() })));
    assert!(acts.iter().any(|a| &*a.name == "v.click" && a.event == "click"), "a tap on the video clicks");
}
