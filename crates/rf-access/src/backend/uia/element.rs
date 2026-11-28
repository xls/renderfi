//! The element providers: one COM object per window root and per node,
//! with all the interfaces UIA asks for.
//!
//! A COM object is a pointer to a struct whose first field points to a
//! table of functions (the vtable). An object with many interfaces has one
//! vtable pointer per interface, one after another; the pointer to an
//! interface is the address of its vtable pointer. So a method finds the
//! object by going back `slot` pointers from `this`.

use super::ffi::*;
use super::text::TextRange;
use super::{Cx, Shared, access};
use crate::backend::uia_map::{self as map, Pattern};
use crate::{AccessId, Item, Request, Snapshot, WindowKey};
use std::ffi::c_void;
use std::sync::Weak;
use std::sync::atomic::{AtomicU32, Ordering};

type P = *mut c_void;

// The interfaces, by slot (the place of their vtable pointer).
pub const SIMPLE: usize = 0;
pub const FRAGMENT: usize = 1;
pub const ROOT: usize = 2;
const INVOKE: usize = 3;
const TOGGLE: usize = 4;
const VALUE: usize = 5;
const RANGE: usize = 6;
const EXPAND: usize = 7;
const SELECTION_ITEM: usize = 8;
const SELECTION: usize = 9;
const SCROLL_ITEM: usize = 10;
const TEXT: usize = 11;
const GRID: usize = 12;
const GRID_ITEM: usize = 13;
const TABLE: usize = 14;
const TABLE_ITEM: usize = 15;
const SLOTS: usize = 16;

/// The interface ids, by slot.
static IIDS: [GUID; SLOTS] = [
    GUID::from_u128(0xd6dd68d1_86fd_4332_8666_9abedea2d24c), // IRawElementProviderSimple
    GUID::from_u128(0xf7063da8_8359_439c_9297_bbc5299a7d87), // IRawElementProviderFragment
    GUID::from_u128(0x620ce2a5_ab8f_40a9_86cb_de3c75599b58), // IRawElementProviderFragmentRoot
    GUID::from_u128(0x54fcb24b_e18e_47a2_b4d3_eccbe77599a2), // IInvokeProvider
    GUID::from_u128(0x56d00bd0_c4f4_433c_a836_1a52a57e0892), // IToggleProvider
    GUID::from_u128(0xc7935180_6fb3_4201_b174_7df73adbf64a), // IValueProvider
    GUID::from_u128(0x36dc7aef_33e6_4691_afe1_2be7274b3d33), // IRangeValueProvider
    GUID::from_u128(0xd847d3a5_cab0_4a98_8c32_ecb45c59ad24), // IExpandCollapseProvider
    GUID::from_u128(0x2acad808_b2d4_452d_a407_91ff1ad167b2), // ISelectionItemProvider
    GUID::from_u128(0xfb8b03af_3bdf_48d4_bd36_1a65793be168), // ISelectionProvider
    GUID::from_u128(0x2360c714_4bf1_4b26_ba65_9b21316127eb), // IScrollItemProvider
    GUID::from_u128(0x3589c92c_63f3_4367_99bb_ada653b77cf2), // ITextProvider
    GUID::from_u128(0xb17d6187_0907_464b_a168_0ef17a1572b1), // IGridProvider
    GUID::from_u128(0xd02541f1_fb81_4d64_ae32_f520f8a6dbd1), // IGridItemProvider
    GUID::from_u128(0x9c860395_97b3_490a_b52a_858cc22af166), // ITableProvider
    GUID::from_u128(0xb9734fa6_771f_4d78_9c90_2517999349cd), // ITableItemProvider
];

/// The slot of a pattern's interface.
fn slot_of(p: Pattern) -> usize {
    match p {
        Pattern::Invoke => INVOKE,
        Pattern::Toggle => TOGGLE,
        Pattern::Value => VALUE,
        Pattern::RangeValue => RANGE,
        Pattern::ExpandCollapse => EXPAND,
        Pattern::SelectionItem => SELECTION_ITEM,
        Pattern::Selection => SELECTION,
        Pattern::ScrollItem => SCROLL_ITEM,
        Pattern::Text => TEXT,
        Pattern::Grid => GRID,
        Pattern::GridItem => GRID_ITEM,
        Pattern::Table => TABLE,
        Pattern::TableItem => TABLE_ITEM,
    }
}

