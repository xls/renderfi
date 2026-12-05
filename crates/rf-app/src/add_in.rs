//! Add-ins: code that joins the loop of an app without a line in the loop.
//!
//! An add-in ([`AddIn`]) lives in the app's `Ui` ([`add_in`]), so it goes
//! wherever the UI goes. The building blocks that every app uses call it
//! by themselves:
//!
//! | hook | called by |
//! |------|-----------|
//! | [`AddIn::event`] | `Ui::input` (every input of the app's UI, whatever the loop: `map_event` and `ui.input`, rf-widgets, [`AppWindow::event`](crate::AppWindow::event), the C API) |
//! | [`AddIn::claims`] | [`FrameClock::event`](crate::FrameClock::event): shortcuts and keys an add-in takes before the app looks at the event |
//! | [`AddIn::paste`] | `Ui::paste` (the answer to a paste the add-in asked for) |
//! | [`AddIn::frame`], [`AddIn::window_event`] | [`FrameClock::begin`](crate::FrameClock::begin), or [`Renderer::draw`](crate::Renderer::draw) in a loop without a clock |
//! | [`AddIn::timeout`] | [`FrameClock::timeout`](crate::FrameClock::timeout) |
//! | [`AddIn::overlay`] | [`Renderer::draw`](crate::Renderer::draw) and `draw_frame`, on the UI thread and with a render thread |
//!
//! [`AppWindow`](crate::AppWindow) and [`run`](crate::run) use these, so
//! apps on them get add-ins too. A UI without add-ins pays one branch per
//! input event and one per frame.
//!
//! The developer tools ([`crate::tools`]) are add-ins:
//! `rf_app::tools::install(&mut ui)` is the whole setup.
//!
//! An add-in belongs to the thread that put it in: the UI may move to
//! another thread (it is `Send`), but there its add-ins sleep, and when the
//! UI is dropped there they are leaked, not dropped.

use crate::{OverlayFrame, Renderer, map_event, map_mods};
use renderfi::{Input, Key, Modifiers, Rect, Ui, UiHook};
use rf_platform as pf;
use rf_util::time::Instant;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;
use std::thread::ThreadId;
use std::time::Duration;

/// Code that joins an app's loop: it sees the input of the app's window
/// first, gets a turn per loop, draws over the app, and can have windows
/// of its own. Every method has a default that does nothing. See the
/// module text for who calls what.
pub trait AddIn: Any {
    /// A short name ("profiler"), for notes.
    fn name(&self) -> &str;

    /// An input event of the app's UI, before the UI sees it. True: the
    /// add-in used it, and the app's UI does not see it. Add-ins get it in
    /// the order they were added, until one uses it.
    fn event(&mut self, _ui: &mut Ui, _input: &Input) -> bool {
        false
    }

    /// Pasted text for the app's UI (the answer to a paste the add-in
    /// asked for with `Ui::push_clipboard_request`). True: the add-in
    /// used it.
    fn paste(&mut self, _ui: &mut Ui, _text: &str) -> bool {
        false
    }

    /// What the add-in takes from the app window's events before the app
    /// looks at them ([`crate::FrameClock::event`] says "taken"). Such
    /// events come to [`AddIn::event`] at the next [`AddIn::frame`]. Asked
    /// after each frame, so it may change as the add-in changes.
    fn claims(&self) -> Claims {
        Claims::default()
    }

    /// The windows of the add-in's own (see [`AddIn::window_event`]).
    fn windows(&self, _out: &mut Vec<pf::WindowId>) {}

    /// An event of one of the add-in's own windows. The app never sees
    /// these. Given at the next [`AddIn::frame`].
    fn window_event(&mut self, _ui: &mut Ui, _event: &pf::Event) {}

    /// Once per turn of the loop, after the events, before the app's
    /// window decides to draw. True: the app's window must draw again.
    fn frame(&mut self, _cx: &mut FrameContext) -> bool {
        false
    }

    /// How long the loop may sleep before the add-in wants a turn.
    fn timeout(&self, _ui: &Ui) -> Option<Duration> {
        None
    }

    /// The add-in's own UI over the app's, when it shows one. Drawn after
    /// the app's picture, in the order the add-ins were added.
    fn overlay(&mut self) -> Option<OverlayFrame<'_>> {
        None
    }
}

