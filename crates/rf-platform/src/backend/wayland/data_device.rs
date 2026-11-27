//! Clipboard, primary selection and drag and drop on Wayland.
//!
//! Two protocols carry data the same way: `wl_data_device` (the clipboard
//! and drag and drop) and `zwp_primary_selection_device_v1` (the primary
//! selection). An app offers formats with a source; another app gets an
//! offer with the MIME types and asks for one with a pipe ([`Transfer`]).
//! [`Proto`] knows the opcodes of both; the `parse_*` functions turn raw
//! events into typed ones (pure, unit tested), the `Conn` methods act.
//!
//! Drag into a window: `enter` (with the offer) .. `motion` .. `leave`, or
//! `drop`. The app answers with `accept_drop`, which sends
//! `wl_data_offer.accept` and `set_actions`. On `drop` the accepted format
//! is read; when it is in, the app gets `Event::Drop` and the offer is
//! finished.
//!
//! Drag out: `start_drag` needs the serial of the button press that is
//! still held. The source answers `send` like a clipboard source and tells
//! the end with `dnd_finished` (with the action) or `cancelled`.

use std::os::fd::{AsRawFd, OwnedFd};
use std::ptr;
use rf_util::time::Instant;

use super::ffi::*;
use super::protocol as p;
use super::transfer::{Step, Transfer};
use super::{Arg, Conn, Kind, Raw, cstring, int, new_id, obj, uint};
use crate::backend::clipboard::{Answer, Want, answer_from, offer_targets, pick, serve};
use crate::backend::linux_sys::ShmMap;
use crate::backend::trace;
use crate::{DragAction, DragIcon, Event, MimeData, Selection, WindowId};

/// Which protocol an offer or a source belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Proto {
    /// `wl_data_*`: the clipboard and drag and drop.
    Data,
    /// `zwp_primary_selection_*_v1`.
    Primary,
}

impl Proto {
    pub(super) fn of(selection: Selection) -> Proto {
        match selection {
            Selection::Clipboard => Proto::Data,
            Selection::Primary => Proto::Primary,
        }
    }
    fn selection(self) -> Selection {
        match self {
            Proto::Data => Selection::Clipboard,
            Proto::Primary => Selection::Primary,
        }
    }
    fn offer_receive(self) -> u32 {
        match self {
            Proto::Data => p::wl_data_offer::REQ_RECEIVE,
            Proto::Primary => p::zwp_primary_selection_offer_v1::REQ_RECEIVE,
        }
    }
    fn offer_destroy(self) -> u32 {
        match self {
            Proto::Data => p::wl_data_offer::REQ_DESTROY,
            Proto::Primary => p::zwp_primary_selection_offer_v1::REQ_DESTROY,
        }
    }
    fn source_offer(self) -> u32 {
        match self {
            Proto::Data => p::wl_data_source::REQ_OFFER,
            Proto::Primary => p::zwp_primary_selection_source_v1::REQ_OFFER,
        }
    }
    fn source_destroy(self) -> u32 {
        match self {
            Proto::Data => p::wl_data_source::REQ_DESTROY,
            Proto::Primary => p::zwp_primary_selection_source_v1::REQ_DESTROY,
        }
    }
    fn set_selection(self) -> u32 {
        match self {
            Proto::Data => p::wl_data_device::REQ_SET_SELECTION,
            Proto::Primary => p::zwp_primary_selection_device_v1::REQ_SET_SELECTION,
        }
    }
}

// ---------------------------------------------------------------------------
// Event parsing (pure)
// ---------------------------------------------------------------------------

/// An event of `wl_data_device` or `zwp_primary_selection_device_v1`.
#[derive(Debug, PartialEq)]
pub(super) enum DeviceEvent {
    /// A new offer; its `offer` events follow.
    DataOffer(*mut wl_proxy),
    /// The clipboard (or primary selection) is now this offer, or empty.
    Selection(*mut wl_proxy),
    /// Drag and drop only.
    Enter { serial: u32, surface: *mut wl_proxy, x: f32, y: f32, offer: *mut wl_proxy },
    Leave,
    Motion { x: f32, y: f32 },
    Drop,
}

