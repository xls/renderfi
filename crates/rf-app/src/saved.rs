//! Saved state: where the windows were and how the docks were laid out,
//! kept from one run of the app to the next (what a web app keeps in
//! `localStorage`).
//!
//! [`SavedState`] is a small text file of keys and values in the app's
//! settings folder: `$XDG_CONFIG_HOME/<app>/saved-state.txt` (or
//! `~/.config`) on Linux, `%APPDATA%\<app>\saved-state.txt` on Windows,
//! `~/Library/Application Support/<app>/saved-state.txt` on macOS, and the
//! page's `localStorage` on the web. Windows are kept as a
//! [`WindowPlacement`] under `window.<id>`, dock layouts (the text of
//! `rf_widgets::dock::Dock::save`) under `dock.<key>`; an app may keep
//! its own values too.
//!
//! - **Restore** before a window opens: [`SavedState::restore_window`]
//!   puts the saved size and place into the `WindowDesc`, checked against
//!   the screens there are now ([`WindowPlacement::fit`]: a window never
//!   opens off screen, also when its screen was unplugged), and
//!   [`SavedState::apply_window`] maximizes it or makes it fullscreen
//!   after it opened.
//! - **Remember**: [`SavedState::observe`] with every event of the window
//!   notes a new size, maximized and fullscreen. With
//!   [`SavedState::set_autosave`] the file is written a moment after the
//!   last change (debounced: a drag of a window edge writes once) and at
//!   once when the window is asked to close or the system asks the app to
//!   quit. Without it, call [`SavedState::save`] yourself.
//!
//! Saving costs nothing while nothing changes: [`SavedState::timeout`]
//! is `None` then, so the loop sleeps.

use rf_platform as pf;
use rf_util::time::Instant;
use std::collections::BTreeMap;
use std::time::Duration;

/// The default wait after the last change before the file is written.
pub const AUTOSAVE_DELAY: Duration = Duration::from_secs(1);

/// The least of a window that must be on a screen, in the units of the
/// screen, for a saved place to count as on screen.
const MIN_VISIBLE: u32 = 64;

/// Where a window was and how: what [`SavedState`] keeps per window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowPlacement {
    /// The logical size of the window when it is neither maximized nor
    /// fullscreen (the size it goes back to).
    pub width: u32,
    pub height: u32,
    /// The place, in the units of `rf_platform::Window::position`. `None`
    /// where the window system does not tell (Wayland, the web).
    pub position: Option<(i32, i32)>,
    pub maximized: bool,
    pub fullscreen: bool,
    /// The name of the screen the window was on (`rf_platform::Monitor::name`).
    pub monitor: Option<String>,
}

impl WindowPlacement {
    /// The placement of `window` now. `monitors`: the screens
    /// (`Platform::monitors`), to name the one the window is on.
    pub fn of(window: &pf::Window, monitors: &[pf::Monitor]) -> WindowPlacement {
        let (width, height, _) = window.size();
        let position = window.position();
        let monitor = position.and_then(|(x, y)| monitors.iter().find(|m| m.shows(x, y, 1, 1, 1))).map(|m| m.name.clone());
        WindowPlacement { width, height, position, maximized: window.is_maximized(), fullscreen: window.is_fullscreen(), monitor }
    }

    /// As text: `1280x800 at 100,50 maximized on DP-1`.
    pub fn to_text(&self) -> String {
        let mut out = format!("{}x{}", self.width, self.height);
        if let Some((x, y)) = self.position {
            out += &format!(" at {x},{y}");
        }
        if self.maximized {
            out += " maximized";
        }
        if self.fullscreen {
            out += " fullscreen";
        }
        if let Some(m) = &self.monitor {
            out += &format!(" on {m}");
        }
        out
    }

