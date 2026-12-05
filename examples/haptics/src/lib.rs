//! Haptics: a button for each kind of tap the system can play
//! ([`rf_platform::Haptic`], `Platform::haptic`; C: `rfPlayHaptic`), and a
//! place to hold down (a long press plays a heavy tap). The line at the top
//! says whether the system played the last one.
//!
//! Feel them on a phone: iOS (`UIFeedbackGenerator`) and Android
//! (`performHapticFeedback`). The simulator and the emulator have no motor:
//! on Android `adb shell dumpsys vibrator_manager` lists what the app
//! played. On a desktop the system plays none (the line says so), and in a
//! browser `navigator.vibrate` plays them where it is there.
//!
//! At the bottom a card leans with the device: CSS `env(device-tilt-x)`
//! and `env(device-tilt-y)` (iOS Core Motion, Android the game rotation
//! vector, the web `deviceorientation`; iOS Safari asks at the first tap).
//! The line under it shows the values. The sensor runs only while the card
//! is there. On a desktop the values stay 0.
//!
//!   scripts/build_android.sh haptics --sim --run
//!   scripts/build_ios.sh haptics --device --run
//!   cargo run --release -p haptics

use renderfi::{Action, Ui};
use rf_app::{AppWindow, Flow};
use rf_platform::{self as pf, Haptic};
use std::time::Duration;

/// Each kind, its name in the markup and what it is for.
pub const KINDS: [(Haptic, &str, &str); 9] = [
    (Haptic::Selection, "selection", "a picker turned, a slider went a step"),
    (Haptic::Light, "light", "something small snapped into place"),
    (Haptic::Medium, "medium", "a medium tap"),
    (Haptic::Heavy, "heavy", "something large landed"),
    (Haptic::Soft, "soft", "a soft, damped tap"),
    (Haptic::Rigid, "rigid", "a hard, short tap"),
    (Haptic::Success, "success", "a task worked"),
    (Haptic::Warning, "warning", "a task needs attention"),
    (Haptic::Error, "error", "a task failed"),
];

const STYLE: &str = r##"
  <style>
    .page { flex-direction: column; gap: 12; padding: 16; padding-top: max(16px, env(safe-area-inset-top));
            width: 100%; height: 100%; overflow: auto; background-color: #17181c; color: #e3e5ea }
    .title { font-size: 22; font-weight: bold }
    .status { color: #9aa0ab }
    .kinds { display: grid; grid-template-columns: repeat(auto-fill, minmax(150px, 1fr)); gap: 10 }
    .kind { flex-direction: column; gap: 2; padding: 12; border-radius: 10; background-color: #262830; cursor: pointer }
    .kind:hover { background-color: #2f323b }
    .kind:active { background-color: #3b3f4a; scale: 0.97 }
    .name { font-weight: bold; text-transform: capitalize }
    .about { font-size: 12; color: #9aa0ab }
    .hold { padding: 24; border-radius: 10; border-width: 2; border-style: dashed; border-color: #4a4f5c;
            align-items: center; color: #9aa0ab }
    .tilt { align-items: center; justify-content: center; height: 140; border-radius: 14; background-color: #2f6fdb;
            transform: perspective(500px) rotateX(env(device-tilt-x)) rotateY(env(device-tilt-y)) }
  </style>"##;

/// The page: the status line, a button per kind, the place to hold.
pub fn markup() -> String {
    let buttons: String = KINDS
        .iter()
        .map(|(_, name, about)| format!(r#"<box class="kind" id="{name}" role="button" on-click="haptic.{name}"><text class="name">{name}</text><text class="about">{about}</text></box>"#))
        .collect();
    format!(
        r#"<box class="page">{STYLE}
  <text class="title">Haptics</text>
  <text class="status" text={{status}}>Tap a kind to feel it.</text>
  <box class="kinds">{buttons}</box>
  <box class="hold" id="hold" on-long-press="haptic.hold"><text>Hold here: a long press plays a heavy tap</text></box>
  <box class="tilt" id="tilt"><text>Tilt the device: the card leans with it</text></box>
  <text class="status" text={{tilt}}>No tilt yet.</text>
</box>"#
    )
}

/// The haptic an action asks for: `haptic.<kind>` of a button, or the long
/// press on the place to hold.
pub fn haptic_of(action: &Action) -> Option<Haptic> {
    let name = action.name.strip_prefix("haptic.")?;
    if name == "hold" {
        return (action.event == "long-press").then_some(Haptic::Heavy);
    }
    KINDS.iter().find(|(_, n, _)| *n == name).map(|(h, _, _)| *h)
}

/// The app (`rf_app::run` runs it on every system; the tests drive it on
/// the headless platform).
#[derive(Default)]
pub struct App {
    pub window: Option<AppWindow>,
    /// The tilt the line under the card shows.
    tilt: Option<[f32; 2]>,
}

impl App {
    /// Play what `actions` ask for, and say on the status line whether the
    /// system played it.
    fn play(&mut self, platform: &pf::Platform, actions: Vec<Action>) {
        let Some(window) = &mut self.window else { return };
        for haptic in actions.iter().filter_map(haptic_of) {
            let played = platform.haptic(haptic);
            let status = if played { format!("Played: {haptic:?}") } else { format!("{haptic:?}: this system has no haptics") };
            window.ui.set_data("status", status);
        }
    }
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "Haptics".into(), width: 520, height: 640, app_id: "renderfi.haptics".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let mut ui = Ui::new();
        let root = ui.load_markup(&markup()).map_err(|e| pf::Error(format!("markup: {e:?}")))?;
        ui.set_root(root).map_err(|e| pf::Error(format!("{e:?}")))?;
        self.window = Some(AppWindow::open(platform, &desc, ui, None)?);
        // the first tap of these kinds comes on time (iOS; elsewhere nothing)
        for kind in [Haptic::Selection, Haptic::Light] {
            platform.prepare_haptic(kind);
        }
        Ok(())
    }

    fn event(&mut self, platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let Some(window) = &mut self.window else { return Flow::Exit };
        if matches!(event, pf::Event::CloseRequested { .. }) {
            return Flow::Exit;
        }
        let actions = window.event(&event);
        self.play(platform, actions);
        Flow::Continue
    }

    fn frame(&mut self, platform: &mut pf::Platform) -> Flow {
        if let Some(window) = &mut self.window {
            window.draw();
            // a long press fires while the finger is held: from the UI's
            // update, not from an input event
            let actions = window.ui.take_actions();
            // the tilt the card reads, as numbers: x grows when the top
            // edge comes toward you, y when the right edge goes away
            let tilt = window.ui.device_tilt();
            if tilt != self.tilt {
                self.tilt = tilt;
                let line = tilt.map_or_else(|| "No tilt (no sensor, or not allowed yet).".to_string(), |[x, y]| format!("Tilt x {x:.1} deg, y {y:.1} deg"));
                window.ui.set_data("tilt", line);
            }
            self.play(platform, actions);
        }
        Flow::Continue
    }

    fn timeout(&self) -> Option<Duration> {
        self.window.as_ref()?.timeout()
    }
}
