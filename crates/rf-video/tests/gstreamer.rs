//! The GStreamer provider, without a window: the pictures go to the
//! provider's own sink and nothing is shown on screen.
//!
//! The clips are made here (AVI with uncompressed and with Motion JPEG
//! frames) and written under the target folder. A machine without
//! GStreamer, or without the plug-ins that read these files, skips the
//! tests and says so.

#![cfg(all(target_os = "linux", feature = "gstreamer"))]

use renderfi::{Cmd, Ui, Value};
use rf_video::gstreamer::GstProvider;
use rf_video::{Decoder, Frame, Provider, Source, VideoInfo};
use std::path::PathBuf;
use std::sync::Arc;

const W: u32 = 32;
const H: u32 = 16;

/// The colour of frame `n`: its number in red and blue, a fixed green.
fn colour(n: u32) -> u32 {
    0xFF00_0000 | (n * 20) << 16 | 0x40 << 8 | (200 - n * 20)
}

/// Write a clip of 10 frames at 10 frames per second and give its path.
fn clip(name: &str, jpeg: bool) -> PathBuf {
    let mut avi = if jpeg { rf_video::avi::Writer::motion_jpeg(W, H, 10.0, 95) } else { rf_video::avi::Writer::new(W, H, 10.0) };
    for n in 0..10 {
        avi.frame(&vec![colour(n); (W * H) as usize]);
    }
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&path, avi.finish()).unwrap();
    path
}

/// Open `path` with GStreamer. `None`: this machine cannot (the reason is
/// printed), and the test is skipped.
fn open(path: &std::path::Path) -> Option<Box<dyn Decoder>> {
    if let Err(why) = rf_video::gstreamer::available() {
        eprintln!("skipped: {why}");
        return None;
    }
    match GstProvider.open(&Source::File(path.into())) {
        Ok(d) => Some(d.expect("GStreamer takes a file")),
        // (GStreamer is there, a plug-in for AVI or JPEG is not)
        Err(why) if why.contains("plug-in") || why.contains("no element") => {
            eprintln!("skipped: {why}");
            None
        }
        Err(why) => panic!("{why}"),
    }
}

/// True: the pixel is `want`, give or take `slack` per channel.
fn near(got: u32, want: u32, slack: i32) -> bool {
    [0, 8, 16].iter().all(|s| ((got >> s & 0xFF) as i32 - (want >> s & 0xFF) as i32).abs() <= slack) && got >> 24 == 0xFF
}

fn plays(name: &str, jpeg: bool, slack: i32) {
    let path = clip(name, jpeg);
    let Some(mut d) = open(&path) else { return };
    let info = d.info();
    assert_eq!((info.width, info.height, info.frame_rate), (W, H, 10.0));
    assert!((info.duration - 1.0).abs() < 0.01, "{}", info.duration);
    // every frame, in order, with its time, then the end
    let mut f = Frame::default();
    for n in 0..10 {
        assert!(d.next_frame(&mut f).unwrap(), "frame {n}");
        assert_eq!((f.width, f.height, f.pixels.len()), (W, H, (W * H) as usize));
        assert!(near(f.pixels[0], colour(n), slack) && near(f.pixels[(W * H - 1) as usize], colour(n), slack), "frame {n}: {:08x}, wanted {:08x}", f.pixels[0], colour(n));
        assert!((f.time - n as f64 / 10.0).abs() < 1e-3 && (f.duration - 0.1).abs() < 1e-3, "frame {n} at {} for {}", f.time, f.duration);
    }
    assert!(!d.next_frame(&mut f).unwrap(), "the end");
    // a seek gives the frame of that time, also after the end was reached
    d.seek(0.55).unwrap();
    assert!(d.next_frame(&mut f).unwrap());
    assert!(near(f.pixels[0], colour(5), slack), "{:08x}", f.pixels[0]);
    // (a decoder may cut the frame at the time of the seek)
    assert!(f.time > 0.5 - 1e-3 && f.time < 0.55 + 1e-3, "{}", f.time);
    assert!(d.next_frame(&mut f).unwrap());
    assert!(near(f.pixels[0], colour(6), slack));
    // a seek to the end gives the last frame
    d.seek(5.0).unwrap();
    assert!(d.next_frame(&mut f).unwrap());
    assert!(near(f.pixels[0], colour(9), slack), "{:08x}", f.pixels[0]);
    assert!(!d.next_frame(&mut f).unwrap());
    d.seek(0.0).unwrap();
    assert!(d.next_frame(&mut f).unwrap());
    assert!(near(f.pixels[0], colour(0), slack));
}

