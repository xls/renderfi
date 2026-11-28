//! The text range objects of the Text pattern (`ITextRangeProvider`): a
//! node and a range of characters of its text. The moves are in
//! `uia_map`; this file only answers COM.

use super::element::{SIMPLE, put};
use super::ffi::*;
use super::{Cx, Shared, access};
use crate::backend::uia_map as map;
use crate::text;
use crate::{AccessId, Item, Request, WindowKey};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError, Weak};

type P = *mut c_void;

/// `ITextRangeProvider` interface id.
const IID_TEXT_RANGE: GUID = GUID::from_u128(0x5347ad7b_c355_46f8_aff5_909033582f63);
/// `UIA_IsReadOnlyAttributeId`.
const ATTR_IS_READ_ONLY: i32 = 40015;
/// `TextPatternRangeEndpoint_Start`.
const ENDPOINT_START: i32 = 0;

#[repr(C)]
pub struct TextRange {
    /// Must be first: COM reads the vtable pointer from the start.
    vtbl: &'static RangeVtbl,
    refs: AtomicU32,
    shared: Weak<Shared>,
    key: WindowKey,
    id: AccessId,
    /// Start and end, in characters.
    span: Mutex<(usize, usize)>,
}

/// What a range method sees: the node, its text and the lines as drawn.
struct Text<'a> {
    item: &'a Item,
    s: &'a str,
    lines: Option<Vec<(usize, usize)>>,
}

impl TextRange {
    /// A new range with one reference.
    pub fn create(shared: &Weak<Shared>, key: WindowKey, id: AccessId, a: usize, b: usize) -> P {
        Box::into_raw(Box::new(TextRange { vtbl: &RANGE_VT, refs: AtomicU32::new(1), shared: shared.clone(), key, id, span: Mutex::new((a.min(b), a.max(b))) })).cast()
    }

    fn span(&self) -> (usize, usize) {
        *self.span.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_span(&self, (a, b): (usize, usize)) {
        *self.span.lock().unwrap_or_else(PoisonError::into_inner) = (a.min(b), a.max(b));
    }

    /// Runs `f` with the node's text and the range (clamped to the text,
    /// which may have changed since).
    fn with<R>(&self, f: impl FnOnce(&mut Cx, &Text, (usize, usize)) -> Result<R, HRESULT>) -> Result<R, HRESULT> {
        access(&self.shared, self.key, Some(self.id), |cx| {
            let Some(item) = cx.item else { return Err(UIA_E_ELEMENTNOTAVAILABLE) };
            let s = item.text().unwrap_or("");
            let t = Text { item, s, lines: item.geometry.as_ref().map(|g| g.lines(s)) };
            let n = text::char_count(s);
            let (a, b) = self.span();
            f(cx, &t, (a.min(n), b.min(n)))
        })
    }

    /// Like `with`, and the range takes the span `f` returns.
    fn change<R>(&self, f: impl FnOnce(&Text, (usize, usize)) -> ((usize, usize), R)) -> Result<R, HRESULT> {
        let (span, r) = self.with(|_, t, span| Ok(f(t, span)))?;
        self.set_span(span);
        Ok(r)
    }
}

impl Text<'_> {
    fn lines(&self) -> Option<&[(usize, usize)]> {
        self.lines.as_deref()
    }
}

/// Our range behind `this`.
///
/// # Safety
/// `this` must be a live TextRange.
unsafe fn tr<'a>(this: P) -> &'a TextRange {
    // SAFETY: by the contract above.
    unsafe { &*this.cast::<TextRange>() }
}

/// Another range given to us, if it is one of ours (of the same node).
///
/// # Safety
/// `other` must be null or a live `ITextRangeProvider`.
unsafe fn ours<'a>(this: &TextRange, other: P) -> Result<&'a TextRange, HRESULT> {
    // SAFETY: by the contract above; our ranges start with RANGE_VT.
    unsafe {
        if other.is_null() || !std::ptr::eq(*other.cast::<*const RangeVtbl>(), &RANGE_VT) {
            return Err(E_INVALIDARG);
        }
        let o = tr(other);
        if o.key != this.key || o.id != this.id {
            return Err(E_INVALIDARG);
        }
        Ok(o)
    }
}

fn endpoint((a, b): (usize, usize), which: i32) -> usize {
    if which == ENDPOINT_START { a } else { b }
}

fn status(r: Result<(), HRESULT>) -> HRESULT {
    r.err().unwrap_or(S_OK)
}

