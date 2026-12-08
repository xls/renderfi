//! Headless backend: invisible windows for tests. Works on every OS.
//!
//! The only events are the ones the windows queue themselves (first
//! `Resized` + `RedrawRequested`, `request_redraw` and `request_clipboard`)
//! and injected ones.
//!
//! The clipboard and the primary selection are data inside the backend,
//! shared by its windows (never the real ones). IME and drag and drop calls
//! are only recorded (see `Window::ime_state` and `Window::drag_state`);
//! drags into a window are injected (`DragEnter`..., `Platform::inject_drop`).
//!
//! Frames: without a virtual clock every `request_frame` is answered at
//! once (nothing paces a test that does not care). With one
//! (`Platform::set_virtual_clock`), frames follow the rules of a real
//! display, and only `Platform::advance_clock` moves the time: a test says
//! when each display frame happens, and nothing ever sleeps. A
//! [`DisplayTicker`](crate::DisplayTicker) moves it from another thread,
//! like a real display that ticks while the loop sleeps: each tick ends a
//! blocked `wait_events`, with no input event needed.
//! `Platform::set_display_silent` makes that display tell no frames (as a
//! compositor that sends no frame callbacks): the frame clock then gives
//! the frame events by itself, late (see `frame_clock::late_wait`).
//!
//! Popups follow the rules of the real backends, so app tests see them: a
//! popup is not ready (`Window::is_ready`) and gets no first `Resized`
//! until its parent showed a frame (`present` or `frame_presented`), as on
//! Wayland; an injected button press closes the popups it is not in
//! (`popup::popups_to_close`), with `CloseRequested` before the press.
//!
//! A phone: `Platform::inject_safe_area` gives the insets of a notch and a
//! home bar, `Platform::inject_keyboard` the keyboard on the screen
//! (`Window::keyboard_rect`); both send a `Resized` at the same size, as
//! iOS and Android do. `Platform::wakes` counts the wake-ups of
//! `wait_events` by a `Waker`, so a test can turn a loop only when the
//! real one would turn.
//!
//! The app's life: `Event::Lifecycle` is injected like any event (an
//! injected `Online` or `Offline` sets `Platform::online`), and
//! `set_visible` queues `Hidden` and `Shown` as the window systems do.
//! `Platform::inject_system_quit` stands for a log out,
//! `Platform::inject_monitors` for the screens, and
//! `Platform::inject_device_tilt` for a motion sensor. A maximized window
//! takes the size of the main screen.
//!
//! The pointer lock (`Window::set_pointer_lock`) always works and follows
//! the rules of the real backends for injected events: `PointerDelta`
//! only reaches a locked window, `PointerMoved` only one that is not
//! locked, and a lost focus ends the lock with `PointerLockChanged`.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use rf_util::time::Instant;
use std::time::Duration;

use super::clipboard::{Want, answer_from};
use super::frame_clock::DisplayClock;
use super::popup;
use super::{BackendImpl, TickImpl, WakeImpl, WindowImpl};
use crate::{
    Appearance, Backend, CursorIcon, DragAction, DragIcon, DragState, Error, Event, FrameSource, FrameTime, ImeState, Lifecycle, MimeData, Monitor,
    RawHandle, Selection, Subpixel, WindowDesc, WindowId,
};

struct WindowState {
    width: u32,
    height: u32,
    scale: f32,
    /// The stripe layout of the screen the window is "on" (`inject_subpixel`).
    subpixel: Subpixel,
    /// The safe area insets (`inject_safe_area`): top, right, bottom, left.
    safe_area: [f32; 4],
    /// The keyboard on the screen and how it slid (`inject_keyboard`).
    keyboard: Option<[f32; 4]>,
    keyboard_slide: (f32, [f32; 4]),
    /// A `RedrawRequested` for this window is already in the queue.
    redraw_queued: bool,
    last_frame: Option<(Vec<u32>, u32, u32)>,
    ime: ImeState,
    /// The fields a system would have (`set_autofill`), and every step so far.
    autofill: crate::autofill::Sync,
    autofill_log: Vec<crate::autofill::Op>,
    drag: DragState,
    /// The parent of a popup.
    popup_parent: Option<WindowId>,
    /// A frame was shown (`present` or `frame_presented`).
    mapped: bool,
    /// A popup waits for its parent's first frame.
    waiting: bool,
    /// `WindowDesc::position`, or (0, 0).
    position: (i32, i32),
    /// `CloseRequested` was sent by a press outside.
    close_sent: bool,
    /// `Window::set_pointer_lock` is on.
    pointer_locked: bool,
    visible: bool,
    /// `WindowDesc::transparent`, and the material asked for.
    transparent: bool,
    material: crate::Material,
    min_size: Option<(u32, u32)>,
    /// While fullscreen: the size to go back to.
    windowed: Option<(u32, u32)>,
    /// While maximized: the size to go back to.
    normal: Option<(u32, u32)>,
    /// The frame clock, while the backend has a virtual clock.
    clock: Option<DisplayClock>,
}

/// The virtual clock: see `Platform::set_virtual_clock`.
#[derive(Clone, Copy)]
struct VirtualClock {
    /// The real time that stands for the virtual time zero.
    start: Instant,
    /// The virtual time.
    now: Duration,
    interval: Duration,
    /// The display tells no frames (`Platform::set_display_silent`).
    silent: bool,
}

impl VirtualClock {
    fn now(&self) -> Instant {
        self.start + self.now
    }

    /// The clock of a window: display frames at whole intervals from zero.
    fn window_clock(&self) -> DisplayClock {
        let mut c = DisplayClock::new(self.interval, self.source());
        c.feedback(self.start, Some(self.interval), Some(0));
        c
    }

    /// What drives the window clocks: the virtual time, or a display that
    /// tells nothing (the clock's own late frames, in virtual time).
    fn source(&self) -> FrameSource {
        if self.silent { FrameSource::Display } else { FrameSource::Virtual(Duration::ZERO) }
    }

    /// `time` as the app gets it: with its virtual time.
    fn stamp(&self, mut time: FrameTime) -> FrameTime {
        time.source = FrameSource::Virtual(time.present.saturating_duration_since(self.start));
        time
    }
}

/// The size of the one screen of the headless backend (for fullscreen).
pub const SCREEN: (u32, u32) = (1920, 1080);

#[derive(Default)]
struct State {
    events: VecDeque<Event>,
    windows: HashMap<u64, WindowState>,
    clipboard: MimeData,
    primary: MimeData,
    appearance: Appearance,
    /// The materials the pretend OS has (`inject_materials`).
    materials: Vec<crate::Material>,
    /// The window `Window::focus` gave the keyboard to.
    focused: Option<WindowId>,
    virtual_clock: Option<VirtualClock>,
    /// The screens (`inject_monitors`); `None`: the one default screen.
    monitors: Option<Vec<Monitor>>,
    /// The last `Online` or `Offline` that was injected.
    offline: bool,
    /// The calls of `set_preferred_dark` (`Platform::preferred_dark_calls`).
    preferred_dark: Vec<Option<bool>>,
    /// The calls of `Platform::haptic` (`Platform::haptic_calls`).
    haptics: Vec<crate::Haptic>,
    /// What the pretend motion sensor reads (`inject_device_tilt`);
    /// `None`: there is none.
    tilt: Option<[f32; 2]>,
    /// The pretend sensor runs (`set_device_tilt`).
    tilt_on: bool,
}

/// The screen of the headless backend while no test set others.
fn default_monitor() -> Monitor {
    Monitor { name: "headless".into(), x: 0, y: 0, width: SCREEN.0, height: SCREEN.1, logical_size: SCREEN, scale: 1.0, primary: true }
}

impl State {
    /// The first events of a window, the same as a real backend's, so app
    /// loops behave the same.
    fn announce(&mut self, id: WindowId) {
        let Some(w) = self.windows.get_mut(&id.0) else { return };
        w.redraw_queued = true;
        let (width, height, scale) = (w.width, w.height, w.scale);
        self.events.push_back(Event::Resized { window: id, width, height, scale });
        self.events.push_back(Event::RedrawRequested { window: id });
    }

    /// Window `id` showed a frame: popups that wait for it are ready.
    fn mapped(&mut self, id: WindowId) {
        let Some(w) = self.windows.get_mut(&id.0) else { return };
        if std::mem::replace(&mut w.mapped, true) {
            return;
        }
        let mut ready: Vec<u64> = self.windows.iter().filter(|(_, c)| c.waiting && c.popup_parent == Some(id)).map(|(k, _)| *k).collect();
        rf_util::sort::sort(&mut ready);
        for k in ready {
            if let Some(c) = self.windows.get_mut(&k) {
                c.waiting = false;
            }
            self.announce(WindowId(k));
        }
    }

