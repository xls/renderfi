//! The AT-SPI objects: the application root, the window frame, and one
//! object per accessible node, answered from the last snapshot. Also the
//! events that announce the changes between two snapshots.

use super::consts::*;
use crate::text;
use crate::{Change, Item, Link, Request, Snapshot};
use crate::AccessId;
use renderfi::NodeId;
use rf_dbus::{Call, Fault, Interface, Message, Method as M, Object, Property as P, Value};

pub const ROOT_PATH: &str = "/org/a11y/atspi/accessible/root";
pub const FRAME_PATH: &str = "/org/a11y/atspi/accessible/frame";
const CACHE_PATH: &str = "/org/a11y/atspi/cache";
const NODE_PREFIX: &str = "/org/a11y/atspi/accessible/n";
const NULL_PATH: &str = "/org/a11y/atspi/null";
pub const EVENT_OBJECT: &str = "org.a11y.atspi.Event.Object";
pub const EVENT_WINDOW: &str = "org.a11y.atspi.Event.Window";

/// `n<node>` for a node, `n<node>p<part>` for a part of a native widget (hex).
fn object_name(id: AccessId) -> String {
    match id.part {
        0 => format!("n{:x}", id.node.0),
        p => format!("n{:x}p{p:x}", id.node.0),
    }
}

pub fn node_path(id: AccessId) -> String {
    format!("/org/a11y/atspi/accessible/{}", object_name(id))
}

fn parse_path(path: &str) -> Option<AccessId> {
    let rest = path.strip_prefix(NODE_PREFIX)?;
    let (node, part) = rest.split_once('p').unwrap_or((rest, "0"));
    Some(AccessId { node: NodeId(u64::from_str_radix(node, 16).ok()?), part: u64::from_str_radix(part, 16).ok()? })
}

const fn m(name: &'static str, args: &'static str, reply: &'static str) -> M {
    M { name, args, reply }
}

const fn p(name: &'static str, sig: &'static str) -> P {
    P { name, sig, writable: false }
}

pub static ACCESSIBLE: Interface = Interface {
    name: "org.a11y.atspi.Accessible",
    methods: &[
        m("GetChildAtIndex", "i", "(so)"),
        m("GetChildren", "", "a(so)"),
        m("GetIndexInParent", "", "i"),
        m("GetRelationSet", "", "a(ua(so))"),
        m("GetRole", "", "u"),
        m("GetRoleName", "", "s"),
        m("GetLocalizedRoleName", "", "s"),
        m("GetState", "", "au"),
        m("GetAttributes", "", "a{ss}"),
        m("GetApplication", "", "(so)"),
        m("GetInterfaces", "", "as"),
    ],
    properties: &[p("Name", "s"), p("Description", "s"), p("Parent", "(so)"), p("ChildCount", "i"), p("Locale", "s"), p("AccessibleId", "s"), p("HelpText", "s")],
    signals: &[],
};

pub static APPLICATION: Interface = Interface {
    name: "org.a11y.atspi.Application",
    methods: &[m("GetLocale", "u", "s")],
    properties: &[p("ToolkitName", "s"), p("Version", "s"), p("AtspiVersion", "s"), P { name: "Id", sig: "i", writable: true }],
    signals: &[],
};

pub static COMPONENT: Interface = Interface {
    name: "org.a11y.atspi.Component",
    methods: &[
        m("Contains", "iiu", "b"),
        m("GetAccessibleAtPoint", "iiu", "(so)"),
        m("GetExtents", "u", "(iiii)"),
        m("GetPosition", "u", "ii"),
        m("GetSize", "", "ii"),
        m("GetLayer", "", "u"),
        m("GetMDIZOrder", "", "n"),
        m("GrabFocus", "", "b"),
        m("GetAlpha", "", "d"),
        m("ScrollTo", "u", "b"),
        m("ScrollToPoint", "uii", "b"),
        m("SetExtents", "iiiiu", "b"),
        m("SetPosition", "iiu", "b"),
        m("SetSize", "ii", "b"),
    ],
    properties: &[],
    signals: &[],
};

