//! The hidden text fields of autofill (`Window::set_autofill`).
//!
//! `RfView` takes typed text as `UIKeyInput`. That is not enough for
//! iOS to fill a login in: iOS wants to see a real text field for the user
//! name and one for the password, both in the window, each with its
//! content type. So while a field with an `autocomplete` field name is
//! edited, the window has one `UITextField` for each such field of the
//! form, at the field's box:
//!
//! - They are in a holder view that is almost transparent (alpha 0.02:
//!   UIKit still counts it as shown), and their text, caret and
//!   background are clear: nothing of them is seen. renderfi draws the
//!   field. Touches never reach them (`RfView`'s `hitTest:withEvent:`).
//! - The one for the edited field is the first responder: the keyboard
//!   types into it, and iOS shows the saved logins, the code from a
//!   message or the contact card above the keyboard. `UITextField` is a
//!   full `UITextInput`, so marked text (Chinese, Japanese, Korean) and
//!   autocorrection work in these fields too.
//! - A read-only field of the form (the user name on the password page
//!   of a sign-in in two steps, often not shown) has a text field too,
//!   with its text and content type, so iOS pairs it with the password
//!   and saves both. It takes no touch and no keyboard, and a change of
//!   its text is refused (the delegate) or put back (`scan`).
//! - After every change (`scan`) the text and the selection of each field
//!   go to the app as `Event::Autofill`: what the user typed, and what iOS
//!   filled in, also in the fields that do not have the focus.
//! - At the end of a form that was sent (`Op::End` with `save`), the
//!   fields leave the window with their text: iOS then asks "Save
//!   password?". Else they are emptied first, and iOS asks nothing.
//!
//! What to do comes from `crate::autofill::Sync`, which has no UIKit and
//! is tested on every OS.

use rf_objc::{Id, NIL, NSInteger, NSRect, NSUInteger, Pool, class, msg, nsstring, sel, string_from};
use rf_util::autofill::FormField;

use super::ffi::*;
use super::{WindowState, trace, view};
use crate::autofill::{Op, byte_offset, utf16_offset};
use crate::{Event, Keyboard, TextInputHints};

/// iOS can fill this field in: it has a content type, one line, and a
/// keyboard of the system.
pub fn usable(field: &FormField) -> bool {
    rf_util::autofill::ios_content_type(&field.hints).is_some() && !field.hints.multiline && field.hints.keyboard != Keyboard::None
}

/// A field's box as the frame of its text field. A field without a box
/// gets one point: iOS skips a text field of no size.
fn frame(rect: [f32; 4]) -> NSRect {
    NSRect::new(rect[0] as f64, rect[1] as f64, rect[2].max(1.0) as f64, rect[3].max(1.0) as f64)
}

/// The view the text fields are in, made at the first need.
unsafe fn holder(st: &WindowState) -> Id {
    if st.field_holder.get().is_null() {
        // SAFETY: main thread; the live view. The holder is owned by
        // the window's state (released in `remove_all`).
        unsafe {
            let bounds = rf_objc::msg_stret![NSRect; st.view, "bounds"];
            let holder = msg![Id; msg![Id; class!("UIView"), "alloc"], "initWithFrame:", bounds];
            msg![(); holder, "setAutoresizingMask:", RESIZE_WIDTH_AND_HEIGHT];
            msg![(); holder, "setAlpha:", 0.02f64];
            msg![(); holder, "setAccessibilityElementsHidden:", rf_objc::YES];
            msg![(); st.view, "addSubview:", holder];
            st.field_holder.set(holder);
        }
    }
    st.field_holder.get()
}

fn field_of(st: &WindowState, slot: i32) -> Option<Id> {
    st.fields.borrow().iter().find(|f| f.0 == slot).map(|f| f.1)
}

unsafe fn set_hints(field: Id, hints: &TextInputHints) {
    // SAFETY: a live UITextField; each setter takes the type given.
    unsafe {
        msg![(); field, "setKeyboardType:", view::keyboard_type_of(hints)];
        msg![(); field, "setReturnKeyType:", view::return_key_of(hints)];
        msg![(); field, "setAutocapitalizationType:", view::capitalization_of(hints)];
        let correct: NSInteger = if hints.autocorrect { TRAIT_YES } else { TRAIT_NO };
        msg![(); field, "setAutocorrectionType:", correct];
        msg![(); field, "setSpellCheckingType:", correct];
        msg![(); field, "setSmartQuotesType:", TRAIT_NO];
        msg![(); field, "setSmartDashesType:", TRAIT_NO];
        msg![(); field, "setSmartInsertDeleteType:", TRAIT_NO];
        msg![(); field, "setSecureTextEntry:", rf_objc::Bool::new(hints.secure)];
        let content = rf_util::autofill::ios_content_type(hints).map_or(NIL, view::content_type_constant);
        msg![(); field, "setTextContentType:", content];
    }
}