    /// A press in window `pressed`: `CloseRequested` for the popups it is
    /// not in (once each).
    fn close_popups_outside(&mut self, pressed: WindowId) {
        let mut popups: Vec<(WindowId, WindowId)> = self.windows.iter().filter_map(|(k, w)| Some((WindowId(*k), w.popup_parent?))).collect();
        rf_util::sort::sort_by_key(&mut popups, |p| p.0.0);
        for id in popup::popups_to_close(&popups, Some(pressed)) {
            if let Some(w) = self.windows.get_mut(&id.0)
                && !std::mem::replace(&mut w.close_sent, true)
            {
                self.events.push_back(Event::CloseRequested { window: id });
            }
        }
    }

    fn set_pointer_lock(&mut self, id: WindowId, lock: bool) {
        if let Some(w) = self.windows.get_mut(&id.0) {
            w.pointer_locked = lock;
        }
    }

    /// Window `id` showed a frame: its clock waits for the next display frame.
    /// Moves the virtual clock forward: windows that wait for a frame get
    /// their frame events. See `Platform::advance_clock`.
    fn advance(&mut self, by: Duration) {
        let Some(v) = &mut self.virtual_clock else { return };
        v.now += by;
        let v = *v;
        // (in the order of the ids: the same events in every run)
        let mut ids: Vec<u64> = self.windows.keys().copied().collect();
        rf_util::sort::sort(&mut ids);
        for id in ids {
            let frame = self.windows.get_mut(&id).and_then(|w| w.clock.as_mut()).and_then(|c| c.poll(v.now()));
            if let Some(time) = frame {
                self.events.push_back(Event::Frame { window: WindowId(id), time: v.stamp(time) });
            }
        }
    }

    fn presented(&mut self, id: WindowId) {
        if let (Some(v), Some(w)) = (self.virtual_clock, self.windows.get_mut(&id.0))
            && let Some(c) = &mut w.clock
        {
            c.presented(v.now());
        }
    }

    /// Give window `id` a new size (as the window system would) and say so.
    fn resize(&mut self, id: WindowId, width: u32, height: u32) {
        let Some(w) = self.windows.get_mut(&id.0) else { return };
        let (min_w, min_h) = w.min_size.unwrap_or((1, 1));
        let (width, height) = (width.max(min_w), height.max(min_h));
        if (w.width, w.height) == (width, height) {
            return;
        }
        (w.width, w.height) = (width, height);
        // a new size shows at once, as on every real backend: the frame
        // at the new size does not wait for the display's next frame
        if let Some(c) = &mut w.clock {
            c.reset();
        }
        let scale = w.scale;
        self.events.push_back(Event::Resized { window: id, width, height, scale });
    }

    fn selection(&mut self, selection: Selection) -> &mut MimeData {
        match selection {
            Selection::Clipboard => &mut self.clipboard,
            Selection::Primary => &mut self.primary,
        }
    }
}

/// Shared by the backend and its windows (same thread).
type Shared = Rc<RefCell<State>>;

/// Wake flag. A mutex and a condvar are enough here: there is no OS event
/// source to wait on.
#[derive(Default)]
struct WakeFlag {
    woken: Mutex<Woken>,
    cond: Condvar,
}

/// What other threads left for the loop.
#[derive(Default)]
struct Woken {
    /// `Waker::wake` was called.
    woken: bool,
    /// Virtual time from a `DisplayTicker` that the loop has not moved
    /// the clock by yet.
    ticks: Duration,
    /// Times `wait_events` returned for a wake (`Platform::wakes`).
    wakes: u64,
}

impl WakeFlag {
    fn lock(&self) -> std::sync::MutexGuard<'_, Woken> {
        self.woken.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl WakeImpl for WakeFlag {
    fn wake(&self) {
        self.lock().woken = true;
        self.cond.notify_all();
    }
}

impl TickImpl for WakeFlag {
    fn tick(&self, by: Duration) {
        self.lock().ticks += by;
        self.cond.notify_all();
    }
}

pub struct HeadlessBackend {
    state: Shared,
    wake: Arc<WakeFlag>,
}

impl HeadlessBackend {
    pub fn new() -> Self {
        crate::locale::set_headless();
        HeadlessBackend { state: Rc::default(), wake: Arc::default() }
    }

    fn take_events(&mut self) -> Vec<Event> {
        let mut st = self.state.borrow_mut();
        for w in st.windows.values_mut() {
            w.redraw_queued = false;
        }
        st.events.drain(..).collect()
    }
}

impl BackendImpl for HeadlessBackend {
    fn kind(&self) -> Backend {
        Backend::Headless
    }

    fn create_window(&mut self, id: WindowId, desc: &WindowDesc) -> Result<Box<dyn WindowImpl>, Error> {
        let (width, height) = (desc.width.max(1), desc.height.max(1));
        let mut st = self.state.borrow_mut();
        let waiting = match desc.popup {
            Some(p) => match st.windows.get(&p.parent.0) {
                Some(parent) => !parent.mapped,
                None => return Err(Error(format!("popup: the parent window {} is closed", p.parent.0))),
            },
            None => false,
        };
        let clock = st.virtual_clock.map(|v| v.window_clock());
        st.windows.insert(id.0, WindowState {
            width,
            height,
            scale: 1.0,
            subpixel: Subpixel::Unknown,
            safe_area: [0.0; 4],
            keyboard: None,
            keyboard_slide: (0.0, [0.0; 4]),
            redraw_queued: false,
            last_frame: None,
            ime: ImeState::default(),
            autofill: Default::default(),
            autofill_log: Vec::new(),
            drag: DragState::default(),
            popup_parent: desc.popup.map(|p| p.parent),
            mapped: false,
            waiting,
            close_sent: false,
            pointer_locked: false,
            position: desc.position.unwrap_or_default(),
            visible: true,
            transparent: desc.transparent,
            material: desc.material,
            min_size: desc.min_size,
            windowed: None,
            normal: None,
            clock,
        });
        if !waiting {
            st.announce(id);
        }
        Ok(Box::new(HeadlessWindow { state: self.state.clone(), id }))
    }

    fn wait_events(&mut self, timeout: Option<Duration>) -> Vec<Event> {
        let deadline = timeout.map(|t| Instant::now() + t);
        let mut woken = self.wake.lock();
        loop {
            // the display ticked meanwhile (another thread)
            let ticks = std::mem::take(&mut woken.ticks);
            if !ticks.is_zero() {
                self.state.borrow_mut().advance(ticks);
            }
            if !self.state.borrow().events.is_empty() || woken.woken {
                break;
            }
            let wait = match deadline {
                Some(d) => match d.checked_duration_since(Instant::now()) {
                    Some(left) if !left.is_zero() => left,
                    _ => break,
                },
                // Nobody else holds the wake flag, so nothing can ever wake
                // us. Return instead of hanging the test.
                None if Arc::strong_count(&self.wake) == 1 => break,
                None => Duration::from_secs(3600),
            };
            woken = self.wake.cond.wait_timeout(woken, wait).unwrap_or_else(|e| e.into_inner()).0;
        }
        if std::mem::take(&mut woken.woken) {
            woken.wakes += 1;
        }
        drop(woken);
        self.take_events()
    }

    fn inject(&mut self, event: Event) {
        let mut st = self.state.borrow_mut();
        if let Event::Resized { window, width, height, scale } = event
            && let Some(w) = st.windows.get_mut(&window.0)
        {
            (w.width, w.height, w.scale) = (width, height, scale);
            // a new size shows at once, as on the real backends
            w.clock.iter_mut().for_each(DisplayClock::reset);
        }
        if let Event::PointerButton { window, pressed: true, .. } = event {
            st.close_popups_outside(window);
        }
        // the pretend system filled a field in (or the user typed in it)
        if let Event::Autofill { window, field, text, selection } = &event
            && let Some(w) = st.windows.get_mut(&window.0)
            && let Some(slot) = w.autofill.slot_of(*field)
        {
            w.autofill.reported(slot, text, *selection);
        }
        match event {
            Event::Lifecycle { change: Lifecycle::Online, .. } => st.offline = false,
            Event::Lifecycle { change: Lifecycle::Offline, .. } => st.offline = true,
            _ => {}
        }
        // The pointer lock, as the real backends do it.
        let locked = st.windows.get(&event.window().0).is_some_and(|w| w.pointer_locked);
        let mut lock_ended = false;
        match event {
            // no raw motion without a lock, no positions with one
            Event::PointerDelta { .. } if !locked => return,
            Event::PointerMoved { .. } if locked => return,
            // the system took the pointer back
            Event::PointerLockChanged { window, locked: false } => st.set_pointer_lock(window, false),
            // a lost focus ends the lock, and the app is told
            Event::Focused { window, focused: false } if locked => {
                st.set_pointer_lock(window, false);
                lock_ended = true;
            }
            _ => {}
        }
        let window = event.window();
        st.events.push_back(event);
        if lock_ended {
            st.events.push_back(Event::PointerLockChanged { window, locked: false });
        }
    }