pub static ACTION: Interface = Interface {
    name: "org.a11y.atspi.Action",
    methods: &[
        m("GetDescription", "i", "s"),
        m("GetName", "i", "s"),
        m("GetLocalizedName", "i", "s"),
        m("GetKeyBinding", "i", "s"),
        m("GetActions", "", "a(sss)"),
        m("DoAction", "i", "b"),
    ],
    properties: &[p("NActions", "i")],
    signals: &[],
};

pub static VALUE: Interface = Interface {
    name: "org.a11y.atspi.Value",
    methods: &[],
    properties: &[p("MinimumValue", "d"), p("MaximumValue", "d"), p("MinimumIncrement", "d"), P { name: "CurrentValue", sig: "d", writable: true }, p("Text", "s")],
    signals: &[],
};

pub static TEXT: Interface = Interface {
    name: "org.a11y.atspi.Text",
    methods: &[
        m("GetStringAtOffset", "iu", "sii"),
        m("GetText", "ii", "s"),
        m("SetCaretOffset", "i", "b"),
        m("GetTextBeforeOffset", "iu", "sii"),
        m("GetTextAtOffset", "iu", "sii"),
        m("GetTextAfterOffset", "iu", "sii"),
        m("GetCharacterAtOffset", "i", "i"),
        m("GetAttributeValue", "is", "s"),
        m("GetAttributes", "i", "a{ss}ii"),
        m("GetDefaultAttributes", "", "a{ss}"),
        m("GetCharacterExtents", "iu", "iiii"),
        m("GetOffsetAtPoint", "iiu", "i"),
        m("GetNSelections", "", "i"),
        m("GetSelection", "i", "ii"),
        m("AddSelection", "ii", "b"),
        m("RemoveSelection", "i", "b"),
        m("SetSelection", "iii", "b"),
        m("GetRangeExtents", "iiu", "iiii"),
        m("GetBoundedRanges", "iiiiuuu", "a(iisv)"),
        m("GetAttributeRun", "ib", "a{ss}ii"),
        m("GetDefaultAttributeSet", "", "a{ss}"),
        m("ScrollSubstringTo", "iiu", "b"),
        m("ScrollSubstringToPoint", "iiuii", "b"),
    ],
    properties: &[p("CharacterCount", "i"), p("CaretOffset", "i")],
    signals: &[],
};

pub static EDITABLE_TEXT: Interface = Interface {
    name: "org.a11y.atspi.EditableText",
    methods: &[m("SetTextContents", "s", "b"), m("InsertText", "isi", "b"), m("CopyText", "ii", ""), m("CutText", "ii", "b"), m("DeleteText", "ii", "b"), m("PasteText", "i", "b")],
    properties: &[],
    signals: &[],
};

pub static SELECTION: Interface = Interface {
    name: "org.a11y.atspi.Selection",
    methods: &[
        m("GetSelectedChild", "i", "(so)"),
        m("SelectChild", "i", "b"),
        m("DeselectSelectedChild", "i", "b"),
        m("IsChildSelected", "i", "b"),
        m("SelectAll", "", "b"),
        m("ClearSelection", "", "b"),
        m("DeselectChild", "i", "b"),
    ],
    properties: &[p("NSelectedChildren", "i")],
    signals: &[],
};

/// libatspi asks for all objects at once when it finds an app; an empty
/// list makes it ask for each object when it needs it.
pub static CACHE: Interface = Interface {
    name: "org.a11y.atspi.Cache",
    methods: &[m("GetItems", "", "a((so)(so)(so)iiassusau)")],
    properties: &[],
    signals: &[],
};

/// What a path points to.
enum Target<'a> {
    Root,
    Frame,
    Node(&'a Item),
}