/// One element: the root of a window (`id` None) or a node.
#[repr(C)]
pub struct Element {
    /// Must be first: the vtable pointers of all interfaces.
    vtbls: [*const c_void; SLOTS],
    refs: AtomicU32,
    shared: Weak<Shared>,
    key: WindowKey,
    id: Option<AccessId>,
}

impl Element {
    /// A new element with one reference, as its `IUnknown` (slot 0).
    pub fn create(shared: &Weak<Shared>, key: WindowKey, id: Option<AccessId>) -> P {
        let vtbls: [*const c_void; SLOTS] = [
            (&SIMPLE_VT as *const SimpleVtbl).cast(),
            (&FRAGMENT_VT as *const FragmentVtbl).cast(),
            (&ROOT_VT as *const RootVtbl).cast(),
            (&INVOKE_VT as *const ActVtbl).cast(),
            (&TOGGLE_VT as *const ToggleVtbl).cast(),
            (&VALUE_VT as *const ValueVtbl).cast(),
            (&RANGE_VT as *const RangeValueVtbl).cast(),
            (&EXPAND_VT as *const ExpandVtbl).cast(),
            (&SELECTION_ITEM_VT as *const SelectionItemVtbl).cast(),
            (&SELECTION_VT as *const SelectionVtbl).cast(),
            (&SCROLL_ITEM_VT as *const ActVtbl).cast(),
            (&TEXT_VT as *const TextVtbl).cast(),
            (&GRID_VT as *const GridVtbl).cast(),
            (&GRID_ITEM_VT as *const GridItemVtbl).cast(),
            (&TABLE_VT as *const TableVtbl).cast(),
            (&TABLE_ITEM_VT as *const TableItemVtbl).cast(),
        ];
        Box::into_raw(Box::new(Element { vtbls, refs: AtomicU32::new(1), shared: shared.clone(), key, id })).cast()
    }

    /// The interface in `slot` of the object `obj` (slot 0), without a new
    /// reference.
    pub fn interface(obj: P, slot: usize) -> P {
        // (an Element has SLOTS vtable pointers at its start)
        obj.cast::<*const c_void>().wrapping_add(slot).cast()
    }

    /// Adds a reference to our own object `obj`.
    ///
    /// # Safety
    /// `obj` must be a live Element.
    pub unsafe fn add_ref(obj: P) {
        // SAFETY: by the contract above.
        unsafe { (*obj.cast::<Element>()).refs.fetch_add(1, Ordering::Relaxed) };
    }

    fn with<R>(&self, f: impl FnOnce(&mut Cx) -> Result<R, HRESULT>) -> Result<R, HRESULT> {
        access(&self.shared, self.key, self.id, f)
    }

    /// Like `with`, for a node (the root fails).
    fn node<R>(&self, f: impl FnOnce(&mut Cx, &Snapshot, &Item) -> Result<R, HRESULT>) -> Result<R, HRESULT> {
        self.with(|cx| {
            let (Some(s), Some(i)) = (cx.snap, cx.item) else { return Err(UIA_E_ELEMENTNOTAVAILABLE) };
            f(cx, s, i)
        })
    }

    /// Sends the request a pattern method makes.
    fn act(&self, f: impl FnOnce(&Item) -> Option<Request>) -> HRESULT {
        status(self.node(|cx, _, i| cx.send(i, f(i))))
    }
}

/// The element behind interface pointer `this` of slot `S`.
///
/// # Safety
/// `this` must be the slot `S` interface of a live Element.
unsafe fn el<'a, const S: usize>(this: P) -> &'a Element {
    // SAFETY: by the contract above; the object starts S pointers before.
    unsafe { &*this.cast::<*const c_void>().sub(S).cast::<Element>() }
}

fn status(r: Result<(), HRESULT>) -> HRESULT {
    r.err().unwrap_or(S_OK)
}

/// Writes the answer to `out`: the value, or `none` and the error.
///
/// # Safety
/// `out` must be null or valid for a write of `T`.
pub unsafe fn put<T>(out: *mut T, none: T, r: Result<T, HRESULT>) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    let (v, hr) = match r {
        Ok(v) => (v, S_OK),
        Err(e) => (none, e),
    };
    // SAFETY: by the contract above.
    unsafe { out.write(v) };
    hr
}

