//! The 16-track mixer in a window, playing through the sound card.
//!
//!   cargo run --release -p mixer            # the system's default output
//!   cargo run --release -p mixer -- --null  # no sound: the null host's clock thread
//!   cargo run --release -p mixer -- --list  # list the audio devices and quit
//!
//! Drag the faders and knobs (double press: 0 dB or center), click M and S.

use rf_audio::{Host, MixerConfig, StreamConfig};
use rf_platform as pf;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let null = args.iter().any(|a| a == "--null");
    let host = if null {
        Host::null()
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
        match host.devices() {
            Ok(list) => {
                for d in list {
                    println!("{:?} {:?}{} {} ({} ch, {} Hz)", host.kind(), d.direction, if d.is_default { " [default]" } else { "" }, d.name, d.channels, d.default_rate);
                }
            }
            Err(e) => eprintln!("{e}"),
        }
        return;
    }
    let mut cfg = StreamConfig { buffer_frames: Some(256), name: "renderfi mixer".into(), ..Default::default() };
    if null {
        cfg.device = Some(rf_audio::DeviceId(rf_audio::device::null::THREAD.into()));
    }
    let mut desk = None;
    let stream = host.open_output(&cfg, |info| {
        let (d, processor) = mixer::Desk::new(MixerConfig::for_stream(info));
        desk = Some(d);
        Box::new(processor)
    });
    let stream = match stream {
        Ok(s) => s,
        Err(e) => {
            eprintln!("cannot open the audio output: {e}");
            std::process::exit(1);
        }
    };
    let info = stream.info().clone();
    println!("audio: {:?} {} at {} Hz, {} frames, latency {:.1} ms", info.host, info.device, info.sample_rate, info.buffer_frames, info.latency_seconds() * 1000.0);
    let mut platform = match pf::Platform::new() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("cannot open a window: {e}");
            std::process::exit(1);
        }
    };
    let mut app = match mixer::App::open(&mut platform, desk.expect("the desk is made with the stream")) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("cannot open the window: {e}");
            std::process::exit(1);
        }
    };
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
