//! XDND (drag and drop for X11), version 5: the client messages and the
//! popup placement math. Pure code without X calls, so it can be tested.
//!
//! Every XDND message is a `ClientMessage` of format 32 with five longs.
//! `data[0]` is always the window that sends it (the source for enter,
//! position, leave and drop; the target for status and finished).
//!
//! - `XdndEnter`: `data[1]` = version << 24, bit 0 = more than three types
//!   (then they are in the source's `XdndTypeList` property); `data[2..5]`
//!   = the first three types.
//! - `XdndPosition`: `data[2]` = root x << 16 | root y, `data[3]` = time,
//!   `data[4]` = the action the source asks for.
//! - `XdndStatus`: `data[1]` bit 0 = the target accepts, bit 1 = send
//!   positions also inside the rectangle; `data[2..4]` = a rectangle
//!   (we send none); `data[4]` = the target's action.
//! - `XdndLeave`: nothing else.
//! - `XdndDrop`: `data[2]` = time.
//! - `XdndFinished`: `data[1]` bit 0 = the drop was taken, `data[2]` = the
//!   action done (both version 5).

use std::ffi::{c_long, c_ulong};

use super::ffi::Atom;
use crate::DragAction;

/// The XDND version we speak.
pub const VERSION: u32 = 5;
/// Most types we read from a source.
pub const MAX_TYPES: usize = 64;

pub type Data = [c_long; 5];

/// The atoms of XDND.
#[derive(Clone, Copy, Debug, Default)]
pub struct DndAtoms {
    pub aware: Atom,
    pub enter: Atom,
    pub position: Atom,
    pub status: Atom,
    pub leave: Atom,
    pub drop: Atom,
    pub finished: Atom,
    pub selection: Atom,
    pub type_list: Atom,
    pub copy: Atom,
    pub move_: Atom,
    pub link: Atom,
}

impl DndAtoms {
    /// The atom names, in field order (for `XInternAtom`).
    pub const NAMES: [&'static str; 12] = [
        "XdndAware",
        "XdndEnter",
        "XdndPosition",
        "XdndStatus",
        "XdndLeave",
        "XdndDrop",
        "XdndFinished",
        "XdndSelection",
        "XdndTypeList",
        "XdndActionCopy",
        "XdndActionMove",
        "XdndActionLink",
    ];

    /// Makes the struct from atoms interned in the order of `NAMES`.
    pub fn from_list(a: [Atom; 12]) -> DndAtoms {
        let [aware, enter, position, status, leave, drop, finished, selection, type_list, copy, move_, link] = a;
        DndAtoms { aware, enter, position, status, leave, drop, finished, selection, type_list, copy, move_, link }
    }

    pub fn action_atom(&self, action: DragAction) -> Atom {
        match action {
            DragAction::Copy => self.copy,
            DragAction::Move => self.move_,
            DragAction::Link => self.link,
        }
    }

    /// The action of an atom. Unknown actions (like `XdndActionAsk`) are a copy.
    pub fn action(&self, atom: Atom) -> DragAction {
        match atom {
            a if a == self.move_ && a != 0 => DragAction::Move,
            a if a == self.link && a != 0 => DragAction::Link,
            _ => DragAction::Copy,
        }
    }

    /// True when `atom` is one of the messages a target receives.
    pub fn is_target_message(&self, atom: Atom) -> bool {
        [self.enter, self.position, self.leave, self.drop].contains(&atom)
    }

    /// True when `atom` is one of the messages a source receives.
    pub fn is_source_message(&self, atom: Atom) -> bool {
        atom == self.status || atom == self.finished
    }
}

fn long(v: impl Into<u64>) -> c_long {
    let v: u64 = v.into();
    v as c_long
}

fn ulong(v: c_long) -> u64 {
    v as u64
}

/// `XdndEnter` from `source`. Up to three `types` go in the message; more
/// set the flag (the caller puts all of them in `XdndTypeList`).
pub fn enter(source: Atom, version: u32, types: &[Atom]) -> Data {
    let mut d = [long(source), long(((version as u64) << 24) | (types.len() > 3) as u64), 0, 0, 0];
    for (slot, &t) in d[2..].iter_mut().zip(types) {
        *slot = long(t);
    }
    d
}

/// A parsed `XdndEnter`.
#[derive(Debug, PartialEq, Eq)]
pub struct Enter {
    pub source: Atom,
    pub version: u32,
    /// The types are in the source's `XdndTypeList` property.
    pub more_types: bool,
    /// The inline types (no zeros).
    pub types: Vec<Atom>,
}

pub fn parse_enter(d: &Data) -> Enter {
    let flags = ulong(d[1]);
    Enter {
        source: ulong(d[0]) as Atom,
        version: ((flags >> 24) & 0xff) as u32,
        more_types: flags & 1 != 0,
        types: d[2..].iter().map(|&t| ulong(t) as Atom).filter(|&t| t != 0).collect(),
    }
}

/// `XdndPosition`: the pointer at root (x, y).
pub fn position(source: Atom, x: i32, y: i32, time: c_ulong, action: Atom) -> Data {
    let xy = ((x.clamp(0, 0xffff) as u64) << 16) | y.clamp(0, 0xffff) as u64;
    [long(source), 0, long(xy), long(time), long(action)]
}

#[derive(Debug, PartialEq, Eq)]
pub struct Position {
    pub source: Atom,
    pub x: i32,
    pub y: i32,
    pub time: u64,
    pub action: Atom,
}

pub fn parse_position(d: &Data) -> Position {
    let xy = ulong(d[2]);
    Position {
        source: ulong(d[0]) as Atom,
        x: ((xy >> 16) & 0xffff) as i32,
        y: (xy & 0xffff) as i32,
        time: ulong(d[3]) & 0xffff_ffff,
        action: ulong(d[4]) as Atom,
    }
}