unsafe extern "system" fn query<const S: usize>(this: P, iid: *const GUID, out: *mut P) -> HRESULT {
    // SAFETY: COM passes our object and valid pointers.
    unsafe {
        if out.is_null() || iid.is_null() {
            return E_POINTER;
        }
        let e = el::<S>(this);
        let base = this.cast::<*const c_void>().sub(S).cast::<c_void>();
        let slot = if *iid == IID_IUNKNOWN { Some(SIMPLE) } else { IIDS.iter().position(|g| *g == *iid) };
        // the root has no patterns, a node is no fragment root
        let slot = slot.filter(|&s| if e.id.is_none() { s <= ROOT } else { s != ROOT });
        match slot {
            Some(s) => {
                e.refs.fetch_add(1, Ordering::Relaxed);
                *out = Element::interface(base, s);
                S_OK
            }
            None => {
                *out = std::ptr::null_mut();
                E_NOINTERFACE
            }
        }
    }
}

unsafe extern "system" fn add_ref<const S: usize>(this: P) -> u32 {
    // SAFETY: COM passes our object.
    unsafe { el::<S>(this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn release<const S: usize>(this: P) -> u32 {
    // SAFETY: COM passes our object; at zero nobody has a pointer to it
    // any more, so the box from `create` is freed.
    unsafe {
        let left = el::<S>(this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            drop(Box::from_raw(this.cast::<*const c_void>().sub(S).cast::<Element>()));
        }
        left
    }
}

const fn unknown<const S: usize>() -> IUnknownVtbl {
    IUnknownVtbl { QueryInterface: query::<S>, AddRef: add_ref::<S>, Release: release::<S> }
}

// IRawElementProviderSimple

#[repr(C)]
struct SimpleVtbl {
    base: IUnknownVtbl,
    provider_options: unsafe extern "system" fn(P, *mut i32) -> HRESULT,
    get_pattern_provider: unsafe extern "system" fn(P, i32, *mut P) -> HRESULT,
    get_property_value: unsafe extern "system" fn(P, i32, *mut Variant) -> HRESULT,
    host_raw_element_provider: unsafe extern "system" fn(P, *mut P) -> HRESULT,
}

static SIMPLE_VT: SimpleVtbl = SimpleVtbl { base: unknown::<SIMPLE>(), provider_options, get_pattern_provider, get_property_value, host_raw_element_provider };

unsafe extern "system" fn provider_options(_this: P, out: *mut i32) -> HRESULT {
    // SAFETY: UIA passes a valid out pointer.
    unsafe { put(out, 0, Ok(PROVIDER_SERVER_SIDE | PROVIDER_USE_COM_THREADING)) }
}

unsafe extern "system" fn get_pattern_provider(this: P, pattern: i32, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let e = el::<SIMPLE>(this);
        let r = e.with(|cx| {
            let (Some(s), Some(i), Some(p)) = (cx.snap, cx.item, Pattern::from_id(pattern)) else { return Ok(std::ptr::null_mut()) };
            if !map::supports(s, i, p) {
                return Ok(std::ptr::null_mut());
            }
            e.refs.fetch_add(1, Ordering::Relaxed);
            Ok(Element::interface(this, slot_of(p)))
        });
        put(out, std::ptr::null_mut(), r)
    }
}

unsafe extern "system" fn get_property_value(this: P, prop: i32, out: *mut Variant) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = el::<SIMPLE>(this).with(|cx| {
            let (Some(s), Some(i)) = (cx.snap, cx.item) else { return Ok(Variant::empty()) };
            let v = map::property(s, i, prop);
            Ok(Variant::of(&v, &mut |id| cx.element(Some(id), SIMPLE)))
        });
        put(out, Variant::empty(), r)
    }
}

unsafe extern "system" fn host_raw_element_provider(this: P, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer; the host
    // provider is asked without our lock (UIA may call back).
    unsafe {
        let e = el::<SIMPLE>(this);
        let hwnd = e.with(|cx| Ok(cx.hwnd));
        match hwnd {
            Ok(hwnd) if e.id.is_none() && !out.is_null() => UiaHostProviderFromHwnd(hwnd, out),
            _ => put(out, std::ptr::null_mut(), Ok(std::ptr::null_mut())),
        }
    }
}

// IRawElementProviderFragment

