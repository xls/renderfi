//! macOS: NSAccessibility (VoiceOver).
//!
//! - VoiceOver talks to the app in the process, on the main thread,
//!   through the window's content view (`RfView` of rf-platform). So there
//!   is no bus and no worker thread: the answers come from the last
//!   snapshot of each window, kept in a [`Local`] on the main thread.
//! - Each window with a view gets a root element: an `RfAccessElement`
//!   (a subclass of `NSAccessibilityElement`, made at run time with
//!   rf-objc). It is hung on the view with
//!   `rf_objc::set_accessibility_root`; `RfView`
//!   then gives it as its child and sends it hit tests and focus
//!   questions (see rf-platform's `view.rs`). The root stands for the
//!   snapshot's root item; its parent is the view.
//! - Each other item gets its own element when a screen reader first asks
//!   for it. The element knows only its window and item id; every answer
//!   is read from the snapshot. When the item leaves the snapshot the
//!   element gets `UIElementDestroyed`, is marked dead (it answers nothing
//!   from then on) and is let go.
//! - The first question to a root turns snapshots on
//!   (`link.set_active(true)`).
//! - What VoiceOver asks to do goes through `link.request(window, ..)`.
//! - What changed ([`crate::diff`]) becomes notifications
//!   (`macos_map::notes`).
//! - Frames are in screen points with y up: the view's rectangle on the
//!   screen (`convertRect:toView:` and `convertRectToScreen:`) with the
//!   item's window rectangle in it. Text ranges are UTF-16 (`NSRange`);
//!   the snapshot counts characters.
//!
//! All decisions without Objective-C (roles, values, actions,
//! notifications, coordinates, offsets) are in `macos_map.rs`, tested on
//! every OS. Only public AppKit API.

use super::local::{Applied, Local};
use super::macos_map::{self as map, Act, NameAs, Note, Val};
use crate::{AccessId, Item, Link, Native, Options, Request, Snapshot, Update, WindowKey, text};
use renderfi::NodeId;
use rf_objc::encoding::{BOOL, ID, NSINTEGER, NSPOINT, NSRANGE, NSRECT, SEL, VOID};
use rf_objc::{Bool, Class, ClassBuilder, Id, NIL, NSInteger, NSPoint, NSRange, NSRect, Sel, YES, class, imp, msg, msg_stret, msg_super, nsstring, sel};
use rf_util::FastMap;
use std::ffi::{CStr, c_void};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    static NSAccessibilityFocusedUIElementChangedNotification: Id;
    static NSAccessibilityValueChangedNotification: Id;
    static NSAccessibilityTitleChangedNotification: Id;
    static NSAccessibilityLayoutChangedNotification: Id;
    static NSAccessibilityCreatedNotification: Id;
    static NSAccessibilityUIElementDestroyedNotification: Id;
    static NSAccessibilitySelectedChildrenChangedNotification: Id;
    static NSAccessibilitySelectedRowsChangedNotification: Id;
    static NSAccessibilitySelectedTextChangedNotification: Id;
    static NSAccessibilityRowExpandedNotification: Id;
    static NSAccessibilityRowCollapsedNotification: Id;
    static NSAccessibilityAnnouncementRequestedNotification: Id;
    static NSAccessibilityAnnouncementKey: Id;
    static NSAccessibilityPriorityKey: Id;
    fn NSAccessibilityPostNotification(element: Id, notification: Id);
    fn NSAccessibilityPostNotificationWithUserInfo(element: Id, notification: Id, user_info: Id);
    fn NSAccessibilityRoleDescription(role: Id, subrole: Id) -> Id;
}

/// `NSAccessibilityPriorityHigh` and `NSAccessibilityPriorityMedium`.
const PRIORITY_HIGH: NSInteger = 90;
const PRIORITY_MEDIUM: NSInteger = 50;

// The ivars of an element: all plain numbers in pointer ivars.
/// The `Shared` state (not owned; see [`kill`]).
const BRIDGE: &CStr = c"rfBridge";
const KEY: &CStr = c"rfKey";
const NODE: &CStr = c"rfNode";
const PART: &CStr = c"rfPart";
/// [`DEAD`], [`ROOT`] or [`ITEM`].
const KIND: &CStr = c"rfKind";

/// An element whose item is gone, or whose bridge stopped: it answers nothing.
const DEAD: usize = 0;
/// The root element of a window (the snapshot's root item).
const ROOT: usize = 1;
/// The element of one item.
const ITEM: usize = 2;

/// What the bridge keeps. Only used on the main thread.
struct Inner {
    local: Local,
    link: Link,
    /// Where this state lives, for the elements' `BRIDGE` ivar.
    me: *const Shared,
    /// The root element of each window that has a view (owned).
    roots: Vec<(WindowKey, Id)>,
    /// The elements made for items so far (owned).
    elements: FastMap<(WindowKey, AccessId), Id>,
    /// Snapshots were turned on.
    started: bool,
}

struct Shared(Mutex<Inner>);

// SAFETY: the object pointers in `Inner` are AppKit objects that are only
// used on the main thread: the UI thread of an app on macOS is the main
// thread, so `post` runs there, and AppKit calls the elements there. The
// mutex only proves to the compiler that the two never overlap; nobody
// waits on it.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}