/// The AT-SPI actions of a node: name and the request it makes. A native
/// widget's part keeps its own action names.
fn actions(item: &Item) -> Vec<(&'static str, Request)> {
    if item.id.part != 0 {
        return item.actions.iter().map(|&a| (a, Request::Part(item.id, a))).collect();
    }
    let mut out = Vec::new();
    for a in &item.actions {
        match *a {
            "click" if matches!(item.role.as_str(), "checkbox" | "switch") => out.push(("toggle", Request::Click(item.id))),
            "click" => out.push(("click", Request::Click(item.id))),
            "edit" => out.push(("activate", Request::Focus(item.id))),
            _ => {}
        }
    }
    out
}

fn b(v: bool) -> Vec<Value> {
    vec![Value::Bool(v)]
}

fn empty_ss() -> Value {
    Value::Dict("s".into(), "s".into(), Vec::new())
}

/// The objects of one app with one window.
pub struct Tree {
    pub snap: Option<Snapshot>,
    /// Our name on the accessibility bus.
    pub bus_name: String,
    /// The registry's desktop object: our application's parent.
    pub desktop: (String, String),
    pub app_name: String,
    pub title: String,
    pub window_focused: bool,
    pub app_id: i32,
    pub link: Link,
}

impl Tree {
    pub fn new(bus_name: String, app_name: String, link: Link) -> Tree {
        Tree {
            snap: None,
            bus_name,
            desktop: ("org.a11y.atspi.Registry".into(), ROOT_PATH.into()),
            title: app_name.clone(),
            app_name,
            window_focused: true,
            app_id: 0,
            link,
        }
    }

    fn reference(&self, path: &str) -> Value {
        Value::Struct(vec![Value::str(&self.bus_name), Value::Path(path.into())])
    }

    fn node_ref(&self, id: AccessId) -> Value {
        self.reference(&node_path(id))
    }

    fn null_ref() -> Value {
        Value::Struct(vec![Value::str(""), Value::Path(NULL_PATH.into())])
    }