/// The selection of a text field as byte offsets in `text` (its text).
unsafe fn selection_of(field: Id, text: &str) -> Option<(usize, usize)> {
    // SAFETY: a live UITextField; positions and ranges are its own.
    unsafe {
        let range = msg![Id; field, "selectedTextRange"];
        if range.is_null() {
            return None;
        }
        let begin = msg![Id; field, "beginningOfDocument"];
        let a = msg![NSInteger; field, "offsetFromPosition:toPosition:", begin, msg![Id; range, "start"]];
        let b = msg![NSInteger; field, "offsetFromPosition:toPosition:", begin, msg![Id; range, "end"]];
        Some((byte_offset(text, a.max(0) as usize), byte_offset(text, b.max(0) as usize)))
    }
}

unsafe fn select(field: Id, start: usize, end: usize) {
    // SAFETY: a live UITextField; nil positions are checked.
    unsafe {
        let text = string_from(msg![Id; field, "text"]);
        let begin = msg![Id; field, "beginningOfDocument"];
        let a = msg![Id; field, "positionFromPosition:offset:", begin, utf16_offset(&text, start) as NSInteger];
        let b = msg![Id; field, "positionFromPosition:offset:", begin, utf16_offset(&text, end) as NSInteger];
        if a.is_null() || b.is_null() {
            return;
        }
        let range = msg![Id; field, "textRangeFromPosition:toPosition:", a, b];
        msg![(); field, "setSelectedTextRange:", range];
    }
}

/// Takes a text field out of the window. `clear`: emptied first, so iOS
/// does not offer to save its text.
unsafe fn remove(field: Id, clear: bool) {
    // SAFETY: a live UITextField that we own one reference of.
    unsafe {
        if clear {
            msg![(); field, "setText:", nsstring("").id()];
        }
        msg![(); field, "setDelegate:", NIL];
        msg![(); field, "removeFromSuperview"];
        rf_objc::release(field);
    }
}

/// Before a text field that has the keyboard goes: the view (or the
/// controller) takes it, so the keyboard does not drop and come back.
unsafe fn take_keyboard_from(st: &WindowState, field: Id) {
    // SAFETY: live objects; main thread.
    unsafe {
        if msg![rf_objc::Bool; field, "isFirstResponder"].get() {
            let next = if st.ime_allowed.get() { st.view } else { st.controller };
            msg![rf_objc::Bool; next, "becomeFirstResponder"];
        }
    }
}

/// Does the steps `Sync::update` gave.
pub fn apply(st: &WindowState, ops: &[Op]) {
    if ops.is_empty() {
        return;
    }
    let _pool = Pool::new();
    // (UIKit calls the view back inside these calls: no scan meanwhile)
    st.applying.set(true);
    // SAFETY: main thread; the view is live, and each field is a live
    // UITextField that the window's state owns.
    unsafe {
        for op in ops {
            match op {
                Op::Add { slot, rect, text, hints, readonly, .. } => {
                    trace!("ios: autofill field {slot} ({})", hints.autofill);
                    let field = msg![Id; msg![Id; class!("UITextField"), "alloc"], "initWithFrame:", frame(*rect)];
                    msg![(); field, "setTag:", *slot as NSInteger];
                    let clear = msg![Id; class!("UIColor"), "clearColor"];
                    msg![(); field, "setTextColor:", clear];
                    msg![(); field, "setTintColor:", clear];
                    msg![(); field, "setBackgroundColor:", clear];
                    set_hints(field, hints);
                    msg![(); field, "setText:", nsstring(text).id()];
                    // a read-only field is there to be read (the user name
                    // of a password): no touch, no keyboard, and the
                    // delegate refuses every change
                    if *readonly {
                        msg![(); field, "setUserInteractionEnabled:", rf_objc::NO];
                    }
                    msg![(); field, "setDelegate:", st.view];
                    msg![(); field, "addTarget:action:forControlEvents:", st.view, sel!("rfFieldChanged:"), CONTROL_EDITING_CHANGED];
                    msg![(); holder(st), "addSubview:", field];
                    st.fields.borrow_mut().push((*slot, field));
                }
                Op::Rect { slot, rect } => {
                    if let Some(f) = field_of(st, *slot) {
                        msg![(); f, "setFrame:", frame(*rect)];
                    }
                }
                Op::Hints { slot, hints } => {
                    if let Some(f) = field_of(st, *slot) {
                        set_hints(f, hints);
                        if msg![rf_objc::Bool; f, "isFirstResponder"].get() {
                            msg![(); f, "reloadInputViews"];
                        }
                    }
                }
                Op::Text { slot, text } => {
                    if let Some(f) = field_of(st, *slot) {
                        msg![(); f, "setText:", nsstring(text).id()];
                    }
                }
                Op::Select { slot, start, end } => {
                    if let Some(f) = field_of(st, *slot) {
                        select(f, *start, *end);
                    }
                }
                // (done once, after all steps: `first_responder`)
                Op::Focus { .. } => {}
                Op::Remove { slot } => {
                    let found = st.fields.borrow().iter().position(|f| f.0 == *slot);
                    if let Some(i) = found {
                        let (_, f) = st.fields.borrow_mut().remove(i);
                        take_keyboard_from(st, f);
                        remove(f, true);
                    }
                }
                Op::End { save } => {
                    trace!("ios: the autofill form is over (save: {save})");
                    let fields = std::mem::take(&mut *st.fields.borrow_mut());
                    for (_, f) in &fields {
                        take_keyboard_from(st, *f);
                    }
                    // with their text they leave the window: iOS asks to
                    // save a login that changed
                    for (_, f) in fields {
                        remove(f, !*save);
                    }
                }
            }
        }
    }
    st.applying.set(false);
    first_responder(st);
    scan(st);
}

