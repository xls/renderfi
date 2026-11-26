//! The desktop's appearance settings on Linux, for Wayland and X11.
//!
//! The source is the settings portal (`org.freedesktop.portal.Settings` of
//! xdg-desktop-portal, on the session bus). GNOME, KDE and most other
//! desktops provide it. It has:
//!
//! | namespace | key | meaning |
//! |---|---|---|
//! | `org.freedesktop.appearance` | `color-scheme` | 1: dark, 2: light |
//! | `org.freedesktop.appearance` | `accent-color` | red, green, blue from 0 to 1 |
//! | `org.freedesktop.appearance` | `contrast` | 1: more contrast |
//! | `org.freedesktop.appearance` | `reduced-motion` | 1: less motion (new portals) |
//! | `org.gnome.desktop.interface` | `enable-animations` | false: less motion |
//!
//! Without a portal: `GTK_THEME` (`Adwaita:dark`) says dark or light, and
//! the rest stays at the defaults.
//!
//! # Cost
//!
//! Nothing happens until the app asks ([`Watcher::get`]). The first call
//! starts one thread that reads the settings and then sleeps on the bus
//! socket until a setting changes. The first call waits a short time for
//! the first answer; if the portal is slower (it may have to start), the
//! answer arrives later like a change: every window gets a redraw.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use rf_dbus::{Connection, Message, Sender, Value};

use super::WakeImpl;
use super::trace;
use crate::appearance::accent_from_portal;
use crate::{Appearance, ColorScheme};

const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const NS_APPEARANCE: &str = "org.freedesktop.appearance";
const NS_GNOME: &str = "org.gnome.desktop.interface";

/// How long the first [`Watcher::get`] waits for the portal.
const FIRST_ANSWER: Duration = Duration::from_millis(250);
/// How long the watcher thread waits for a reply of the portal.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

/// The settings without a portal.
fn from_env() -> Appearance {
    let theme = std::env::var("GTK_THEME").unwrap_or_default();
    Appearance { scheme: ColorScheme::from_gtk_theme(&theme), ..Appearance::default() }
}

/// Applies one setting of the portal to `a`. Unknown settings change
/// nothing.
fn apply(a: &mut Appearance, namespace: &str, key: &str, value: &Value) {
    let number = || value.as_i64().unwrap_or(0);
    match (namespace, key) {
        (NS_APPEARANCE, "color-scheme") => a.scheme = ColorScheme::from_portal(number() as u32),
        (NS_APPEARANCE, "accent-color") => {
            let rgb: Vec<f64> = value.items().iter().filter_map(Value::as_f64).collect();
            a.accent = <[f64; 3]>::try_from(rgb).ok().and_then(accent_from_portal);
        }
        (NS_APPEARANCE, "contrast") => a.high_contrast = number() == 1,
        (NS_APPEARANCE, "reduced-motion") => a.reduced_motion = number() == 1,
        (NS_GNOME, "enable-animations") => a.reduced_motion = value.as_bool() == Some(false),
        _ => {}
    }
}

/// Applies the answer of `ReadAll` (`a{sa{sv}}`: namespaces of keys).
fn apply_all(a: &mut Appearance, all: &Value) {
    let Value::Dict(_, _, namespaces) = all.unwrap_variant() else { return };
    // GNOME's own key first, so the portal's standard key wins when both
    // say something about motion.
    for wanted in [NS_GNOME, NS_APPEARANCE] {
        for (namespace, keys) in namespaces {
            if namespace.as_str() != Some(wanted) {
                continue;
            }
            if let Value::Dict(_, _, keys) = keys.unwrap_variant() {
                for (key, value) in keys {
                    apply(a, wanted, key.as_str().unwrap_or_default(), value);
                }
            }
        }
    }
}

/// Shared by the UI thread and the watcher thread.
struct State {
    /// The settings, and whether the first read is done.
    value: Mutex<(Appearance, bool)>,
    first_read: Condvar,
    /// The settings changed since the UI thread last looked.
    changed: AtomicBool,
    /// The sending half of the bus connection: closing it ends the thread.
    sender: Mutex<Option<Sender>>,
    /// The `Watcher` is gone: the thread should end.
    closed: AtomicBool,
    wake: Arc<dyn WakeImpl>,
}