/// The mutex, or None while it is held: a call from AppKit that comes back
/// into the bridge while it is inside its own AppKit call.
fn try_lock(shared: &Shared) -> Option<MutexGuard<'_, Inner>> {
    match shared.0.try_lock() {
        Ok(g) => Some(g),
        Err(TryLockError::Poisoned(p)) => Some(p.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

impl Inner {
    /// The snapshot of window `key` and an item of it (None: the root item).
    fn find(&self, key: WindowKey, id: Option<AccessId>) -> Option<(&Snapshot, &Item)> {
        let s = self.local.get(key)?.snap.as_ref()?;
        let item = match id {
            Some(id) => s.get(id)?,
            None => s.root()?,
        };
        Some((s, item))
    }

    fn root(&self, key: WindowKey) -> Id {
        self.roots.iter().find(|r| r.0 == key).map_or(NIL, |r| r.1)
    }

    /// The element of an item: the root element for the root item, else
    /// the item's own element, made when first asked for.
    fn element(&mut self, key: WindowKey, id: AccessId) -> Id {
        if self.find(key, None).is_some_and(|(_, r)| r.id == id) {
            return self.root(key);
        }
        let me = self.me;
        // SAFETY: main thread; `me` is the live state (it owns this map).
        *self.elements.entry((key, id)).or_insert_with(|| unsafe { make_element(me, key, ITEM, id) })
    }

    /// The element of an item only when it was made already (or is the root).
    fn made(&self, key: WindowKey, id: AccessId) -> Id {
        if self.find(key, None).is_some_and(|(_, r)| r.id == id) {
            return self.root(key);
        }
        self.elements.get(&(key, id)).copied().unwrap_or(NIL)
    }

    fn elements_of(&mut self, key: WindowKey, ids: &[AccessId]) -> Vec<Id> {
        ids.iter().map(|&id| self.element(key, id)).collect()
    }

    /// Lets go of the elements of window `key` (all windows: None) after
    /// they get `UIElementDestroyed`, and of their roots.
    fn drop_windows(&mut self, key: Option<WindowKey>, out: &mut Out) {
        let ids: Vec<(WindowKey, AccessId)> = self.elements.keys().filter(|k| key.is_none_or(|w| k.0 == w)).copied().collect();
        for k in ids {
            if let Some(e) = self.elements.remove(&k) {
                out.destroy(e);
            }
        }
        let (gone, kept): (Vec<_>, Vec<_>) = self.roots.drain(..).partition(|r| key.is_none_or(|w| r.0 == w));
        self.roots = kept;
        for (_, root) in gone {
            // SAFETY: main thread; our own live root.
            unsafe { detach(root) };
            out.destroy(root);
        }
    }
}

/// What to do after the lock is let go: notifications to post, then
/// elements to release.
#[derive(Default)]
struct Out {
    notes: Vec<(Id, Id)>,
    announcements: Vec<(String, bool)>,
    release: Vec<Id>,
}

impl Out {
    /// An element (owned) that goes: dead now, destroyed and released later.
    fn destroy(&mut self, e: Id) {
        // SAFETY: main thread; a live element we own.
        unsafe { kill(e) };
        // SAFETY: AppKit's constant string.
        self.notes.push((e, unsafe { NSAccessibilityUIElementDestroyedNotification }));
        self.release.push(e);
    }

    fn send(self) {
        // SAFETY: main thread. Every element is live (we still own it); the
        // notification names are AppKit's constants.
        unsafe {
            for (e, name) in self.notes {
                if !e.is_null() {
                    NSAccessibilityPostNotification(e, name);
                }
            }
            for (text, high) in self.announcements {
                let keys = [NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey];
                let priority = msg![Id; class!("NSNumber"), "numberWithInteger:", if high { PRIORITY_HIGH } else { PRIORITY_MEDIUM }];
                let values = [nsstring(&text).autorelease(), priority];
                let info = msg![Id; class!("NSDictionary"), "dictionaryWithObjects:forKeys:count:", values.as_ptr(), keys.as_ptr(), 2usize];
                let app = msg![Id; class!("NSApplication"), "sharedApplication"];
                NSAccessibilityPostNotificationWithUserInfo(app, NSAccessibilityAnnouncementRequestedNotification, info);
            }
            for e in self.release {
                rf_objc::release(e);
            }
        }
    }
}

/// The bridge, as owned by the `post` function.
struct Backend(Arc<Shared>);

impl Backend {
    fn post(&self, u: Update) {
        let _pool = rf_objc::Pool::new();
        let mut out = Out::default();
        {
            let Some(mut inner) = try_lock(&self.0) else { return };
            let applied = inner.local.update(u);
            apply(&mut inner, applied, &mut out);
        }
        out.send();
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        // (the bridge also says Quit first; a second time does nothing)
        self.post(Update::Quit);
    }
}

pub(crate) fn start(options: Options, link: Link) -> Option<Box<dyn Fn(Update) + Send>> {
    if options.force {
        link.set_active(true);
    }
    let inner = Inner { local: Local::new(&options.app_name), link, me: std::ptr::null(), roots: Vec::new(), elements: FastMap::default(), started: options.force };
    let shared = Arc::new(Shared(Mutex::new(inner)));
    try_lock(&shared)?.me = Arc::as_ptr(&shared);
    let backend = Backend(shared);
    Some(Box::new(move |u| backend.post(u)))
}

/// Turns what an update changed into AppKit calls.
fn apply(inner: &mut Inner, applied: Applied, out: &mut Out) {
    match applied {
        Applied::Nothing => {}
        Applied::Window { key, title, focus } => {
            let (root, focused) = match inner.find(key, None) {
                Some((s, r)) => (r.id, s.focus),
                None => return,
            };
            // the root's label falls back to the title
            if title {
                note(inner, key, Note::TitleChanged(root), out);
            }
            // a window that comes to the front says where its focus is
            if let Some(f) = focused.filter(|_| focus && inner.local.get(key).is_some_and(|w| w.focused)) {
                note(inner, key, Note::FocusedUIElementChanged(f), out);
            }
        }
        Applied::First(key) => {
            note(inner, key, Note::LayoutChanged(None), out);
            if let Some(f) = inner.find(key, None).and_then(|(s, _)| s.focus) {
                note(inner, key, Note::FocusedUIElementChanged(f), out);
            }
        }
        Applied::Changes { key, old, changes } => {
            let Some((new, _)) = inner.find(key, None) else { return };
            let gone = map::gone(inner.elements.keys().filter(|k| k.0 == key).map(|k| k.1), new);
            let notes = map::notes(&old, new, &changes);
            for id in gone {
                if let Some(e) = inner.elements.remove(&(key, id)) {
                    out.destroy(e);
                }
            }
            for n in notes {
                note(inner, key, n, out);
            }
        }
        Applied::Native { key, .. } => {
            let root = inner.root(key);
            let view = match inner.local.get(key).map(|w| w.native) {
                Some(Native::AppKit { view, .. }) if view != 0 => view as Id,
                _ => NIL,
            };
            if !root.is_null() {
                // SAFETY: main thread; our own live root.
                unsafe { detach(root) };
            }
            if view.is_null() {
                if !root.is_null() {
                    inner.roots.retain(|r| r.0 != key);
                    out.destroy(root);
                }
                return;
            }
            let root = if root.is_null() {
                // SAFETY: main thread; `me` is the live state.
                let r = unsafe { make_element(inner.me, key, ROOT, AccessId::node(NodeId(0))) };
                inner.roots.push((key, r));
                r
            } else {
                root
            };
            // SAFETY: main thread; rf-app gives the live content view of the
            // window. NSAccessibilityElement keeps its parent weakly, so a
            // view that goes first leaves no dangling pointer behind.
            unsafe {
                msg![(); root, "setAccessibilityParent:", view];
                rf_objc::set_accessibility_root(view, root);
            }
        }
        Applied::Closed(w) => inner.drop_windows(Some(w.key), out),
        Applied::Quit => inner.drop_windows(None, out),
    }
}

/// The AppKit name of a notification (nil for announcements, which have
/// their own call).
fn post_name(n: &Note) -> Id {
    // SAFETY: reading AppKit's constant strings.
    unsafe {
        match n {
            Note::FocusedUIElementChanged(_) => NSAccessibilityFocusedUIElementChangedNotification,
            Note::ValueChanged(_) => NSAccessibilityValueChangedNotification,
            Note::TitleChanged(_) => NSAccessibilityTitleChangedNotification,
            Note::LayoutChanged(_) => NSAccessibilityLayoutChangedNotification,
            Note::Created(_) => NSAccessibilityCreatedNotification,
            Note::SelectedChildrenChanged(_) => NSAccessibilitySelectedChildrenChangedNotification,
            Note::SelectedRowsChanged(_) => NSAccessibilitySelectedRowsChangedNotification,
            Note::SelectedTextChanged(_) => NSAccessibilitySelectedTextChangedNotification,
            Note::RowExpanded(_) => NSAccessibilityRowExpandedNotification,
            Note::RowCollapsed(_) => NSAccessibilityRowCollapsedNotification,
            Note::Announcement { .. } => NIL,
        }
    }
}

/// Posts one notification: the focus always, the others only on elements
/// a screen reader has seen (it does not know the rest).
fn note(inner: &mut Inner, key: WindowKey, n: Note, out: &mut Out) {
    let name = post_name(&n);
    let e = match n {
        Note::Announcement { text, high } => {
            out.announcements.push((text, high));
            return;
        }
        Note::FocusedUIElementChanged(id) => inner.element(key, id),
        // a new element only under one the screen reader knows
        Note::Created(id) => match inner.find(key, Some(id)).and_then(|(_, i)| i.parent) {
            Some(p) if !inner.made(key, p).is_null() => inner.element(key, id),
            _ => NIL,
        },
        Note::LayoutChanged(None) => inner.root(key),
        Note::LayoutChanged(Some(id))
        | Note::ValueChanged(id)
        | Note::TitleChanged(id)
        | Note::SelectedChildrenChanged(id)
        | Note::SelectedRowsChanged(id)
        | Note::SelectedTextChanged(id)
        | Note::RowExpanded(id)
        | Note::RowCollapsed(id) => inner.made(key, id),
    };
    if !e.is_null() {
        out.notes.push((e, name));
    }
}

// ---------------------------------------------------------------------
// Elements
// ---------------------------------------------------------------------

/// A new element (owned) of window `key`.
///
/// # Safety
/// Main thread; `me` is the live state.
unsafe fn make_element(me: *const Shared, key: WindowKey, kind: usize, id: AccessId) -> Id {
    // SAFETY: our class, whose plain init is NSAccessibilityElement's; the
    // ivars exist (they are added in `build_class`).
    unsafe {
        let e = rf_objc::new(element_class());
        rf_objc::set_ivar(e, BRIDGE, me as *mut c_void);
        rf_objc::set_ivar(e, KEY, key as usize as *mut c_void);
        rf_objc::set_ivar(e, NODE, id.node.0 as usize as *mut c_void);
        rf_objc::set_ivar(e, PART, id.part as usize as *mut c_void);
        rf_objc::set_ivar(e, KIND, kind as *mut c_void);
        e
    }
}

/// Marks an element dead: from now on it answers nothing, and it never
/// reads its `BRIDGE` pointer again (the state may go before a screen
/// reader lets go of the element).
///
/// # Safety
/// Main thread; `e` is a live element.
unsafe fn kill(e: Id) {
    // SAFETY: as the caller promises.
    unsafe { rf_objc::set_ivar(e, KIND, DEAD as *mut c_void) };
}

/// Takes a root off its view, if the view is still there.
///
/// # Safety
/// Main thread; `root` is a live root element.
unsafe fn detach(root: Id) {
    // SAFETY: the parent is kept weakly by NSAccessibilityElement: nil
    // when the view is gone, else a live view.
    unsafe {
        let view = msg_super![Id; root, class!("NSAccessibilityElement"), "accessibilityParent"];
        if !view.is_null() {
            rf_objc::set_accessibility_root(view, NIL);
        }
    }
}

/// The content view's rectangle on the screen (points, y up: x, y of its
/// bottom left corner, width, height), from a window's root element.
///
/// # Safety
/// Main thread; `root` is nil or a live root element.
unsafe fn view_on_screen(root: Id) -> Option<(f64, f64, f64, f64)> {
    if root.is_null() {
        return None;
    }
    // SAFETY: the root's parent is nil or the live view (see `detach`).
    unsafe {
        let view = msg_super![Id; root, class!("NSAccessibilityElement"), "accessibilityParent"];
        let window = if view.is_null() { NIL } else { msg![Id; view, "window"] };
        if window.is_null() {
            return None;
        }
        let bounds = msg_stret![NSRect; view, "bounds"];
        let in_window = msg_stret![NSRect; view, "convertRect:toView:", bounds, NIL];
        let s = msg_stret![NSRect; window, "convertRectToScreen:", in_window];
        Some((s.origin.x, s.origin.y, s.size.width, s.size.height))
    }
}

/// Runs `f` with the state, the window and the item (None: the root) of
/// `this`. None when the element is dead or the state is busy. The first
/// question to a root turns snapshots on.
fn with<R>(this: Id, f: impl FnOnce(&mut Inner, WindowKey, Option<AccessId>) -> Option<R>) -> Option<R> {
    // SAFETY: AppKit calls our methods with a live RfAccessElement, which
    // has these ivars; they hold plain numbers.
    let (shared, key, id, kind) = unsafe {
        let n = |name| rf_objc::get_ivar(this, name) as usize;
        (n(BRIDGE) as *const Shared, n(KEY) as WindowKey, AccessId { node: NodeId(n(NODE) as u64), part: n(PART) as u64 }, n(KIND))
    };
    if kind == DEAD || shared.is_null() {
        return None;
    }
    // SAFETY: a live element's bridge is live: elements are marked dead
    // before the state goes (`Backend` drop says Quit).
    let shared = unsafe { &*shared };
    let mut inner = try_lock(shared)?;
    if kind == ROOT && !inner.started {
        inner.started = true;
        inner.link.set_active(true);
    }
    f(&mut inner, key, (kind == ITEM).then_some(id))
}

/// An answer read from the snapshot and the item of `this`.
fn read<R>(this: Id, f: impl FnOnce(&Snapshot, &Item) -> Option<R>) -> Option<R> {
    with(this, |inner, key, id| {
        let (s, i) = inner.find(key, id)?;
        f(s, i)
    })
}

/// Sends the request `f` makes for the item of `this`; YES when there is one.
fn ask(this: Id, f: impl FnOnce(&Snapshot, &Item) -> Option<Request>) -> Bool {
    let sent = with(this, |inner, key, id| {
        let r = {
            let (s, i) = inner.find(key, id)?;
            f(s, i)?
        };
        inner.link.request(key, r);
        Some(())
    });
    Bool::new(sent.is_some())
}

/// The element of the item `f` picks, or nil.
fn one(this: Id, f: impl FnOnce(&Snapshot, &Item) -> Option<AccessId>) -> Id {
    with(this, |inner, key, id| {
        let pick = {
            let (s, i) = inner.find(key, id)?;
            f(s, i)?
        };
        Some(inner.element(key, pick))
    })
    .unwrap_or(NIL)
}

/// An array of the elements of the items `f` lists (empty when none).
fn many(this: Id, f: impl FnOnce(&Snapshot, &Item) -> Vec<AccessId>) -> Id {
    let ids = with(this, |inner, key, id| {
        let list = {
            let (s, i) = inner.find(key, id)?;
            f(s, i)
        };
        Some(inner.elements_of(key, &list))
    })
    .unwrap_or_default();
    // SAFETY: live elements (the state owns them).
    unsafe { rf_objc::ns_array(&ids) }
}

fn string(s: &str) -> Id {
    nsstring(s).autorelease()
}

fn number(v: f64) -> Id {
    // SAFETY: a class method with a double.
    unsafe { msg![Id; class!("NSNumber"), "numberWithDouble:", v] }
}

fn ns_rect((x, y, w, h): (f64, f64, f64, f64)) -> NSRect {
    NSRect::new(x, y, w, h)
}

fn ns_range((location, length): (usize, usize)) -> NSRange {
    NSRange { location, length }
}

// The methods. AppKit calls them on the main thread with a live element.

extern "C" fn ax_role(this: Id, _cmd: Sel) -> Id {
    string(read(this, |_, i| Some(map::role(i).0)).unwrap_or("AXGroup"))
}

extern "C" fn ax_subrole(this: Id, _cmd: Sel) -> Id {
    read(this, |_, i| map::role(i).1).map_or(NIL, string)
}

extern "C" fn ax_role_description(this: Id, _cmd: Sel) -> Id {
    let (role, sub, words) = read(this, |_, i| {
        let (r, s) = map::role(i);
        Some((r, s, map::role_words(i)))
    })
    .unwrap_or(("AXGroup", None, ""));
    // SAFETY: AppKit's function, with live strings (or nil for no subrole).
    let d = unsafe { NSAccessibilityRoleDescription(string(role), sub.map_or(NIL, string)) };
    // SAFETY: nil or a live NSString.
    let empty = d.is_null() || unsafe { msg![usize; d, "length"] } == 0;
    if empty || !words.is_empty() { string(words) } else { d }
}

/// The name, where [`map::name_as`] puts it; the root falls back to the
/// window title.
fn name_in(this: Id, place: NameAs) -> Id {
    let name = with(this, |inner, key, id| {
        let named = inner.find(key, id).filter(|(_, i)| map::name_as(i) == place).map(|(_, i)| i.name.clone()).filter(|n| !n.is_empty());
        match (named, id) {
            (Some(n), _) => Some(n),
            (None, None) if place == NameAs::Label => inner.local.get(key).map(|w| w.title.clone()),
            _ => None,
        }
    });
    name.map_or(NIL, |n| string(&n))
}

extern "C" fn ax_label(this: Id, _cmd: Sel) -> Id {
    name_in(this, NameAs::Label)
}

extern "C" fn ax_title(this: Id, _cmd: Sel) -> Id {
    name_in(this, NameAs::Title)
}

extern "C" fn ax_help(this: Id, _cmd: Sel) -> Id {
    read(this, |_, i| (!i.description.is_empty()).then(|| string(&i.description))).unwrap_or(NIL)
}

extern "C" fn ax_value(this: Id, _cmd: Sel) -> Id {
    read(this, |_, i| {
        Some(match map::value(i)? {
            Val::Number(n) => number(n),
            Val::Text(t) => string(t),
        })
    })
    .unwrap_or(NIL)
}

extern "C" fn ax_min_value(this: Id, _cmd: Sel) -> Id {
    read(this, |_, i| map::limits(i).map(|l| number(l.0))).unwrap_or(NIL)
}

extern "C" fn ax_max_value(this: Id, _cmd: Sel) -> Id {
    read(this, |_, i| map::limits(i).map(|l| number(l.1))).unwrap_or(NIL)
}

extern "C" fn ax_orientation(this: Id, _cmd: Sel) -> NSInteger {
    // NSAccessibilityOrientationVertical 1, Horizontal 2, Unknown 0
    read(this, |_, i| i.range.map(|_| if i.vertical { 1 } else { 2 })).unwrap_or(0)
}

extern "C" fn ax_frame(this: Id, _cmd: Sel) -> NSRect {
    with(this, |inner, key, id| {
        // SAFETY: main thread; the root is nil or live.
        let view = unsafe { view_on_screen(inner.root(key)) }?;
        Some(ns_rect(match id {
            None => view,
            Some(_) => map::to_screen(inner.find(key, id)?.1.bounds, view),
        }))
    })
    .unwrap_or_default()
}

extern "C" fn ax_parent(this: Id, _cmd: Sel) -> Id {
    // SAFETY: a live element.
    if unsafe { rf_objc::get_ivar(this, KIND) } as usize == ROOT {
        // the view (kept weakly by NSAccessibilityElement)
        // SAFETY: our superclass's own property.
        return unsafe { msg_super![Id; this, class!("NSAccessibilityElement"), "accessibilityParent"] };
    }
    with(this, |inner, key, id| {
        let parent = inner.find(key, id)?.1.parent;
        Some(match parent {
            Some(p) => inner.element(key, p),
            None => inner.root(key),
        })
    })
    .unwrap_or(NIL)
}

extern "C" fn ax_children(this: Id, _cmd: Sel) -> Id {
    many(this, |_, i| i.children.clone())
}

extern "C" fn ax_window(this: Id, _cmd: Sel) -> Id {
    with(this, |inner, key, _| {
        let root = inner.root(key);
        if root.is_null() {
            return None;
        }
        // SAFETY: the root's parent is nil or the live view.
        unsafe {
            let view = msg_super![Id; root, class!("NSAccessibilityElement"), "accessibilityParent"];
            Some(if view.is_null() { NIL } else { msg![Id; view, "window"] })
        }
    })
    .unwrap_or(NIL)
}

extern "C" fn ax_enabled(this: Id, _cmd: Sel) -> Bool {
    Bool::new(read(this, |_, i| Some(!i.disabled)).unwrap_or(false))
}

extern "C" fn ax_focused(this: Id, _cmd: Sel) -> Bool {
    Bool::new(read(this, |s, i| Some(s.focus == Some(i.id))).unwrap_or(false))
}

extern "C" fn ax_set_focused(this: Id, _cmd: Sel, on: Bool) {
    if on.get() {
        ask(this, |_, i| map::set_focused(i));
    }
}

extern "C" fn answer_yes(_this: Id, _cmd: Sel) -> Bool {
    YES
}

extern "C" fn ax_press(this: Id, _cmd: Sel) -> Bool {
    ask(this, |_, i| map::action(i, Act::Press))
}

extern "C" fn ax_increment(this: Id, _cmd: Sel) -> Bool {
    ask(this, |_, i| map::action(i, Act::Increment))
}

extern "C" fn ax_decrement(this: Id, _cmd: Sel) -> Bool {
    ask(this, |_, i| map::action(i, Act::Decrement))
}

extern "C" fn ax_show_menu(this: Id, _cmd: Sel) -> Bool {
    ask(this, |_, i| map::action(i, Act::ShowMenu))
}

extern "C" fn ax_cancel(this: Id, _cmd: Sel) -> Bool {
    ask(this, |_, i| map::action(i, Act::Cancel))
}

extern "C" fn ax_set_value(this: Id, _cmd: Sel, value: Id) {
    if value.is_null() {
        return;
    }
    // SAFETY: a live object from AppKit: an NSString or an NSNumber.
    let (text, n) = unsafe {
        if msg![Bool; value, "isKindOfClass:", class!("NSString")].get() {
            (Some(rf_objc::string_from(value)), 0.0)
        } else if msg![Bool; value, "isKindOfClass:", class!("NSNumber")].get() {
            (None, msg![f64; value, "doubleValue"])
        } else {
            return;
        }
    };
    ask(this, |_, i| map::set_value(i, text.as_deref().map_or(Val::Number(n), Val::Text)));
}

extern "C" fn ax_expanded(this: Id, _cmd: Sel) -> Bool {
    Bool::new(read(this, |_, i| i.expanded).unwrap_or(false))
}

extern "C" fn ax_set_expanded(this: Id, _cmd: Sel, open: Bool) {
    ask(this, |_, i| map::set_expanded(i, open.get()));
}

extern "C" fn ax_selected(this: Id, _cmd: Sel) -> Bool {
    Bool::new(read(this, |_, i| Some(i.selected)).unwrap_or(false))
}

extern "C" fn ax_set_selected(this: Id, _cmd: Sel, on: Bool) {
    ask(this, |_, i| map::set_selected(i, on.get()));
}

extern "C" fn ax_selected_children(this: Id, _cmd: Sel) -> Id {
    many(this, |s, i| if i.selects_children() { s.selected_under(i.id) } else { Vec::new() })
}

extern "C" fn ax_title_element(this: Id, _cmd: Sel) -> Id {
    one(this, |s, i| s.relations(i.id).into_iter().find(|r| r.0 == crate::RelationKind::LabelledBy).and_then(|r| r.1.first().copied()))
}

extern "C" fn ax_linked(this: Id, _cmd: Sel) -> Id {
    many(this, |s, i| s.relations(i.id).into_iter().filter(|r| r.0 == crate::RelationKind::ControllerFor).flat_map(|r| r.1).collect())
}

// Text. Ranges in and out are UTF-16; the snapshot counts characters.

/// The item's text, for the text methods ("" for items without text).
fn text_of(i: &Item) -> &str {
    i.text().unwrap_or("")
}

extern "C" fn ax_number_of_characters(this: Id, _cmd: Sel) -> NSInteger {
    read(this, |_, i| Some(map::utf16_len(text_of(i)) as NSInteger)).unwrap_or(0)
}

extern "C" fn ax_selected_text(this: Id, _cmd: Sel) -> Id {
    read(this, |s, i| map::selection(s, i).map(|(a, b)| string(text::slice(text_of(i), a, b)))).unwrap_or(NIL)
}

extern "C" fn ax_selected_text_range(this: Id, _cmd: Sel) -> NSRange {
    // text without a caret: the start
    read(this, |s, i| map::selection(s, i).or_else(|| i.text().map(|_| (0, 0))).map(|(a, b)| ns_range(map::to_utf16_range(text_of(i), a, b))))
        .unwrap_or(NSRange { location: rf_objc::NS_NOT_FOUND, length: 0 })
}

extern "C" fn ax_set_selected_text_range(this: Id, _cmd: Sel, r: NSRange) {
    ask(this, |_, i| {
        let (a, b) = map::from_utf16_range(text_of(i), r.location, r.length);
        map::set_text_selection(i, a, b)
    });
}

extern "C" fn ax_visible_character_range(this: Id, _cmd: Sel) -> NSRange {
    read(this, |_, i| Some(NSRange { location: 0, length: map::utf16_len(text_of(i)) })).unwrap_or_default()
}

extern "C" fn ax_insertion_line(this: Id, _cmd: Sel) -> NSInteger {
    read(this, |s, i| map::caret(s, i).map(|c| map::line_of(&map::lines(i), c) as NSInteger)).unwrap_or(0)
}

extern "C" fn ax_line_for_index(this: Id, _cmd: Sel, index: NSInteger) -> NSInteger {
    read(this, |_, i| {
        let at = map::char_of_utf16(text_of(i), index.max(0) as usize);
        Some(map::line_of(&map::lines(i), at) as NSInteger)
    })
    .unwrap_or(0)
}

extern "C" fn ax_range_for_line(this: Id, _cmd: Sel, line: NSInteger) -> NSRange {
    read(this, |_, i| {
        let (a, b) = *map::lines(i).get(usize::try_from(line).ok()?)?;
        Some(ns_range(map::to_utf16_range(text_of(i), a, b)))
    })
    .unwrap_or_default()
}

extern "C" fn ax_string_for_range(this: Id, _cmd: Sel, r: NSRange) -> Id {
    read(this, |_, i| {
        let s = text_of(i);
        let (a, b) = map::from_utf16_range(s, r.location, r.length);
        Some(string(text::slice(s, a, b)))
    })
    .unwrap_or(NIL)
}

extern "C" fn ax_attributed_string_for_range(this: Id, _cmd: Sel, r: NSRange) -> Id {
    let plain = ax_string_for_range(this, _cmd, r);
    if plain.is_null() {
        return NIL;
    }
    // SAFETY: a plain alloc/initWithString: with a live string; we give the
    // object to the autorelease pool.
    unsafe {
        let a = msg![Id; class!("NSAttributedString"), "alloc"];
        msg![Id; msg![Id; a, "initWithString:", plain], "autorelease"]
    }
}

extern "C" fn ax_range_for_index(this: Id, _cmd: Sel, index: NSInteger) -> NSRange {
    read(this, |_, i| {
        let s = text_of(i);
        let at = map::char_of_utf16(s, index.max(0) as usize);
        Some(ns_range(map::to_utf16_range(s, at, (at + 1).min(text::char_count(s)))))
    })
    .unwrap_or_default()
}

extern "C" fn ax_style_range(this: Id, _cmd: Sel, _index: NSInteger) -> NSRange {
    // one style for the whole text
    ax_visible_character_range(this, _cmd)
}

extern "C" fn ax_frame_for_range(this: Id, _cmd: Sel, r: NSRange) -> NSRect {
    with(this, |inner, key, id| {
        // SAFETY: main thread; the root is nil or live.
        let view = unsafe { view_on_screen(inner.root(key)) }?;
        let (_, i) = inner.find(key, id)?;
        let s = text_of(i);
        let (a, b) = map::from_utf16_range(s, r.location, r.length);
        let rect = match &i.geometry {
            Some(g) if !s.is_empty() => g.range_rect(s, a.min(text::char_count(s) - 1), b),
            _ => i.bounds,
        };
        Some(ns_rect(map::to_screen(rect, view)))
    })
    .unwrap_or_default()
}

extern "C" fn ax_range_for_position(this: Id, _cmd: Sel, p: NSPoint) -> NSRange {
    with(this, |inner, key, id| {
        // SAFETY: main thread; the root is nil or live.
        let view = unsafe { view_on_screen(inner.root(key)) }?;
        let (_, i) = inner.find(key, id)?;
        let (x, y) = map::from_screen(p.x, p.y, view);
        let b = i.bounds;
        let inside = x >= b.x && y >= b.y && x < b.x + b.width && y < b.y + b.height;
        let s = text_of(i);
        let g = i.geometry.as_ref().filter(|_| inside && !s.is_empty())?;
        let at = g.offset_at(s, x, y);
        Some(ns_range(map::to_utf16_range(s, at, at + 1)))
    })
    .unwrap_or(NSRange { location: rf_objc::NS_NOT_FOUND, length: 0 })
}

// Tables and outlines.

extern "C" fn ax_rows(this: Id, _cmd: Sel) -> Id {
    many(this, map::rows)
}

extern "C" fn ax_selected_rows(this: Id, _cmd: Sel) -> Id {
    many(this, |s, i| map::rows(s, i).into_iter().filter(|&r| s.get(r).is_some_and(|r| r.selected)).collect())
}

extern "C" fn ax_row_count(this: Id, _cmd: Sel) -> NSInteger {
    read(this, |s, i| map::table_size(s, i).map(|t| t.0 as NSInteger)).unwrap_or(0)
}

extern "C" fn ax_column_count(this: Id, _cmd: Sel) -> NSInteger {
    read(this, |s, i| map::table_size(s, i).map(|t| t.1 as NSInteger)).unwrap_or(0)
}

extern "C" fn ax_index(this: Id, _cmd: Sel) -> NSInteger {
    read(this, |s, i| map::row_index(s, i).map(|r| r as NSInteger)).unwrap_or(0)
}

extern "C" fn ax_row_index_range(this: Id, _cmd: Sel) -> NSRange {
    read(this, |s, i| map::cell_place(s, i).map(|p| ns_range((p.0, 1)))).unwrap_or_default()
}

extern "C" fn ax_column_index_range(this: Id, _cmd: Sel) -> NSRange {
    read(this, |s, i| map::cell_place(s, i).map(|p| ns_range((p.1, 1)))).unwrap_or_default()
}

extern "C" fn ax_cell(this: Id, _cmd: Sel, column: NSInteger, row: NSInteger) -> Id {
    one(this, |s, i| map::cell_at(s, i, usize::try_from(row).ok()?, usize::try_from(column).ok()?))
}

extern "C" fn ax_disclosure_level(this: Id, _cmd: Sel) -> NSInteger {
    read(this, |_, i| Some(map::disclosure_level(i) as NSInteger)).unwrap_or(0)
}

extern "C" fn ax_disclosed_by(this: Id, _cmd: Sel) -> Id {
    one(this, |s, i| s.ancestor(i.id, |a| a.role == "treeitem").map(|a| a.id))
}

// Hit tests and the focus.

extern "C" fn ax_hit_test(this: Id, _cmd: Sel, p: NSPoint) -> Id {
    let hit = with(this, |inner, key, id| {
        // SAFETY: main thread; the root is nil or live.
        let view = unsafe { view_on_screen(inner.root(key)) }?;
        let (x, y) = map::from_screen(p.x, p.y, view);
        let pick = {
            let (s, top) = inner.find(key, id)?;
            s.at_point(x, y).map(|h| h.id).filter(|&h| s.is_under(h, top.id))?
        };
        Some(inner.element(key, pick))
    });
    hit.unwrap_or(this)
}

extern "C" fn ax_focused_element(this: Id, _cmd: Sel) -> Id {
    let focus = with(this, |inner, key, _| {
        let f = inner.find(key, None)?.0.focus?;
        Some(inner.element(key, f))
    });
    focus.unwrap_or(this)
}

/// Which actions and setters an element has: AppKit lists and offers
/// only the allowed ones.
extern "C" fn ax_selector_allowed(this: Id, _cmd: Sel, selector: Sel) -> Bool {
    let act = |a: Act| move |_: &Snapshot, i: &Item| Some(map::action(i, a).is_some());
    let answer = if selector == sel!("accessibilityPerformPress") {
        read(this, act(Act::Press))
    } else if selector == sel!("accessibilityPerformIncrement") {
        read(this, act(Act::Increment))
    } else if selector == sel!("accessibilityPerformDecrement") {
        read(this, act(Act::Decrement))
    } else if selector == sel!("accessibilityPerformShowMenu") {
        read(this, act(Act::ShowMenu))
    } else if selector == sel!("accessibilityPerformCancel") {
        read(this, act(Act::Cancel))
    } else if selector == sel!("setAccessibilityValue:") {
        read(this, |_, i| Some(map::value_settable(i)))
    } else if selector == sel!("setAccessibilityFocused:") {
        read(this, |_, i| Some(map::set_focused(i).is_some()))
    } else if selector == sel!("setAccessibilitySelectedTextRange:") {
        read(this, |_, i| Some(map::set_text_selection(i, 0, 0).is_some()))
    } else if selector == sel!("setAccessibilityExpanded:") || selector == sel!("setAccessibilityDisclosed:") {
        read(this, |_, i| Some(map::set_expanded(i, true).is_some()))
    } else if selector == sel!("setAccessibilitySelected:") {
        read(this, |_, i| Some(i.selected || map::set_selected(i, true).is_some()))
    } else {
        // SAFETY: the superclass's own method, with a selector.
        return unsafe { msg_super![Bool; this, class!("NSAccessibilityElement"), "isAccessibilitySelectorAllowed:", selector] };
    };
    Bool::new(answer.unwrap_or(false))
}

// ---------------------------------------------------------------------
// The class
// ---------------------------------------------------------------------

/// `RfAccessElement`, made once.
fn element_class() -> Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    *CLASS.get_or_init(|| build_class() as usize) as Class
}

fn build_class() -> Class {
    // SAFETY: NSAccessibilityElement is a class (macOS 10.10 and later).
    let mut b = unsafe { ClassBuilder::new(c"RfAccessElement", class!("NSAccessibilityElement")) }.expect("the class RfAccessElement exists once");
    for name in [BRIDGE, KEY, NODE, PART, KIND] {
        b.add_pointer_ivar(name);
    }
    type Get = extern "C" fn(Id, Sel) -> Id;
    type Flag = extern "C" fn(Id, Sel) -> Bool;
    type SetFlag = extern "C" fn(Id, Sel, Bool);
    type Int = extern "C" fn(Id, Sel) -> NSInteger;
    type Range = extern "C" fn(Id, Sel) -> NSRange;
    type Frame = extern "C" fn(Id, Sel) -> NSRect;
    type IntToInt = extern "C" fn(Id, Sel, NSInteger) -> NSInteger;
    type IntToRange = extern "C" fn(Id, Sel, NSInteger) -> NSRange;
    type RangeToId = extern "C" fn(Id, Sel, NSRange) -> Id;
    type PointTo<T> = extern "C" fn(Id, Sel, NSPoint) -> T;

    // SAFETY: each function has the C signature of the NSAccessibility
    // protocol method it is added for; the encodings say the same.
    unsafe {
        let gets: [(Sel, Get); 22] = [
            (sel!("accessibilityRole"), ax_role),
            (sel!("accessibilitySubrole"), ax_subrole),
            (sel!("accessibilityRoleDescription"), ax_role_description),
            (sel!("accessibilityLabel"), ax_label),
            (sel!("accessibilityTitle"), ax_title),
            (sel!("accessibilityHelp"), ax_help),
            (sel!("accessibilityValue"), ax_value),
            (sel!("accessibilityMinValue"), ax_min_value),
            (sel!("accessibilityMaxValue"), ax_max_value),
            (sel!("accessibilityParent"), ax_parent),
            (sel!("accessibilityChildren"), ax_children),
            (sel!("accessibilityWindow"), ax_window),
            (sel!("accessibilityTopLevelUIElement"), ax_window),
            (sel!("accessibilitySelectedChildren"), ax_selected_children),
            (sel!("accessibilityTitleUIElement"), ax_title_element),
            (sel!("accessibilityLinkedUIElements"), ax_linked),
            (sel!("accessibilitySelectedText"), ax_selected_text),
            (sel!("accessibilityRows"), ax_rows),
            (sel!("accessibilityVisibleRows"), ax_rows),
            (sel!("accessibilitySelectedRows"), ax_selected_rows),
            (sel!("accessibilityDisclosedByRow"), ax_disclosed_by),
            (sel!("accessibilityFocusedUIElement"), ax_focused_element),
        ];
        for (s, f) in gets {
            b.add_method(s, imp!(f: Get), &[ID]);
        }
        let flags: [(Sel, Flag); 11] = [
            (sel!("isAccessibilityElement"), answer_yes),
            (sel!("isAccessibilityEnabled"), ax_enabled),
            (sel!("isAccessibilityFocused"), ax_focused),
            (sel!("isAccessibilityExpanded"), ax_expanded),
            (sel!("isAccessibilityDisclosed"), ax_expanded),
            (sel!("isAccessibilitySelected"), ax_selected),
            (sel!("accessibilityPerformPress"), ax_press),
            (sel!("accessibilityPerformIncrement"), ax_increment),
            (sel!("accessibilityPerformDecrement"), ax_decrement),
            (sel!("accessibilityPerformShowMenu"), ax_show_menu),
            (sel!("accessibilityPerformCancel"), ax_cancel),
        ];
        for (s, f) in flags {
            b.add_method(s, imp!(f: Flag), &[BOOL]);
        }
        let set_flags: [(Sel, SetFlag); 4] = [
            (sel!("setAccessibilityFocused:"), ax_set_focused),
            (sel!("setAccessibilityExpanded:"), ax_set_expanded),
            (sel!("setAccessibilityDisclosed:"), ax_set_expanded),
            (sel!("setAccessibilitySelected:"), ax_set_selected),
        ];
        for (s, f) in set_flags {
            b.add_method(s, imp!(f: SetFlag), &[VOID, BOOL]);
        }
        let ints: [(Sel, Int); 7] = [
            (sel!("accessibilityNumberOfCharacters"), ax_number_of_characters),
            (sel!("accessibilityInsertionPointLineNumber"), ax_insertion_line),
            (sel!("accessibilityRowCount"), ax_row_count),
            (sel!("accessibilityColumnCount"), ax_column_count),
            (sel!("accessibilityIndex"), ax_index),
            (sel!("accessibilityDisclosureLevel"), ax_disclosure_level),
            (sel!("accessibilityOrientation"), ax_orientation),
        ];
        for (s, f) in ints {
            b.add_method(s, imp!(f: Int), &[NSINTEGER]);
        }
        let ranges: [(Sel, Range); 4] = [
            (sel!("accessibilitySelectedTextRange"), ax_selected_text_range),
            (sel!("accessibilityVisibleCharacterRange"), ax_visible_character_range),
            (sel!("accessibilityRowIndexRange"), ax_row_index_range),
            (sel!("accessibilityColumnIndexRange"), ax_column_index_range),
        ];
        for (s, f) in ranges {
            b.add_method(s, imp!(f: Range), &[NSRANGE]);
        }
        b.add_method(sel!("accessibilityFrame"), imp!(ax_frame: Frame), &[NSRECT]);
        b.add_method(sel!("setAccessibilityValue:"), imp!(ax_set_value: extern "C" fn(Id, Sel, Id)), &[VOID, ID]);
        b.add_method(sel!("setAccessibilitySelectedTextRange:"), imp!(ax_set_selected_text_range: extern "C" fn(Id, Sel, NSRange)), &[VOID, NSRANGE]);
        b.add_method(sel!("accessibilityLineForIndex:"), imp!(ax_line_for_index: IntToInt), &[NSINTEGER, NSINTEGER]);
        b.add_method(sel!("accessibilityRangeForLine:"), imp!(ax_range_for_line: IntToRange), &[NSRANGE, NSINTEGER]);
        b.add_method(sel!("accessibilityRangeForIndex:"), imp!(ax_range_for_index: IntToRange), &[NSRANGE, NSINTEGER]);
        b.add_method(sel!("accessibilityStyleRangeForIndex:"), imp!(ax_style_range: IntToRange), &[NSRANGE, NSINTEGER]);
        b.add_method(sel!("accessibilityStringForRange:"), imp!(ax_string_for_range: RangeToId), &[ID, NSRANGE]);
        b.add_method(sel!("accessibilityAttributedStringForRange:"), imp!(ax_attributed_string_for_range: RangeToId), &[ID, NSRANGE]);
        b.add_method(sel!("accessibilityFrameForRange:"), imp!(ax_frame_for_range: extern "C" fn(Id, Sel, NSRange) -> NSRect), &[NSRECT, NSRANGE]);
        b.add_method(sel!("accessibilityRangeForPosition:"), imp!(ax_range_for_position: PointTo<NSRange>), &[NSRANGE, NSPOINT]);
        b.add_method(sel!("accessibilityHitTest:"), imp!(ax_hit_test: PointTo<Id>), &[ID, NSPOINT]);
        b.add_method(
            sel!("accessibilityCellForColumn:row:"),
            imp!(ax_cell: extern "C" fn(Id, Sel, NSInteger, NSInteger) -> Id),
            &[ID, NSINTEGER, NSINTEGER],
        );
        b.add_method(sel!("isAccessibilitySelectorAllowed:"), imp!(ax_selector_allowed: extern "C" fn(Id, Sel, Sel) -> Bool), &[BOOL, SEL]);
    }
    b.register()
}