/// What an add-in takes from the app window's events before the app sees
/// them, told without the app's UI ([`AddIn::claims`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Claims {
    /// Key presses with exactly these modifiers: the add-in's shortcuts.
    /// Letters match in both cases.
    pub keys: Vec<(Key, Modifiers)>,
    /// All keys, typed text and input method text: a text field of the
    /// add-in has the keyboard.
    pub keyboard: bool,
    /// All pointer input but the wheel: the add-in has the pointer (it
    /// picks an element, or a drag started over it).
    pub pointer: bool,
    /// The wheel too, wherever the pointer is (a drag started over the
    /// add-in). A pick leaves the wheel to the app.
    pub wheel: bool,
    /// Pointer input over these parts of the app's window (logical
    /// pixels): the add-in's picture over the app. Once one event of a
    /// turn went to the add-in this way, the pointer's later events of
    /// the turn go there too, so the add-in sees them in order.
    pub areas: Vec<Rect>,
}

impl Claims {
    fn is_empty(&self) -> bool {
        self.keys.is_empty() && !self.keyboard && !self.pointer && !self.wheel && self.areas.is_empty()
    }

    fn over(&self, (x, y): (f32, f32)) -> bool {
        self.areas.iter().any(|r| x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height)
    }

    fn add(&mut self, other: Claims) {
        self.keys.extend(other.keys);
        self.keyboard |= other.keyboard;
        self.pointer |= other.pointer;
        self.wheel |= other.wheel;
        self.areas.extend(other.areas);
    }
}

/// Letters match in both cases: with Shift held a key may come as `P`.
fn same_key(a: &Key, b: &Key) -> bool {
    match (a, b) {
        (Key::Char(x), Key::Char(y)) => x.eq_ignore_ascii_case(y),
        _ => a == b,
    }
}

/// What [`AddIn::frame`] gets: the app's UI, its window and renderer, and
/// the window system for windows of the add-in's own.
pub struct FrameContext<'a> {
    pub ui: &'a mut Ui,
    /// The app's window.
    pub window: &'a mut pf::Window,
    /// The app window's renderer. A window of the add-in's own draws on
    /// the same GPU ([`Renderer::for_tool_window`]).
    pub renderer: &'a Renderer,
    platform: Option<Option<pf::Platform>>,
}

impl FrameContext<'_> {
    /// The window system, to open windows or to give the app input as
    /// events (`Platform::inject`). `None` once the app dropped it.
    pub fn platform(&mut self) -> Option<&mut pf::Platform> {
        let window = &*self.window;
        self.platform.get_or_insert_with(|| window.platform()).as_mut()
    }
}

/// Put `add_in` into the app's UI, after the ones it has. Nothing else is
/// needed: the app's loop calls it (see the module text).
pub fn add_in(ui: &mut Ui, add_in: impl AddIn) {
    with_host(ui, |host, _| host.add_ins.push(Box::new(add_in)));
}

/// Run `f` with the add-in of type `A` in the UI and the UI itself (while
/// `f` runs, the add-ins are out of the UI). `None` when the UI has no
/// such add-in.
pub fn with_add_in<A: AddIn, R>(ui: &mut Ui, f: impl FnOnce(&mut A, &mut Ui) -> R) -> Option<R> {
    let mut hook = ui.take_hook::<Bound>()?;
    let result = Host::of(&mut hook).and_then(|host| host.add_ins.iter_mut().find_map(|a| (a.as_mut() as &mut dyn Any).downcast_mut::<A>())).map(|a| f(a, ui));
    put_back(ui, hook);
    result
}

/// Take the add-ins of type `A` out of the UI. True when there was one.
pub fn remove_add_in<A: AddIn>(ui: &mut Ui) -> bool {
    let Some(mut hook) = ui.take_hook::<Bound>() else { return false };
    let removed = Host::of(&mut hook).is_some_and(|host| {
        let before = host.add_ins.len();
        host.add_ins.retain(|a| !(a.as_ref() as &dyn Any).is::<A>());
        host.add_ins.len() != before
    });
    put_back(ui, hook);
    removed
}

/// The names of the add-ins in the UI, in order.
pub fn add_in_names(ui: &mut Ui) -> Vec<String> {
    let Some(mut hook) = ui.take_hook::<Bound>() else { return Vec::new() };
    let names = Host::of(&mut hook).map(|h| h.add_ins.iter().map(|a| a.name().to_string()).collect()).unwrap_or_default();
    put_back(ui, hook);
    names
}