    fn target(&self, path: &str) -> Option<Target<'_>> {
        match path {
            ROOT_PATH => Some(Target::Root),
            FRAME_PATH => Some(Target::Frame),
            _ => {
                let id = parse_path(path)?;
                self.snap.as_ref()?.get(id).map(Target::Node)
            }
        }
    }

    fn kids(&self, t: &Target) -> Vec<Value> {
        match t {
            Target::Root => vec![self.reference(FRAME_PATH)],
            Target::Frame => self.snap.as_ref().and_then(|s| s.root()).map(|r| self.node_ref(r.id)).into_iter().collect(),
            Target::Node(i) => i.children.iter().map(|&c| self.node_ref(c)).collect(),
        }
    }

    fn parent(&self, t: &Target) -> Value {
        match t {
            Target::Root => Value::Struct(vec![Value::str(&self.desktop.0), Value::Path(self.desktop.1.clone())]),
            Target::Frame => self.reference(ROOT_PATH),
            Target::Node(i) => match i.parent {
                Some(p) => self.node_ref(p),
                None => self.reference(FRAME_PATH),
            },
        }
    }

    fn role(&self, t: &Target) -> u32 {
        match t {
            Target::Root => ROLE_APPLICATION,
            Target::Frame => ROLE_FRAME,
            Target::Node(i) => role(i),
        }
    }

    fn name(&self, t: &Target) -> String {
        match t {
            Target::Root => self.app_name.clone(),
            Target::Frame => self.title.clone(),
            Target::Node(i) => i.name.clone(),
        }
    }

    fn states(&self, t: &Target) -> u64 {
        match t {
            Target::Root => 0,
            Target::Frame => {
                let s = bit(ENABLED) | bit(SENSITIVE) | bit(SHOWING) | bit(VISIBLE) | bit(RESIZABLE);
                if self.window_focused { s | bit(ACTIVE) } else { s }
            }
            Target::Node(i) => states(i),
        }
    }

    fn extents(&self, t: &Target) -> (i32, i32, i32, i32) {
        let r = match t {
            Target::Root => return (0, 0, 0, 0),
            Target::Frame => self.snap.as_ref().and_then(|s| s.root()).map(|r| r.bounds).unwrap_or_default(),
            Target::Node(i) => i.bounds,
        };
        (r.x.round() as i32, r.y.round() as i32, r.width.round() as i32, r.height.round() as i32)
    }

    fn index_in_parent(&self, t: &Target) -> i32 {
        match t {
            Target::Root => -1,
            Target::Frame => 0,
            Target::Node(i) => self.snap.as_ref().and_then(|s| s.index_in_parent(i.id)).map_or(-1, |x| x as i32),
        }
    }

    fn caret(&self, item: &Item) -> Option<crate::Caret> {
        self.snap.as_ref()?.caret.filter(|c| c.node == item.id)
    }

    fn accessible(&self, t: &Target, c: &Call) -> Result<Vec<Value>, Fault> {
        Ok(match c.member {
            "GetChildAtIndex" => {
                let kids = self.kids(t);
                vec![usize::try_from(c.i32(0)).ok().and_then(|i| kids.into_iter().nth(i)).unwrap_or_else(Tree::null_ref)]
            }
            "GetChildren" => vec![Value::Array("(so)".into(), self.kids(t))],
            "GetIndexInParent" => vec![Value::I32(self.index_in_parent(t))],
            "GetRelationSet" => vec![Value::Array("(ua(so))".into(), Vec::new())],
            "GetRole" => vec![Value::U32(self.role(t))],
            "GetRoleName" | "GetLocalizedRoleName" => vec![Value::str(role_name(self.role(t)))],
            "GetState" => vec![Value::Array("u".into(), state_words(self.states(t)).map(Value::U32).to_vec())],
            "GetAttributes" => {
                let mut attrs = vec![(Value::str("toolkit"), Value::str("renderfi"))];
                if let Target::Node(i) = t
                    && i.level > 0
                {
                    attrs.push((Value::str("level"), Value::str(i.level.to_string())));
                }
                vec![Value::Dict("s".into(), "s".into(), attrs)]
            }
            "GetApplication" => vec![self.reference(ROOT_PATH)],
            "GetInterfaces" => vec![Value::Array("s".into(), self.interfaces_of(t).iter().map(|i| Value::str(i.name)).collect())],
            _ => return Err(Fault::failed("unknown method")),
        })
    }

    fn component(&self, t: &Target, c: &Call) -> Result<Vec<Value>, Fault> {
        let (x, y, w, h) = self.extents(t);
        Ok(match c.member {
            "Contains" => b(c.i32(0) >= x && c.i32(1) >= y && c.i32(0) < x + w && c.i32(1) < y + h),
            "GetAccessibleAtPoint" => {
                let hit = self.snap.as_ref().and_then(|s| s.at_point(c.i32(0) as f32, c.i32(1) as f32)).filter(|hit| match t {
                    Target::Node(i) => self.snap.as_ref().is_some_and(|s| is_under(s, hit.id, i.id)) && hit.id != i.id,
                    _ => true,
                });
                vec![hit.map_or_else(Tree::null_ref, |h| self.node_ref(h.id))]
            }
            "GetExtents" => vec![Value::Struct(vec![Value::I32(x), Value::I32(y), Value::I32(w), Value::I32(h)])],
            "GetPosition" => vec![Value::I32(x), Value::I32(y)],
            "GetSize" => vec![Value::I32(w), Value::I32(h)],
            "GetLayer" => vec![Value::U32(if matches!(t, Target::Frame) { LAYER_WINDOW } else { LAYER_WIDGET })],
            "GetMDIZOrder" => vec![Value::I16(0)],
            "GrabFocus" => match t {
                Target::Node(i) if i.focusable() => {
                    self.link.request(Request::Focus(i.id));
                    b(true)
                }
                _ => b(false),
            },
            "GetAlpha" => vec![Value::F64(1.0)],
            _ => b(false),
        })
    }

    fn action(&self, item: &Item, c: &Call) -> Result<Vec<Value>, Fault> {
        let list = actions(item);
        let at = usize::try_from(c.i32(0)).ok().and_then(|i| list.get(i));
        Ok(match c.member {
            "GetName" | "GetLocalizedName" | "GetDescription" => vec![Value::str(at.map_or("", |a| a.0))],
            "GetKeyBinding" => vec![Value::str("")],
            "GetActions" => vec![Value::Array("(sss)".into(), list.iter().map(|a| Value::Struct(vec![Value::str(a.0), Value::str(a.0), Value::str("")])).collect())],
            "DoAction" => match at {
                Some((_, r)) => {
                    self.link.request(r.clone());
                    b(true)
                }
                None => b(false),
            },
            _ => return Err(Fault::failed("unknown method")),
        })
    }

    fn text(&self, item: &Item, c: &Call) -> Result<Vec<Value>, Fault> {
        let s = item.text().unwrap_or("");
        let n = text::char_count(s) as i32;
        let clamp = |v: i32| v.clamp(0, n) as usize;
        // an end of -1 means the end of the text
        let end = |v: i32| if v < 0 { n as usize } else { clamp(v) };
        let piece = |a: usize, b: usize| vec![Value::str(text::slice(s, a, b)), Value::I32(a as i32), Value::I32(b as i32)];
        let (x, y, w, h) = (item.bounds.x.round() as i32, item.bounds.y.round() as i32, item.bounds.width.round() as i32, item.bounds.height.round() as i32);
        let caret = self.caret(item);
        let selection = caret.map(|c| c.selection).filter(|(a, b)| a != b);
        Ok(match c.member {
            "GetText" => vec![Value::str(text::slice(s, clamp(c.i32(0)), end(c.i32(1))))],
            "GetStringAtOffset" => {
                let (a, b) = text::range_at(s, clamp(c.i32(0)), granularity_unit(c.u32(1)));
                piece(a, b)
            }
            "GetTextAtOffset" => {
                let (a, b) = text::range_at(s, clamp(c.i32(0)), boundary_unit(c.u32(1)));
                piece(a, b)
            }
            "GetTextBeforeOffset" => {
                let unit = boundary_unit(c.u32(1));
                let (a, _) = text::range_at(s, clamp(c.i32(0)), unit);
                if a == 0 { piece(0, 0) } else { piece(text::range_at(s, a - 1, unit).0, a) }
            }
            "GetTextAfterOffset" => {
                let unit = boundary_unit(c.u32(1));
                let (_, b) = text::range_at(s, clamp(c.i32(0)), unit);
                if b as i32 >= n { piece(n as usize, n as usize) } else { piece(b, text::range_at(s, b, unit).1) }
            }
            "GetCharacterAtOffset" => vec![Value::I32(text::slice(s, clamp(c.i32(0)), clamp(c.i32(0)) + 1).chars().next().map_or(0, |ch| ch as i32))],
            "GetAttributeValue" => vec![Value::str("")],
            "GetAttributes" | "GetAttributeRun" => vec![empty_ss(), Value::I32(0), Value::I32(n)],
            "GetDefaultAttributes" | "GetDefaultAttributeSet" => vec![empty_ss()],
            // glyph positions are not in the snapshot: the whole node
            "GetCharacterExtents" | "GetRangeExtents" => vec![Value::I32(x), Value::I32(y), Value::I32(w), Value::I32(h)],
            "GetOffsetAtPoint" => vec![Value::I32(-1)],
            "GetNSelections" => vec![Value::I32(selection.is_some() as i32)],
            "GetSelection" => {
                let (a, b) = selection.unwrap_or((0, 0));
                vec![Value::I32(a as i32), Value::I32(b as i32)]
            }
            "GetBoundedRanges" => vec![Value::Array("(iisv)".into(), Vec::new())],
            // moving the caret or the selection is not supported yet
            _ => b(false),
        })
    }

    fn editable(&self, item: &Item, c: &Call) -> Result<Vec<Value>, Fault> {
        let s = item.text().unwrap_or("");
        let n = text::char_count(s);
        let at = |v: i32| (v.max(0) as usize).min(n);
        let new = match c.member {
            "SetTextContents" => c.str(0).to_string(),
            "InsertText" => {
                let p = at(c.i32(0));
                let ins: String = c.str(1).chars().take(c.i32(2).max(0) as usize).collect();
                format!("{}{ins}{}", text::slice(s, 0, p), text::slice(s, p, n))
            }
            "DeleteText" => {
                let (a, b) = (at(c.i32(0)), at(c.i32(1)));
                format!("{}{}", text::slice(s, 0, a.min(b)), text::slice(s, a.max(b), n))
            }
            // no clipboard: copy, cut and paste are not offered
            "CopyText" => return Ok(Vec::new()),
            _ => return Ok(b(false)),
        };
        self.link.request(Request::SetText(item.id, new));
        Ok(b(true))
    }

    fn selection(&self, item: &Item, c: &Call) -> Result<Vec<Value>, Fault> {
        let Some(snap) = &self.snap else { return Ok(b(false)) };
        let selected = snap.selected_under(item.id);
        let child = usize::try_from(c.i32(0)).ok().and_then(|i| item.children.get(i).copied());
        Ok(match c.member {
            "GetSelectedChild" => vec![usize::try_from(c.i32(0)).ok().and_then(|i| selected.get(i)).map_or_else(Tree::null_ref, |&id| self.node_ref(id))],
            "IsChildSelected" => b(child.is_some_and(|id| selected.contains(&id))),
            "SelectChild" => match child {
                Some(id) => {
                    self.link.request(Request::Click(id));
                    b(true)
                }
                None => b(false),
            },
            _ => b(false),
        })
    }

    fn interfaces_of(&self, t: &Target) -> Vec<&'static Interface> {
        match t {
            Target::Root => vec![&ACCESSIBLE, &APPLICATION],
            Target::Frame => vec![&ACCESSIBLE, &COMPONENT],
            Target::Node(i) => {
                let mut v = vec![&ACCESSIBLE, &COMPONENT];
                if !actions(i).is_empty() {
                    v.push(&ACTION);
                }
                if i.range.is_some() {
                    v.push(&VALUE);
                }
                if i.text().is_some() {
                    v.push(&TEXT);
                }
                if i.is_text_field() && !i.disabled {
                    v.push(&EDITABLE_TEXT);
                }
                if i.selects_children() {
                    v.push(&SELECTION);
                }
                v
            }
        }
    }

    /// The events that announce `changes` (from `old` to the current snapshot).
    pub fn events(&self, old: &Snapshot, changes: &[Change]) -> Vec<Message> {
        let Some(new) = &self.snap else { return Vec::new() };
        let mut out = Vec::new();
        let ev = |path: &str, member: &str, detail: &str, d1: i32, d2: i32, any: Value| {
            Message::signal(path, EVENT_OBJECT, member).with_args(&[Value::str(detail), Value::I32(d1), Value::I32(d2), Value::variant(any), Value::Dict("s".into(), "v".into(), Vec::new())])
        };
        let state = |path: &str, bit: u32, on: bool| ev(path, "StateChanged", state_name(bit), on as i32, 0, Value::I32(0));
        for c in changes {
            match c {
                Change::Children { parent, removed, added } => {
                    let path = parent.map_or_else(|| FRAME_PATH.to_string(), node_path);
                    for &(i, id) in removed {
                        out.push(ev(&path, "ChildrenChanged", "remove", i as i32, 0, self.node_ref(id)));
                    }
                    for &(i, id) in added {
                        out.push(ev(&path, "ChildrenChanged", "add", i as i32, 0, self.node_ref(id)));
                    }
                }
                Change::Name(id) => {
                    let name = new.get(*id).map_or("", |i| i.name.as_str());
                    out.push(ev(&node_path(*id), "PropertyChange", "accessible-name", 0, 0, Value::str(name)));
                }
                Change::Role(id) => {
                    let r = new.get(*id).map_or(ROLE_UNKNOWN, role);
                    out.push(ev(&node_path(*id), "PropertyChange", "accessible-role", 0, 0, Value::U32(r)));
                }
                Change::Value(id) => {
                    let (Some(o), Some(n)) = (old.get(*id), new.get(*id)) else { continue };
                    let path = node_path(*id);
                    if n.is_text_field() {
                        let (a, b) = (o.value.as_deref().unwrap_or(""), n.value.as_deref().unwrap_or(""));
                        if let Some((at, removed, inserted)) = text::edit_between(a, b) {
                            if !removed.is_empty() {
                                out.push(ev(&path, "TextChanged", "delete", at as i32, text::char_count(removed) as i32, Value::str(removed)));
                            }
                            if !inserted.is_empty() {
                                out.push(ev(&path, "TextChanged", "insert", at as i32, text::char_count(inserted) as i32, Value::str(inserted)));
                            }
                        }
                    } else if let Some(r) = n.range {
                        out.push(ev(&path, "PropertyChange", "accessible-value", 0, 0, Value::F64(r.value)));
                    }
                }
                Change::States(id) => {
                    let (Some(o), Some(n)) = (old.get(*id), new.get(*id)) else { continue };
                    let (a, b) = (states(o), states(n));
                    let changed = (a ^ b) & !super::consts::bit(FOCUSED);
                    for s in 0..64 {
                        if changed & (1 << s) != 0 {
                            out.push(state(&node_path(*id), s, b & (1 << s) != 0));
                        }
                    }
                }
                Change::Selection(id) => out.push(ev(&node_path(*id), "SelectionChanged", "", 0, 0, Value::I32(0))),
                Change::Focus { old: before, new: now } => {
                    if let Some(o) = before.filter(|o| new.get(*o).is_some()) {
                        out.push(state(&node_path(o), FOCUSED, false));
                    }
                    if let Some(n) = now {
                        out.push(state(&node_path(*n), FOCUSED, true));
                    }
                }
                Change::Caret(id) => {
                    let offset = new.caret.map_or(0, |c| c.offset);
                    out.push(ev(&node_path(*id), "TextCaretMoved", "", offset as i32, 0, Value::I32(0)));
                }
                Change::TextSelection(id) => out.push(ev(&node_path(*id), "TextSelectionChanged", "", 0, 0, Value::I32(0))),
                Change::Bounds(_) => {}
            }
        }
        out
    }

    /// The events for the window gaining or losing the focus.
    pub fn window_events(&self) -> Vec<Message> {
        let member = if self.window_focused { "Activate" } else { "Deactivate" };
        let args = |detail: &str, d1: i32, any: Value| [Value::str(detail), Value::I32(d1), Value::I32(0), Value::variant(any), Value::Dict("s".into(), "v".into(), Vec::new())];
        vec![
            Message::signal(FRAME_PATH, EVENT_OBJECT, "StateChanged").with_args(&args("active", self.window_focused as i32, Value::I32(0))),
            Message::signal(FRAME_PATH, EVENT_WINDOW, member).with_args(&args("", 0, Value::str(&self.title))),
        ]
    }

    /// The event for a new window title.
    pub fn title_event(&self) -> Message {
        Message::signal(FRAME_PATH, EVENT_OBJECT, "PropertyChange").with_args(&[
            Value::str("accessible-name"),
            Value::I32(0),
            Value::I32(0),
            Value::variant(Value::str(&self.title)),
            Value::Dict("s".into(), "v".into(), Vec::new()),
        ])
    }
}