impl State {
    /// Stores new settings. After the first read, a change wakes the UI
    /// thread.
    fn publish(&self, appearance: Appearance) {
        let mut value = self.value.lock().unwrap_or_else(|e| e.into_inner());
        let first = !value.1;
        let changed = value.0 != appearance;
        *value = (appearance, true);
        if changed {
            // Set under the lock: `Watcher::get` clears the flag under the
            // same lock when it returns this very value.
            self.changed.store(true, Ordering::Release);
        }
        drop(value);
        if first {
            self.first_read.notify_all();
        }
        if changed {
            trace!("appearance: {appearance:?}");
            self.wake.wake();
        }
    }

    /// The watcher thread: read everything once, then follow the changes.
    fn watch(&self) {
        let mut current = from_env();
        let mut bus = match Connection::session() {
            Ok(bus) => bus,
            Err(e) => {
                trace!("appearance: no session bus ({e}); using GTK_THEME");
                return self.publish(current);
            }
        };
        let namespaces = Value::Array("s".into(), vec![Value::str(NS_APPEARANCE), Value::str(NS_GNOME)]);
        let read_all = Message::call(Some(PORTAL_NAME), PORTAL_PATH, SETTINGS, "ReadAll").with_args(&[namespaces]);
        match bus.call(read_all, CALL_TIMEOUT).and_then(|reply| reply.args()) {
            Ok(args) => {
                if let Some(all) = args.first() {
                    apply_all(&mut current, all);
                }
            }
            Err(e) => {
                trace!("appearance: no settings portal ({e}); using GTK_THEME");
                return self.publish(current);
            }
        }
        self.publish(current);
        if let Err(e) = bus.add_match(&format!("type='signal',interface='{SETTINGS}',member='SettingChanged'")) {
            trace!("appearance: cannot follow changes ({e})");
            return;
        }
        let (sender, mut receiver, _) = bus.split();
        *self.sender.lock().unwrap_or_else(|e| e.into_inner()) = Some(sender);
        if self.closed.load(Ordering::Acquire) {
            return; // dropped while we were setting up
        }
        // Ends with an error when `Watcher` closes the connection.
        while let Ok(message) = receiver.read() {
            if message.member.as_deref() != Some("SettingChanged") || message.interface.as_deref() != Some(SETTINGS) {
                continue;
            }
            // (namespace, key, value)
            if let Ok(args) = message.args()
                && let [namespace, key, value] = &args[..]
            {
                apply(&mut current, namespace.as_str().unwrap_or_default(), key.as_str().unwrap_or_default(), value);
                self.publish(current);
            }
        }
    }
}

/// The appearance settings of a backend. Starts its thread at the first
/// [`Watcher::get`] and stops it when dropped.
pub struct Watcher {
    wake: Arc<dyn WakeImpl>,
    state: OnceLock<Arc<State>>,
}

impl Watcher {
    /// `wake` is the backend's waker: a change makes `wait_events` return,
    /// where the backend calls [`Watcher::take_changed`].
    pub fn new(wake: Arc<dyn WakeImpl>) -> Watcher {
        Watcher { wake, state: OnceLock::new() }
    }

    /// The settings as far as they are known now.
    pub fn get(&self) -> Appearance {
        let state = self.state.get_or_init(|| {
            let state = Arc::new(State {
                value: Mutex::new((from_env(), false)),
                first_read: Condvar::new(),
                changed: AtomicBool::new(false),
                sender: Mutex::new(None),
                closed: AtomicBool::new(false),
                wake: self.wake.clone(),
            });
            let for_thread = state.clone();
            let spawned = std::thread::Builder::new().name("rf-appearance".into()).spawn(move || for_thread.watch());
            // Wait a moment for the first answer (only this one time).
            if spawned.is_ok() {
                let value = state.value.lock().unwrap_or_else(|e| e.into_inner());
                let value = state.first_read.wait_timeout_while(value, FIRST_ANSWER, |v| !v.1);
                // What we have now is what this call returns: not a change.
                state.changed.store(false, Ordering::Release);
                drop(value);
            }
            state
        });
        state.value.lock().unwrap_or_else(|e| e.into_inner()).0
    }