/// Run `f` with the UI's host (made when the UI has none).
pub(crate) fn with_host<R>(ui: &mut Ui, f: impl FnOnce(&mut Host, &mut Ui) -> R) -> R {
    let mut hook = ui.take_hook::<Bound>().unwrap_or_else(|| Box::new(Bound::new()));
    let result = match Host::of(&mut hook) {
        Some(host) => f(host, ui),
        // (the UI moved to this thread: a host of its own here)
        None => {
            hook = Box::new(Bound::new());
            f(Host::of(&mut hook).expect("made on this thread"), ui)
        }
    };
    put_back(ui, hook);
    result
}

/// Put the host back: before the UI's other hooks (rf-widgets), so the
/// add-ins see the input first.
pub(crate) fn put_back(ui: &mut Ui, hook: Box<dyn UiHook>) {
    if !ui.has_hook::<Bound>() {
        ui.add_hook_first(hook);
    }
}

/// The add-ins of one UI.
#[derive(Default)]
pub(crate) struct Host {
    add_ins: Vec<Box<dyn AddIn>>,
    /// The app's window, from the last frame.
    window: Option<pf::WindowId>,
    /// A frame ran since the last picture of the app.
    framed: bool,
    /// The environment was asked whether it wants the tools (`RF_TOOLS`).
    #[cfg_attr(not(feature = "tools"), allow(dead_code))]
    pub(crate) env_asked: bool,
}

impl Host {
    /// The host in a UI's hook, on its own thread.
    fn of(hook: &mut Box<dyn UiHook>) -> Option<&mut Host> {
        (hook.as_mut() as &mut dyn Any).downcast_mut::<Bound>()?.get()
    }

    /// True when it has an add-in of type `A`.
    #[cfg_attr(not(feature = "tools"), allow(dead_code))]
    pub(crate) fn has<A: AddIn>(&self) -> bool {
        self.add_ins.iter().any(|a| (a.as_ref() as &dyn Any).is::<A>())
    }

    fn input(&mut self, ui: &mut Ui, input: &Input) -> bool {
        // a shortcut goes to its add-in first, even while another one has
        // the keyboard (Ctrl+Shift+P while the inspector's field has it)
        if let Input::Key { key, pressed: true, mods } = input
            && let Some(a) = self.add_ins.iter_mut().find(|a| a.claims().keys.iter().any(|(k, m)| m == mods && same_key(k, key)))
            && a.event(ui, input)
        {
            return true;
        }
        self.add_ins.iter_mut().any(|a| a.event(ui, input))
    }

    fn paste(&mut self, ui: &mut Ui, text: &str) -> bool {
        self.add_ins.iter_mut().any(|a| a.paste(ui, text))
    }

    /// The turn of every add-in: first the events that were claimed for
    /// it, then its frame. Then what it claims and owns is noted for the
    /// clocks. True when the app's window must draw again.
    fn frame(&mut self, ui: &mut Ui, window: &mut pf::Window, renderer: &Renderer) -> bool {
        self.framed = true;
        let id = window.id();
        if let Some(old) = self.window.replace(id).filter(|old| *old != id) {
            REGISTRY.with(|r| r.borrow_mut().forget(old));
        }
        let mut owned = Vec::new();
        for a in &self.add_ins {
            a.windows(&mut owned);
        }
        for event in REGISTRY.with(|r| r.borrow_mut().take_events(id, &owned)) {
            self.queued_event(ui, id, &owned, &event);
        }
        let mut cx = FrameContext { ui, window, renderer, platform: None };
        let mut redraw = false;
        for a in &mut self.add_ins {
            redraw |= a.frame(&mut cx);
        }
        // what the clocks hand over from now on
        let mut claims = Claims::default();
        owned.clear();
        for a in &self.add_ins {
            claims.add(a.claims());
            a.windows(&mut owned);
        }
        REGISTRY.with(|r| r.borrow_mut().set(id, claims, owned));
        redraw
    }

    /// An event a clock took for the add-ins.
    fn queued_event(&mut self, ui: &mut Ui, app: pf::WindowId, owned: &[pf::WindowId], event: &pf::Event) {
        let window = event.window();
        if window != app {
            let mut mine = Vec::new();
            for a in &mut self.add_ins {
                mine.clear();
                a.windows(&mut mine);
                if mine.contains(&window) {
                    a.window_event(ui, event);
                    return;
                }
            }
            debug_assert!(!owned.contains(&window), "a window with no add-in");
            return;
        }
        // the wheel has no modifiers of its own in the UI (Ctrl+wheel zooms)
        if let pf::Event::Wheel { mods, .. } = event {
            ui.set_modifiers(map_mods(*mods));
        }
        // (an event the add-ins no longer want is dropped: it came in
        // while one of them had the keys or the pointer)
        if let Some(input) = map_event(event) {
            self.input(ui, &input);
        }
    }