#[repr(C)]
struct FragmentVtbl {
    base: IUnknownVtbl,
    navigate: unsafe extern "system" fn(P, i32, *mut P) -> HRESULT,
    get_runtime_id: unsafe extern "system" fn(P, *mut SafeArray) -> HRESULT,
    bounding_rectangle: unsafe extern "system" fn(P, *mut UiaRect) -> HRESULT,
    get_embedded_fragment_roots: unsafe extern "system" fn(P, *mut SafeArray) -> HRESULT,
    set_focus: unsafe extern "system" fn(P) -> HRESULT,
    fragment_root: unsafe extern "system" fn(P, *mut P) -> HRESULT,
}

static FRAGMENT_VT: FragmentVtbl = FragmentVtbl { base: unknown::<FRAGMENT>(), navigate, get_runtime_id, bounding_rectangle, get_embedded_fragment_roots, set_focus, fragment_root };

unsafe extern "system" fn navigate(this: P, dir: i32, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = el::<FRAGMENT>(this).with(|cx| {
            let Some(s) = cx.snap else { return Ok(std::ptr::null_mut()) };
            let target = match cx.item {
                // the root's only child is the tree's root; its parent is the window's
                None => match dir {
                    NAV_FIRST_CHILD | NAV_LAST_CHILD => s.root().map(|r| Some(r.id)),
                    _ => None,
                },
                Some(i) => match dir {
                    NAV_PARENT => Some(i.parent),
                    NAV_FIRST_CHILD => i.children.first().map(|&c| Some(c)),
                    NAV_LAST_CHILD => i.children.last().map(|&c| Some(c)),
                    NAV_NEXT_SIBLING | NAV_PREVIOUS_SIBLING => {
                        let siblings = i.parent.and_then(|p| s.get(p)).map_or(&[][..], |p| &p.children[..]);
                        let at = siblings.iter().position(|&c| c == i.id);
                        let other = at.and_then(|a| if dir == NAV_NEXT_SIBLING { a.checked_add(1) } else { a.checked_sub(1) });
                        other.and_then(|o| siblings.get(o)).map(|&c| Some(c))
                    }
                    _ => None,
                },
            };
            Ok(target.map_or(std::ptr::null_mut(), |t| cx.element(t, FRAGMENT)))
        });
        put(out, std::ptr::null_mut(), r)
    }
}

unsafe extern "system" fn get_runtime_id(this: P, out: *mut SafeArray) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer. The root
    // answers null: UIA makes its id from the window.
    unsafe {
        let r = el::<FRAGMENT>(this).with(|cx| Ok(cx.item.map_or(std::ptr::null_mut(), |i| i32_array(&map::runtime_id(i.id)))));
        put(out, std::ptr::null_mut(), r)
    }
}

unsafe extern "system" fn bounding_rectangle(this: P, out: *mut UiaRect) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer. The root
    // answers nothing: the window gives its own rectangle.
    unsafe {
        let r = el::<FRAGMENT>(this).with(|cx| {
            let Some(i) = cx.item else { return Ok(UiaRect::default()) };
            let [left, top, width, height] = cx.screen_rect(i.bounds);
            Ok(UiaRect { left, top, width, height })
        });
        put(out, UiaRect::default(), r)
    }
}

unsafe extern "system" fn get_embedded_fragment_roots(_this: P, out: *mut SafeArray) -> HRESULT {
    // SAFETY: UIA passes a valid out pointer.
    unsafe { put(out, std::ptr::null_mut(), Ok(std::ptr::null_mut())) }
}

unsafe extern "system" fn set_focus(this: P) -> HRESULT {
    // SAFETY: UIA passes our object.
    let e = unsafe { el::<FRAGMENT>(this) };
    if e.id.is_none() {
        return S_OK;
    }
    e.act(|i| Some(Request::Focus(i.id)))
}

unsafe extern "system" fn fragment_root(this: P, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = el::<FRAGMENT>(this).with(|cx| Ok(cx.element(None, ROOT)));
        put(out, std::ptr::null_mut(), r)
    }
}

// IRawElementProviderFragmentRoot (the window's root only)

#[repr(C)]
struct RootVtbl {
    base: IUnknownVtbl,
    element_provider_from_point: unsafe extern "system" fn(P, f64, f64, *mut P) -> HRESULT,
    get_focus: unsafe extern "system" fn(P, *mut P) -> HRESULT,
}

static ROOT_VT: RootVtbl = RootVtbl { base: unknown::<ROOT>(), element_provider_from_point, get_focus };