    fn set_virtual_clock(&mut self, interval: Duration) {
        let mut st = self.state.borrow_mut();
        let v = VirtualClock { start: Instant::now(), now: Duration::ZERO, interval, silent: false };
        st.virtual_clock = Some(v);
        st.windows.values_mut().for_each(|w| w.clock = Some(v.window_clock()));
    }

    fn set_display_silent(&mut self, silent: bool) {
        let mut st = self.state.borrow_mut();
        let Some(v) = &mut st.virtual_clock else { return };
        v.silent = silent;
        let v = *v;
        st.windows.values_mut().filter_map(|w| w.clock.as_mut()).for_each(|c| c.set_source(v.interval, v.source()));
    }

    fn advance_clock(&mut self, by: Duration) {
        self.state.borrow_mut().advance(by);
    }

    fn display_ticker(&self) -> Option<Arc<dyn TickImpl>> {
        Some(self.wake.clone())
    }

    fn inject_drop(&mut self, window: WindowId, x: f32, y: f32, data: &MimeData) {
        let mut st = self.state.borrow_mut();
        let accepted = st.windows.get(&window.0).and_then(|w| w.drag.accepted.clone());
        let event = match accepted {
            Some((mime, action)) => Event::Drop { window, x, y, action, data: data.get(&mime).cloned() },
            None => Event::DragLeave { window },
        };
        st.events.push_back(event);
    }

    fn waker(&self) -> Arc<dyn WakeImpl> {
        self.wake.clone()
    }

    fn appearance(&self) -> Appearance {
        self.state.borrow().appearance
    }

    fn inject_subpixel(&mut self, window: WindowId, subpixel: Subpixel) {
        let mut st = self.state.borrow_mut();
        let State { windows, events, .. } = &mut *st;
        let Some(w) = windows.get_mut(&window.0) else { return };
        w.subpixel = subpixel;
        if !w.redraw_queued {
            w.redraw_queued = true;
            events.push_back(Event::RedrawRequested { window });
        }
    }

    fn inject_safe_area(&mut self, window: WindowId, insets: [f32; 4]) {
        let mut st = self.state.borrow_mut();
        let State { windows, events, .. } = &mut *st;
        let Some(w) = windows.get_mut(&window.0) else { return };
        if w.safe_area == insets {
            return;
        }
        w.safe_area = insets;
        // as on iOS and Android: a `Resized` at the same size says it
        events.push_back(Event::Resized { window, width: w.width, height: w.height, scale: w.scale });
    }

    fn inject_keyboard(&mut self, window: WindowId, rect: Option<[f32; 4]>, slide: (f32, [f32; 4])) {
        let mut st = self.state.borrow_mut();
        let State { windows, events, .. } = &mut *st;
        let Some(w) = windows.get_mut(&window.0) else { return };
        if w.keyboard == rect {
            return;
        }
        w.keyboard = rect;
        w.keyboard_slide = slide;
        // as on iOS: a `Resized` at the same size says it
        events.push_back(Event::Resized { window, width: w.width, height: w.height, scale: w.scale });
    }

    fn wakes(&self) -> u64 {
        self.wake.lock().wakes
    }

    fn set_preferred_dark(&mut self, dark: Option<bool>) {
        self.state.borrow_mut().preferred_dark.push(dark);
    }

    fn preferred_dark_calls(&self) -> Vec<Option<bool>> {
        self.state.borrow().preferred_dark.clone()
    }

    /// Records the call; a test reads it with `Platform::haptic_calls`.
    fn haptic(&self, haptic: crate::Haptic) -> bool {
        self.state.borrow_mut().haptics.push(haptic);
        true
    }

    fn has_haptics(&self) -> bool {
        true
    }

    fn haptic_calls(&self) -> Vec<crate::Haptic> {
        self.state.borrow().haptics.clone()
    }

    fn monitors(&self) -> Vec<Monitor> {
        self.state.borrow().monitors.clone().unwrap_or_else(|| vec![default_monitor()])
    }

    /// The pretend sensor: on while asked, when there is one.
    fn set_device_tilt(&mut self, on: bool) -> bool {
        let mut st = self.state.borrow_mut();
        st.tilt_on = on && st.tilt.is_some();
        st.tilt.is_some()
    }

    fn device_tilt(&self) -> Option<[f32; 2]> {
        let st = self.state.borrow();
        st.tilt.filter(|_| st.tilt_on)
    }

    fn device_tilt_running(&self) -> bool {
        self.state.borrow().tilt_on
    }

    /// A new reading wakes the loop while the sensor runs, as a real one does.
    fn inject_device_tilt(&mut self, tilt: Option<[f32; 2]>) {
        // (inject the sensor before a window wants it: a sensor that
        // appears later does not start by itself)
        let mut st = self.state.borrow_mut();
        st.tilt = tilt;
        if tilt.is_none() {
            st.tilt_on = false;
        }
        let running = st.tilt_on;
        drop(st);
        if running {
            self.wake.wake();
        }
    }

    fn inject_monitors(&mut self, monitors: Vec<Monitor>) {
        self.state.borrow_mut().monitors = Some(monitors);
    }

    fn online(&self) -> bool {
        !self.state.borrow().offline
    }

    fn inject_materials(&mut self, has: &[crate::Material]) {
        self.state.borrow_mut().materials = has.to_vec();
    }

    fn inject_appearance(&mut self, appearance: Appearance) {
        let mut st = self.state.borrow_mut();
        st.appearance = appearance;
        // Like a real backend: every window gets a redraw.
        let State { windows, events, .. } = &mut *st;
        let mut ids: Vec<u64> = windows.keys().copied().collect();
        rf_util::sort::sort(&mut ids);
        for id in ids {
            let w = windows.get_mut(&id).unwrap();
            if !w.redraw_queued {
                w.redraw_queued = true;
                events.push_back(Event::RedrawRequested { window: WindowId(id) });
            }
        }
    }
}

struct HeadlessWindow {
    state: Shared,
    id: WindowId,
}

impl WindowImpl for HeadlessWindow {
    fn id(&self) -> WindowId {
        self.id
    }

    fn size(&self) -> (u32, u32, f32) {
        let st = self.state.borrow();
        st.windows.get(&self.id.0).map_or((1, 1, 1.0), |w| (w.width, w.height, w.scale))
    }

    fn subpixel(&self) -> Subpixel {
        self.state.borrow().windows.get(&self.id.0).map_or(Subpixel::Unknown, |w| w.subpixel)
    }

    fn safe_area(&self) -> [f32; 4] {
        self.state.borrow().windows.get(&self.id.0).map_or([0.0; 4], |w| w.safe_area)
    }

    fn keyboard_rect(&self) -> Option<[f32; 4]> {
        self.state.borrow().windows.get(&self.id.0).and_then(|w| w.keyboard)
    }

    fn keyboard_slide(&self) -> (f32, [f32; 4]) {
        self.state.borrow().windows.get(&self.id.0).map_or((0.0, [0.0; 4]), |w| w.keyboard_slide)
    }

    fn position(&self) -> Option<(i32, i32)> {
        self.state.borrow().windows.get(&self.id.0).map(|w| w.position)
    }

    fn set_title(&mut self, _title: &str) {}

    fn transparent(&self) -> bool {
        self.state.borrow().windows.get(&self.id.0).is_some_and(|w| w.transparent)
    }

    fn set_material(&mut self, material: crate::Material) {
        if let Some(w) = self.state.borrow_mut().windows.get_mut(&self.id.0) {
            w.material = material;
        }
    }

    fn material(&self) -> crate::Material {
        let st = self.state.borrow();
        // like a real window system: the closest material it has, and none
        // for a window that is not transparent
        st.windows.get(&self.id.0).filter(|w| w.transparent).map_or(crate::Material::None, |w| w.material.closest(&st.materials))
    }

    fn set_size(&mut self, width: u32, height: u32) {
        let mut st = self.state.borrow_mut();
        match st.windows.get_mut(&self.id.0) {
            // a fullscreen window keeps the screen's size: the new one is for later
            Some(w) if w.windowed.is_some() => w.windowed = Some((width, height)),
            Some(_) => st.resize(self.id, width, height),
            None => {}
        }
    }