    fn timeout(&self, ui: &Ui) -> Option<Duration> {
        self.add_ins.iter().filter_map(|a| a.timeout(ui)).min()
    }

    fn overlays(&mut self) -> Vec<OverlayFrame<'_>> {
        self.add_ins.iter_mut().filter_map(|a| a.overlay()).collect()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // the windows go with their add-ins, the claims with the app's window
        if let Some(id) = self.window {
            let _ = REGISTRY.try_with(|r| r.borrow_mut().forget(id));
        }
    }
}

/// The host in a UI's hook. The UI is `Send`, the add-ins are not (they
/// hold windows): they are used and dropped only on the thread that made
/// them.
struct Bound {
    owner: ThreadId,
    host: ManuallyDrop<Host>,
}

// SAFETY: the host is only touched on `owner` (`get`, `drop`): moving the
// box to another thread moves only the pointer.
unsafe impl Send for Bound {}

impl Bound {
    fn new() -> Bound {
        Bound { owner: std::thread::current().id(), host: ManuallyDrop::new(Host::default()) }
    }

    /// The host, on its own thread.
    fn get(&mut self) -> Option<&mut Host> {
        (std::thread::current().id() == self.owner).then_some(&mut *self.host)
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        if std::thread::current().id() == self.owner {
            // SAFETY: dropped once, here.
            unsafe { ManuallyDrop::drop(&mut self.host) }
        } else {
            note!("rf-app: a UI with add-ins was dropped on another thread: its add-ins are leaked");
        }
    }
}

impl UiHook for Bound {
    fn input(&mut self, ui: &mut Ui, input: &Input) -> Option<Vec<renderfi::Action>> {
        self.get().is_some_and(|h| h.input(ui, input)).then(Vec::new)
    }

    fn paste(&mut self, ui: &mut Ui, text: Option<&str>, _html: Option<&str>) -> Option<Vec<renderfi::Action>> {
        match (self.get(), text) {
            (Some(h), Some(text)) => h.paste(ui, text).then(Vec::new),
            _ => None,
        }
    }
}

// ---- what the building blocks call --------------------------------------

/// [`crate::FrameClock::begin`] (and `Renderer::draw` for loops without a
/// clock): the add-ins' turn. Also where the tools come in by themselves
/// (`RF_TOOLS`). Returns when the add-ins want the next turn; asks the UI
/// for a new picture when they want one.
pub(crate) fn frame(ui: &mut Ui, window: &mut pf::Window, renderer: &Renderer) -> Option<Instant> {
    // the browser (web) or Core Text (iOS) draws what the app's fonts
    // lack (emoji, other scripts)
    #[cfg(target_arch = "wasm32")]
    crate::web_text::install(ui);
    #[cfg(target_os = "ios")]
    crate::core_text::install(ui);
    crate::tools::auto_install(ui);
    let mut hook = ui.take_hook::<Bound>()?;
    let wake = match Host::of(&mut hook) {
        Some(host) => {
            if host.frame(ui, window, renderer) {
                ui.request_redraw();
            }
            wake_at(host, ui)
        }
        None => None,
    };
    put_back(ui, hook);
    wake
}

fn wake_at(host: &Host, ui: &Ui) -> Option<Instant> {
    host.timeout(ui).map(|t| Instant::now() + t)
}

/// [`crate::Renderer::draw_frame`]: take the add-ins out of the UI while
/// the app's frame is drawn ([`overlays`], then [`put_back`]).
pub(crate) fn take(ui: &mut Ui) -> Option<Box<dyn UiHook>> {
    if ui.has_hooks() { ui.take_hook::<Bound>() } else { None }
}

/// The add-ins' pictures over the app's, in order. A loop without a frame
/// clock gets the add-ins' turn here first.
pub(crate) fn overlays<'h>(hook: Option<&'h mut Box<dyn UiHook>>, ui: &mut Ui, window: &mut pf::Window, renderer: &Renderer) -> Vec<OverlayFrame<'h>> {
    let Some(host) = hook.and_then(Host::of) else { return Vec::new() };
    if !host.framed {
        host.frame(ui, window, renderer);
    }
    host.framed = false;
    host.overlays()
}

/// For a loop that hands events to its windows by their id, without a
/// [`crate::FrameClock`] or [`crate::AppWindow`] (the C API): true when
/// `event` is one of an add-in's own windows (a tool's window). It is the
/// add-in's: skip it. [`crate::run`], `FrameClock` and `AppWindow` do this
/// by themselves.
pub fn claim_add_in_event(event: &pf::Event) -> bool {
    claim(None, event)
}