unsafe extern "system" fn element_provider_from_point(this: P, x: f64, y: f64, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = el::<ROOT>(this).with(|cx| {
            let (wx, wy) = cx.window_point(x, y);
            let hit = cx.snap.and_then(|s| s.at_point(wx, wy)).map(|i| i.id);
            Ok(hit.map_or(std::ptr::null_mut(), |id| cx.element(Some(id), FRAGMENT)))
        });
        put(out, std::ptr::null_mut(), r)
    }
}

unsafe extern "system" fn get_focus(this: P, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = el::<ROOT>(this).with(|cx| {
            let focus = cx.snap.and_then(|s| s.focus);
            Ok(focus.map_or(std::ptr::null_mut(), |id| cx.element(Some(id), FRAGMENT)))
        });
        put(out, std::ptr::null_mut(), r)
    }
}

// Patterns with one method and no state: Invoke and ScrollItem.

#[repr(C)]
struct ActVtbl {
    base: IUnknownVtbl,
    act: unsafe extern "system" fn(P) -> HRESULT,
}

static INVOKE_VT: ActVtbl = ActVtbl { base: unknown::<INVOKE>(), act: invoke };
static SCROLL_ITEM_VT: ActVtbl = ActVtbl { base: unknown::<SCROLL_ITEM>(), act: scroll_into_view };

unsafe extern "system" fn invoke(this: P) -> HRESULT {
    // SAFETY: UIA passes our object.
    unsafe { el::<INVOKE>(this) }.act(map::invoke)
}

unsafe extern "system" fn scroll_into_view(this: P) -> HRESULT {
    // SAFETY: UIA passes our object.
    unsafe { el::<SCROLL_ITEM>(this) }.act(|i| Some(Request::ScrollIntoView(i.id)))
}

/// A getter of a number, a bool (as `BOOL`) or an element of a node.
macro_rules! getter {
    ($name:ident, $slot:expr, $t:ty, $none:expr, |$cx:ident, $s:ident, $i:ident| $body:expr) => {
        unsafe extern "system" fn $name(this: P, out: *mut $t) -> HRESULT {
            // SAFETY: UIA passes our object and a valid out pointer.
            unsafe {
                #[allow(unused_variables)]
                let r = el::<{ $slot }>(this).node(|$cx, $s, $i| Ok($body));
                put(out, $none, r)
            }
        }
    };
}

// IToggleProvider

#[repr(C)]
struct ToggleVtbl {
    base: IUnknownVtbl,
    toggle: unsafe extern "system" fn(P) -> HRESULT,
    toggle_state: unsafe extern "system" fn(P, *mut i32) -> HRESULT,
}

static TOGGLE_VT: ToggleVtbl = ToggleVtbl { base: unknown::<TOGGLE>(), toggle, toggle_state };

unsafe extern "system" fn toggle(this: P) -> HRESULT {
    // SAFETY: UIA passes our object.
    unsafe { el::<TOGGLE>(this) }.act(map::toggle)
}

getter!(toggle_state, TOGGLE, i32, 0, |cx, s, i| map::toggle_state(i));

// IValueProvider

#[repr(C)]
struct ValueVtbl {
    base: IUnknownVtbl,
    set_value: unsafe extern "system" fn(P, *const u16) -> HRESULT,
    value: unsafe extern "system" fn(P, *mut Bstr) -> HRESULT,
    is_read_only: unsafe extern "system" fn(P, *mut BOOL) -> HRESULT,
}

static VALUE_VT: ValueVtbl = ValueVtbl { base: unknown::<VALUE>(), set_value, value: value_value, is_read_only: value_read_only };

unsafe extern "system" fn set_value(this: P, text: *const u16) -> HRESULT {
    // SAFETY: UIA passes our object and a 0-terminated string.
    let text = unsafe { wide_str(text) };
    unsafe { el::<VALUE>(this) }.act(|i| map::set_value(i, &text))
}

getter!(value_value, VALUE, Bstr, std::ptr::null_mut(), |cx, s, i| bstr(map::value_text(i).unwrap_or("")));
getter!(value_read_only, VALUE, BOOL, 1, |cx, s, i| (map::property(s, i, map::P_VALUE_IS_READ_ONLY) != map::Val::Bool(false)) as BOOL);

// IRangeValueProvider