pub(super) fn parse_device(proto: Proto, opcode: u32, args: &[Arg]) -> Option<DeviceEvent> {
    use p::wl_data_device as d;
    use p::zwp_primary_selection_device_v1 as ps;
    Some(match (proto, opcode, args) {
        (Proto::Data, d::EV_DATA_OFFER, [Arg::Obj(o)]) | (Proto::Primary, ps::EV_DATA_OFFER, [Arg::Obj(o)]) => DeviceEvent::DataOffer(*o),
        (Proto::Data, d::EV_SELECTION, [Arg::Obj(o)]) | (Proto::Primary, ps::EV_SELECTION, [Arg::Obj(o)]) => DeviceEvent::Selection(*o),
        (Proto::Data, d::EV_ENTER, [Arg::Uint(serial), Arg::Obj(surface), Arg::Fixed(x), Arg::Fixed(y), Arg::Obj(offer)]) => {
            DeviceEvent::Enter { serial: *serial, surface: *surface, x: *x, y: *y, offer: *offer }
        }
        (Proto::Data, d::EV_LEAVE, []) => DeviceEvent::Leave,
        (Proto::Data, d::EV_MOTION, [Arg::Uint(_time), Arg::Fixed(x), Arg::Fixed(y)]) => DeviceEvent::Motion { x: *x, y: *y },
        (Proto::Data, d::EV_DROP, []) => DeviceEvent::Drop,
        _ => return None,
    })
}

/// An event of `wl_data_offer` or `zwp_primary_selection_offer_v1`.
#[derive(Debug, PartialEq)]
pub(super) enum OfferEvent {
    Mime(String),
    /// The actions the source allows (`DND_ACTION_*` bits).
    SourceActions(u32),
    /// The action the compositor chose.
    Action(u32),
}

pub(super) fn parse_offer(proto: Proto, opcode: u32, args: &[Arg]) -> Option<OfferEvent> {
    use p::wl_data_offer as o;
    Some(match (proto, opcode, args) {
        (Proto::Data, o::EV_OFFER, [Arg::Str(m)]) | (Proto::Primary, p::zwp_primary_selection_offer_v1::EV_OFFER, [Arg::Str(m)]) => {
            OfferEvent::Mime(m.clone())
        }
        (Proto::Data, o::EV_SOURCE_ACTIONS, [Arg::Uint(a)]) => OfferEvent::SourceActions(*a),
        (Proto::Data, o::EV_ACTION, [Arg::Uint(a)]) => OfferEvent::Action(*a),
        _ => return None,
    })
}

/// An event of `wl_data_source` or `zwp_primary_selection_source_v1`.
#[derive(Debug)]
pub(super) enum SourceEvent {
    /// Another app wants the data in this format, written into the fd.
    Send(String, OwnedFd),
    /// Replaced by another source, or the drag was cancelled.
    Cancelled,
    /// Drag and drop: the target took the drop and is done.
    Finished,
    /// Drag and drop: the action the compositor chose.
    Action(u32),
}

pub(super) fn parse_source(proto: Proto, opcode: u32, args: Vec<Arg>) -> Option<SourceEvent> {
    use p::wl_data_source as s;
    use p::zwp_primary_selection_source_v1 as ps;
    let send = (proto == Proto::Data && opcode == s::EV_SEND) || (proto == Proto::Primary && opcode == ps::EV_SEND);
    if send {
        let mut args = args.into_iter();
        return match (args.next(), args.next()) {
            (Some(Arg::Str(mime)), Some(Arg::Fd(fd))) => Some(SourceEvent::Send(mime, fd)),
            _ => None,
        };
    }
    Some(match (proto, opcode, args.as_slice()) {
        (Proto::Data, s::EV_CANCELLED, _) | (Proto::Primary, ps::EV_CANCELLED, _) => SourceEvent::Cancelled,
        (Proto::Data, s::EV_DND_FINISHED, _) => SourceEvent::Finished,
        (Proto::Data, s::EV_ACTION, [Arg::Uint(a)]) => SourceEvent::Action(*a),
        _ => return None,
    })
}

/// `DND_ACTION_*` bits for actions.
pub(super) fn wl_actions(actions: &[DragAction]) -> u32 {
    use p::wl_data_device_manager as m;
    actions.iter().fold(0, |bits, a| {
        bits | match a {
            DragAction::Copy => m::DND_ACTION_COPY,
            DragAction::Move => m::DND_ACTION_MOVE,
            // Wayland has no link; a link is a kind of copy
            DragAction::Link => m::DND_ACTION_COPY,
        }
    })
}

/// The action of a `DND_ACTION_*` value (one bit), `None` for none or ask.
pub(super) fn drag_action(bits: u32) -> Option<DragAction> {
    use p::wl_data_device_manager as m;
    match bits {
        m::DND_ACTION_COPY => Some(DragAction::Copy),
        m::DND_ACTION_MOVE => Some(DragAction::Move),
        _ => None,
    }
}

/// What to send for `accept_drop`: the offered name to accept (`None`:
/// refuse), the actions we take and the preferred one.
pub(super) fn accept_args(offered: &[String], mime: Option<&str>, action: DragAction) -> (Option<String>, u32, u32) {
    let name = mime.and_then(|m| pick(offered, |s| s.as_str(), &Want::Mimes(vec![m.to_string()]))).map(|p| p.offer.clone());
    match name {
        Some(n) => {
            use p::wl_data_device_manager as m;
            (Some(n), m::DND_ACTION_COPY | m::DND_ACTION_MOVE, wl_actions(&[action]))
        }
        None => (None, 0, 0),
    }
}

