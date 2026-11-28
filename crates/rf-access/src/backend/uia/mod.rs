//! Windows: UI Automation (UIA), for Narrator, NVDA and JAWS.
//!
//! UIA asks a window for its accessibility tree with the `WM_GETOBJECT`
//! message. The answer is a COM object (a "provider"); UIA then calls the
//! providers for the children, names, roles and actions of each node.
//!
//! - When the app gives a window's `HWND` ([`crate::Native::Win32`]), the
//!   window is subclassed (`SetWindowSubclass`) to answer `WM_GETOBJECT`
//!   with `UiaReturnRawElementProvider` and the window's root provider.
//! - The first `WM_GETOBJECT` turns the bridge on (`link.set_active`):
//!   apps without a screen reader pay nothing. Until the first snapshot
//!   comes the root has no children; then UIA hears that they changed.
//! - One element object per node (`element.rs`), made when UIA first asks
//!   for it and kept in a cache until the node goes away. Each answers
//!   from the last snapshot of its window; an element whose node is gone
//!   answers `UIA_E_ELEMENTNOTAVAILABLE`. What it says (control types,
//!   patterns, properties, requests, events) is decided in `uia_map`.
//! - Text ranges (`text.rs`) are small objects of their own.
//! - Changes between two snapshots become UIA events (focus, properties,
//!   structure, text, selection, notifications for live regions).
//!
//! UIA calls the providers on the window's thread (the UI thread, an OLE
//! thread in rf-platform; `ProviderOptions_UseComThreading`), and `post`
//! runs there too. So this backend has no thread of its own. The state is
//! behind a mutex anyway (nobody waits for it), and UIA is never called
//! while it is held: UIA may call back into the providers.
//!
//! Not done: the Scroll pattern of scrolled containers (screen readers
//! scroll with ScrollItem), LabeledBy of the window, row headers, text
//! attributes (fonts, colors), and turning the bridge off when the last
//! screen reader stops.

mod element;
mod ffi;
mod text;

use super::local::{Applied, Local};
use super::uia_map::{self as map, UiaEvent};
use crate::{AccessId, Item, Link, Native, Options, Request, Snapshot, Update, WindowKey};
use element::{Element, SIMPLE};
use ffi::*;
use renderfi::Rect;
use rf_util::FastMap;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

type P = *mut c_void;

/// The id of our window subclass.
const SUBCLASS_ID: usize = 0x7266_6163; // "rfac"

/// What the providers and `post` share.
pub(crate) struct Shared {
    inner: Mutex<Inner>,
    link: Link,
    notify: Option<RaiseNotification>,
}

struct Inner {
    local: Local,
    cache: Cache,
    hosts: Vec<Host>,
}

/// A subclassed window.
struct Host {
    key: WindowKey,
    hwnd: HWND,
    /// The `Weak<Shared>` given to the subclass (`Weak::into_raw`).
    data: usize,
}

/// A COM object we hold one reference to.
pub(crate) struct Obj(P);

// SAFETY: the objects are only called on the UI thread (UIA calls them
// there, and `post` runs there); the pointer only moves with the state.
unsafe impl Send for Obj {}

impl Drop for Obj {
    fn drop(&mut self) {
        // SAFETY: we hold one reference.
        unsafe { release(self.0) };
    }
}

/// The element objects made so far, by window and node (None: the
/// window's root).
#[derive(Default)]
struct Cache {
    map: FastMap<(WindowKey, Option<AccessId>), Obj>,
}

impl Cache {
    /// The element of `id`, made when new, as interface `slot` with a new
    /// reference for the caller.
    fn element(&mut self, shared: &Weak<Shared>, key: WindowKey, id: Option<AccessId>, slot: usize) -> P {
        let obj = self.map.entry((key, id)).or_insert_with(|| Obj(Element::create(shared, key, id))).0;
        // SAFETY: the cache holds a reference, so the object lives.
        unsafe { Element::add_ref(obj) };
        Element::interface(obj, slot)
    }

    /// Takes out the elements of window `key` for which `gone` holds.
    fn take(&mut self, key: WindowKey, gone: impl Fn(Option<AccessId>) -> bool) -> Vec<Obj> {
        let keys: Vec<_> = self.map.keys().filter(|(k, id)| *k == key && gone(*id)).copied().collect();
        keys.iter().filter_map(|k| self.map.remove(k)).collect()
    }
}