    fn set_min_size(&mut self, size: Option<(u32, u32)>) {
        let mut st = self.state.borrow_mut();
        let Some(w) = st.windows.get_mut(&self.id.0) else { return };
        w.min_size = size;
        let (width, height) = (w.width, w.height);
        st.resize(self.id, width, height);
    }

    fn set_position(&mut self, x: i32, y: i32) {
        if let Some(w) = self.state.borrow_mut().windows.get_mut(&self.id.0) {
            w.position = (x, y);
        }
    }

    fn set_visible(&mut self, visible: bool) {
        let mut st = self.state.borrow_mut();
        let Some(w) = st.windows.get_mut(&self.id.0) else { return };
        if std::mem::replace(&mut w.visible, visible) != visible {
            // as the window systems do: a hidden window cannot be seen
            let change = if visible { Lifecycle::Shown } else { Lifecycle::Hidden };
            st.events.push_back(Event::Lifecycle { window: self.id, change });
        }
    }

    fn is_visible(&self) -> bool {
        self.state.borrow().windows.get(&self.id.0).is_some_and(|w| w.visible)
    }

    fn focus(&mut self) {
        let mut st = self.state.borrow_mut();
        if st.focused == Some(self.id) || !st.windows.contains_key(&self.id.0) {
            return;
        }
        if let Some(old) = st.focused.replace(self.id) {
            st.events.push_back(Event::Focused { window: old, focused: false });
        }
        st.events.push_back(Event::Focused { window: self.id, focused: true });
    }

    fn set_fullscreen(&mut self, fullscreen: bool) {
        let mut st = self.state.borrow_mut();
        let Some(w) = st.windows.get_mut(&self.id.0) else { return };
        let to = match (fullscreen, w.windowed) {
            (true, None) => {
                w.windowed = Some((w.width, w.height));
                SCREEN
            }
            (false, Some(size)) => {
                w.windowed = None;
                size
            }
            _ => return,
        };
        st.resize(self.id, to.0, to.1);
    }

    fn is_fullscreen(&self) -> bool {
        self.state.borrow().windows.get(&self.id.0).is_some_and(|w| w.windowed.is_some())
    }

    fn set_maximized(&mut self, maximized: bool) {
        let mut st = self.state.borrow_mut();
        let screen = st.monitors.as_ref().and_then(|m| m.iter().find(|m| m.primary).or(m.first()).map(|m| m.logical_size)).unwrap_or(SCREEN);
        let Some(w) = st.windows.get_mut(&self.id.0) else { return };
        let to = match (maximized, w.normal) {
            (true, None) => {
                w.normal = Some((w.width, w.height));
                screen
            }
            (false, Some(size)) => {
                w.normal = None;
                size
            }
            _ => return,
        };
        if w.windowed.is_some() {
            // a fullscreen window keeps the screen's size; maximized is for later
            return;
        }
        st.resize(self.id, to.0, to.1);
    }

    fn is_maximized(&self) -> bool {
        self.state.borrow().windows.get(&self.id.0).is_some_and(|w| w.normal.is_some())
    }

    fn set_cursor(&mut self, _cursor: CursorIcon) {}

    fn set_pointer_lock(&mut self, lock: bool) -> bool {
        self.state.borrow_mut().set_pointer_lock(self.id, lock);
        self.pointer_locked()
    }

    fn pointer_locked(&self) -> bool {
        self.state.borrow().windows.get(&self.id.0).is_some_and(|w| w.pointer_locked)
    }

    fn request_redraw(&mut self) {
        let mut st = self.state.borrow_mut();
        let Some(w) = st.windows.get_mut(&self.id.0) else { return };
        if !w.redraw_queued {
            w.redraw_queued = true;
            st.events.push_back(Event::RedrawRequested { window: self.id });
        }
    }

    fn request_frame(&mut self) -> Option<FrameTime> {
        let mut st = self.state.borrow_mut();
        let Some(v) = st.virtual_clock else { return Some(FrameTime::unpaced()) };
        let clock = st.windows.get_mut(&self.id.0)?.clock.as_mut()?;
        clock.request(v.now()).map(|t| v.stamp(t))
    }

    fn will_present(&mut self, _width: u32, _height: u32) {
        self.state.borrow_mut().presented(self.id);
    }

    fn frame_interval(&self) -> Duration {
        self.state.borrow().virtual_clock.map_or(super::frame_clock::DEFAULT_FRAME_INTERVAL, |v| v.interval)
    }

    fn present(&mut self, pixels: &[u32], width: u32, height: u32, stride: u32) -> Result<(), Error> {
        if !self.ready() {
            return Ok(()); // as on Wayland: dropped until the popup is ready
        }
        let (w, h, stride) = (width as usize, height as usize, stride as usize);
        let mut frame = Vec::with_capacity(w * h);
        for row in 0..h {
            frame.extend_from_slice(&pixels[row * stride..row * stride + w]);
        }
        let mut st = self.state.borrow_mut();
        if let Some(win) = st.windows.get_mut(&self.id.0) {
            win.last_frame = Some((frame, width, height));
        }
        st.presented(self.id);
        st.mapped(self.id);
        Ok(())
    }

    fn raw_handle(&self) -> RawHandle {
        RawHandle::Headless
    }

    fn ready(&self) -> bool {
        self.state.borrow().windows.get(&self.id.0).is_some_and(|w| !w.waiting)
    }

    fn presented(&mut self, _at: Instant) {
        if self.ready() {
            let mut st = self.state.borrow_mut();
            st.presented(self.id);
            st.mapped(self.id);
        }
    }

    fn last_frame(&self) -> Option<(Vec<u32>, u32, u32)> {
        self.state.borrow().windows.get(&self.id.0).and_then(|w| w.last_frame.clone())
    }

    fn set_selection(&mut self, selection: Selection, data: MimeData) {
        *self.state.borrow_mut().selection(selection) = data;
    }

    fn request_selection(&mut self, selection: Selection, want: Want) {
        let mut st = self.state.borrow_mut();
        let event = answer_from(st.selection(selection), self.id, selection, &want);
        st.events.push_back(event);
    }

    fn accept_drop(&mut self, mime: Option<&str>, action: DragAction) {
        if let Some(w) = self.state.borrow_mut().windows.get_mut(&self.id.0) {
            w.drag.accepted = mime.map(|m| (m.to_string(), action));
        }
    }

    fn start_drag(&mut self, data: MimeData, actions: &[DragAction], _icon: Option<&DragIcon>) {
        if let Some(w) = self.state.borrow_mut().windows.get_mut(&self.id.0) {
            w.drag.started = Some((data, actions.to_vec()));
        }
    }

    fn drag_state(&self) -> Option<DragState> {
        self.state.borrow().windows.get(&self.id.0).map(|w| w.drag.clone())
    }

    fn set_ime_allowed(&mut self, allowed: bool) {
        if let Some(w) = self.state.borrow_mut().windows.get_mut(&self.id.0) {
            w.ime.allowed = allowed;
        }
    }

    fn reset_ime(&mut self) {
        if let Some(w) = self.state.borrow_mut().windows.get_mut(&self.id.0) {
            w.ime.resets += 1;
        }
    }

    fn set_ime_cursor_area(&mut self, x: f32, y: f32, width: f32, height: f32) {
        if let Some(w) = self.state.borrow_mut().windows.get_mut(&self.id.0) {
            w.ime.cursor_area = Some((x, y, width, height));
        }
    }

    fn ime_state(&self) -> Option<ImeState> {
        self.state.borrow().windows.get(&self.id.0).map(|w| w.ime)
    }

    fn takes_autofill(&self) -> bool {
        true
    }

    /// Recorded: every field with a field name gets a field of the
    /// pretend system.
    fn set_autofill(&mut self, state: &rf_util::autofill::FormState) {
        if let Some(w) = self.state.borrow_mut().windows.get_mut(&self.id.0) {
            let ops = w.autofill.update(state, |_| true);
            w.autofill_log.extend(ops);
        }
    }

    fn autofill_log(&self) -> Option<Vec<crate::autofill::Op>> {
        self.state.borrow().windows.get(&self.id.0).map(|w| w.autofill_log.clone())
    }
}

impl Drop for HeadlessWindow {
    fn drop(&mut self) {
        let mut st = self.state.borrow_mut();
        st.windows.remove(&self.id.0);
        if st.focused == Some(self.id) {
            st.focused = None;
        }
        // Events of a closed window are of no use to anybody.
        let id = self.id;
        st.events.retain(|e| e.window() != id);
    }
}

#[cfg(test)]
mod tests {
    use crate::*;
    use rf_util::time::Instant;
    use std::time::Duration;

    fn open(p: &mut Platform, w: u32, h: u32) -> Window {
        p.create_window(&WindowDesc { width: w, height: h, ..WindowDesc::default() }).unwrap()
    }