#[repr(C)]
struct RangeValueVtbl {
    base: IUnknownVtbl,
    set_value: unsafe extern "system" fn(P, f64) -> HRESULT,
    value: unsafe extern "system" fn(P, *mut f64) -> HRESULT,
    is_read_only: unsafe extern "system" fn(P, *mut BOOL) -> HRESULT,
    maximum: unsafe extern "system" fn(P, *mut f64) -> HRESULT,
    minimum: unsafe extern "system" fn(P, *mut f64) -> HRESULT,
    large_change: unsafe extern "system" fn(P, *mut f64) -> HRESULT,
    small_change: unsafe extern "system" fn(P, *mut f64) -> HRESULT,
}

static RANGE_VT: RangeValueVtbl =
    RangeValueVtbl { base: unknown::<RANGE>(), set_value: range_set_value, value: range_value, is_read_only: range_read_only, maximum: range_max, minimum: range_min, large_change: range_large, small_change: range_small };

unsafe extern "system" fn range_set_value(this: P, v: f64) -> HRESULT {
    // SAFETY: UIA passes our object.
    unsafe { el::<RANGE>(this) }.act(|i| map::set_range_value(i, v))
}

getter!(range_value, RANGE, f64, 0.0, |cx, s, i| i.range.map_or(0.0, |r| r.value));
getter!(range_read_only, RANGE, BOOL, 1, |cx, s, i| i.disabled as BOOL);
getter!(range_max, RANGE, f64, 0.0, |cx, s, i| i.range.map_or(0.0, |r| r.max));
getter!(range_min, RANGE, f64, 0.0, |cx, s, i| i.range.map_or(0.0, |r| r.min));
getter!(range_large, RANGE, f64, 0.0, |cx, s, i| map::large_change(i));
getter!(range_small, RANGE, f64, 0.0, |cx, s, i| map::small_change(i));

// IExpandCollapseProvider

#[repr(C)]
struct ExpandVtbl {
    base: IUnknownVtbl,
    expand: unsafe extern "system" fn(P) -> HRESULT,
    collapse: unsafe extern "system" fn(P) -> HRESULT,
    state: unsafe extern "system" fn(P, *mut i32) -> HRESULT,
}

static EXPAND_VT: ExpandVtbl = ExpandVtbl { base: unknown::<EXPAND>(), expand, collapse, state: expand_state };

unsafe extern "system" fn expand(this: P) -> HRESULT {
    // SAFETY: UIA passes our object.
    unsafe { el::<EXPAND>(this) }.act(|i| map::expand(i, true))
}

unsafe extern "system" fn collapse(this: P) -> HRESULT {
    // SAFETY: UIA passes our object.
    unsafe { el::<EXPAND>(this) }.act(|i| map::expand(i, false))
}

getter!(expand_state, EXPAND, i32, 0, |cx, s, i| map::expand_state(i));

// ISelectionItemProvider

#[repr(C)]
struct SelectionItemVtbl {
    base: IUnknownVtbl,
    select: unsafe extern "system" fn(P) -> HRESULT,
    add_to_selection: unsafe extern "system" fn(P) -> HRESULT,
    remove_from_selection: unsafe extern "system" fn(P) -> HRESULT,
    is_selected: unsafe extern "system" fn(P, *mut BOOL) -> HRESULT,
    selection_container: unsafe extern "system" fn(P, *mut P) -> HRESULT,
}

static SELECTION_ITEM_VT: SelectionItemVtbl =
    SelectionItemVtbl { base: unknown::<SELECTION_ITEM>(), select: select_item, add_to_selection: select_item, remove_from_selection: unselect_item, is_selected, selection_container };

unsafe extern "system" fn select_item(this: P) -> HRESULT {
    // SAFETY: UIA passes our object.
    unsafe { el::<SELECTION_ITEM>(this) }.act(map::select)
}

unsafe extern "system" fn unselect_item(this: P) -> HRESULT {
    // SAFETY: UIA passes our object. Nothing to do when not selected; a
    // click would not unselect (renderfi selects one at a time).
    status(unsafe { el::<SELECTION_ITEM>(this) }.node(|_, _, i| if i.selected { Err(UIA_E_INVALIDOPERATION) } else { Ok(()) }))
}

getter!(is_selected, SELECTION_ITEM, BOOL, 0, |cx, s, i| i.selected as BOOL);
getter!(selection_container, SELECTION_ITEM, P, std::ptr::null_mut(), |cx, s, i| map::selection_container(s, i).map_or(std::ptr::null_mut(), |c| cx.element(Some(c), SIMPLE)));

// ISelectionProvider