/// What a provider method sees: the window and the node (None for the
/// window's root), and the cache to make other elements.
pub(crate) struct Cx<'a> {
    shared: &'a Weak<Shared>,
    key: WindowKey,
    hwnd: HWND,
    pub snap: Option<&'a Snapshot>,
    pub item: Option<&'a Item>,
    cache: &'a mut Cache,
    link: &'a Link,
}

impl Cx<'_> {
    /// Element `id` (None: the root) as interface `slot`, with a reference
    /// for the caller.
    pub fn element(&mut self, id: Option<AccessId>, slot: usize) -> P {
        self.cache.element(self.shared, self.key, id, slot)
    }

    /// A `SAFEARRAY` of elements.
    pub fn elements(&mut self, ids: Vec<AccessId>) -> SafeArray {
        unknown_array(ids.into_iter().map(|id| self.element(Some(id), SIMPLE)).collect())
    }

    /// Sends a pattern method's request; None: the method cannot run.
    pub fn send(&self, item: &Item, r: Option<Request>) -> Result<(), HRESULT> {
        match r {
            Some(r) => {
                self.link.request(self.key, r);
                Ok(())
            }
            None if item.disabled => Err(UIA_E_ELEMENTNOTENABLED),
            None => Err(UIA_E_INVALIDOPERATION),
        }
    }

    /// A window rectangle in screen pixels (left, top, width, height).
    pub fn screen_rect(&self, r: Rect) -> [f64; 4] {
        let (origin, scale) = window_place(self.hwnd);
        map::to_screen(r, scale, origin)
    }

    /// A point on the screen in window coordinates.
    pub fn window_point(&self, x: f64, y: f64) -> (f32, f32) {
        let (origin, scale) = window_place(self.hwnd);
        map::to_window(x, y, scale, origin)
    }
}

fn lock(shared: &Shared) -> MutexGuard<'_, Inner> {
    shared.inner.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `f` for element `id` of window `key`. Fails with
/// `UIA_E_ELEMENTNOTAVAILABLE` when the window or the node is gone.
pub(crate) fn access<R>(shared: &Weak<Shared>, key: WindowKey, id: Option<AccessId>, f: impl FnOnce(&mut Cx) -> Result<R, HRESULT>) -> Result<R, HRESULT> {
    let strong = shared.upgrade().ok_or(UIA_E_ELEMENTNOTAVAILABLE)?;
    let mut g = lock(&strong);
    let Inner { local, cache, .. } = &mut *g;
    let w = local.get(key).ok_or(UIA_E_ELEMENTNOTAVAILABLE)?;
    let Native::Win32 { hwnd } = w.native else { return Err(UIA_E_ELEMENTNOTAVAILABLE) };
    let snap = w.snap.as_ref();
    let item = match id {
        None => None,
        Some(id) => Some(snap.and_then(|s| s.get(id)).ok_or(UIA_E_ELEMENTNOTAVAILABLE)?),
    };
    f(&mut Cx { shared, key, hwnd, snap, item, cache, link: &strong.link })
}

/// Starts the UIA backend. It does nothing until the app gives a window's
/// `HWND` and a client asks it.
pub(crate) fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    let inner = Inner { local: Local::new(&options.app_name), cache: Cache::default(), hosts: Vec::new() };
    // forced on (`RF_ACCESSIBILITY=1`): snapshots before the first request
    if options.force {
        link.set_active(true);
    }
    let shared = Arc::new(Shared { inner: Mutex::new(inner), link, notify: raise_notification_fn() });
    Some(Box::new(move |u| update(&shared, u)))
}

/// One event to raise, with the provider it is raised on (one reference).
enum Raise {
    Event(Obj, i32),
    Property(Obj, i32, Variant, Variant),
    Structure(Obj, i32, Option<[i32; 5]>),
    Notify(Obj, String, bool),
}

/// What `update` does after it lets the state go.
#[derive(Default)]
struct After {
    raise: Vec<Raise>,
    /// Elements whose node or window went away.
    gone: Vec<Obj>,
    subclass: Vec<(WindowKey, HWND)>,
    /// Windows to let go: (hwnd, subclass data).
    unhost: Vec<(HWND, usize)>,
}