    /// From [`WindowPlacement::to_text`]. `None` when the text is damaged.
    pub fn parse(text: &str) -> Option<WindowPlacement> {
        let (text, monitor) = match text.split_once(" on ") {
            Some((head, m)) => (head, Some(m.trim().to_string()).filter(|m| !m.is_empty())),
            None => (text, None),
        };
        let mut words = text.split_whitespace();
        let (w, h) = words.next()?.split_once('x')?;
        let mut p = WindowPlacement { width: w.parse().ok().filter(|v| *v > 0)?, height: h.parse().ok().filter(|v| *v > 0)?, monitor, ..Default::default() };
        while let Some(word) = words.next() {
            match word {
                "at" => {
                    let (x, y) = words.next()?.split_once(',')?;
                    p.position = Some((x.parse().ok()?, y.parse().ok()?));
                }
                "maximized" => p.maximized = true,
                "fullscreen" => p.fullscreen = true,
                _ => return None,
            }
        }
        Some(p)
    }

    /// This placement made to fit the screens there are now: no larger
    /// than its screen, and a place where at least a corner of the window
    /// can be grabbed. A place that no screen shows any more (the screen
    /// was unplugged, or another layout of screens) is moved to the middle
    /// of the saved screen when it is still there, else of the main
    /// screen. With no screens known nothing changes.
    pub fn fit(&self, monitors: &[pf::Monitor]) -> WindowPlacement {
        let mut p = self.clone();
        let named = p.monitor.as_deref().and_then(|name| monitors.iter().find(|m| m.name == name));
        let Some(target) = named.or_else(|| monitors.iter().find(|m| m.primary)).or(monitors.first()) else { return p };
        let (lw, lh) = target.logical_size;
        if lw > 0 && lh > 0 {
            (p.width, p.height) = (p.width.clamp(1, lw), p.height.clamp(1, lh));
        }
        let Some((x, y)) = p.position else { return p };
        // the window's size in the units of the screens
        let units = |m: &pf::Monitor, v: u32, logical: u32| if logical == 0 { v } else { (v as f64 * m.width as f64 / logical as f64).round() as u32 };
        let shown = monitors.iter().any(|m| m.shows(x, y, units(m, p.width, m.logical_size.0), units(m, p.height, m.logical_size.0), MIN_VISIBLE));
        if !shown {
            let (w, h) = (units(target, p.width, lw), units(target, p.height, lw));
            p.position = Some((target.x + (target.width.saturating_sub(w) / 2) as i32, target.y + (target.height.saturating_sub(h) / 2) as i32));
            p.monitor = Some(target.name.clone());
        }
        p
    }
}

/// Saved keys and values of an app, written to its settings folder (the
/// web: `localStorage`). See the module text.
pub struct SavedState {
    values: BTreeMap<String, String>,
    store: Store,
    /// Changed since the last save, and when the last change was.
    changed: Option<Instant>,
    autosave: Option<Duration>,
    saves: u64,
    /// The last size and place of each window while it was neither
    /// maximized nor fullscreen.
    normal: BTreeMap<String, Normal>,
}

/// The size and place of a window while it is neither maximized nor
/// fullscreen.
type Normal = ((u32, u32), Option<(i32, i32)>);

enum Store {
    Memory,
    #[cfg(not(target_arch = "wasm32"))]
    File(std::path::PathBuf),
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    Web(String),
}

/// The file name in the app's settings folder.
pub const FILE_NAME: &str = "saved-state.txt";

impl SavedState {
    /// The saved state of app `app_id` (a name for a folder, like the
    /// `app_id` of the window: "my-app"): read now, written by
    /// [`SavedState::save`]. A missing or damaged file gives an empty
    /// state.
    pub fn open(app_id: &str) -> SavedState {
        #[cfg(target_arch = "wasm32")]
        {
            let key = format!("renderfi.saved-state.{app_id}");
            let text = pf::web::storage_get(&key).unwrap_or_default();
            SavedState::from_text(&text, Store::Web(key))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let safe = !app_id.is_empty() && !app_id.contains(['/', '\\']) && app_id != "..";
            match rf_util::paths::config_dir(app_id).filter(|_| safe) {
                Some(dir) => SavedState::at(dir.join(FILE_NAME)),
                None => SavedState::in_memory(),
            }
        }
    }