    /// The frame events in `events`.
    fn frames(events: &[Event]) -> Vec<FrameTime> {
        events.iter().filter_map(|e| if let Event::Frame { time, .. } = e { Some(*time) } else { None }).collect()
    }

    #[test]
    fn without_a_virtual_clock_frames_are_not_paced() {
        let mut p = Platform::headless();
        let mut w = open(&mut p, 320, 200);
        p.wait_events(None);
        for _ in 0..3 {
            let t = w.request_frame().expect("at once");
            assert_eq!(t.source, FrameSource::Unpaced);
            w.frame_presented();
        }
        assert!(p.wait_events(None).is_empty(), "no frame events");
    }

    #[test]
    fn the_virtual_clock_gives_one_frame_per_display_frame() {
        let i = Duration::from_millis(10);
        let virt = |t: FrameTime| match t.source {
            FrameSource::Virtual(at) => at,
            other => panic!("not virtual: {other:?}"),
        };
        let mut p = Platform::headless();
        let mut w = open(&mut p, 320, 200);
        p.set_virtual_clock(i);
        p.wait_events(None);
        assert_eq!(w.frame_interval(), i);
        // nothing asked: time passes without events (an idle app is never woken)
        p.advance_clock(i * 20);
        assert!(p.wait_events(None).is_empty());
        // the first frame after a pause comes at once, for the next display frame
        let first = w.request_frame().expect("no frame is on its way");
        assert_eq!((virt(first), first.seq, first.interval), (i * 21, 21, i));
        w.frame_presented();
        // the next one waits for the display
        assert!(w.request_frame().is_none());
        assert!(w.request_frame().is_none(), "asking twice changes nothing");
        p.advance_clock(i / 2);
        assert!(frames(&p.wait_events(None)).is_empty(), "the display frame has not come yet");
        p.advance_clock(i / 2);
        let next = frames(&p.wait_events(None));
        assert_eq!(next.len(), 1);
        assert_eq!((virt(next[0]), next[0].seq), (i * 22, 22));
        // the frame time is a real time too: the same distance apart
        assert_eq!(next[0].present - first.present, i);
        // one request, one event
        p.advance_clock(i * 3);
        assert!(frames(&p.wait_events(None)).is_empty());
    }