/// Gives the keyboard to who should have it: the text field of the edited
/// field, else the view while the app takes text, else the controller
/// (hardware keys, no keyboard on the screen).
pub fn first_responder(st: &WindowState) {
    let field = st.autofill.borrow().focused().and_then(|slot| field_of(st, slot));
    let want = match (st.ime_allowed.get(), field) {
        (true, Some(f)) => f,
        (true, None) => st.view,
        (false, _) => st.controller,
    };
    // SAFETY: live objects; main thread.
    unsafe {
        if !msg![rf_objc::Bool; want, "isFirstResponder"].get() {
            msg![rf_objc::Bool; want, "becomeFirstResponder"];
        }
    }
}

/// The marked text of the text field that has the keyboard becomes normal
/// text (`Window::reset_ime`). Its text holds it already, so the app has it.
pub fn unmark(st: &WindowState) {
    let Some(field) = st.autofill.borrow().focused().and_then(|slot| field_of(st, slot)) else { return };
    // SAFETY: a live UITextField; main thread.
    unsafe {
        if !msg![Id; field, "markedTextRange"].is_null() {
            msg![(); field, "unmarkText"];
        }
    }
}

/// Reads every text field: a text or a selection that the app does not
/// know yet goes to it as `Event::Autofill`. Called after anything that
/// can change a field (typing, a fill by iOS, a move of the caret).
pub fn scan(st: &WindowState) {
    if st.applying.get() || st.fields.borrow().is_empty() {
        return;
    }
    let _pool = Pool::new();
    let fields: Vec<(i32, Id)> = st.fields.borrow().clone();
    let focused = st.autofill.borrow().focused();
    for (slot, field) in fields {
        // SAFETY: a live UITextField; main thread.
        let (text, selection) = unsafe {
            let text = string_from(msg![Id; field, "text"]);
            let selection = if focused == Some(slot) { selection_of(field, &text) } else { None };
            (text, selection)
        };
        // iOS wrote into a read-only field all the same: the text goes back
        let keep = st.autofill.borrow().readonly_text(slot).filter(|t| *t != text).map(str::to_string);
        if let Some(keep) = keep {
            // SAFETY: as above.
            unsafe { msg![(); field, "setText:", nsstring(&keep).id()] };
            continue;
        }
        let news = st.autofill.borrow_mut().reported(slot, &text, selection);
        if let Some(id) = news {
            trace!("ios: autofill field {slot} changed ({} bytes)", text.len());
            st.shared.push(Event::Autofill { window: st.id, field: id, text, selection });
        }
    }
}

/// Is `view` one of the text fields, or their holder?
pub fn owns(st: &WindowState, view: Id) -> bool {
    let holder = st.field_holder.get();
    // SAFETY: live views; main thread.
    !holder.is_null() && !view.is_null() && unsafe { msg![rf_objc::Bool; view, "isDescendantOfView:", holder].get() }
}

/// The window closes: the text fields and their holder go (emptied:
/// nothing is offered for saving).
pub unsafe fn remove_all(st: &WindowState) {
    // SAFETY: we own one reference of each field and of the holder.
    unsafe {
        for (_, f) in std::mem::take(&mut *st.fields.borrow_mut()) {
            remove(f, true);
        }
        let holder = st.field_holder.replace(NIL);
        if !holder.is_null() {
            msg![(); holder, "removeFromSuperview"];
            rf_objc::release(holder);
        }
    }
}

// UIViewAutoresizing: flexible width and height
const RESIZE_WIDTH_AND_HEIGHT: NSUInteger = (1 << 1) | (1 << 4);