#[test]
fn gstreamer_decodes_an_uncompressed_clip_frame_by_frame() {
    plays("rf-video-gst-rgb.avi", false, 0);
}

#[test]
fn gstreamer_decodes_a_motion_jpeg_clip() {
    plays("rf-video-gst-mjpeg.avi", true, 8);
}

#[test]
fn a_file_that_is_no_video_is_an_error_with_a_reason() {
    if let Err(why) = rf_video::gstreamer::available() {
        eprintln!("skipped: {why}");
        return;
    }
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("rf-video-gst-text.mp4");
    std::fs::write(&path, "this is text, not a video\n".repeat(50)).unwrap();
    let why = GstProvider.open(&Source::File(path)).err().expect("no video");
    assert!(why.starts_with("GStreamer: "), "{why}");
    let why = GstProvider.open(&Source::File("/no/such/folder/clip.mp4".into())).err().expect("no file");
    assert!(why.contains("no such file"), "{why}");
    // bytes in memory are for the built-in decoder
    assert!(GstProvider.open(&Source::Bytes(Arc::from(&b"x"[..]))).unwrap().is_none());
}

/// The whole way: a `<video>` whose file GStreamer decodes, on the
/// player's thread, shown at the times of the UI clock.
#[test]
fn the_video_element_plays_a_file_with_gstreamer() {
    let path = clip("rf-video-gst-element.avi", false);
    if open(&path).is_none() {
        return;
    }
    let mut ui = Ui::with_threads(1);
    let video = rf_video::install(&mut ui).unwrap();
    assert_eq!(video.providers(), ["avi", "gstreamer"]);
    // (asked first, so the built-in decoder does not take the AVI file)
    video.add_provider(Arc::new(GstProvider));
    let markup = format!(r#"<box><video id="v" src="{}" autoplay on-ended="ended" style="width: 320px; height: 160px"/></box>"#, path.display());
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    let v = ui.find("v").unwrap();
    let (mut shown, mut ended) = (Vec::new(), false);
    let started = renderfi::time::Instant::now();
    while !ended && started.elapsed().as_secs() < 60 {
        ui.set_time(ui.now() + 0.02);
        ui.update(400.0, 300.0);
        ended |= ui.take_actions().iter().any(|a| &*a.name == "ended");
        let list = ui.display_list().flatten();
        let picture = list.cmds.iter().find_map(|c| match c {
            Cmd::Image { image, rect, .. } => Some((image.pixels[0], rect.width, rect.height)),
            _ => None,
        });
        if let Some((pixel, w, h)) = picture {
            assert_eq!((w, h), (320.0, 160.0));
            let n = (0..10).find(|n| pixel == colour(*n)).expect("a frame of the clip");
            if shown.last() != Some(&n) {
                shown.push(n);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(shown, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    let state = rf_video::video(&mut ui, v, &VideoInfo::default()).unwrap();
    assert_eq!((state.backend, state.ended, state.width, state.height), ("gstreamer", true, W, H));
    assert!((state.duration - 1.0).abs() < 0.01 && (state.time - state.duration).abs() < 1e-9, "{state:?}");
    assert_eq!(ui.get(v, "ended").unwrap(), Value::Bool(true));
}

/// A check by hand for a real file or URL (MP4, WebM ...): set
/// `RF_VIDEO_TEST_SOURCE` to a path or a URL. Without it the test does
/// nothing. It decodes a second of pictures, seeks to the middle and
/// prints what it found.
#[test]
fn a_source_of_the_user_decodes() {
    let Some(source) = rf_util::env::text("RF_VIDEO_TEST_SOURCE") else { return };
    let source = if source.contains("://") { Source::Url(source) } else { Source::File(source.into()) };
    let mut d = GstProvider.open(&source).expect("it opens").expect("GStreamer takes it");
    let info = d.info();
    assert!(info.width > 0 && info.height > 0, "{info:?}");
    let mut f = Frame::default();
    let (mut frames, mut last) = (0, -1.0);
    while frames < 30 && d.next_frame(&mut f).expect("a frame") {
        assert!(f.time >= last, "the times go up: {} after {last}", f.time);
        assert_eq!(f.pixels.len(), (f.width * f.height) as usize);
        last = f.time;
        frames += 1;
    }
    let middle = info.duration / 2.0;
    d.seek(middle).expect("a seek");
    assert!(d.next_frame(&mut f).expect("a frame after the seek"));
    println!("{info:?}: {frames} frames to {last:.3} s; after a seek to {middle:.3} s the frame is at {:.3} s", f.time);
    assert!(info.duration == 0.0 || (f.time - middle).abs() < 1.0, "the seek went to {}", f.time);
}
