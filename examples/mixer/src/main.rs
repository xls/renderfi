//! The 16-track mixer in a window, playing through the sound card.
//!
//!   cargo run --release -p mixer                       # the system's default output
//!   cargo run --release -p mixer -- --null             # no sound: the null host's clock thread
//!   cargo run --release -p mixer -- --list             # list the audio devices and quit
//!   cargo run --release -p mixer -- --device <id|name> # play to one device (id, name or a unique part)
//!   cargo run --release -p mixer -- --backend alsa     # force a host: pipewire, alsa, wasapi, coreaudio, aaudio, null
//!
//! Set `RF_AUDIO_LOG=1` to see what the audio host does (device choice,
//! format, stream state, callbacks per second, peak level, xruns).
//!
//! Drag the faders and knobs (double press: 0 dB or center), click M and S.

use rf_audio::{Direction, Host, HostKind, MixerConfig, StreamConfig};
use rf_platform as pf;

/// The value after `--name`, or after `--name=`.
fn arg_value(args: &[String], name: &str) -> Option<String> {
    let eq = format!("{name}=");
    args.iter().enumerate().find_map(|(i, a)| if a == name { args.get(i + 1).cloned() } else { a.strip_prefix(&eq).map(str::to_string) })
}

fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("{msg}");
    std::process::exit(1);
}

/// On iOS UIKit starts first and then runs the app's code
/// (`rf_platform::launch`); elsewhere this just calls it.
fn main() {
    pf::launch(app_main);
}

fn app_main() {
    let args: Vec<String> = std::env::args().collect();
    let null = args.iter().any(|a| a == "--null");
    let backend = arg_value(&args, "--backend");
    let host = if null {
        Host::null()
    } else if let Some(b) = &backend {
        let kind = HostKind::from_name(b).unwrap_or_else(|| fail(format!("unknown backend {b:?}: use pipewire, alsa, wasapi, coreaudio, aaudio or null")));
        Host::with_kind(kind).unwrap_or_else(|e| fail(format!("cannot use the {kind:?} backend: {e}")))
    } else {
        match Host::new() {
            Ok(h) => h,
            Err(e) => {
                eprintln!("no sound system ({e}); running on the null host");
                Host::null()
            }
        }
    };
    if args.iter().any(|a| a == "--list") {
        list(&host);
        return;
    }
    let mut cfg = StreamConfig { buffer_frames: Some(256), name: "renderfi mixer".into(), ..Default::default() };
    if null {
        cfg.device = Some(rf_audio::DeviceId(rf_audio::device::null::THREAD.into()));
    }
    if let Some(q) = arg_value(&args, "--device") {
        let d = host.find_device(Direction::Output, &q).unwrap_or_else(|e| fail(format!("--device {q:?}: {e} (see --list)")));
        println!("audio: using the device {} ({})", d.id, d.name);
        cfg.device = Some(d.id);
    }
    let mut desk = None;
    let stream = host.open_output(&cfg, |info| {
        let (d, processor) = mixer::Desk::new(MixerConfig::for_stream(info));
        desk = Some(d);
        Box::new(processor)
    });
    let stream = stream.unwrap_or_else(|e| fail(format!("cannot open the audio output: {e}")));
    let info = stream.info().clone();
    let target = if cfg.device.is_some() { "the device asked for" } else { "the system default" };
    println!("audio: {:?} {} ({target}) at {} Hz, {} frames, latency {:.1} ms", info.host, info.device, info.sample_rate, info.buffer_frames, info.latency_seconds() * 1000.0);
    let mut platform = pf::Platform::new().unwrap_or_else(|e| fail(format!("cannot open a window: {e}")));
    let mut app = mixer::App::open(&mut platform, desk.expect("the desk is made with the stream")).unwrap_or_else(|e| fail(format!("cannot open the window: {e}")));
    loop {
        for event in platform.wait_events(Some(app.timeout())) {
            if !app.event(event) {
                return;
            }
        }
        for e in host.events() {
            println!("audio device event: {e:?}");
        }
        if !stream.status().is_alive() {
            eprintln!("the audio stream stopped: {}", stream.status().error().unwrap_or_default());
            return;
        }
        app.frame();
    }
}

/// `--list`: every device, then the defaults and how the host found them.
fn list(host: &Host) {
    let list = host.devices().unwrap_or_else(|e| fail(e));
    println!("host: {:?}", host.kind());
    for dir in [Direction::Output, Direction::Input] {
        println!("{dir:?} devices:");
        for d in list.iter().filter(|d| d.direction == dir) {
            println!("  {} {}  ({} ch, {} Hz)\n      id: {}", if d.is_default { "*" } else { " " }, d.name, d.channels, d.default_rate, d.id);
        }
    }
    for dir in [Direction::Output, Direction::Input] {
        println!("default {dir:?}: {}", host.default_reason(dir));
    }
    println!("(* = default. Pick one with --device <id, name or a unique part of either>.)");
}