/// Keeps an update and announces what it changed (on the UI thread).
fn update(shared: &Arc<Shared>, u: Update) {
    // SAFETY: a plain query (UIA does not call the providers for it).
    let listening = || unsafe { UiaClientsAreListening() != 0 };
    let mut after = After::default();
    {
        let mut g = lock(shared);
        let applied = g.local.update(u);
        let weak = Arc::downgrade(shared);
        let g = &mut *g;
        // a client asked (`WM_GETOBJECT`) and still listens
        let on = || shared.link.is_active() && listening();
        match applied {
            Applied::Native { key, old } => {
                if let Native::Win32 { hwnd } = old {
                    unhost(g, hwnd, &mut after);
                }
                if let Some(Native::Win32 { hwnd }) = g.local.get(key).map(|w| w.native)
                    && !g.hosts.iter().any(|h| h.hwnd == hwnd)
                {
                    after.subclass.push((key, hwnd));
                }
            }
            Applied::First(key) if on() => {
                // the root had no children before: UIA asks again
                after.raise.push(Raise::Structure(Obj(g.cache.element(&weak, key, None, SIMPLE)), CHILDREN_INVALIDATED, None));
            }
            Applied::Changes { key, old, changes } => {
                let Inner { local, cache, .. } = g;
                let Some(new) = local.get(key).and_then(|w| w.snap.as_ref()) else { return };
                if on() {
                    after.raise = map::events(&old, new, &changes).into_iter().map(|e| raise(cache, &weak, key, e)).collect();
                }
                if changes.iter().any(|c| matches!(c, crate::Change::Children { .. })) {
                    after.gone = cache.take(key, |id| id.is_some_and(|id| new.get(id).is_none()));
                }
            }
            Applied::Window { key, focus: true, .. } if on() => {
                let w = g.local.get(key);
                if let Some(id) = w.filter(|w| w.focused).and_then(|w| w.snap.as_ref()?.focus) {
                    after.raise.push(Raise::Event(Obj(g.cache.element(&weak, key, Some(id), SIMPLE)), map::E_FOCUS_CHANGED));
                }
            }
            Applied::Closed(w) => {
                if let Native::Win32 { hwnd } = w.native {
                    unhost(g, hwnd, &mut after);
                }
                after.gone.extend(g.cache.take(w.key, |_| true));
            }
            Applied::Quit => {
                for hwnd in g.hosts.iter().map(|h| h.hwnd).collect::<Vec<_>>() {
                    unhost(g, hwnd, &mut after);
                }
                after.gone.extend(g.cache.map.drain().map(|(_, o)| o));
            }
            _ => {}
        }
    }
    // (an old window first: the new one may be the same)
    for (hwnd, data) in after.unhost {
        // SAFETY: on the window's thread, with the data we gave it.
        unsafe { unsubclass(hwnd, data) };
    }
    for (key, hwnd) in after.subclass {
        host(shared, key, hwnd);
    }
    for r in after.raise {
        fire(shared, r);
    }
    for o in after.gone {
        // SAFETY: our own live object; UIA lets go of it.
        unsafe { UiaDisconnectProvider(o.0) };
    }
}

/// Turns a `uia_map` event into one to raise, with its provider.
fn raise(cache: &mut Cache, weak: &Weak<Shared>, key: WindowKey, e: UiaEvent) -> Raise {
    let mut el = |id: Option<AccessId>| Obj(cache.element(weak, key, id, SIMPLE));
    match e {
        UiaEvent::Focus(id) => Raise::Event(el(Some(id)), map::E_FOCUS_CHANGED),
        UiaEvent::Event(id, event) => Raise::Event(el(Some(id)), event),
        UiaEvent::Property { id, prop, old: a, new: b } => {
            let target = el(Some(id));
            let mut other = |id: AccessId| cache.element(weak, key, Some(id), SIMPLE);
            Raise::Property(target, prop, Variant::of(&a, &mut other), Variant::of(&b, &mut other))
        }
        UiaEvent::ChildAdded(child) => Raise::Structure(el(Some(child)), CHILD_ADDED, Some(map::runtime_id(child))),
        // (the removed child is only in the old snapshot; its id is enough)
        UiaEvent::ChildRemoved { parent, child } => Raise::Structure(el(parent), CHILD_REMOVED, Some(map::runtime_id(child))),
        UiaEvent::ChildrenInvalidated(parent) => Raise::Structure(el(parent), CHILDREN_INVALIDATED, parent.map(map::runtime_id)),
        UiaEvent::Notify { id, text, assertive } => Raise::Notify(el(Some(id)), text, assertive),
    }
}