    /// The saved state in the file `path`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn at(path: impl Into<std::path::PathBuf>) -> SavedState {
        let path = path.into();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        SavedState::from_text(&text, Store::File(path))
    }

    /// A state that only lives in memory (tests, or no settings folder).
    pub fn in_memory() -> SavedState {
        SavedState::from_text("", Store::Memory)
    }

    fn from_text(text: &str, store: Store) -> SavedState {
        let values = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| l.split_once(" = "))
            .map(|(k, v)| (k.trim().to_string(), unescape(v)))
            .collect();
        SavedState { values, store, changed: None, autosave: None, saves: 0, normal: BTreeMap::new() }
    }

    /// All values as the text of the file.
    pub fn to_text(&self) -> String {
        let mut out = String::from("# renderfi saved state: window places and dock layouts\n");
        for (k, v) in &self.values {
            out += &format!("{k} = {}\n", escape(v));
        }
        out
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    /// Set a value. A value that changed counts as a change (see
    /// [`SavedState::set_autosave`]). A key holds no `=` and no line break.
    pub fn set(&mut self, key: &str, value: &str) {
        let key: String = key.chars().filter(|c| *c != '=' && !c.is_control()).collect();
        if self.values.get(&key).map(String::as_str) != Some(value) {
            self.values.insert(key, value.to_string());
            self.changed = Some(Instant::now());
        }
    }

    pub fn remove(&mut self, key: &str) {
        if self.values.remove(key).is_some() {
            self.changed = Some(Instant::now());
        }
    }

    /// The saved placement of window `id`.
    pub fn window(&self, id: &str) -> Option<WindowPlacement> {
        self.get(&format!("window.{id}")).and_then(WindowPlacement::parse)
    }

    pub fn set_window(&mut self, id: &str, placement: &WindowPlacement) {
        self.set(&format!("window.{id}"), &placement.to_text());
    }

    /// Before window `id` opens: its saved size and place into `desc`,
    /// fitted to `monitors` (`Platform::monitors`). Returns the fitted
    /// placement for [`SavedState::apply_window`]; `None` when nothing
    /// was saved (then `desc` keeps its own size).
    pub fn restore_window(&self, id: &str, desc: &mut pf::WindowDesc, monitors: &[pf::Monitor]) -> Option<WindowPlacement> {
        let p = self.window(id)?.fit(monitors);
        (desc.width, desc.height) = (p.width, p.height);
        if p.position.is_some() {
            desc.position = p.position;
        }
        Some(p)
    }

    /// After the window opened: maximize it or make it fullscreen as it
    /// was.
    pub fn apply_window(placement: &WindowPlacement, window: &mut pf::Window) {
        if placement.maximized {
            window.set_maximized(true);
        }
        if placement.fullscreen {
            window.set_fullscreen(true);
        }
    }

    /// Note where window `id` is now. Its normal size and place are kept
    /// while it is maximized or fullscreen.
    pub fn remember_window(&mut self, id: &str, window: &pf::Window, monitors: &[pf::Monitor]) {
        let mut p = WindowPlacement::of(window, monitors);
        if p.maximized || p.fullscreen {
            if let Some(&((w, h), pos)) = self.normal.get(id) {
                (p.width, p.height, p.position) = (w, h, pos);
            } else if let Some(old) = self.window(id) {
                (p.width, p.height, p.position) = (old.width, old.height, old.position);
            }
        } else {
            self.normal.insert(id.to_string(), ((p.width, p.height), p.position));
        }
        self.set_window(id, &p);
    }

    /// The dock layout saved under `key` (for `Dock::restore`).
    pub fn dock(&self, key: &str) -> Option<&str> {
        self.get(&format!("dock.{key}"))
    }

    /// Keep a dock layout (the text of `Dock::save`).
    pub fn set_dock(&mut self, key: &str, layout: &str) {
        self.set(&format!("dock.{key}"), layout);
    }

    /// Write the state by itself: `delay` after the last change (`None`:
    /// never; [`AUTOSAVE_DELAY`] is a good wait), and at once when
    /// [`SavedState::observe`] sees a close request or a quit request.
    pub fn set_autosave(&mut self, delay: Option<Duration>) {
        self.autosave = delay;
    }

    /// Hand every event here, with window `id` and its platform: a new
    /// size, maximized or fullscreen of the window is noted, and with
    /// autosave a close request of the window, a quit request or a freeze
    /// of the app (a system sleep, the browser freezing the page) writes
    /// the state at once. Cheap for all other events (the screens are only
    /// asked for when something is noted).
    pub fn observe(&mut self, id: &str, window: &pf::Window, platform: &pf::Platform, event: &pf::Event) {
        let mine = event.window() == window.id();
        match event {
            pf::Event::Resized { .. } if mine => self.remember_window(id, window, &platform.monitors()),
            pf::Event::CloseRequested { .. } if mine => self.final_save(id, window, platform),
            pf::Event::Lifecycle { change: pf::Lifecycle::QuitRequested | pf::Lifecycle::Freeze, .. } => self.final_save(id, window, platform),
            _ => {}
        }
    }

    fn final_save(&mut self, id: &str, window: &pf::Window, platform: &pf::Platform) {
        // a move without a resize sends no event: note the place now
        self.remember_window(id, window, &platform.monitors());
        if self.autosave.is_some() {
            let _ = self.save();
        }
    }

    /// True when something changed since the last save.
    pub fn is_dirty(&self) -> bool {
        self.changed.is_some()
    }

    /// How long the loop may sleep before the autosave is due; `None`
    /// while nothing waits (an idle app does not wake for it).
    pub fn timeout(&self) -> Option<Duration> {
        self.timeout_at(Instant::now())
    }

    pub fn timeout_at(&self, now: Instant) -> Option<Duration> {
        let (delay, changed) = (self.autosave?, self.changed?);
        Some((changed + delay).saturating_duration_since(now))
    }

    /// Write the state when the autosave is due. Call once per turn of
    /// the loop. True when it wrote.
    pub fn tick(&mut self) -> bool {
        self.tick_at(Instant::now())
    }

    pub fn tick_at(&mut self, now: Instant) -> bool {
        if self.timeout_at(now).is_some_and(|t| t.is_zero()) {
            // (an error is kept for the next change: nothing to do now)
            return self.save().is_ok();
        }
        false
    }

    /// Write the state now (to its file, or `localStorage`).
    pub fn save(&mut self) -> Result<(), String> {
        let text = self.to_text();
        match &self.store {
            Store::Memory => {}
            #[cfg(not(target_arch = "wasm32"))]
            Store::File(path) => write_file(path, &text).map_err(|e| format!("{}: {e}", path.display()))?,
            #[cfg(target_arch = "wasm32")]
            Store::Web(key) => {
                if !pf::web::storage_set(key, &text) {
                    return Err("localStorage is full or turned off".into());
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Store::Web(_) => {}
        }
        self.changed = None;
        self.saves += 1;
        Ok(())
    }

    /// How many times the state was written (for tests).
    pub fn saves(&self) -> u64 {
        self.saves
    }
}

/// Write `text` to `path` through a file next to it, so a crash leaves
/// the old file or the new one, never half of one.
#[cfg(not(target_arch = "wasm32"))]
fn write_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("txt.new");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

fn escape(v: &str) -> String {
    v.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r")
}

fn unescape(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, true) => match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(other) => out.push(other),
                None => {}
            },
            (c, false) => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, x: i32, w: u32, primary: bool) -> pf::Monitor {
        pf::Monitor { name: name.into(), x, y: 0, width: w, height: 1080, logical_size: (w, 1080), scale: 1.0, primary }
    }

    #[test]
    fn placements_round_trip_as_text() {
        let p = WindowPlacement { width: 1280, height: 800, position: Some((-100, 50)), maximized: true, fullscreen: false, monitor: Some("DP 1".into()) };
        assert_eq!(p.to_text(), "1280x800 at -100,50 maximized on DP 1");
        assert_eq!(WindowPlacement::parse(&p.to_text()), Some(p));
        assert_eq!(WindowPlacement::parse("640x480"), Some(WindowPlacement { width: 640, height: 480, ..Default::default() }));
        assert_eq!(WindowPlacement::parse("0x480"), None);
        assert_eq!(WindowPlacement::parse("640x480 at 1"), None);
        assert_eq!(WindowPlacement::parse("640x480 bogus"), None);
    }

    #[test]
    fn a_place_on_a_screen_that_went_away_moves_to_one_that_is_there() {
        let both = [monitor("left", 0, 1920, true), monitor("right", 1920, 2560, false)];
        let p = WindowPlacement { width: 1000, height: 700, position: Some((2400, 100)), monitor: Some("right".into()), ..Default::default() };
        // both screens there: nothing moves
        assert_eq!(p.fit(&both), p);
        // the right screen was unplugged: to the middle of the main screen
        let fitted = p.fit(&both[..1]);
        assert_eq!(fitted.position, Some(((1920 - 1000) / 2, (1080 - 700) / 2)));
        assert_eq!(fitted.monitor.as_deref(), Some("left"));
        // a window larger than the screen that is left gets its size
        let big = WindowPlacement { width: 3000, height: 2000, position: Some((5000, 0)), ..Default::default() };
        let fitted = big.fit(&both[..1]);
        assert_eq!((fitted.width, fitted.height, fitted.position), (1920, 1080, Some((0, 0))));
        // a window mostly off the left edge, with a corner still there, stays
        let edge = WindowPlacement { width: 800, height: 600, position: Some((-700, 10)), ..Default::default() };
        assert_eq!(edge.fit(&both).position, Some((-700, 10)));
        let gone = WindowPlacement { position: Some((-790, 10)), ..edge };
        assert_eq!(gone.fit(&both).position, Some(((1920 - 800) / 2, (1080 - 600) / 2)));
        // no screens known: nothing changes
        assert_eq!(p.fit(&[]), p);
    }

    #[test]
    fn values_round_trip_through_the_file() {
        let dir = std::env::temp_dir().join(format!("rf-saved-{}", std::process::id()));
        let path = dir.join(FILE_NAME);
        let mut s = SavedState::at(&path);
        s.set("dock.main", "row([a] [b,c]@1)");
        s.set("odd", "two\nlines \\ and = signs");
        s.save().unwrap();
        let again = SavedState::at(&path);
        assert_eq!(again.dock("main"), Some("row([a] [b,c]@1)"));
        assert_eq!(again.get("odd"), Some("two\nlines \\ and = signs"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn autosave_waits_for_the_last_change() {
        let mut s = SavedState::in_memory();
        let start = Instant::now();
        assert_eq!(s.timeout(), None, "no autosave: never wakes the loop");
        s.set_autosave(Some(Duration::from_secs(1)));
        s.set("a", "1");
        assert!(s.timeout_at(start).is_some());
        assert!(!s.tick_at(start + Duration::from_millis(500)));
        // another change moves the save later (a drag of a window edge
        // writes once, at the end)
        let later = Instant::now();
        s.set("a", "2");
        assert!(!s.tick_at(later + Duration::from_millis(900)));
        assert!(s.tick_at(later + Duration::from_millis(1100)));
        assert_eq!(s.saves(), 1);
        // the same value again is no change
        s.set("a", "2");
        assert_eq!(s.timeout(), None);
    }
}