    /// The bug "the frame rate follows the mouse": the display's frame
    /// must end the loop's wait by itself. Here the display ticks on
    /// another thread while the loop sleeps with no timeout, and no input
    /// event ever comes.
    #[test]
    fn display_frames_wake_the_loop_without_input() {
        let i = Duration::from_millis(10);
        let mut p = Platform::headless();
        let mut w = open(&mut p, 320, 200);
        p.set_virtual_clock(i);
        p.wait_events(None);
        let ticker = p.display_ticker().expect("the headless backend has a display");
        let (ready, asked) = std::sync::mpsc::channel::<()>();
        let display = std::thread::spawn(move || {
            // one display frame each time the loop waits for one
            while asked.recv().is_ok() {
                std::thread::sleep(Duration::from_millis(2)); // (the loop is asleep by now)
                ticker.tick(i);
            }
        });
        // An animation that a timer started: the loop's timeout ran out,
        // with no event, and the app draws its first frame at once.
        assert!(p.wait_events(Some(Duration::from_millis(1))).is_empty(), "only the timeout");
        assert!(w.request_frame().is_some(), "the first frame never waits");
        w.frame_presented();
        let mut seq = None;
        for n in 0..5 {
            assert!(w.request_frame().is_none(), "frame {n} waits for the display");
            ready.send(()).unwrap();
            let events = p.wait_events(None);
            let got = frames(&events);
            assert_eq!((got.len(), events.len()), (1, 1), "frame {n}: one frame event and nothing else: {events:?}");
            if let Some(last) = seq {
                assert_eq!(got[0].seq, last + 1, "one display frame apart");
            }
            seq = Some(got[0].seq);
            w.frame_presented();
        }
        // The animation ends. The last frame was the request for one more
        // (the request comes first): that frame event comes, the app
        // draws nothing for it, and then nothing is asked.
        ready.send(()).unwrap();
        assert_eq!(frames(&p.wait_events(None)).len(), 1, "the frame that the last frame asked for");
        ready.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(10));
        assert!(p.wait_events(Some(Duration::from_millis(1))).is_empty(), "nobody asked: no frame event");
        // Another thread (a download, a worker) wakes the loop; the app
        // asks for a frame and gets it at once (nothing is on its way).
        let waker = p.waker();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(2));
            waker.wake();
        });
        assert!(p.wait_events(None).is_empty(), "woken, with no event");
        assert!(w.request_frame().is_some(), "a frame at once after the wake-up");
        drop(ready);
        display.join().unwrap();
    }

    /// The bug "animations at half the display rate" (macOS): the app's
    /// request for the next frame came after the next display frame, that
    /// display frame found nobody waiting, and the frame after it was the
    /// next one served. A frame shown during a run now is the request for
    /// the next display frame, so every display frame gives a frame event,
    /// however late the app asks. A request that comes just after a
    /// display frame (the grace) is answered at once. An idle app gets no
    /// frame events.
    #[test]
    fn an_animation_gets_a_frame_event_at_every_display_frame() {
        let i = Duration::from_millis(10);
        let mut p = Platform::headless();
        let mut w = open(&mut p, 320, 200);
        p.set_virtual_clock(i);
        p.wait_events(None);
        // The display ticks on another thread at a steady pace while the
        // loop sleeps, with no timeout and no input; the app's work is a
        // small part of a display frame.
        let ticker = p.display_ticker().expect("the headless backend has a display");
        let (ready, asked) = std::sync::mpsc::channel::<()>();
        let display = std::thread::spawn(move || {
            while asked.recv().is_ok() {
                std::thread::sleep(Duration::from_millis(1)); // (the loop is asleep by now)
                ticker.tick(i);
            }
        });
        // the first frame of the animation, at once, and the request for the next
        assert!(w.request_frame().is_some());
        w.frame_presented();
        assert!(w.request_frame().is_none());
        let ticks = 30;
        let mut served = 0;
        for _ in 0..ticks {
            ready.send(()).unwrap();
            // (a time limit: a display frame that serves nothing must not hang the test)
            let got = frames(&p.wait_events(Some(Duration::from_millis(500))));
            assert!(got.len() <= 1, "never a burst: {got:?}");
            if got.len() == 1 {
                served += 1;
                // the app draws and shows its frame; it asks for the next
                // one only in its next turn, after the next display frame
                w.frame_presented();
            }
        }
        assert_eq!(served, ticks, "one frame per display frame, not every other one");
        // The app is slow with one frame: the display frame passes before
        // it is shown, and its request comes just after. The grace covers
        // it: it is answered at once, for the display frame that started.
        ready.send(()).unwrap();
        assert_eq!(frames(&p.wait_events(None)).len(), 1);
        ready.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        assert!(frames(&p.wait_events(Some(Duration::from_millis(1)))).is_empty(), "nothing was shown or asked");
        assert!(w.request_frame().is_some(), "the late request is answered at once");
        w.frame_presented();
        // the run goes on
        ready.send(()).unwrap();
        assert_eq!(frames(&p.wait_events(None)).len(), 1);
        // Idle: the app takes the last frame event and shows nothing.
        // Display frames pass and none is served.
        for n in 0..10 {
            ready.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(3));
            assert!(frames(&p.wait_events(Some(Duration::from_millis(1)))).is_empty(), "idle display frame {n}: no frame event");
        }
        drop(ready);
        display.join().unwrap();
    }

    #[test]
    fn missed_display_frames_give_one_frame_event() {
        let i = Duration::from_millis(10);
        let mut p = Platform::headless();
        let mut w = open(&mut p, 320, 200);
        p.set_virtual_clock(i);
        p.wait_events(None);
        let first = w.request_frame().unwrap();
        w.present(&[0; 4], 2, 2, 2).unwrap();
        assert!(w.request_frame().is_none());
        // the app (or the display) was stuck for seven display frames
        p.advance_clock(i * 7);
        let got = frames(&p.wait_events(None));
        assert_eq!(got.len(), 1, "one frame, not seven: {got:?}");
        assert_eq!(got[0].seq - first.seq, 7, "the count says how many passed");
        assert_eq!(got[0].present - first.present, i * 7);
        // a resize shows at once
        w.frame_presented();
        p.inject(Event::Resized { window: w.id(), width: 100, height: 100, scale: 1.0 });
        assert!(w.request_frame().is_some());
    }

    #[test]
    fn each_window_has_its_own_virtual_frames() {
        let i = Duration::from_millis(10);
        let mut p = Platform::headless();
        p.set_virtual_clock(i);
        let (mut a, mut b) = (open(&mut p, 10, 10), open(&mut p, 10, 10));
        p.wait_events(None);
        a.request_frame().unwrap();
        a.frame_presented();
        assert!(a.request_frame().is_none());
        // b never showed a frame: it is not held back by a
        assert!(b.request_frame().is_some());
        p.advance_clock(i);
        let events = p.wait_events(None);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], Event::Frame { window, .. } if window == a.id()));
    }

    #[test]
    fn a_transparent_window_gets_the_closest_material_the_system_has() {
        use crate::{Material, Platform, WindowDesc};
        let mut p = Platform::headless();
        let mut plain = p.create_window(&WindowDesc { material: Material::Blur, ..Default::default() }).unwrap();
        let mut glass = p.create_window(&WindowDesc { transparent: true, material: Material::Mica, ..Default::default() }).unwrap();
        assert!(!plain.is_transparent() && glass.is_transparent());
        // a system without materials gives none
        assert_eq!((plain.material(), glass.material()), (Material::None, Material::None));
        // a compositor that can blur gives its blur for every material
        p.inject_materials(&[Material::Blur]);
        assert_eq!((plain.material(), glass.material()), (Material::None, Material::Blur));
        // Windows 11: the one asked for
        p.inject_materials(&[Material::Acrylic, Material::Mica]);
        assert_eq!(glass.material(), Material::Mica);
        glass.set_material(Material::Vibrancy);
        assert_eq!(glass.material(), Material::Acrylic);
        glass.set_material(Material::None);
        plain.set_material(Material::Mica);
        assert_eq!((plain.material(), glass.material()), (Material::None, Material::None), "a window that is not transparent shows none");
    }

    #[test]
    fn first_events_are_resize_and_redraw() {
        let mut p = Platform::headless();
        assert_eq!(p.backend(), Backend::Headless);
        let w = open(&mut p, 320, 200);
        let id = w.id();
        assert_eq!(w.size(), (320, 200, 1.0));
        assert_eq!(w.physical_size(), (320, 200));
        assert!(matches!(w.raw_handle(), RawHandle::Headless));
        // no handle for other processes (file dialogs get no parent)
        assert_eq!(w.export_handle(), None);
        assert_eq!(
            p.wait_events(None),
            vec![
                Event::Resized { window: id, width: 320, height: 200, scale: 1.0 },
                Event::RedrawRequested { window: id }
            ]
        );
        // Nothing left, and no waker exists: must return at once, not hang.
        assert!(p.wait_events(None).is_empty());
    }

    #[test]
    fn window_ids_are_unique() {
        let mut p = Platform::headless();
        let a = open(&mut p, 10, 10);
        let b = open(&mut p, 10, 10);
        assert_ne!(a.id(), b.id());
    }

    #[test]
    fn inject_returns_events_in_order() {
        let mut p = Platform::headless();
        let w = open(&mut p, 100, 100);
        let id = w.id();
        p.wait_events(Some(Duration::ZERO));
        let key = Event::Key { window: id, key: Key::Char('a'), pressed: true, repeat: false, mods: Modifiers::default() };
        let text = Event::Text { window: id, text: "a".into() };
        p.inject(key.clone());
        p.inject(text.clone());
        assert_eq!(p.wait_events(Some(Duration::from_secs(5))), vec![key, text]);
    }

    #[test]
    fn injected_resize_changes_the_window() {
        let mut p = Platform::headless();
        let w = open(&mut p, 100, 100);
        p.inject(Event::Resized { window: w.id(), width: 201, height: 99, scale: 1.5 });
        assert_eq!(w.size(), (201, 99, 1.5));
        assert_eq!(w.scale(), 1.5);
        assert_eq!(w.physical_size(), (302, 149));
    }

    #[test]
    fn redraw_requests_are_coalesced() {
        let mut p = Platform::headless();
        let mut w = open(&mut p, 100, 100);
        let id = w.id();
        // The first redraw is already queued by create_window.
        w.request_redraw();
        assert_eq!(p.wait_events(None).iter().filter(|e| matches!(e, Event::RedrawRequested { .. })).count(), 1);
        w.request_redraw();
        w.request_redraw();
        assert_eq!(p.wait_events(None), vec![Event::RedrawRequested { window: id }]);
        assert!(p.wait_events(Some(Duration::ZERO)).is_empty());
    }

    #[test]
    fn present_keeps_the_last_frame_without_stride_padding() {
        let mut p = Platform::headless();
        let mut w = open(&mut p, 2, 2);
        assert!(w.last_frame().is_none());
        // 2x2 with stride 3: the third pixel of each row is padding.
        w.present(&[1, 2, 99, 3, 4, 99], 2, 2, 3).unwrap();
        assert_eq!(w.last_frame(), Some((vec![1, 2, 3, 4], 2, 2)));
        w.present(&[7, 8, 9, 10], 2, 2, 2).unwrap();
        assert_eq!(w.last_frame(), Some((vec![7, 8, 9, 10], 2, 2)));
        assert!(w.present(&[1, 2, 3], 2, 2, 2).is_err());
        assert!(w.present(&[], 0, 0, 0).is_err());
    }

    #[test]
    fn timeout_expires_when_idle() {
        let mut p = Platform::headless();
        let _w = open(&mut p, 10, 10);
        p.wait_events(None);
        let t = Instant::now();
        assert!(p.wait_events(Some(Duration::from_millis(30))).is_empty());
        assert!(t.elapsed() >= Duration::from_millis(25));
    }

    #[test]
    fn waker_wakes_from_another_thread() {
        let mut p = Platform::headless();
        let waker = p.waker();
        let t = Instant::now();
        let th = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            waker.wake();
        });
        assert!(p.wait_events(None).is_empty());
        assert!(t.elapsed() < Duration::from_secs(30));
        th.join().unwrap();
        // A wake before the wait is not lost.
        p.waker().wake();
        assert!(p.wait_events(Some(Duration::from_secs(60))).is_empty());
    }

    #[test]
    fn clipboard_round_trip() {
        let mut p = Platform::headless();
        let mut a = open(&mut p, 10, 10);
        let mut b = open(&mut p, 10, 10);
        p.wait_events(None);
        // Empty at first.
        a.request_clipboard();
        assert_eq!(p.wait_events(None), vec![Event::Clipboard { window: a.id(), text: None }]);
        // Shared by all windows of the backend; the last copy wins.
        a.set_clipboard("first");
        a.set_clipboard("héllo ✓");
        b.request_clipboard();
        a.request_clipboard();
        assert_eq!(
            p.wait_events(None),
            vec![
                Event::Clipboard { window: b.id(), text: Some("héllo ✓".into()) },
                Event::Clipboard { window: a.id(), text: Some("héllo ✓".into()) }
            ]
        );
        // A pending answer goes away with its window.
        b.request_clipboard();
        drop(b);
        assert!(p.wait_events(None).is_empty());
        // Another platform has its own clipboard.
        let mut q = Platform::headless();
        let mut c = open(&mut q, 10, 10);
        q.wait_events(None);
        c.request_clipboard();
        assert_eq!(q.wait_events(None), vec![Event::Clipboard { window: c.id(), text: None }]);
    }

    #[test]
    fn appearance_can_be_injected() {
        let mut p = Platform::headless();
        let a = open(&mut p, 10, 10);
        let b = open(&mut p, 10, 10);
        p.wait_events(None);
        assert_eq!(p.appearance(), Appearance::default());
        let dark = Appearance { dark: true, accent: Some(0xFF00_78D7), reduced_motion: true, high_contrast: false, reduced_transparency: false, scroll_jump: false, pointer: crate::PointerDevices::MOUSE };
        p.inject_appearance(dark);
        assert_eq!(p.appearance(), dark);
        // every window draws again with the new look
        assert_eq!(p.wait_events(None), vec![Event::RedrawRequested { window: a.id() }, Event::RedrawRequested { window: b.id() }]);
    }

    #[test]
    fn ime_calls_are_recorded() {
        let mut p = Platform::headless();
        let mut w = open(&mut p, 10, 10);
        assert_eq!(w.ime_state(), Some(ImeState::default()));
        w.set_ime_allowed(true);
        w.set_ime_cursor_area(10.0, 20.0, 1.0, 16.0);
        assert_eq!(w.ime_state(), Some(ImeState { allowed: true, cursor_area: Some((10.0, 20.0, 1.0, 16.0)), resets: 0 }));
        w.reset_ime();
        assert_eq!(w.ime_state().unwrap().resets, 1);
        w.set_ime_allowed(false);
        assert!(!w.ime_state().unwrap().allowed);
        // IME events can be injected like any other event.
        let id = w.id();
        p.wait_events(None);
        let ev = [
            Event::ImePreedit { window: id, text: "ka".into(), cursor: Some((2, 2)) },
            Event::Text { window: id, text: "か".into() },
            Event::ImePreedit { window: id, text: "ki".into(), cursor: Some((2, 2)) },
            Event::ImeFinish { window: id },
        ];
        for e in &ev {
            p.inject(e.clone());
        }
        assert_eq!(p.wait_events(None), ev);
    }

    #[test]
    fn clipboard_formats_and_primary_selection() {
        let mut p = Platform::headless();
        let mut a = open(&mut p, 10, 10);
        let mut b = open(&mut p, 10, 10);
        p.wait_events(None);
        let (ia, ib) = (a.id(), b.id());
        a.set_clipboard_data(Selection::Clipboard, MimeData::from_text("hi").with_html("<b>hi</b>").with_png(vec![0x89, 1]));
        a.set_clipboard_data(Selection::Primary, MimeData::from_text("selected"));
        // the first wanted format that is offered
        b.request_clipboard_data(Selection::Clipboard, &["image/jpeg", mime::PNG, mime::TEXT]);
        b.request_clipboard_data(Selection::Clipboard, &[mime::HTML]);
        b.request_clipboard_data(Selection::Clipboard, &[mime::URI_LIST]);
        b.request_clipboard();
        b.request_clipboard_data(Selection::Primary, &[mime::TEXT]);
        a.request_clipboard_data(Selection::Primary, &[mime::HTML]);
        assert_eq!(
            p.wait_events(None),
            vec![
                Event::ClipboardData { window: ib, selection: Selection::Clipboard, data: Some(DataItem::new(mime::PNG, vec![0x89, 1])) },
                Event::ClipboardData { window: ib, selection: Selection::Clipboard, data: Some(DataItem::new(mime::HTML, "<b>hi</b>")) },
                Event::ClipboardData { window: ib, selection: Selection::Clipboard, data: None },
                Event::Clipboard { window: ib, text: Some("hi".into()) },
                Event::ClipboardData { window: ib, selection: Selection::Primary, data: Some(DataItem::new(mime::TEXT, "selected")) },
                Event::ClipboardData { window: ia, selection: Selection::Primary, data: None },
            ]
        );
        // files
        a.set_clipboard_data(Selection::Clipboard, MimeData::new().with_paths(&["/tmp/a b.txt"]));
        b.request_clipboard_data(Selection::Clipboard, &[mime::URI_LIST]);
        let ev = p.wait_events(None);
        let [Event::ClipboardData { data: Some(item), .. }] = ev.as_slice() else { panic!("{ev:?}") };
        assert_eq!(item.paths(), [std::path::PathBuf::from("/tmp/a b.txt")]);
        // only text: request_clipboard finds none in a file list
        b.request_clipboard();
        assert_eq!(p.wait_events(None), vec![Event::Clipboard { window: ib, text: None }]);
    }

    #[test]
    fn drops_follow_what_the_window_accepted() {
        let mut p = Platform::headless();
        let mut w = open(&mut p, 200, 100);
        let id = w.id();
        p.wait_events(None);
        let files = MimeData::new().with_paths(&["/home/me/a.txt", "/home/me/b c.png"]).with_text("/home/me/a.txt");
        let mimes: Vec<String> = files.mimes().map(String::from).collect();
        p.inject(Event::DragEnter { window: id, x: 10.0, y: 20.0, mimes: mimes.clone() });
        assert_eq!(p.wait_events(None), vec![Event::DragEnter { window: id, x: 10.0, y: 20.0, mimes }]);
        assert_eq!(w.drag_state(), Some(DragState::default()));
        // refused: the drop becomes a leave
        p.inject_drop(id, 12.0, 20.0, &files);
        assert_eq!(p.wait_events(None), vec![Event::DragLeave { window: id }]);
        // accepted as a file list, moved
        w.accept_drop(Some(mime::URI_LIST), DragAction::Move);
        assert_eq!(w.drag_state().unwrap().accepted, Some((mime::URI_LIST.to_string(), DragAction::Move)));
        p.inject_drop(id, 12.0, 21.0, &files);
        let ev = p.wait_events(None);
        let [Event::Drop { window, x, y, action: DragAction::Move, data: Some(item) }] = ev.as_slice() else { panic!("{ev:?}") };
        assert_eq!((*window, *x, *y), (id, 12.0, 21.0));
        assert_eq!(item.paths(), ["/home/me/a.txt", "/home/me/b c.png"].map(std::path::PathBuf::from));
        // a refusal after an accept
        w.accept_drop(None, DragAction::Copy);
        assert_eq!(w.drag_state().unwrap().accepted, None);
    }

    #[test]
    fn drags_out_are_recorded() {
        let mut p = Platform::headless();
        let mut w = open(&mut p, 10, 10);
        let id = w.id();
        w.start_drag(MimeData::from_text("cube"), &[], None);
        assert_eq!(w.drag_state().unwrap().started, Some((MimeData::from_text("cube"), vec![DragAction::Copy])));
        let icon = DragIcon { pixels: vec![0xff00_00ff; 4], width: 2, height: 2, hotspot: (1, 1) };
        w.start_drag(MimeData::from_text("a"), &[DragAction::Copy, DragAction::Move], Some(&icon));
        assert_eq!(w.drag_state().unwrap().started.unwrap().1, [DragAction::Copy, DragAction::Move]);
        p.wait_events(None);
        p.inject(Event::DragEnded { window: id, action: Some(DragAction::Move) });
        assert_eq!(p.wait_events(None), vec![Event::DragEnded { window: id, action: Some(DragAction::Move) }]);
    }

    #[test]
    fn several_windows_get_their_own_events() {
        let mut p = Platform::headless();
        let main = open(&mut p, 800, 600);
        let palette = p
            .create_window(&WindowDesc { title: "Tools".into(), width: 200, height: 300, ..WindowDesc::default() })
            .unwrap();
        let (m, t) = (main.id(), palette.id());
        let first = p.wait_events(None);
        assert_eq!(first.iter().filter(|e| e.window() == m).count(), 2);
        assert_eq!(first.iter().filter(|e| e.window() == t).count(), 2);
        for e in [
            Event::Focused { window: m, focused: false },
            Event::Focused { window: t, focused: true },
            Event::Resized { window: t, width: 220, height: 310, scale: 2.0 },
            Event::PointerMoved { window: t, x: 5.0, y: 6.0 },
            Event::CloseRequested { window: t },
        ] {
            p.inject(e);
        }
        let ev = p.wait_events(None);
        assert_eq!(ev.len(), 5);
        assert_eq!(ev.iter().map(Event::window).collect::<Vec<_>>(), [m, t, t, t, t]);
        // resizes apply per window
        assert_eq!(palette.size(), (220, 310, 2.0));
        assert_eq!(main.size(), (800, 600, 1.0));
        // the app closes the palette; the main window goes on
        drop(palette);
        p.inject(Event::PointerMoved { window: m, x: 1.0, y: 1.0 });
        assert_eq!(p.wait_events(None), vec![Event::PointerMoved { window: m, x: 1.0, y: 1.0 }]);
    }

    #[test]
    fn popups_need_an_open_parent() {
        let mut p = Platform::headless();
        let main = open(&mut p, 400, 300);
        let popup = |parent| WindowDesc { width: 120, height: 80, popup: Some(Popup { parent, anchor: (10, 20, 60, 20), grab: true }), ..WindowDesc::default() };
        let menu = p.create_window(&popup(main.id())).unwrap();
        assert_eq!(menu.size(), (120, 80, 1.0));
        let sub = p.create_window(&popup(menu.id())).unwrap();
        assert_ne!(sub.id(), menu.id());
        assert!(p.create_window(&popup(WindowId(999))).is_err());
    }

    #[test]
    fn popups_wait_for_the_parents_first_frame() {
        let mut p = Platform::headless();
        let mut main = open(&mut p, 400, 300);
        let desc = |parent| WindowDesc { width: 100, height: 50, popup: Some(Popup { parent, anchor: (5, 5, 1, 1), grab: false }), ..WindowDesc::default() };
        p.wait_events(None);
        // the parent has shown nothing yet: the popup waits, its frames are dropped
        let mut menu = p.create_window(&desc(main.id())).unwrap();
        assert!(!menu.is_ready() && main.is_ready());
        assert!(p.wait_events(None).is_empty());
        menu.present(&[1; 5000], 100, 50, 100).unwrap();
        assert_eq!(menu.last_frame(), None);
        // the parent's first frame (here from a GPU): the popup is ready now
        main.frame_presented();
        assert!(menu.is_ready());
        let m = menu.id();
        assert_eq!(p.wait_events(None), [Event::Resized { window: m, width: 100, height: 50, scale: 1.0 }, Event::RedrawRequested { window: m }]);
        // a popup of a parent that has drawn opens at once
        main.present(&[0; 4], 2, 2, 2).unwrap();
        let other = p.create_window(&desc(main.id())).unwrap();
        assert!(other.is_ready());
    }

    #[test]
    fn a_press_outside_closes_popups() {
        let mut p = Platform::headless();
        let mut main = open(&mut p, 400, 300);
        main.present(&[0; 4], 2, 2, 2).unwrap();
        let desc = |parent, grab| WindowDesc { width: 100, height: 50, popup: Some(Popup { parent, anchor: (5, 5, 1, 1), grab }), ..WindowDesc::default() };
        let mut menu = p.create_window(&desc(main.id(), true)).unwrap();
        menu.present(&[0; 4], 2, 2, 2).unwrap();
        let sub = p.create_window(&desc(menu.id(), true)).unwrap();
        let (m, s) = (menu.id(), sub.id());
        p.wait_events(None);
        let press = |window| Event::PointerButton { window, x: 1.0, y: 1.0, button: MouseButton::Left, pressed: true, mods: Modifiers::default() };
        // in the sub-menu: the menu it came from stays open
        p.inject(press(s));
        assert_eq!(p.wait_events(None), [press(s)]);
        // in the main window: both close (once), before the press
        p.inject(press(main.id()));
        p.inject(press(main.id()));
        let closed = Event::CloseRequested { window: m };
        assert_eq!(p.wait_events(None), [closed, Event::CloseRequested { window: s }, press(main.id()), press(main.id())]);
    }

    #[test]
    fn pointer_lock_gives_deltas_until_the_focus_goes() {
        let mut p = Platform::headless();
        let mut w = open(&mut p, 400, 300);
        let other = open(&mut p, 100, 100);
        let id = w.id();
        p.wait_events(None);
        let delta = |dx, dy| Event::PointerDelta { window: id, dx, dy };
        let moved = Event::PointerMoved { window: id, x: 10.0, y: 20.0 };
        // not locked: positions come, raw motion does not
        assert!(!w.pointer_locked());
        p.inject(delta(3.0, -1.0));
        p.inject(moved.clone());
        assert_eq!(p.wait_events(None), std::slice::from_ref(&moved));
        // locked: the other way round; buttons and keys still come
        assert!(w.set_pointer_lock(true));
        assert!(w.set_pointer_lock(true), "locking twice is fine");
        assert!(w.pointer_locked() && !other.pointer_locked());
        let press = Event::PointerButton { window: id, x: 10.0, y: 20.0, button: MouseButton::Right, pressed: true, mods: Modifiers::default() };
        p.inject(moved.clone());
        p.inject(delta(3.0, -1.0));
        p.inject(press.clone());
        p.inject(delta(-250.5, 40.0));
        assert_eq!(p.wait_events(None), [delta(3.0, -1.0), press, delta(-250.5, 40.0)]);
        // another window losing the focus changes nothing
        let blur = |window| Event::Focused { window, focused: false };
        p.inject(blur(other.id()));
        assert_eq!(p.wait_events(None), [blur(other.id())]);
        assert!(w.pointer_locked());
        // this window losing it ends the lock; the app is told, once
        p.inject(blur(id));
        p.inject(delta(1.0, 1.0));
        p.inject(blur(id));
        assert_eq!(p.wait_events(None), [blur(id), Event::PointerLockChanged { window: id, locked: false }, blur(id)]);
        assert!(!w.pointer_locked());
        p.inject(moved.clone());
        assert_eq!(p.wait_events(None), [moved]);
    }

    #[test]
    fn pointer_lock_ends_by_the_app_or_the_system() {
        let mut p = Platform::headless();
        let mut w = open(&mut p, 400, 300);
        let id = w.id();
        p.wait_events(None);
        // the app unlocks: no event about it
        assert!(w.set_pointer_lock(true));
        assert!(!w.set_pointer_lock(false));
        assert!(!w.pointer_locked());
        assert!(!w.set_pointer_lock(false), "unlocking twice is fine");
        assert!(p.wait_events(None).is_empty());
        // the system takes the pointer back (a compositor may at any time)
        assert!(w.set_pointer_lock(true));
        let ended = Event::PointerLockChanged { window: id, locked: false };
        p.inject(ended.clone());
        assert_eq!(p.wait_events(None), [ended]);
        assert!(!w.pointer_locked());
        // a closed window has no lock
        assert!(w.set_pointer_lock(true));
        drop(w);
        p.inject(Event::PointerDelta { window: id, dx: 1.0, dy: 1.0 });
        assert!(p.wait_events(None).is_empty());
    }

    #[test]
    fn windows_can_be_resized_hidden_focused_and_made_fullscreen() {
        let mut p = Platform::headless();
        let mut a = p.create_window(&WindowDesc { width: 300, height: 200, min_size: Some((100, 80)), ..WindowDesc::default() }).unwrap();
        let mut b = open(&mut p, 50, 50);
        p.wait_events(Some(Duration::ZERO));
        a.set_size(400, 50);
        // the minimum size wins
        assert_eq!(a.size(), (400, 80, 1.0));
        a.set_min_size(Some((500, 100)));
        assert_eq!(a.size(), (500, 100, 1.0));
        let resized: Vec<_> = p.wait_events(Some(Duration::ZERO)).into_iter().filter_map(|e| if let Event::Resized { width, height, .. } = e { Some((width, height)) } else { None }).collect();
        assert_eq!(resized, [(400, 80), (500, 100)]);
        a.set_fullscreen(true);
        assert!(a.is_fullscreen());
        assert_eq!(a.size().0, super::SCREEN.0);
        a.set_size(600, 300); // kept for when it leaves fullscreen
        a.set_fullscreen(false);
        assert_eq!(a.size(), (600, 300, 1.0));
        a.set_visible(false);
        assert!(!a.is_visible() && b.is_visible());
        a.set_position(10, 20);
        assert_eq!(a.position(), Some((10, 20)));
        p.wait_events(Some(Duration::ZERO));
        a.focus();
        b.focus();
        let focus: Vec<_> = p.wait_events(Some(Duration::ZERO)).into_iter().filter_map(|e| if let Event::Focused { window, focused } = e { Some((window, focused)) } else { None }).collect();
        assert_eq!(focus, [(a.id(), true), (a.id(), false), (b.id(), true)]);
    }

    #[test]
    fn closed_windows_leave_no_events() {
        let mut p = Platform::headless();
        let a = open(&mut p, 10, 10);
        let b = open(&mut p, 10, 10);
        let b_id = b.id();
        drop(a);
        let ev = p.wait_events(None);
        assert_eq!(ev.len(), 2);
        assert!(ev.iter().all(|e| e.window() == b_id));
        // A window outlives its platform without trouble.
        drop(p);
        assert_eq!(b.size(), (10, 10, 1.0));
    }

    #[test]
    fn the_pretend_keyboard_covers_the_window_and_says_so() {
        let mut p = Platform::headless();
        let w = open(&mut p, 390, 844);
        p.wait_events(Some(Duration::ZERO));
        let slide = (0.25, [0.17, 0.59, 0.4, 0.77]);
        p.inject_keyboard(w.id(), Some([0.0, 508.0, 390.0, 336.0]), slide);
        let ev = p.wait_events(Some(Duration::ZERO));
        assert!(matches!(ev[..], [Event::Resized { width: 390, height: 844, .. }]), "{ev:?}");
        assert_eq!(w.keyboard_rect(), Some([0.0, 508.0, 390.0, 336.0]));
        assert_eq!(w.keyboard_slide(), slide);
        // the same again says nothing
        p.inject_keyboard(w.id(), Some([0.0, 508.0, 390.0, 336.0]), slide);
        assert!(p.wait_events(Some(Duration::ZERO)).is_empty());
        p.inject_keyboard(w.id(), None, slide);
        assert_eq!(p.wait_events(Some(Duration::ZERO)).len(), 1);
        assert_eq!(w.keyboard_rect(), None);
    }

    #[test]
    fn wakes_are_counted() {
        let mut p = Platform::headless();
        let waker = p.waker();
        assert_eq!(p.wakes(), 0);
        p.wait_events(Some(Duration::ZERO));
        assert_eq!(p.wakes(), 0, "a timeout is no wake");
        waker.wake();
        assert!(p.wait_events(Some(Duration::ZERO)).is_empty());
        assert_eq!(p.wakes(), 1);
    }
}
