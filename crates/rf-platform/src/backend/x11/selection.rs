//! Clipboard (the `CLIPBOARD` selection) for X11.
//!
//! A hidden helper window owns the selection and receives pasted data, so
//! the clipboard does not depend on which app window is open.
//!
//! - Copy: we become the owner and answer `SelectionRequest` for `TARGETS`
//!   and the formats of [`TextFormat::ALL`]. Data is written in one
//!   property; INCR is not used for sending, so a text larger than the
//!   server's maximum request (usually 16 MiB or more with BIG-REQUESTS) is
//!   refused.
//! - Paste: ask for `TARGETS`, pick the best text format, ask for it.
//!   Large data in INCR steps is read. If the owner refuses `TARGETS`, we
//!   ask for `UTF8_STRING` directly. All of it is driven by events; nothing
//!   waits. A paste that takes longer than [`PASTE_TIMEOUT`] (since the
//!   last data) answers `None`.

use std::ffi::{c_int, c_long, c_uchar, c_ulong};
use std::ptr;
use std::time::Instant;

use super::Conn;
use super::ffi::*;
use crate::backend::clipboard::{PASTE_TIMEOUT, TextFormat, best_offer};
use crate::backend::trace;
use crate::{Event, WindowId};

/// Atoms the clipboard uses.
pub struct Atoms {
    pub clipboard: Atom,
    pub targets: Atom,
    pub incr: Atom,
    /// Our property on the helper window that pasted data goes into.
    pub property: Atom,
    /// One per entry of `TextFormat::ALL`, in that order.
    pub formats: [Atom; 4],
}

impl Atoms {
    fn format(&self, atom: Atom) -> Option<TextFormat> {
        self.formats.iter().position(|&a| a == atom && a != 0).map(|i| TextFormat::ALL[i])
    }
}

/// What a running paste waits for.
enum Stage {
    Targets,
    Data(TextFormat),
    /// INCR transfer: chunks come as property changes.
    Incr(TextFormat, Vec<u8>),
}

pub struct Paste {
    /// Windows that asked; each gets the answer.
    windows: Vec<WindowId>,
    stage: Stage,
    deadline: Instant,
}

/// A property read from a window.
struct Property {
    kind: Atom,
    format: c_int,
    bytes: Vec<u8>,
}

impl Conn {
    pub(super) fn set_clipboard(&mut self, text: &str) {
        let a = &self.atoms;
        // SAFETY: open display and our own helper window.
        let owner = unsafe {
            (self.x.XSetSelectionOwner)(self.display, a.clipboard, self.helper, self.last_time);
            (self.x.XGetSelectionOwner)(self.display, a.clipboard)
        };
        self.clip_text = (owner == self.helper).then(|| text.to_string());
        self.flush();
    }

    pub(super) fn request_clipboard(&mut self, window: WindowId) {
        if let Some(text) = &self.clip_text {
            let text = Some(text.clone());
            self.events.push(Event::Clipboard { window, text });
            return;
        }
        if let Some(p) = &mut self.paste {
            // One transfer answers every window that asked meanwhile.
            p.windows.push(window);
            return;
        }
        // SAFETY: open display.
        let owner = unsafe { (self.x.XGetSelectionOwner)(self.display, self.atoms.clipboard) };
        if owner == 0 {
            self.events.push(Event::Clipboard { window, text: None });
            return;
        }
        let deadline = Instant::now() + PASTE_TIMEOUT;
        self.paste = Some(Paste { windows: vec![window], stage: Stage::Targets, deadline });
        self.convert(self.atoms.targets);
    }

    /// Asks the owner to put the selection as `target` into our property.
    fn convert(&self, target: Atom) {
        let a = &self.atoms;
        // SAFETY: open display, our own helper window.
        unsafe { (self.x.XConvertSelection)(self.display, a.clipboard, target, a.property, self.helper, self.last_time) };
        self.flush();
    }

    /// Ends the paste with `text` for every window that asked.
    fn finish_paste(&mut self, text: Option<String>) {
        let Some(p) = self.paste.take() else { return };
        trace!("x11: paste done, {} bytes", text.as_ref().map_or(0, |t| t.len()));
        for window in p.windows {
            self.events.push(Event::Clipboard { window, text: text.clone() });
        }
    }

    /// When the running paste gives up, if any.
    pub(super) fn paste_deadline(&self) -> Option<Instant> {
        self.paste.as_ref().map(|p| p.deadline)
    }

    pub(super) fn expire_paste(&mut self, now: Instant) {
        if self.paste.as_ref().is_some_and(|p| now >= p.deadline) {
            self.finish_paste(None);
        }
    }