    /// True once after the settings changed: the backend then asks every
    /// window for a redraw.
    pub fn take_changed(&self) -> bool {
        self.state.get().is_some_and(|s| s.changed.swap(false, Ordering::AcqRel))
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let Some(state) = self.state.get() else { return };
        state.closed.store(true, Ordering::Release);
        if let Some(sender) = state.sender.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            sender.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(entries: Vec<(&str, Value)>) -> Value {
        Value::Dict("s".into(), "v".into(), entries.into_iter().map(|(k, v)| (Value::str(k), Value::variant(v))).collect())
    }

    #[test]
    fn single_settings() {
        let mut a = Appearance::default();
        apply(&mut a, NS_APPEARANCE, "color-scheme", &Value::variant(Value::U32(1)));
        assert!(a.is_dark());
        apply(&mut a, NS_APPEARANCE, "color-scheme", &Value::U32(2));
        assert_eq!(a.scheme, ColorScheme::Light);
        let color = Value::Struct(vec![Value::F64(1.0), Value::F64(0.5), Value::F64(0.0)]);
        apply(&mut a, NS_APPEARANCE, "accent-color", &Value::variant(color));
        assert_eq!(a.accent, Some([255, 128, 0]));
        // out of range: no accent color
        let none = Value::Struct(vec![Value::F64(-1.0), Value::F64(0.0), Value::F64(0.0)]);
        apply(&mut a, NS_APPEARANCE, "accent-color", &none);
        assert_eq!(a.accent, None);
        apply(&mut a, NS_APPEARANCE, "contrast", &Value::U32(1));
        assert!(a.high_contrast);
        apply(&mut a, NS_GNOME, "enable-animations", &Value::Bool(false));
        assert!(a.reduced_motion);
        apply(&mut a, NS_APPEARANCE, "reduced-motion", &Value::U32(0));
        assert!(!a.reduced_motion);
        // other settings change nothing
        let before = a;
        apply(&mut a, NS_GNOME, "gtk-theme", &Value::str("Adwaita-dark"));
        apply(&mut a, "org.example", "color-scheme", &Value::U32(1));
        assert_eq!(a, before);
    }

    /// Asks the real settings portal of this desktop and prints the
    /// answer. Not run by default: `cargo test -p rf-platform -- --ignored
    /// --nocapture real_portal`.
    #[test]
    #[ignore]
    fn real_portal() {
        struct NoWake;
        impl WakeImpl for NoWake {
            fn wake(&self) {}
        }
        let watcher = Watcher::new(Arc::new(NoWake));
        println!("appearance: {:?}", watcher.get());
        assert!(!watcher.take_changed());
    }

    #[test]
    fn read_all_answer() {
        let all = Value::Dict(
            "s".into(),
            "a{sv}".into(),
            vec![
                (Value::str(NS_APPEARANCE), dict(vec![("color-scheme", Value::U32(1)), ("reduced-motion", Value::U32(0))])),
                (Value::str(NS_GNOME), dict(vec![("enable-animations", Value::Bool(false)), ("font-name", Value::str("Sans 11"))])),
            ],
        );
        let mut a = Appearance::default();
        apply_all(&mut a, &all);
        assert!(a.is_dark());
        // the portal's own key wins over GNOME's
        assert!(!a.reduced_motion);
        // only GNOME's key
        let all = Value::Dict("s".into(), "a{sv}".into(), vec![(Value::str(NS_GNOME), dict(vec![("enable-animations", Value::Bool(false))]))]);
        let mut a = Appearance::default();
        apply_all(&mut a, &all);
        assert!(a.reduced_motion);
    }
}