/// Is `id` inside the subtree of `top`?
fn is_under(s: &Snapshot, id: AccessId, top: AccessId) -> bool {
    let mut cur = Some(id);
    while let Some(c) = cur {
        if c == top {
            return true;
        }
        cur = s.get(c).and_then(|i| i.parent);
    }
    false
}

impl Object for Tree {
    fn interfaces(&self, path: &str) -> Option<Vec<&'static Interface>> {
        if path == CACHE_PATH {
            return Some(vec![&CACHE]);
        }
        self.target(path).map(|t| self.interfaces_of(&t))
    }

    fn children(&self, path: &str) -> Vec<String> {
        match path {
            "/" => vec!["org".into()],
            "/org" => vec!["a11y".into()],
            "/org/a11y" => vec!["atspi".into()],
            "/org/a11y/atspi" => vec!["accessible".into()],
            "/org/a11y/atspi/accessible" => {
                let mut v = vec!["root".to_string(), "frame".to_string()];
                if let Some(s) = &self.snap {
                    v.extend(s.items.iter().map(|i| object_name(i.id)));
                }
                v
            }
            _ => Vec::new(),
        }
    }

    fn call(&mut self, c: &Call) -> Result<Vec<Value>, Fault> {
        if c.path == CACHE_PATH {
            return Ok(vec![Value::Array("((so)(so)(so)iiassusau)".into(), Vec::new())]);
        }
        let t = self.target(c.path).ok_or_else(|| Fault::unknown_object(c.path))?;
        match (c.interface, &t) {
            ("org.a11y.atspi.Accessible", _) => self.accessible(&t, c),
            ("org.a11y.atspi.Component", _) => self.component(&t, c),
            ("org.a11y.atspi.Application", _) => Ok(vec![Value::str("")]),
            ("org.a11y.atspi.Action", Target::Node(i)) => self.action(i, c),
            ("org.a11y.atspi.Text", Target::Node(i)) => self.text(i, c),
            ("org.a11y.atspi.EditableText", Target::Node(i)) => self.editable(i, c),
            ("org.a11y.atspi.Selection", Target::Node(i)) => self.selection(i, c),
            _ => Err(Fault::failed("not supported")),
        }
    }

    fn get(&self, path: &str, interface: &str, name: &str) -> Option<Value> {
        let t = self.target(path)?;
        Some(match (interface, name) {
            (_, "Name") => Value::str(self.name(&t)),
            (_, "Description" | "Locale" | "HelpText") => Value::str(""),
            (_, "Parent") => self.parent(&t),
            (_, "ChildCount") => Value::I32(self.kids(&t).len() as i32),
            (_, "AccessibleId") => Value::str(match &t {
                Target::Node(i) => object_name(i.id),
                Target::Root => "root".into(),
                Target::Frame => "frame".into(),
            }),
            (_, "ToolkitName") => Value::str("renderfi"),
            (_, "Version") => Value::str(env!("CARGO_PKG_VERSION")),
            (_, "AtspiVersion") => Value::str("2.1"),
            (_, "Id") => Value::I32(self.app_id),
            ("org.a11y.atspi.Action", "NActions") => match &t {
                Target::Node(i) => Value::I32(actions(i).len() as i32),
                _ => Value::I32(0),
            },
            ("org.a11y.atspi.Value", _) => {
                let Target::Node(i) = &t else { return None };
                let r = i.range?;
                match name {
                    "MinimumValue" => Value::F64(r.min),
                    "MaximumValue" => Value::F64(r.max),
                    "MinimumIncrement" => Value::F64(r.step),
                    "CurrentValue" => Value::F64(r.value),
                    _ => Value::str(i.value.clone().unwrap_or_default()),
                }
            }
            ("org.a11y.atspi.Text", "CharacterCount") => match &t {
                Target::Node(i) => Value::I32(text::char_count(i.text().unwrap_or("")) as i32),
                _ => return None,
            },
            ("org.a11y.atspi.Text", "CaretOffset") => match &t {
                Target::Node(i) => Value::I32(self.caret(i).map_or(-1, |c| c.offset as i32)),
                _ => return None,
            },
            ("org.a11y.atspi.Selection", "NSelectedChildren") => match &t {
                Target::Node(i) => Value::I32(self.snap.as_ref().map_or(0, |s| s.selected_under(i.id).len()) as i32),
                _ => return None,
            },
            _ => return None,
        })
    }

    fn set(&mut self, path: &str, _interface: &str, name: &str, value: &Value) -> Result<(), Fault> {
        match (self.target(path), name) {
            (Some(Target::Root), "Id") => {
                self.app_id = value.as_i64().unwrap_or(0) as i32;
                Ok(())
            }
            // setting a value needs the widget (rf-widgets) to do it: not yet
            _ => Err(Fault::failed("not supported")),
        }
    }
}