#[repr(C)]
struct SelectionVtbl {
    base: IUnknownVtbl,
    get_selection: unsafe extern "system" fn(P, *mut SafeArray) -> HRESULT,
    can_select_multiple: unsafe extern "system" fn(P, *mut BOOL) -> HRESULT,
    is_selection_required: unsafe extern "system" fn(P, *mut BOOL) -> HRESULT,
}

static SELECTION_VT: SelectionVtbl = SelectionVtbl { base: unknown::<SELECTION>(), get_selection, can_select_multiple: no, is_selection_required: no };

getter!(get_selection, SELECTION, SafeArray, std::ptr::null_mut(), |cx, s, i| cx.elements(s.selected_under(i.id)));
getter!(no, SELECTION, BOOL, 0, |cx, s, i| 0);

// ITextProvider

#[repr(C)]
struct TextVtbl {
    base: IUnknownVtbl,
    get_selection: unsafe extern "system" fn(P, *mut SafeArray) -> HRESULT,
    get_visible_ranges: unsafe extern "system" fn(P, *mut SafeArray) -> HRESULT,
    range_from_child: unsafe extern "system" fn(P, P, *mut P) -> HRESULT,
    range_from_point: unsafe extern "system" fn(P, UiaPoint, *mut P) -> HRESULT,
    document_range: unsafe extern "system" fn(P, *mut P) -> HRESULT,
    supported_text_selection: unsafe extern "system" fn(P, *mut i32) -> HRESULT,
}

static TEXT_VT: TextVtbl =
    TextVtbl { base: unknown::<TEXT>(), get_selection: text_selection, get_visible_ranges: visible_ranges, range_from_child, range_from_point, document_range, supported_text_selection };

/// A text range object over characters `a..b` of the node.
fn range(e: &Element, i: &Item, (a, b): (usize, usize)) -> P {
    TextRange::create(&e.shared, e.key, i.id, a, b)
}

fn whole(i: &Item) -> (usize, usize) {
    (0, crate::text::char_count(i.text().unwrap_or("")))
}

unsafe extern "system" fn text_selection(this: P, out: *mut SafeArray) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let e = el::<TEXT>(this);
        let r = e.node(|_, s, i| Ok(unknown_array(map::text_selection(s, i).map(|r| range(e, i, r)).into_iter().collect())));
        put(out, std::ptr::null_mut(), r)
    }
}

unsafe extern "system" fn visible_ranges(this: P, out: *mut SafeArray) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let e = el::<TEXT>(this);
        let r = e.node(|_, _, i| Ok(unknown_array(vec![range(e, i, whole(i))])));
        put(out, std::ptr::null_mut(), r)
    }
}

unsafe extern "system" fn range_from_child(_this: P, _child: P, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes a valid out pointer. Text nodes have no children
    // inside their text.
    unsafe { put(out, std::ptr::null_mut(), Err(E_INVALIDARG)) }
}

unsafe extern "system" fn range_from_point(this: P, p: UiaPoint, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let e = el::<TEXT>(this);
        let r = e.node(|cx, _, i| {
            let (x, y) = cx.window_point(p.x, p.y);
            let s = i.text().unwrap_or("");
            let at = i.geometry.as_ref().map_or(0, |g| g.offset_at(s, x, y));
            Ok(range(e, i, (at, at)))
        });
        put(out, std::ptr::null_mut(), r)
    }
}

unsafe extern "system" fn document_range(this: P, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let e = el::<TEXT>(this);
        let r = e.node(|_, _, i| Ok(range(e, i, whole(i))));
        put(out, std::ptr::null_mut(), r)
    }
}

// SupportedTextSelection_Single for fields, _None for the rest
getter!(supported_text_selection, TEXT, i32, 0, |cx, s, i| i.is_text_field() as i32);

// IGridProvider and ITableProvider

#[repr(C)]
struct GridVtbl {
    base: IUnknownVtbl,
    get_item: unsafe extern "system" fn(P, i32, i32, *mut P) -> HRESULT,
    row_count: unsafe extern "system" fn(P, *mut i32) -> HRESULT,
    column_count: unsafe extern "system" fn(P, *mut i32) -> HRESULT,
}

static GRID_VT: GridVtbl = GridVtbl { base: unknown::<GRID>(), get_item: grid_item, row_count, column_count };