    /// Reads and deletes our property on the helper window.
    fn take_property(&self) -> Option<Property> {
        let (mut kind, mut format, mut items, mut after) = (0 as Atom, 0 as c_int, 0 as c_ulong, 0 as c_ulong);
        let mut data: *mut c_uchar = ptr::null_mut();
        // SAFETY: open display, our window; all out pointers are valid.
        // The length is in 32-bit units and asks for everything at once.
        unsafe {
            let status = (self.x.XGetWindowProperty)(
                self.display,
                self.helper,
                self.atoms.property,
                0,
                c_long::MAX / 8,
                1,
                ANY_PROPERTY_TYPE,
                &mut kind,
                &mut format,
                &mut items,
                &mut after,
                &mut data,
            );
            if status != 0 {
                return None;
            }
            // Format 32 data is an array of C longs.
            let unit = match format {
                8 => 1,
                16 => 2,
                32 => size_of::<c_long>(),
                _ => 0,
            };
            let bytes = if data.is_null() || unit == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(data, items as usize * unit).to_vec()
            };
            if !data.is_null() {
                (self.x.XFree)(data.cast());
            }
            Some(Property { kind, format, bytes })
        }
    }

    /// `SelectionNotify`: the owner answered a `convert`.
    pub(super) fn on_selection_notify(&mut self, ev: &XSelectionEvent) {
        let Some(stage) = self.paste.as_ref().map(|p| &p.stage) else { return };
        if ev.selection != self.atoms.clipboard {
            return;
        }
        let asked_targets = matches!(stage, Stage::Targets);
        if ev.property == 0 {
            // Refused. Without TARGETS, try the common UTF-8 format.
            if asked_targets {
                self.set_stage(Stage::Data(TextFormat::Utf8String));
                self.convert(self.atoms.formats[1]);
            } else {
                self.finish_paste(None);
            }
            return;
        }
        let Some(prop) = self.take_property() else { return self.finish_paste(None) };
        match self.paste.as_ref().map(|p| &p.stage) {
            Some(Stage::Targets) => {
                let atoms = if prop.kind == XA_ATOM && prop.format == 32 {
                    prop.bytes.as_chunks::<{ size_of::<c_ulong>() }>().0.iter().map(|c| c_ulong::from_ne_bytes(*c)).collect()
                } else {
                    Vec::new()
                };
                match best_offer(atoms, |&a| self.atoms.format(a)) {
                    Some((atom, format)) => {
                        self.set_stage(Stage::Data(format));
                        self.convert(atom);
                    }
                    None => self.finish_paste(None),
                }
            }
            Some(&Stage::Data(format)) => {
                if prop.kind == self.atoms.incr {
                    // Deleting the property (done by take_property) starts
                    // the INCR transfer.
                    self.set_stage(Stage::Incr(format, Vec::new()));
                    self.flush();
                } else {
                    self.finish_paste(Some(format.decode(&prop.bytes)));
                }
            }
            _ => {}
        }
    }

    /// `PropertyNotify` on the helper window: the next INCR chunk.
    pub(super) fn on_property_notify(&mut self, ev: &XPropertyEvent) {
        if ev.atom != self.atoms.property || ev.state != PROPERTY_NEW_VALUE {
            return;
        }
        if !matches!(self.paste.as_ref().map(|p| &p.stage), Some(Stage::Incr(..))) {
            return;
        }
        let chunk = self.take_property().map(|p| p.bytes).unwrap_or_default();
        self.flush();
        let Some(Paste { stage: Stage::Incr(format, buf), deadline, .. }) = &mut self.paste else { return };
        if chunk.is_empty() {
            // An empty chunk ends the transfer.
            let text = format.decode(buf);
            self.finish_paste(Some(text));
        } else {
            buf.extend_from_slice(&chunk);
            *deadline = Instant::now() + PASTE_TIMEOUT;
        }
    }

    fn set_stage(&mut self, stage: Stage) {
        if let Some(p) = &mut self.paste {
            p.stage = stage;
        }
    }

    /// `SelectionRequest`: another app pastes from us.
    pub(super) fn on_selection_request(&mut self, r: &XSelectionRequestEvent) {
        let a = &self.atoms;
        // Old clients give no property: use the target name.
        let property = if r.property == 0 { r.target } else { r.property };
        let text = self.clip_text.as_deref().filter(|_| r.selection == a.clipboard);
        // SAFETY: open display. The property data is `n` items of the
        // given format and lives across the call; Xlib copies it.
        let ok = unsafe {
            match text {
                Some(_) if r.target == a.targets => {
                    let list: Vec<c_long> = [a.targets].iter().chain(&a.formats).map(|&t| t as c_long).collect();
                    let (data, n) = (list.as_ptr().cast(), list.len() as c_int);
                    (self.x.XChangeProperty)(self.display, r.requestor, property, XA_ATOM, 32, PROP_MODE_REPLACE, data, n);
                    true
                }
                Some(text) => match a.format(r.target) {
                    Some(format) => {
                        let bytes = format.encode(text);
                        if bytes.len() <= self.max_property_bytes {
                            let (data, n) = (bytes.as_ptr(), bytes.len() as c_int);
                            (self.x.XChangeProperty)(self.display, r.requestor, property, r.target, 8, PROP_MODE_REPLACE, data, n);
                            true
                        } else {
                            trace!("x11: clipboard text too large to send ({} bytes)", bytes.len());
                            false
                        }
                    }
                    None => false,
                },
                None => false,
            }
        };
        let mut reply = XEvent { pad: [0; 24] };
        reply.selection = XSelectionEvent {
            any: XAnyEvent { type_: SELECTION_NOTIFY, serial: 0, send_event: 1, display: self.display, window: r.requestor },
            selection: r.selection,
            target: r.target,
            property: if ok { property } else { 0 },
            time: r.time,
        };
        // SAFETY: open display; `reply` is a complete event.
        unsafe { (self.x.XSendEvent)(self.display, r.requestor, 0, 0, &mut reply) };
        self.flush();
    }

    /// `SelectionClear`: another app owns the clipboard now.
    pub(super) fn on_selection_clear(&mut self, ev: &XSelectionClearEvent) {
        if ev.selection == self.atoms.clipboard {
            self.clip_text = None;
        }
    }
}