/// [`crate::FrameClock::event`] (and the run loop, with `None`): true when
/// the event is the add-ins': an event of a window of their own, or an
/// event of the app's `window` that they claim. It waits for their next
/// turn; the app skips it.
pub(crate) fn claim(window: Option<pf::WindowId>, event: &pf::Event) -> bool {
    if !ACTIVE.with(Cell::get) {
        return false;
    }
    REGISTRY.with(|r| r.borrow_mut().claim(window, event))
}

// ---- the clocks' view of the add-ins ------------------------------------

thread_local! {
    /// Some host on this thread claims events or owns windows.
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static REGISTRY: RefCell<Registry> = RefCell::default();
}

/// What the hosts of this thread claim and own, for the clocks, which see
/// the events but not the UIs.
#[derive(Default)]
struct Registry {
    hosts: Vec<Entry>,
    /// Events taken for the hosts, oldest first.
    events: Vec<pf::Event>,
}

/// One host: what its add-ins claim of its app window, and their windows.
struct Entry {
    app: pf::WindowId,
    claims: Claims,
    owned: Vec<pf::WindowId>,
    /// Where the pointer was last in the app's window.
    pointer: Option<(f32, f32)>,
    /// The pointer's events go to the add-ins until their next frame.
    taken: bool,
}

impl Entry {
    /// Does `event` of the app's window belong to the add-ins?
    fn takes(&mut self, event: &pf::Event) -> bool {
        let c = &self.claims;
        let pointer = c.pointer || self.taken;
        let taken = match *event {
            pf::Event::PointerMoved { x, y, .. } | pf::Event::PointerButton { x, y, .. } => {
                self.pointer = Some((x, y));
                pointer || c.over((x, y))
            }
            // (moves taken while the add-in holds the pointer do not take the wheel)
            pf::Event::Wheel { .. } | pf::Event::ScrollPhase { .. } | pf::Event::Pinch { .. } => c.wheel || (self.taken && !c.pointer) || self.pointer.is_some_and(|p| c.over(p)),
            pf::Event::PointerLeft { .. } => {
                self.pointer = None;
                pointer
            }
            pf::Event::Key { .. } | pf::Event::Text { .. } | pf::Event::ImePreedit { .. } | pf::Event::ImeFinish { .. } if c.keyboard => return true,
            pf::Event::Key { .. } => {
                return match map_event(event) {
                    Some(Input::Key { key, pressed: true, mods }) => c.keys.iter().any(|(k, m)| *m == mods && same_key(k, &key)),
                    _ => false,
                };
            }
            _ => return false,
        };
        self.taken |= taken;
        taken
    }
}

impl Registry {
    fn set(&mut self, app: pf::WindowId, claims: Claims, owned: Vec<pf::WindowId>) {
        let pointer = self.hosts.iter().find(|e| e.app == app).and_then(|e| e.pointer);
        self.hosts.retain(|e| e.app != app);
        if !claims.is_empty() || !owned.is_empty() {
            self.hosts.push(Entry { app, claims, owned, pointer, taken: false });
        }
        self.update();
    }

    fn forget(&mut self, app: pf::WindowId) {
        self.hosts.retain(|e| e.app != app);
        self.events.retain(|e| e.window() != app);
        self.update();
    }

    fn update(&mut self) {
        ACTIVE.with(|a| a.set(!self.hosts.is_empty() || !self.events.is_empty()));
    }

    fn claim(&mut self, window: Option<pf::WindowId>, event: &pf::Event) -> bool {
        let to = event.window();
        let taken = self.hosts.iter_mut().any(|e| e.owned.contains(&to) || (Some(e.app) == window && to == e.app && e.takes(event)));
        if taken {
            self.events.push(event.clone());
        }
        taken
    }

    /// The events taken for the host of `app` with these windows.
    fn take_events(&mut self, app: pf::WindowId, owned: &[pf::WindowId]) -> Vec<pf::Event> {
        if self.events.is_empty() {
            return Vec::new();
        }
        let (mine, rest) = std::mem::take(&mut self.events).into_iter().partition(|e| e.window() == app || owned.contains(&e.window()));
        self.events = rest;
        mine
    }
}

/// True when the UI has the add-in host (it has, or had, add-ins).
#[cfg_attr(not(feature = "tools"), allow(dead_code))]
pub(crate) fn has_host(ui: &Ui) -> bool {
    ui.has_hook::<Bound>()
}