#[repr(C)]
struct RangeVtbl {
    base: IUnknownVtbl,
    clone: unsafe extern "system" fn(P, *mut P) -> HRESULT,
    compare: unsafe extern "system" fn(P, P, *mut BOOL) -> HRESULT,
    compare_endpoints: unsafe extern "system" fn(P, i32, P, i32, *mut i32) -> HRESULT,
    expand_to_enclosing_unit: unsafe extern "system" fn(P, i32) -> HRESULT,
    find_attribute: unsafe extern "system" fn(P, i32, ManuallyDrop<Variant>, BOOL, *mut P) -> HRESULT,
    find_text: unsafe extern "system" fn(P, Bstr, BOOL, BOOL, *mut P) -> HRESULT,
    get_attribute_value: unsafe extern "system" fn(P, i32, *mut Variant) -> HRESULT,
    get_bounding_rectangles: unsafe extern "system" fn(P, *mut SafeArray) -> HRESULT,
    get_enclosing_element: unsafe extern "system" fn(P, *mut P) -> HRESULT,
    get_text: unsafe extern "system" fn(P, i32, *mut Bstr) -> HRESULT,
    move_by: unsafe extern "system" fn(P, i32, i32, *mut i32) -> HRESULT,
    move_endpoint_by_unit: unsafe extern "system" fn(P, i32, i32, i32, *mut i32) -> HRESULT,
    move_endpoint_by_range: unsafe extern "system" fn(P, i32, P, i32) -> HRESULT,
    select: unsafe extern "system" fn(P) -> HRESULT,
    add_to_selection: unsafe extern "system" fn(P) -> HRESULT,
    remove_from_selection: unsafe extern "system" fn(P) -> HRESULT,
    scroll_into_view: unsafe extern "system" fn(P, BOOL) -> HRESULT,
    get_children: unsafe extern "system" fn(P, *mut SafeArray) -> HRESULT,
}

static RANGE_VT: RangeVtbl = RangeVtbl {
    base: IUnknownVtbl { QueryInterface: query, AddRef: add_ref, Release: release_range },
    clone: clone_range,
    compare,
    compare_endpoints,
    expand_to_enclosing_unit,
    find_attribute,
    find_text,
    get_attribute_value,
    get_bounding_rectangles,
    get_enclosing_element,
    get_text,
    move_by,
    move_endpoint_by_unit,
    move_endpoint_by_range,
    select,
    add_to_selection: invalid,
    remove_from_selection: invalid,
    scroll_into_view,
    get_children,
};

unsafe extern "system" fn query(this: P, iid: *const GUID, out: *mut P) -> HRESULT {
    // SAFETY: COM passes our object and valid pointers.
    unsafe {
        if out.is_null() || iid.is_null() {
            return E_POINTER;
        }
        if *iid == IID_IUNKNOWN || *iid == IID_TEXT_RANGE {
            tr(this).refs.fetch_add(1, Ordering::Relaxed);
            *out = this;
            S_OK
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn add_ref(this: P) -> u32 {
    // SAFETY: COM passes our object.
    unsafe { tr(this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
}

unsafe extern "system" fn release_range(this: P) -> u32 {
    // SAFETY: COM passes our object; at zero nobody has a pointer to it.
    unsafe {
        let left = tr(this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
        if left == 0 {
            drop(Box::from_raw(this.cast::<TextRange>()));
        }
        left
    }
}

unsafe extern "system" fn clone_range(this: P, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = tr(this);
        let (a, b) = r.span();
        put(out, std::ptr::null_mut(), Ok(TextRange::create(&r.shared, r.key, r.id, a, b)))
    }
}

unsafe extern "system" fn compare(this: P, other: P, out: *mut BOOL) -> HRESULT {
    // SAFETY: UIA passes our object, a range and a valid out pointer.
    unsafe {
        let r = tr(this);
        // a range of another node or object is simply not the same
        let same = ours(r, other).is_ok_and(|o| o.span() == r.span());
        put(out, 0, Ok(same as BOOL))
    }
}

unsafe extern "system" fn compare_endpoints(this: P, which: i32, other: P, other_which: i32, out: *mut i32) -> HRESULT {
    // SAFETY: UIA passes our object, a range and a valid out pointer.
    unsafe {
        let r = tr(this);
        let res = ours(r, other).map(|o| (endpoint(r.span(), which) as i64 - endpoint(o.span(), other_which) as i64).signum() as i32);
        put(out, 0, res)
    }
}

unsafe extern "system" fn expand_to_enclosing_unit(this: P, unit: i32) -> HRESULT {
    // SAFETY: UIA passes our object.
    status(unsafe { tr(this) }.change(|t, span| (map::expand_range(t.s, t.lines(), span, unit), ())))
}

unsafe extern "system" fn find_attribute(_this: P, _attr: i32, _value: ManuallyDrop<Variant>, _backward: BOOL, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes a valid out pointer; the value stays the
    // caller's. No attributes (fonts, colors) are known: nothing found.
    unsafe { put(out, std::ptr::null_mut(), Ok(std::ptr::null_mut())) }
}

unsafe extern "system" fn find_text(this: P, needle: Bstr, backward: BOOL, ignore_case: BOOL, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object, a BSTR (0-terminated) and a valid
    // out pointer.
    unsafe {
        let r = tr(this);
        let needle = wide_str(needle);
        let hit = r.with(|_, t, span| Ok(map::find_text(t.s, span, &needle, backward != 0, ignore_case != 0)));
        put(out, std::ptr::null_mut(), hit.map(|h| h.map_or(std::ptr::null_mut(), |(a, b)| TextRange::create(&r.shared, r.key, r.id, a, b))))
    }
}

unsafe extern "system" fn get_attribute_value(this: P, attr: i32, out: *mut Variant) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer. Attributes we
    // do not know answer UIA's "not supported" object.
    unsafe {
        let r = tr(this).with(|_, t, _| Ok((attr == ATTR_IS_READ_ONLY).then(|| !(t.item.is_text_field() && !t.item.disabled))));
        let v = match r {
            Ok(Some(read_only)) => Variant::bool(read_only),
            Ok(None) => {
                let mut not_supported = std::ptr::null_mut();
                UiaGetReservedNotSupportedValue(&mut not_supported);
                Variant::unknown(not_supported)
            }
            Err(e) => return put(out, Variant::empty(), Err(e)),
        };
        put(out, Variant::empty(), Ok(v))
    }
}

unsafe extern "system" fn get_bounding_rectangles(this: P, out: *mut SafeArray) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = tr(this).with(|cx, t, (a, b)| {
            let rects: Vec<f64> = map::range_rects(t.item, a, b).into_iter().flat_map(|r| cx.screen_rect(r)).collect();
            Ok(f64_array(&rects))
        });
        put(out, std::ptr::null_mut(), r)
    }
}

unsafe extern "system" fn get_enclosing_element(this: P, out: *mut P) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = tr(this);
        let res = r.with(|cx, _, _| Ok(cx.element(Some(r.id), SIMPLE)));
        put(out, std::ptr::null_mut(), res)
    }
}