/// How a drag icon of `size` device pixels shows at the window's scale.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct IconLayout {
    /// The buffer size: `size`, padded to a multiple of `buffer_scale`.
    pub buffer: (u32, u32),
    /// For `wl_surface.set_buffer_scale` (1 with a viewport).
    pub buffer_scale: i32,
    /// For `wp_viewport.set_destination` (logical size), when needed.
    pub destination: Option<(i32, i32)>,
    /// The surface offset: minus the hotspot, in logical pixels.
    pub offset: (i32, i32),
}

/// The icon is drawn at the window's scale (`scale120` in 1/120 steps):
/// with a viewport it shows at `size / scale`, which works for any scale;
/// without one at `size / int_scale` through the buffer scale.
pub(super) fn icon_layout(size: (u32, u32), hotspot: (i32, i32), scale120: u32, int_scale: u32, viewport: bool) -> IconLayout {
    let logical = |v: i32, s: f64| (v as f64 * 120.0 / s).round() as i32;
    if viewport {
        let s = scale120.max(1) as f64;
        let destination = (scale120 != 120).then(|| (logical(size.0 as i32, s).max(1), logical(size.1 as i32, s).max(1)));
        IconLayout { buffer: size, buffer_scale: 1, destination, offset: (-logical(hotspot.0, s), -logical(hotspot.1, s)) }
    } else {
        let k = int_scale.max(1);
        let buffer = (size.0.next_multiple_of(k), size.1.next_multiple_of(k));
        IconLayout { buffer, buffer_scale: k as i32, destination: None, offset: (-hotspot.0 / k as i32, -hotspot.1 / k as i32) }
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// An offer and what we know about it.
pub(super) struct Offer {
    pub proxy: *mut wl_proxy,
    pub proto: Proto,
    pub mimes: Vec<String>,
    /// Drag and drop: the action the compositor chose (`DND_ACTION_*`).
    pub action: u32,
}

/// Our data on the clipboard, the primary selection or in a drag.
pub(super) struct Source {
    pub proxy: *mut wl_proxy,
    pub proto: Proto,
    pub data: MimeData,
}

/// A drag over one of our windows.
pub(super) struct DropIn {
    pub window: WindowId,
    pub offer: Offer,
    /// Serial of `enter`; `accept` needs it.
    pub serial: u32,
    pub pos: (f32, f32),
    /// What the app accepted: its MIME type and action.
    pub accepted: Option<(String, DragAction)>,
    /// The last `accept_args` we sent, to skip repeats.
    pub sent: Option<(Option<String>, u32, u32)>,
}

/// A drag out of one of our windows.
pub(super) struct DragOut {
    pub window: WindowId,
    pub source: Source,
    /// The action the compositor chose so far.
    pub action: u32,
    pub icon_surface: *mut wl_proxy,
    /// Scales the icon on HiDPI screens (null without a viewporter, or at
    /// scale 1).
    pub icon_viewport: *mut wl_proxy,
    pub icon_buffer: Option<(*mut wl_proxy, ShmMap)>,
}

fn index(selection: Selection) -> usize {
    match selection {
        Selection::Clipboard => 0,
        Selection::Primary => 1,
    }
}

impl Conn {
    fn device(&self, proto: Proto) -> *mut wl_proxy {
        match proto {
            Proto::Data => self.data_device,
            Proto::Primary => self.primary_device,
        }
    }

    fn destroy_offer(&self, offer: Offer) {
        self.send_destroy(offer.proxy, offer.proto.offer_destroy());
    }

    pub(super) fn destroy_source(&self, source: &Source) {
        self.send_destroy(source.proxy, source.proto.source_destroy());
    }

    fn destroy_drag_out(&self, d: DragOut) {
        self.destroy_source(&d.source);
        if let Some((buffer, _map)) = d.icon_buffer {
            self.send_destroy(buffer, p::wl_buffer::REQ_DESTROY);
        }
        self.send_destroy(d.icon_viewport, p::wp_viewport::REQ_DESTROY);
        self.send_destroy(d.icon_surface, p::wl_surface::REQ_DESTROY);
    }

    /// Every proxy of this module, for `Conn::drop` (our side only).
    pub(super) fn data_proxies(&mut self) -> Vec<*mut wl_proxy> {
        let mut out: Vec<*mut wl_proxy> = self.offers.drain(..).map(|o| o.proxy).collect();
        out.extend(self.selections.iter_mut().filter_map(Option::take).map(|o| o.proxy));
        out.extend(self.sources.iter_mut().filter_map(Option::take).map(|s| s.proxy));
        out.extend(self.drop_in.take().into_iter().chain(self.dropping.take()).map(|d| d.offer.proxy));
        if let Some(d) = self.drag_out.take() {
            out.push(d.source.proxy);
            out.push(d.icon_viewport);
            out.push(d.icon_surface);
            out.extend(d.icon_buffer.map(|b| b.0));
        }
        out
    }

    // -- events -------------------------------------------------------------

    pub(super) fn on_device(&mut self, proto: Proto, raw: Raw) {
        let Some(ev) = parse_device(proto, raw.opcode, &raw.args) else { return };
        match ev {
            // `dispatch` already listens to the new offer.
            DeviceEvent::DataOffer(proxy) => self.offers.push(Offer { proxy, proto, mimes: Vec::new(), action: 0 }),
            DeviceEvent::Selection(proxy) => {
                let new = self.take_offer(proxy);
                if let Some(old) = std::mem::replace(&mut self.selections[index(proto.selection())], new) {
                    self.destroy_offer(old);
                }
                trace!("wayland: {:?} offers {:?}", proto.selection(), self.selections[index(proto.selection())].as_ref().map(|o| &o.mimes));
            }
            DeviceEvent::Enter { serial, surface, x, y, offer } => {
                if let Some(old) = self.drop_in.take() {
                    self.destroy_offer(old.offer);
                }
                let window = self.win_by(|w| w.surface, surface).map(|i| self.windows[i].id);
                let Some(offer) = self.take_offer(offer) else { return };
                match window {
                    Some(window) => {
                        trace!("wayland: drag enters window {} with {:?}", window.0, offer.mimes);
                        self.events.push(Event::DragEnter { window, x, y, mimes: offer.mimes.clone() });
                        self.drop_in = Some(DropIn { window, offer, serial, pos: (x, y), accepted: None, sent: None });
                    }
                    // a surface that is not a window (a drag icon): refuse
                    None => self.destroy_offer(offer),
                }
            }
            DeviceEvent::Motion { x, y } => {
                if let Some(d) = &mut self.drop_in {
                    d.pos = (x, y);
                    self.events.push(Event::DragMove { window: d.window, x, y });
                }
            }
            DeviceEvent::Leave => {
                if let Some(d) = self.drop_in.take() {
                    self.events.push(Event::DragLeave { window: d.window });
                    self.destroy_offer(d.offer);
                }
            }
            DeviceEvent::Drop => self.on_drop(),
        }
    }

    /// Removes an announced offer from the list (`None` for null or unknown).
    fn take_offer(&mut self, proxy: *mut wl_proxy) -> Option<Offer> {
        let i = self.offers.iter().position(|o| o.proxy == proxy && !proxy.is_null())?;
        Some(self.offers.swap_remove(i))
    }

    pub(super) fn on_offer(&mut self, proto: Proto, raw: Raw) {
        let Some(ev) = parse_offer(proto, raw.opcode, &raw.args) else { return };
        let offer = self
            .offers
            .iter_mut()
            .chain(self.selections.iter_mut().flatten())
            .chain(self.drop_in.iter_mut().chain(self.dropping.iter_mut()).map(|d| &mut d.offer))
            .find(|o| o.proxy == raw.proxy);
        let Some(offer) = offer else { return };
        match ev {
            OfferEvent::Mime(m) => offer.mimes.push(m),
            OfferEvent::SourceActions(_) => {}
            OfferEvent::Action(a) => offer.action = a,
        }
    }

    /// The user dropped: read the accepted format, or refuse.
    fn on_drop(&mut self) {
        let Some(d) = self.drop_in.take() else { return };
        let (x, y) = d.pos;
        let Some((mime, action)) = d.accepted.clone() else {
            self.events.push(Event::DragLeave { window: d.window });
            return self.destroy_offer(d.offer);
        };
        let action = drag_action(d.offer.action).unwrap_or(action);
        let answer_for = |text| Answer::Drop { window: d.window, x, y, action, mime: mime.clone(), text };
        let picked = pick(&d.offer.mimes, |s| s.as_str(), &Want::Mimes(vec![mime.clone()]));
        let started = picked.and_then(|pk| {
            let (reader, writer) = std::io::pipe().ok()?;
            let t = Transfer::read(reader.into(), answer_for(pk.text)).ok()?;
            let name = cstring(&pk.offer);
            // wl_data_offer.receive(mime_type: string, fd: fd)
            let args = &mut [wl_argument { s: name.as_ptr() }, wl_argument { h: writer.as_raw_fd() }];
            self.send(d.offer.proxy, p::wl_data_offer::REQ_RECEIVE, args);
            self.flush();
            Some(t)
        });
        trace!("wayland: drop on window {} as {mime} ({action:?})", d.window.0);
        match started {
            Some(t) => {
                self.transfers.push(t);
                // finished when the data is in (see `finish_drop`)
                if let Some(old) = self.dropping.replace(d) {
                    self.destroy_offer(old.offer);
                }
            }
            None => {
                self.events.push(answer_for(None).event(None));
                self.destroy_offer(d.offer);
            }
        }
    }

    /// The data of a drop is in: tell the source we are done.
    pub(super) fn finish_drop(&mut self) {
        let Some(d) = self.dropping.take() else { return };
        if self.version(d.offer.proxy) >= 3 {
            self.send(d.offer.proxy, p::wl_data_offer::REQ_FINISH, &mut []);
        }
        self.destroy_offer(d.offer);
        self.flush();
    }

    pub(super) fn on_source(&mut self, proto: Proto, raw: Raw) {
        let proxy = raw.proxy;
        let Some(ev) = parse_source(proto, raw.opcode, raw.args) else { return };
        let is_drag = self.drag_out.as_ref().is_some_and(|d| d.source.proxy == proxy);
        match ev {
            SourceEvent::Send(mime, fd) => {
                let data = self
                    .sources
                    .iter()
                    .flatten()
                    .chain(self.drag_out.iter().map(|d| &d.source))
                    .find(|s| s.proxy == proxy)
                    .and_then(|s| serve(&s.data, &mime))
                    .map(|b| b.into_owned());
                // An unknown format: dropping the fd closes it, the other
                // app reads nothing.
                let Some(bytes) = data else { return };
                match Transfer::write(fd, bytes) {
                    // Small data fits in the pipe at once.
                    Ok(mut t) => {
                        if t.step(Instant::now()) == Step::Busy {
                            self.transfers.push(t);
                        }
                    }
                    Err(e) => trace!("wayland: sending {mime} failed: {e}"),
                }
            }
            SourceEvent::Action(a) => {
                if let Some(d) = self.drag_out.as_mut().filter(|_| is_drag) {
                    d.action = a;
                }
            }
            SourceEvent::Finished | SourceEvent::Cancelled if is_drag => {
                let finished = matches!(ev, SourceEvent::Finished);
                let Some(d) = self.drag_out.take() else { return };
                let action = if finished { Some(drag_action(d.action).unwrap_or(DragAction::Copy)) } else { None };
                trace!("wayland: drag from window {} ended: {action:?}", d.window.0);
                self.events.push(Event::DragEnded { window: d.window, action });
                self.destroy_drag_out(d);
                self.flush();
            }
            SourceEvent::Cancelled => {
                // Another app owns the selection now.
                let slot = &mut self.sources[index(proto.selection())];
                if let Some(s) = slot.take_if(|s| s.proxy == proxy) {
                    self.destroy_source(&s);
                }
            }
            SourceEvent::Finished => {}
        }
    }

    // -- requests -----------------------------------------------------------

    /// A new source offering every format of `data`.
    fn create_source(&self, proto: Proto, data: &MimeData) -> *mut wl_proxy {
        let (manager, opcode, interface, kind) = match proto {
            Proto::Data => (self.data_manager, p::wl_data_device_manager::REQ_CREATE_DATA_SOURCE, self.core.data_source, Kind::DataSource),
            Proto::Primary => (
                self.primary_manager,
                p::zwp_primary_selection_device_manager_v1::REQ_CREATE_SOURCE,
                &p::zwp_primary_selection_source_v1::INTERFACE.0 as *const wl_interface,
                Kind::PrimarySource,
            ),
        };
        let source = self.send_new(manager, opcode, interface, None, &mut [new_id()]);
        if source.is_null() {
            return source;
        }
        self.listen(source, kind);
        for name in offer_targets(data) {
            let name = cstring(&name);
            self.send(source, proto.source_offer(), &mut [wl_argument { s: name.as_ptr() }]);
        }
        source
    }

    pub(super) fn set_selection(&mut self, selection: Selection, data: MimeData) {
        let proto = Proto::of(selection);
        let device = self.device(proto);
        if self.dead || device.is_null() {
            trace!("wayland: no device for {selection:?}, not set");
            return;
        }
        let source = if data.is_empty() { ptr::null_mut() } else { self.create_source(proto, &data) };
        // set_selection(source: ?object, serial: uint)
        self.send(device, proto.set_selection(), &mut [obj(source), uint(self.input_serial)]);
        let new = (!source.is_null()).then_some(Source { proxy: source, proto, data });
        if let Some(old) = std::mem::replace(&mut self.sources[index(selection)], new) {
            self.destroy_source(&old);
        }
        self.flush();
    }

    pub(super) fn request_selection(&mut self, window: WindowId, selection: Selection, want: Want) {
        if let Some(src) = &self.sources[index(selection)] {
            let ev = answer_from(&src.data, window, selection, &want);
            self.events.push(ev);
            return;
        }
        let offer = self.selections[index(selection)].as_ref();
        let picked = offer.and_then(|o| pick(&o.mimes, |m| m.as_str(), &want).map(|pk| (o.proxy, o.proto, pk)));
        let started = picked.and_then(|(proxy, proto, pk)| {
            let (reader, writer) = std::io::pipe().ok()?;
            let t = Transfer::read(reader.into(), Answer::for_pick(window, selection, &want, &pk)).ok()?;
            let name = cstring(&pk.offer);
            // receive(mime_type: string, fd: fd). libwayland sends a copy of
            // the fd, so ours is closed right after.
            self.send(proxy, proto.offer_receive(), &mut [wl_argument { s: name.as_ptr() }, wl_argument { h: writer.as_raw_fd() }]);
            self.flush();
            Some(t)
        });
        match started {
            Some(t) if !self.dead => self.transfers.push(t),
            _ => self.events.push(Answer::for_want(window, selection, &want).event(None)),
        }
    }

    pub(super) fn accept_drop(&mut self, window: WindowId, mime: Option<&str>, action: DragAction) {
        let Some(d) = self.drop_in.as_mut().filter(|d| d.window == window) else { return };
        let args = accept_args(&d.offer.mimes, mime, action);
        if d.sent.as_ref() == Some(&args) {
            return;
        }
        d.accepted = args.0.as_ref().and(mime).map(|m| (m.to_string(), action));
        d.sent = Some(args.clone());
        let (proxy, serial) = (d.offer.proxy, d.serial);
        let (name, actions, preferred) = args;
        let name = name.map(|n| cstring(&n));
        // wl_data_offer.accept(serial: uint, mime_type: ?string)
        let s = name.as_ref().map_or(ptr::null(), |n| n.as_ptr());
        self.send(proxy, p::wl_data_offer::REQ_ACCEPT, &mut [uint(serial), wl_argument { s }]);
        if self.version(proxy) >= 3 {
            // set_actions(dnd_actions: uint, preferred_action: uint)
            self.send(proxy, p::wl_data_offer::REQ_SET_ACTIONS, &mut [uint(actions), uint(preferred)]);
        }
        self.flush();
    }

    pub(super) fn start_drag(&mut self, window: WindowId, data: MimeData, actions: &[DragAction], icon: Option<&DragIcon>) {
        let Some(i) = self.win_index(window) else { return };
        if self.dead || self.data_device.is_null() || self.buttons_down == 0 || self.pointer_focus != Some(window) {
            trace!("wayland: start_drag ignored (no button held on window {})", window.0);
            return;
        }
        let source = self.create_source(Proto::Data, &data);
        if source.is_null() {
            return;
        }
        if self.version(source) >= 3 {
            self.send(source, p::wl_data_source::REQ_SET_ACTIONS, &mut [uint(wl_actions(actions))]);
        }
        let mut drag = DragOut {
            window,
            source: Source { proxy: source, proto: Proto::Data, data },
            action: 0,
            icon_surface: ptr::null_mut(),
            icon_viewport: ptr::null_mut(),
            icon_buffer: None,
        };
        let w = &self.windows[i];
        let layout = icon.map(|icon| {
            let viewport = !self.viewporter.is_null();
            icon_layout((icon.width, icon.height), icon.hotspot, self.scale120(w), self.integer_scale(w), viewport)
        });
        if let (Some(icon), Some(layout)) = (icon.filter(|i| i.width > 0 && i.height > 0 && i.pixels.len() >= (i.width * i.height) as usize), &layout) {
            drag.icon_surface = self.send_new(self.compositor, p::wl_compositor::REQ_CREATE_SURFACE, self.core.surface, None, &mut [new_id()]);
            match self.create_shm_buffer(layout.buffer.0, layout.buffer.1) {
                Ok((buffer, map)) => {
                    let (w, bw) = (icon.width as usize, layout.buffer.0 as usize);
                    for (row, src) in icon.pixels.chunks_exact(w).take(icon.height as usize).enumerate() {
                        // SAFETY: the mapping holds the padded buffer (bw >= w
                        // pixels per row, at least `height` rows), is page
                        // aligned (so aligned for u32) and is ours alone.
                        unsafe { ptr::copy_nonoverlapping(src.as_ptr(), (map.as_mut_ptr() as *mut u32).add(row * bw), w) };
                    }
                    drag.icon_buffer = Some((buffer, map));
                }
                Err(e) => trace!("wayland: no drag icon: {e}"),
            }
            if let Some((dw, dh)) = layout.destination {
                // wp_viewporter.get_viewport(id: new_id, surface: object)
                let args = &mut [new_id(), obj(drag.icon_surface)];
                drag.icon_viewport = self.send_new(self.viewporter, p::wp_viewporter::REQ_GET_VIEWPORT, &p::wp_viewport::INTERFACE.0, None, args);
                self.send(drag.icon_viewport, p::wp_viewport::REQ_SET_DESTINATION, &mut [int(dw), int(dh)]);
            }
        }
        // wl_data_device.start_drag(source: ?object, origin: object, icon: ?object, serial: uint)
        let origin = self.windows[i].surface;
        let args = &mut [obj(source), obj(origin), obj(drag.icon_surface), uint(self.button_serial)];
        self.send(self.data_device, p::wl_data_device::REQ_START_DRAG, args);
        if let (Some((buffer, _)), Some(layout)) = (&drag.icon_buffer, &layout) {
            // the icon surface has its role now: show the buffer, the hotspot
            // under the pointer
            let s = drag.icon_surface;
            let (hx, hy) = layout.offset;
            if layout.buffer_scale > 1 && self.version(s) >= 3 {
                self.send(s, p::wl_surface::REQ_SET_BUFFER_SCALE, &mut [int(layout.buffer_scale)]);
            }
            if self.version(s) >= 5 {
                self.send(s, p::wl_surface::REQ_ATTACH, &mut [obj(*buffer), int(0), int(0)]);
                self.send(s, p::wl_surface::REQ_OFFSET, &mut [int(hx), int(hy)]);
            } else {
                self.send(s, p::wl_surface::REQ_ATTACH, &mut [obj(*buffer), int(hx), int(hy)]);
            }
            self.send(s, p::wl_surface::REQ_DAMAGE, &mut [int(0), int(0), int(i32::MAX), int(i32::MAX)]);
            self.send(s, p::wl_surface::REQ_COMMIT, &mut []);
        }
        if let Some(old) = self.drag_out.replace(drag) {
            self.destroy_drag_out(old);
        }
        self.flush();
        trace!("wayland: drag started from window {}", window.0);
    }

    /// A window closes: forget drags that belong to it.
    pub(super) fn forget_window_drags(&mut self, id: WindowId) {
        if let Some(d) = self.drop_in.take_if(|d| d.window == id) {
            self.destroy_offer(d.offer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(n: usize) -> *mut wl_proxy {
        n as *mut wl_proxy
    }

    #[test]
    fn device_events_parse() {
        use p::wl_data_device as d;
        let enter = [Arg::Uint(7), Arg::Obj(fake(16)), Arg::Fixed(10.5), Arg::Fixed(20.0), Arg::Obj(fake(32))];
        assert_eq!(
            parse_device(Proto::Data, d::EV_ENTER, &enter),
            Some(DeviceEvent::Enter { serial: 7, surface: fake(16), x: 10.5, y: 20.0, offer: fake(32) })
        );
        assert_eq!(parse_device(Proto::Data, d::EV_MOTION, &[Arg::Uint(99), Arg::Fixed(1.0), Arg::Fixed(2.5)]), Some(DeviceEvent::Motion { x: 1.0, y: 2.5 }));
        assert_eq!(parse_device(Proto::Data, d::EV_LEAVE, &[]), Some(DeviceEvent::Leave));
        assert_eq!(parse_device(Proto::Data, d::EV_DROP, &[]), Some(DeviceEvent::Drop));
        assert_eq!(parse_device(Proto::Data, d::EV_DATA_OFFER, &[Arg::Obj(fake(8))]), Some(DeviceEvent::DataOffer(fake(8))));
        assert_eq!(parse_device(Proto::Data, d::EV_SELECTION, &[Arg::Obj(ptr::null_mut())]), Some(DeviceEvent::Selection(ptr::null_mut())));
        // the primary selection device has other opcodes and no drag events
        use p::zwp_primary_selection_device_v1 as ps;
        assert_eq!(parse_device(Proto::Primary, ps::EV_DATA_OFFER, &[Arg::Obj(fake(8))]), Some(DeviceEvent::DataOffer(fake(8))));
        assert_eq!(parse_device(Proto::Primary, ps::EV_SELECTION, &[Arg::Obj(fake(8))]), Some(DeviceEvent::Selection(fake(8))));
        assert_eq!(parse_device(Proto::Primary, d::EV_DROP, &[]), None);
        // wrong arguments are ignored, not misread
        assert_eq!(parse_device(Proto::Data, d::EV_ENTER, &[Arg::Uint(7)]), None);
    }

    #[test]
    fn offer_and_source_events_parse() {
        use p::wl_data_offer as o;
        assert_eq!(parse_offer(Proto::Data, o::EV_OFFER, &[Arg::Str("text/uri-list".into())]), Some(OfferEvent::Mime("text/uri-list".into())));
        assert_eq!(parse_offer(Proto::Data, o::EV_SOURCE_ACTIONS, &[Arg::Uint(3)]), Some(OfferEvent::SourceActions(3)));
        assert_eq!(parse_offer(Proto::Data, o::EV_ACTION, &[Arg::Uint(2)]), Some(OfferEvent::Action(2)));
        assert_eq!(parse_offer(Proto::Primary, 0, &[Arg::Str("UTF8_STRING".into())]), Some(OfferEvent::Mime("UTF8_STRING".into())));
        assert_eq!(parse_offer(Proto::Primary, o::EV_ACTION, &[Arg::Uint(2)]), None);

        use p::wl_data_source as s;
        let (_reader, writer) = std::io::pipe().unwrap();
        let send = parse_source(Proto::Data, s::EV_SEND, vec![Arg::Str("image/png".into()), Arg::Fd(writer.into())]);
        assert!(matches!(send, Some(SourceEvent::Send(m, _)) if m == "image/png"));
        assert!(matches!(parse_source(Proto::Data, s::EV_CANCELLED, vec![]), Some(SourceEvent::Cancelled)));
        assert!(matches!(parse_source(Proto::Data, s::EV_DND_FINISHED, vec![]), Some(SourceEvent::Finished)));
        assert!(matches!(parse_source(Proto::Data, s::EV_ACTION, vec![Arg::Uint(1)]), Some(SourceEvent::Action(1))));
        assert!(parse_source(Proto::Data, s::EV_TARGET, vec![Arg::Str(String::new())]).is_none());
        use p::zwp_primary_selection_source_v1 as ps;
        let (_reader, writer) = std::io::pipe().unwrap();
        assert!(matches!(parse_source(Proto::Primary, ps::EV_SEND, vec![Arg::Str("x".into()), Arg::Fd(writer.into())]), Some(SourceEvent::Send(..))));
        assert!(matches!(parse_source(Proto::Primary, ps::EV_CANCELLED, vec![]), Some(SourceEvent::Cancelled)));
    }

    #[test]
    fn actions_map_to_bits() {
        assert_eq!(wl_actions(&[DragAction::Copy]), 1);
        assert_eq!(wl_actions(&[DragAction::Copy, DragAction::Move]), 3);
        assert_eq!(wl_actions(&[DragAction::Link]), 1);
        assert_eq!(drag_action(1), Some(DragAction::Copy));
        assert_eq!(drag_action(2), Some(DragAction::Move));
        assert_eq!(drag_action(0), None);
        assert_eq!(drag_action(4), None);
    }

    #[test]
    fn accept_picks_an_offered_name() {
        let offered: Vec<String> = ["text/uri-list", "UTF8_STRING", "text/plain"].map(String::from).to_vec();
        assert_eq!(accept_args(&offered, Some("text/uri-list"), DragAction::Copy), (Some("text/uri-list".into()), 3, 1));
        // UTF-8 text is asked for under the offered text name
        assert_eq!(accept_args(&offered, Some(crate::mime::TEXT), DragAction::Move), (Some("UTF8_STRING".into()), 3, 2));
        assert_eq!(accept_args(&offered, Some("image/png"), DragAction::Copy), (None, 0, 0));
        assert_eq!(accept_args(&offered, None, DragAction::Copy), (None, 0, 0));
    }

    #[test]
    fn drag_icons_keep_their_size_on_hidpi_screens() {
        // scale 1: nothing to do
        let l = icon_layout((24, 24), (12, 12), 120, 1, true);
        assert_eq!(l, IconLayout { buffer: (24, 24), buffer_scale: 1, destination: None, offset: (-12, -12) });
        // a 48 px icon drawn at scale 2 shows 24 logical px wide
        let l = icon_layout((48, 48), (24, 24), 240, 2, true);
        assert_eq!(l, IconLayout { buffer: (48, 48), buffer_scale: 1, destination: Some((24, 24)), offset: (-12, -12) });
        // fractional scale 1.5 with a viewport
        let l = icon_layout((36, 30), (18, 0), 180, 2, true);
        assert_eq!((l.destination, l.offset), (Some((24, 20)), (-12, 0)));
        // no viewporter: the buffer scale, with the buffer padded to it
        let l = icon_layout((47, 48), (24, 24), 240, 2, false);
        assert_eq!(l, IconLayout { buffer: (48, 48), buffer_scale: 2, destination: None, offset: (-12, -12) });
    }
}