/// Raises one event (without the lock).
fn fire(shared: &Shared, r: Raise) {
    // SAFETY: the providers are our own live objects; the variants and
    // strings live until the calls return (UIA copies what it keeps).
    unsafe {
        match r {
            Raise::Event(p, id) => {
                UiaRaiseAutomationEvent(p.0, id);
            }
            Raise::Property(p, id, old, new) => {
                // passed by value: the copies are ours to clear, so the
                // originals are cleared when they drop
                UiaRaiseAutomationPropertyChangedEvent(p.0, id, std::ptr::read(&old), std::ptr::read(&new));
            }
            Raise::Structure(p, kind, id) => {
                let mut id = id;
                let (ptr, len) = id.as_mut().map_or((std::ptr::null_mut(), 0), |a| (a.as_mut_ptr(), a.len() as i32));
                UiaRaiseStructureChangedEvent(p.0, kind, ptr, len);
            }
            Raise::Notify(p, text, assertive) => match shared.notify {
                Some(notify) => {
                    let (text, activity) = (bstr(&text), bstr("renderfi-live"));
                    let processing = if assertive { PROCESSING_IMPORTANT_MOST_RECENT } else { PROCESSING_MOST_RECENT };
                    notify(p.0, NOTIFICATION_OTHER, processing, text, activity);
                    SysFreeString(text);
                    SysFreeString(activity);
                }
                // older Windows: the live region (its LiveSetting) says it
                None => {
                    UiaRaiseAutomationEvent(p.0, map::E_LIVE_REGION_CHANGED);
                }
            },
        }
    }
}

/// Subclasses window `hwnd` so it answers UIA.
fn host(shared: &Arc<Shared>, key: WindowKey, hwnd: HWND) {
    let data = Weak::into_raw(Arc::downgrade(shared)) as usize;
    // SAFETY: on the window's thread (the UI thread); the data is a Weak
    // that `subclass_proc` borrows and `unsubclass` frees.
    unsafe {
        if SetWindowSubclass(hwnd, subclass_proc, SUBCLASS_ID, data) != 0 {
            lock(shared).hosts.push(Host { key, hwnd, data });
        } else {
            drop(Weak::from_raw(data as *const Shared));
        }
    }
}

/// Forgets window `hwnd`: it is let go (after the lock) and its elements
/// go away.
fn unhost(g: &mut Inner, hwnd: HWND, after: &mut After) {
    if let Some(i) = g.hosts.iter().position(|h| h.hwnd == hwnd) {
        let h = g.hosts.remove(i);
        after.gone.extend(g.cache.take(h.key, |_| true));
        after.unhost.push((h.hwnd, h.data));
    }
}

/// Removes our subclass and tells UIA the window has no provider any more.
///
/// # Safety
/// On the window's thread, with the data given to `SetWindowSubclass`.
unsafe fn unsubclass(hwnd: HWND, data: usize) {
    // SAFETY: by the contract above; the Weak is freed once, when the
    // subclass really went away.
    unsafe {
        UiaReturnRawElementProvider(hwnd, 0, 0, std::ptr::null_mut());
        if RemoveWindowSubclass(hwnd, subclass_proc, SUBCLASS_ID) != 0 {
            drop(Weak::from_raw(data as *const Shared));
        }
    }
}

/// The window's root provider for `hwnd` (a new reference).
fn root_for(shared: &Arc<Shared>, hwnd: HWND) -> Option<P> {
    let mut g = lock(shared);
    let key = g.local.by_native(Native::Win32 { hwnd })?.key;
    Some(g.cache.element(&Arc::downgrade(shared), key, None, SIMPLE))
}

unsafe extern "system" fn subclass_proc(hwnd: HWND, msg: u32, wparam: usize, lparam: isize, _id: usize, data: usize) -> isize {
    // SAFETY: `data` is the Weak of `host`, alive while the subclass is;
    // it is borrowed here (not dropped) except when the window goes away.
    unsafe {
        let weak = ManuallyDrop::new(Weak::from_raw(data as *const Shared));
        match msg {
            WM_GETOBJECT if lparam as i32 == UIA_ROOT_OBJECT_ID => {
                if let Some(s) = weak.upgrade()
                    && let Some(root) = root_for(&s, hwnd)
                {
                    if !s.link.is_active() {
                        // a screen reader listens: the UI sends snapshots now
                        s.link.set_active(true);
                    }
                    let answer = UiaReturnRawElementProvider(hwnd, wparam, lparam, root);
                    release(root);
                    return answer;
                }
            }
            WM_NCDESTROY => {
                let mut after = After::default();
                if let Some(s) = weak.upgrade() {
                    unhost(&mut lock(&s), hwnd, &mut after);
                }
                for o in after.gone {
                    UiaDisconnectProvider(o.0);
                }
                if after.unhost.is_empty() {
                    // the state is gone already: only the subclass is left
                    unsubclass(hwnd, data);
                } else {
                    for (hwnd, data) in after.unhost {
                        unsubclass(hwnd, data);
                    }
                }
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}