unsafe extern "system" fn get_text(this: P, max: i32, out: *mut Bstr) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = tr(this).with(|_, t, (a, b)| {
            // -1: all of it
            let b = if max >= 0 { b.min(a + max as usize) } else { b };
            Ok(bstr(text::slice(t.s, a, b)))
        });
        put(out, std::ptr::null_mut(), r)
    }
}

unsafe extern "system" fn move_by(this: P, unit: i32, count: i32, out: *mut i32) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = tr(this).change(|t, span| map::move_range(t.s, t.lines(), span, unit, count));
        put(out, 0, r)
    }
}

unsafe extern "system" fn move_endpoint_by_unit(this: P, which: i32, unit: i32, count: i32, out: *mut i32) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer.
    unsafe {
        let r = tr(this).change(|t, span| map::move_endpoint(t.s, t.lines(), span, which == ENDPOINT_START, unit, count));
        put(out, 0, r)
    }
}

unsafe extern "system" fn move_endpoint_by_range(this: P, which: i32, other: P, other_which: i32) -> HRESULT {
    // SAFETY: UIA passes our object and a range.
    unsafe {
        let r = tr(this);
        let Ok(o) = ours(r, other) else { return E_INVALIDARG };
        let to = endpoint(o.span(), other_which);
        let (a, b) = r.span();
        // the other end follows when they would cross
        r.set_span(if which == ENDPOINT_START { (to, b.max(to)) } else { (a.min(to), to) });
        S_OK
    }
}

unsafe extern "system" fn select(this: P) -> HRESULT {
    // SAFETY: UIA passes our object.
    let r = unsafe { tr(this) };
    status(r.with(|cx, t, (a, b)| cx.send(t.item, map::select_text(t.item, a, b))))
}

unsafe extern "system" fn invalid(_this: P) -> HRESULT {
    UIA_E_INVALIDOPERATION
}

unsafe extern "system" fn scroll_into_view(this: P, _align_top: BOOL) -> HRESULT {
    // SAFETY: UIA passes our object.
    let r = unsafe { tr(this) };
    status(r.with(|cx, t, _| cx.send(t.item, Some(Request::ScrollIntoView(t.item.id)))))
}

unsafe extern "system" fn get_children(this: P, out: *mut SafeArray) -> HRESULT {
    // SAFETY: UIA passes our object and a valid out pointer. The text of a
    // node has no elements inside it.
    let r = unsafe { tr(this) }.with(|_, _, _| Ok(unknown_array(Vec::new())));
    unsafe { put(out, std::ptr::null_mut(), r) }
}