unsafe extern "system" fn grid_item(this: P, row: i32, col: i32, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = el::<GRID>(this).node(|cx, s, i| {
            let (Ok(row), Ok(col)) = (u32::try_from(row), u32::try_from(col)) else { return Err(E_INVALIDARG) };
            let cell = s.table(i.id).and_then(|t| t.cell_at(row, col));
            Ok(cell.map_or(std::ptr::null_mut(), |c| cx.element(Some(c), SIMPLE)))
        });
        put(out, std::ptr::null_mut(), r)
    }
}

getter!(row_count, GRID, i32, 0, |cx, s, i| s.table(i.id).map_or(0, |t| t.rows as i32));
getter!(column_count, GRID, i32, 0, |cx, s, i| s.table(i.id).map_or(0, |t| t.cols as i32));

#[repr(C)]
struct TableVtbl {
    base: IUnknownVtbl,
    get_row_headers: unsafe extern "system" fn(P, *mut SafeArray) -> HRESULT,
    get_column_headers: unsafe extern "system" fn(P, *mut SafeArray) -> HRESULT,
    row_or_column_major: unsafe extern "system" fn(P, *mut i32) -> HRESULT,
}

static TABLE_VT: TableVtbl = TableVtbl { base: unknown::<TABLE>(), get_row_headers: no_headers, get_column_headers: column_headers, row_or_column_major };

getter!(no_headers, TABLE, SafeArray, std::ptr::null_mut(), |cx, s, i| unknown_array(Vec::new()));
getter!(column_headers, TABLE, SafeArray, std::ptr::null_mut(), |cx, s, i| {
    let mut headers = s.table(i.id).map(|t| t.headers).unwrap_or_default();
    headers.sort_by_key(|h| h.0);
    cx.elements(headers.into_iter().map(|h| h.1).collect())
});
// RowOrColumnMajor_RowMajor
getter!(row_or_column_major, TABLE, i32, 0, |cx, s, i| 0);

// IGridItemProvider and ITableItemProvider

#[repr(C)]
struct GridItemVtbl {
    base: IUnknownVtbl,
    row: unsafe extern "system" fn(P, *mut i32) -> HRESULT,
    column: unsafe extern "system" fn(P, *mut i32) -> HRESULT,
    row_span: unsafe extern "system" fn(P, *mut i32) -> HRESULT,
    column_span: unsafe extern "system" fn(P, *mut i32) -> HRESULT,
    containing_grid: unsafe extern "system" fn(P, *mut P) -> HRESULT,
}

static GRID_ITEM_VT: GridItemVtbl = GridItemVtbl { base: unknown::<GRID_ITEM>(), row: cell_row, column: cell_column, row_span: one, column_span: one, containing_grid };

/// The (row, column) of a cell; a column header is in row 0.
fn place(s: &Snapshot, i: &Item) -> (i32, i32) {
    let pos = s.table_of(i.id).and_then(|t| s.table(t.id)?.position(i.id));
    pos.map_or((0, 0), |(r, c)| (if r == u32::MAX { 0 } else { r as i32 }, c as i32))
}

getter!(cell_row, GRID_ITEM, i32, 0, |cx, s, i| place(s, i).0);
getter!(cell_column, GRID_ITEM, i32, 0, |cx, s, i| place(s, i).1);
getter!(one, GRID_ITEM, i32, 1, |cx, s, i| 1);
getter!(containing_grid, GRID_ITEM, P, std::ptr::null_mut(), |cx, s, i| s.table_of(i.id).map_or(std::ptr::null_mut(), |t| cx.element(Some(t.id), SIMPLE)));

#[repr(C)]
struct TableItemVtbl {
    base: IUnknownVtbl,
    get_row_header_items: unsafe extern "system" fn(P, *mut SafeArray) -> HRESULT,
    get_column_header_items: unsafe extern "system" fn(P, *mut SafeArray) -> HRESULT,
}

static TABLE_ITEM_VT: TableItemVtbl = TableItemVtbl { base: unknown::<TABLE_ITEM>(), get_row_header_items: no_header_items, get_column_header_items: column_header_items };

getter!(no_header_items, TABLE_ITEM, SafeArray, std::ptr::null_mut(), |cx, s, i| unknown_array(Vec::new()));
getter!(column_header_items, TABLE_ITEM, SafeArray, std::ptr::null_mut(), |cx, s, i| {
    let header = s.table_of(i.id).and_then(|t| s.table(t.id)?.header(place(s, i).1 as u32));
    cx.elements(header.into_iter().filter(|&h| h != i.id).collect())
});
