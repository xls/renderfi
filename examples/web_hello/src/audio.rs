//! A probe for sound on the web: rf-audio's Web Audio host plays a quiet
//! 440 Hz tone through the mixer. The browser test `web/tests/audio.mjs`
//! checks that the page's `AudioContext` waits for the first gesture and
//! that the worklet then plays samples that are not silent.
//!
//! It writes one line (the browser's console on the web, stdout
//! natively): `audio host=<host> rate=<Hz> buffer=<frames>
//! latency=<frames>`, or `audio error <text>`.
//!
//!   RF_WEB_NAME=web-audio scripts/build_web.sh web-hello web-audio
//!   cargo run -p web-hello --bin web-audio      # the same in a native window

use renderfi::Ui;
use rf_app::{AppWindow, Flow};
use rf_audio::{Host, Mixer, MixerConfig, Source, Stream, StreamConfig, Wave};
use rf_platform as pf;

const MARKUP: &str = r##"<box style="padding: 20; width: 100%; height: 100%; background-color: #1d1f23; color: #d8dbe0"><text>A tone plays after the first click or key.</text></box>"##;

fn line(text: &str) {
    #[cfg(target_arch = "wasm32")]
    pf::web::log(0, text);
    #[cfg(not(target_arch = "wasm32"))]
    println!("{text}");
}

struct Probe {
    window: Option<AppWindow>,
    sound: Option<(Stream, Mixer)>,
}

fn start_sound() -> Result<(Stream, Mixer), String> {
    let host = Host::new().map_err(|e| e.to_string())?;
    let mut mixer = None;
    let stream = host
        .open_output(&StreamConfig::default(), |info| {
            let (m, processor) = Mixer::new(MixerConfig::for_stream(info));
            mixer = Some(m);
            Box::new(processor)
        })
        .map_err(|e| e.to_string())?;
    let mut mixer = mixer.ok_or("no mixer")?;
    mixer.add_track("tone", Source::tone(Wave::Sine, 440.0, 0.1)).map_err(|e| format!("{e:?}"))?;
    mixer.commit();
    let i = stream.info();
    line(&format!("audio host={:?} rate={} buffer={} latency={}", i.host, i.sample_rate, i.buffer_frames, i.latency_frames));
    Ok((stream, mixer))
}

impl rf_app::App for Probe {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "audio".into(), width: 640, height: 400, fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let mut ui = Ui::new();
        let root = ui.load_markup(MARKUP).expect("markup");
        ui.set_root(root).expect("root");
        self.window = Some(AppWindow::open(platform, &desc, ui, None)?);
        match start_sound() {
            Ok(s) => self.sound = Some(s),
            Err(e) => line(&format!("audio error {e}")),
        }
        Ok(())
    }

    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(window) = &mut self.window else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        window.event(&event);
        Flow::Continue
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        if let Some(window) = &mut self.window {
            window.draw();
        }
        // (frees what the audio side gave back)
        if let Some((_, mixer)) = &mut self.sound {
            mixer.commit();
        }
        Flow::Continue
    }

    fn timeout(&self) -> Option<std::time::Duration> {
        self.window.as_ref()?.timeout()
    }
}

fn main() {
    if let Err(e) = rf_app::run(Probe { window: None, sound: None }) {
        eprintln!("cannot open a window: {e}");
        std::process::exit(1);
    }
}