/// `XdndStatus` from `target`. Asks for every position (bit 1).
pub fn status(target: Atom, accept: bool, action: Atom) -> Data {
    [long(target), long(2 | accept as u64), 0, 0, long(if accept { action } else { 0 })]
}

#[derive(Debug, PartialEq, Eq)]
pub struct Status {
    pub target: Atom,
    pub accept: bool,
    pub action: Atom,
}

pub fn parse_status(d: &Data) -> Status {
    Status { target: ulong(d[0]) as Atom, accept: ulong(d[1]) & 1 != 0, action: ulong(d[4]) as Atom }
}

pub fn leave(source: Atom) -> Data {
    [long(source), 0, 0, 0, 0]
}

pub fn drop(source: Atom, time: c_ulong) -> Data {
    [long(source), 0, long(time), 0, 0]
}

/// The time of an `XdndDrop`.
pub fn parse_drop_time(d: &Data) -> u64 {
    ulong(d[2]) & 0xffff_ffff
}

/// `XdndFinished` from `target`.
pub fn finished(target: Atom, accepted: bool, action: Atom) -> Data {
    [long(target), long(accepted as u64), long(if accepted { action } else { 0 }), 0, 0]
}

#[derive(Debug, PartialEq, Eq)]
pub struct Finished {
    pub target: Atom,
    pub accepted: bool,
    pub action: Atom,
}

pub fn parse_finished(d: &Data) -> Finished {
    Finished { target: ulong(d[0]) as Atom, accepted: ulong(d[1]) & 1 != 0, action: ulong(d[2]) as Atom }
}

/// Where a popup of `size` goes on a screen of `screen` size, next to the
/// `anchor` rectangle (x, y, width, height; all device pixels, root
/// coordinates): below the anchor's left edge. Flipped above the anchor
/// when there is no room below but more above, and moved left when it
/// would leave the right edge. Never off the top-left corner.
pub fn place_popup(anchor: (i32, i32, i32, i32), size: (i32, i32), screen: (i32, i32)) -> (i32, i32) {
    let (ax, ay, _aw, ah) = anchor;
    let (w, h) = size;
    let below = ay + ah;
    let y = if below + h <= screen.1 || ay - h < 0 && screen.1 - below >= ay { below } else { ay - h };
    let y = y.min(screen.1 - h).max(0);
    let x = ax.min(screen.0 - w).max(0);
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_round_trips() {
        let d = enter(77, 5, &[10, 11]);
        assert_eq!(d[1], 5 << 24);
        assert_eq!(parse_enter(&d), Enter { source: 77, version: 5, more_types: false, types: vec![10, 11] });
        let d = enter(77, 4, &[1, 2, 3, 4]);
        assert_eq!(parse_enter(&d), Enter { source: 77, version: 4, more_types: true, types: vec![1, 2, 3] });
    }

    #[test]
    fn position_packs_root_coordinates() {
        let d = position(9, 1920, 1080, 0xdead_beef, 42);
        assert_eq!(d[2], (1920 << 16) | 1080);
        assert_eq!(parse_position(&d), Position { source: 9, x: 1920, y: 1080, time: 0xdead_beef, action: 42 });
        // negative coordinates (pointer off the screen) clamp to 0
        let p = parse_position(&position(9, -5, 70000, 0, 0));
        assert_eq!((p.x, p.y), (0, 0xffff));
    }

    #[test]
    fn status_drop_and_finished() {
        assert_eq!(status(5, true, 33), [5, 3, 0, 0, 33]);
        assert_eq!(status(5, false, 33), [5, 2, 0, 0, 0]);
        assert_eq!(parse_status(&status(5, true, 33)), Status { target: 5, accept: true, action: 33 });
        assert!(!parse_status(&status(5, false, 33)).accept);
        assert_eq!(leave(8), [8, 0, 0, 0, 0]);
        assert_eq!(parse_drop_time(&drop(8, 1234)), 1234);
        assert_eq!(parse_finished(&finished(6, true, 31)), Finished { target: 6, accepted: true, action: 31 });
        assert_eq!(parse_finished(&finished(6, false, 31)), Finished { target: 6, accepted: false, action: 0 });
    }

    #[test]
    fn actions_and_atoms() {
        let names: Vec<Atom> = (1..=12).collect();
        let a = DndAtoms::from_list(names.try_into().unwrap());
        assert_eq!((a.aware, a.type_list, a.link), (1, 9, 12));
        for action in [DragAction::Copy, DragAction::Move, DragAction::Link] {
            assert_eq!(a.action(a.action_atom(action)), action);
        }
        assert_eq!(a.action(999), DragAction::Copy);
        assert!(a.is_target_message(a.position) && !a.is_target_message(a.status));
        assert!(a.is_source_message(a.finished) && !a.is_source_message(a.drop));
    }

    #[test]
    fn popups_stay_on_the_screen() {
        let screen = (1000, 800);
        // room below: under the anchor's left edge
        assert_eq!(place_popup((100, 100, 50, 20), (200, 300), screen), (100, 120));
        // no room below: above the anchor
        assert_eq!(place_popup((100, 700, 50, 20), (200, 300), screen), (100, 400));
        // too far right: moved left
        assert_eq!(place_popup((900, 100, 50, 20), (200, 300), screen), (800, 120));
        // taller than the room above and below: the larger side, kept on screen
        assert_eq!(place_popup((0, 300, 10, 10), (100, 700), screen), (0, 100));
        assert_eq!(place_popup((-50, -40, 10, 10), (100, 100), screen), (0, 0));
    }
}
