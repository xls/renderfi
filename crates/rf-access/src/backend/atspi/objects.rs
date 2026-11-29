//! The AT-SPI objects: the application root, one frame per window, and one
//! object per accessible node, answered from the last snapshot of its
//! window. Also the events that announce the changes between two
//! snapshots.

use super::consts::*;
use crate::text::{self, TextGeometry};
use crate::{AccessId, Change, ClipboardOp, Item, Link, Live, RelationKind, Request, Snapshot, WindowKey};
use renderfi::{NodeId, Rect};
use rf_dbus::{Call, Fault, Interface, Message, Method as M, Object, Property as P, Value};

pub const ROOT_PATH: &str = "/org/a11y/atspi/accessible/root";
const CACHE_PATH: &str = "/org/a11y/atspi/cache";
const PREFIX: &str = "/org/a11y/atspi/accessible/";
const NULL_PATH: &str = "/org/a11y/atspi/null";
pub const EVENT_OBJECT: &str = "org.a11y.atspi.Event.Object";
pub const EVENT_WINDOW: &str = "org.a11y.atspi.Event.Window";

/// `f<window>` for a window's frame (hex).
fn frame_name(key: WindowKey) -> String {
    format!("f{key:x}")
}

/// `w<window>n<node>` for a node, `w<window>n<node>p<part>` for a part of a
/// native widget (hex).
fn object_name(key: WindowKey, id: AccessId) -> String {
    match id.part {
        0 => format!("w{key:x}n{:x}", id.node.0),
        p => format!("w{key:x}n{:x}p{p:x}", id.node.0),
    }
}

pub fn frame_path(key: WindowKey) -> String {
    format!("{PREFIX}{}", frame_name(key))
}

pub fn node_path(key: WindowKey, id: AccessId) -> String {
    format!("{PREFIX}{}", object_name(key, id))
}

/// What a path names: a frame (window key), or a node of a window.
enum Name {
    Frame(WindowKey),
    Node(WindowKey, AccessId),
}

fn parse_path(path: &str) -> Option<Name> {
    let rest = path.strip_prefix(PREFIX)?;
    let hex = |s: &str| u64::from_str_radix(s, 16).ok();
    if let Some(k) = rest.strip_prefix('f') {
        return Some(Name::Frame(hex(k)?));
    }
    let (key, rest) = rest.strip_prefix('w')?.split_once('n')?;
    let (node, part) = rest.split_once('p').unwrap_or((rest, "0"));
    Some(Name::Node(hex(key)?, AccessId { node: NodeId(hex(node)?), part: hex(part)? }))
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

pub static TABLE: Interface = Interface {
    name: "org.a11y.atspi.Table",
    methods: &[
        m("GetAccessibleAt", "ii", "(so)"),
        m("GetIndexAt", "ii", "i"),
        m("GetRowAtIndex", "i", "i"),
        m("GetColumnAtIndex", "i", "i"),
        m("GetRowDescription", "i", "s"),
        m("GetColumnDescription", "i", "s"),
        m("GetRowExtentAt", "ii", "i"),
        m("GetColumnExtentAt", "ii", "i"),
        m("GetRowHeader", "i", "(so)"),
        m("GetColumnHeader", "i", "(so)"),
        m("GetSelectedRows", "", "ai"),
        m("GetSelectedColumns", "", "ai"),
        m("IsRowSelected", "i", "b"),
        m("IsColumnSelected", "i", "b"),
        m("IsSelected", "ii", "b"),
        m("AddRowSelection", "i", "b"),
        m("AddColumnSelection", "i", "b"),
        m("RemoveRowSelection", "i", "b"),
        m("RemoveColumnSelection", "i", "b"),
        m("GetRowColumnExtentsAtIndex", "i", "biiiib"),
    ],
    properties: &[p("NRows", "i"), p("NColumns", "i"), p("Caption", "(so)"), p("Summary", "(so)"), p("NSelectedRows", "i"), p("NSelectedColumns", "i")],
    signals: &[],
};

pub static TABLE_CELL: Interface = Interface {
    name: "org.a11y.atspi.TableCell",
    methods: &[m("GetColumnHeaderCells", "", "a(so)"), m("GetRowHeaderCells", "", "a(so)"), m("GetRowColumnSpan", "", "iiii")],
    properties: &[p("ColumnSpan", "i"), p("Position", "(ii)"), p("RowSpan", "i"), p("Table", "(so)")],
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

/// One window: its frame and the last snapshot of its UI.
pub struct Frame {
    pub key: WindowKey,
    pub title: String,
    pub focused: bool,
    pub snap: Option<Snapshot>,
    /// The window's top left corner on the screen (device pixels), when
    /// the window system tells (X11).
    pub origin: Option<(i32, i32)>,
    pub scale: f32,
}

impl Frame {
    pub fn new(key: WindowKey, title: String) -> Frame {
        Frame { key, title, focused: key == crate::MAIN, snap: None, origin: None, scale: 1.0 }
    }

    /// Device pixels per logical pixel in what screen readers get: the
    /// scale when screen coordinates are known, else logical pixels.
    fn px(&self) -> f32 {
        if self.origin.is_some() { self.scale } else { 1.0 }
    }

    /// A rectangle in window coordinates (logical) as AT-SPI wants it:
    /// `coords` 0 is the screen, 1 the window, 2 the parent (`parent` in
    /// window coordinates). Without a known place on the screen, screen
    /// coordinates are window coordinates.
    fn out(&self, r: Rect, coords: u32, parent: Rect) -> (i32, i32, i32, i32) {
        let s = self.px();
        let (ox, oy) = match coords {
            COORDS_SCREEN => self.origin.map_or((0.0, 0.0), |(x, y)| (x as f32, y as f32)),
            COORDS_PARENT => (-parent.x * s, -parent.y * s),
            _ => (0.0, 0.0),
        };
        ((r.x * s + ox).round() as i32, (r.y * s + oy).round() as i32, (r.width * s).round() as i32, (r.height * s).round() as i32)
    }

    /// A point from AT-SPI coordinates to window coordinates (logical).
    fn point_in(&self, x: i32, y: i32, coords: u32, parent: Rect) -> (f32, f32) {
        let s = self.px();
        let (x, y) = (x as f32, y as f32);
        match coords {
            COORDS_SCREEN => {
                let (ox, oy) = self.origin.map_or((0.0, 0.0), |(x, y)| (x as f32, y as f32));
                ((x - ox) / s, (y - oy) / s)
            }
            COORDS_PARENT => (x / s + parent.x, y / s + parent.y),
            _ => (x / s, y / s),
        }
    }

    /// The window's own rectangle (window coordinates).
    fn bounds(&self) -> Rect {
        self.snap.as_ref().and_then(|s| s.root()).map(|r| Rect::new(0.0, 0.0, r.bounds.x + r.bounds.width, r.bounds.y + r.bounds.height)).unwrap_or_default()
    }
}

/// The frame of window `key` in `frames`, added (titled `app_name`) when
/// it is not there.
pub fn frame_in<'a>(frames: &'a mut Vec<Frame>, key: WindowKey, app_name: &str) -> &'a mut Frame {
    let i = match frames.iter().position(|f| f.key == key) {
        Some(i) => i,
        None => {
            frames.push(Frame::new(key, app_name.to_string()));
            frames.len() - 1
        }
    };
    &mut frames[i]
}

/// What a path points to.
enum Target<'a> {
    Root,
    Frame(&'a Frame),
    Node(&'a Frame, &'a Item),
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
    // an item that opens, and a slider or spin button, as from the keyboard
    match item.expanded {
        Some(false) => out.push(("expand", Request::Expand(item.id, true))),
        Some(true) => out.push(("collapse", Request::Expand(item.id, false))),
        None => {}
    }
    if matches!(item.role.as_str(), "slider" | "spinbutton") && !item.disabled {
        out.push(("increment", Request::Step(item.id, true)));
        out.push(("decrement", Request::Step(item.id, false)));
    }
    out
}

fn b(v: bool) -> Vec<Value> {
    vec![Value::Bool(v)]
}

fn i4((x, y, w, h): (i32, i32, i32, i32)) -> Vec<Value> {
    vec![Value::I32(x), Value::I32(y), Value::I32(w), Value::I32(h)]
}

fn empty_ss() -> Value {
    Value::Dict("s".into(), "s".into(), Vec::new())
}

/// The AT-SPI number of a relation.
fn relation_type(k: RelationKind) -> u32 {
    match k {
        RelationKind::LabelFor => RELATION_LABEL_FOR,
        RelationKind::LabelledBy => RELATION_LABELLED_BY,
        RelationKind::ControllerFor => RELATION_CONTROLLER_FOR,
        RelationKind::ControlledBy => RELATION_CONTROLLED_BY,
        RelationKind::MemberOf => RELATION_MEMBER_OF,
        RelationKind::DescriptionFor => RELATION_DESCRIPTION_FOR,
        RelationKind::DescribedBy => RELATION_DESCRIBED_BY,
    }
}

/// The objects of one app: its windows and their nodes.
pub struct Tree {
    pub frames: Vec<Frame>,
    /// Our name on the accessibility bus.
    pub bus_name: String,
    /// The registry's desktop object: our application's parent.
    pub desktop: (String, String),
    pub app_name: String,
    pub app_id: i32,
    pub link: Link,
}

impl Tree {
    pub fn new(bus_name: String, app_name: String, link: Link) -> Tree {
        Tree { frames: Vec::new(), bus_name, desktop: ("org.a11y.atspi.Registry".into(), ROOT_PATH.into()), app_name, app_id: 0, link }
    }

    /// The frame of a window, made when first named.
    pub fn frame(&mut self, key: WindowKey) -> &mut Frame {
        frame_in(&mut self.frames, key, &self.app_name)
    }

    fn reference(&self, path: &str) -> Value {
        Value::Struct(vec![Value::str(&self.bus_name), Value::Path(path.into())])
    }

    fn node_ref(&self, key: WindowKey, id: AccessId) -> Value {
        self.reference(&node_path(key, id))
    }

    fn null_ref() -> Value {
        Value::Struct(vec![Value::str(""), Value::Path(NULL_PATH.into())])
    }

    fn target(&self, path: &str) -> Option<Target<'_>> {
        if path == ROOT_PATH {
            return Some(Target::Root);
        }
        match parse_path(path)? {
            Name::Frame(k) => self.frames.iter().find(|f| f.key == k).map(Target::Frame),
            Name::Node(k, id) => {
                let f = self.frames.iter().find(|f| f.key == k)?;
                f.snap.as_ref()?.get(id).map(|i| Target::Node(f, i))
            }
        }
    }

    fn kids(&self, t: &Target) -> Vec<Value> {
        match t {
            Target::Root => self.frames.iter().map(|f| self.reference(&frame_path(f.key))).collect(),
            Target::Frame(f) => f.snap.as_ref().and_then(|s| s.root()).map(|r| self.node_ref(f.key, r.id)).into_iter().collect(),
            Target::Node(f, i) => i.children.iter().map(|&c| self.node_ref(f.key, c)).collect(),
        }
    }

    fn parent(&self, t: &Target) -> Value {
        match t {
            Target::Root => Value::Struct(vec![Value::str(&self.desktop.0), Value::Path(self.desktop.1.clone())]),
            Target::Frame(_) => self.reference(ROOT_PATH),
            Target::Node(f, i) => match i.parent {
                Some(p) => self.node_ref(f.key, p),
                None => self.reference(&frame_path(f.key)),
            },
        }
    }

    fn role(&self, t: &Target) -> u32 {
        match t {
            Target::Root => ROLE_APPLICATION,
            Target::Frame(_) => ROLE_FRAME,
            Target::Node(_, i) => role(i),
        }
    }

    fn name(&self, t: &Target) -> String {
        match t {
            Target::Root => self.app_name.clone(),
            Target::Frame(f) => f.title.clone(),
            Target::Node(_, i) => i.name.clone(),
        }
    }

    fn states(&self, t: &Target) -> u64 {
        match t {
            Target::Root => 0,
            Target::Frame(f) => {
                let s = bit(ENABLED) | bit(SENSITIVE) | bit(SHOWING) | bit(VISIBLE) | bit(RESIZABLE);
                if f.focused { s | bit(ACTIVE) } else { s }
            }
            Target::Node(_, i) => states(i),
        }
    }

    /// The window rectangle of a target and of its parent (for parent
    /// coordinates).
    fn rects(&self, t: &Target) -> (Rect, Rect) {
        match t {
            Target::Root => (Rect::default(), Rect::default()),
            Target::Frame(f) => (f.bounds(), Rect::default()),
            Target::Node(f, i) => (i.bounds, i.parent.and_then(|p| f.snap.as_ref()?.get(p)).map_or_else(|| f.bounds(), |p| p.bounds)),
        }
    }

    fn index_in_parent(&self, t: &Target) -> i32 {
        match t {
            Target::Root => -1,
            Target::Frame(f) => self.frames.iter().position(|o| o.key == f.key).map_or(-1, |i| i as i32),
            Target::Node(f, i) => f.snap.as_ref().and_then(|s| s.index_in_parent(i.id)).map_or(-1, |x| x as i32),
        }
    }

    fn accessible(&self, t: &Target, c: &Call) -> Result<Vec<Value>, Fault> {
        Ok(match c.member {
            "GetChildAtIndex" => {
                let kids = self.kids(t);
                vec![usize::try_from(c.i32(0)).ok().and_then(|i| kids.into_iter().nth(i)).unwrap_or_else(Tree::null_ref)]
            }
            "GetChildren" => vec![Value::Array("(so)".into(), self.kids(t))],
            "GetIndexInParent" => vec![Value::I32(self.index_in_parent(t))],
            "GetRelationSet" => {
                let set = match t {
                    Target::Node(f, i) => f.snap.as_ref().map(|s| s.relations(i.id)).unwrap_or_default(),
                    _ => Vec::new(),
                };
                let key = match t {
                    Target::Node(f, _) => f.key,
                    _ => 0,
                };
                let entries = set.into_iter().map(|(k, ids)| Value::Struct(vec![Value::U32(relation_type(k)), Value::Array("(so)".into(), ids.into_iter().map(|id| self.node_ref(key, id)).collect())])).collect();
                vec![Value::Array("(ua(so))".into(), entries)]
            }
            "GetRole" => vec![Value::U32(self.role(t))],
            "GetRoleName" | "GetLocalizedRoleName" => vec![Value::str(role_name(self.role(t)))],
            "GetState" => vec![Value::Array("u".into(), state_words(self.states(t)).map(Value::U32).to_vec())],
            "GetAttributes" => {
                let mut attrs = vec![(Value::str("toolkit"), Value::str("renderfi"))];
                if let Target::Node(f, i) = t {
                    if i.level > 0 {
                        attrs.push((Value::str("level"), Value::str(i.level.to_string())));
                    }
                    if i.set_size > 0 && i.pos_in_set > 0 {
                        attrs.push((Value::str("setsize"), Value::str(i.set_size.to_string())));
                        attrs.push((Value::str("posinset"), Value::str(i.pos_in_set.to_string())));
                    }
                    // a live region and what is inside it (Orca reads changes there)
                    let region = if i.live().is_some() { Some(*i) } else { f.snap.as_ref().and_then(|s| s.ancestor(i.id, |a| a.live().is_some())) };
                    if let Some(live) = region.and_then(Item::live) {
                        let word = if live == Live::Assertive { "assertive" } else { "polite" };
                        if region.is_some_and(|r| r.id == i.id) {
                            attrs.push((Value::str("live"), Value::str(word)));
                        }
                        attrs.push((Value::str("container-live"), Value::str(word)));
                        attrs.push((Value::str("container-atomic"), Value::str("true")));
                    }
                }
                vec![Value::Dict("s".into(), "s".into(), attrs)]
            }
            "GetApplication" => vec![self.reference(ROOT_PATH)],
            "GetInterfaces" => vec![Value::Array("s".into(), self.interfaces_of(t).iter().map(|i| Value::str(i.name)).collect())],
            _ => return Err(Fault::failed("unknown method")),
        })
    }

    fn component(&self, t: &Target, c: &Call) -> Result<Vec<Value>, Fault> {
        let (own, parent) = self.rects(t);
        let frame = match t {
            Target::Frame(f) | Target::Node(f, _) => Some(*f),
            Target::Root => None,
        };
        let out = |coords: u32| frame.map_or((0, 0, 0, 0), |f| f.out(own, coords, parent));
        let point = |f: &Frame| f.point_in(c.i32(0), c.i32(1), c.u32(2), parent);
        Ok(match c.member {
            "Contains" => b(frame.is_some_and(|f| {
                let (x, y) = point(f);
                contains(own, x, y)
            })),
            "GetAccessibleAtPoint" => {
                let hit = frame.and_then(|f| {
                    let (x, y) = point(f);
                    let s = f.snap.as_ref()?;
                    let hit = s.at_point(x, y)?;
                    match t {
                        Target::Node(_, i) if hit.id == i.id || !s.is_under(hit.id, i.id) => None,
                        _ => Some(self.node_ref(f.key, hit.id)),
                    }
                });
                vec![hit.unwrap_or_else(Tree::null_ref)]
            }
            "GetExtents" => vec![Value::Struct(i4(out(c.u32(0))))],
            "GetPosition" => {
                let (x, y, ..) = out(c.u32(0));
                vec![Value::I32(x), Value::I32(y)]
            }
            "GetSize" => {
                let (.., w, h) = out(COORDS_WINDOW);
                vec![Value::I32(w), Value::I32(h)]
            }
            "GetLayer" => vec![Value::U32(if matches!(t, Target::Frame(_)) { LAYER_WINDOW } else { LAYER_WIDGET })],
            "GetMDIZOrder" => vec![Value::I16(0)],
            "GrabFocus" => match t {
                Target::Node(f, i) if i.focusable() => {
                    self.link.request(f.key, Request::Focus(i.id));
                    b(true)
                }
                _ => b(false),
            },
            "GetAlpha" => vec![Value::F64(1.0)],
            "ScrollTo" | "ScrollToPoint" => match t {
                Target::Node(f, i) => {
                    self.link.request(f.key, Request::ScrollIntoView(i.id));
                    b(true)
                }
                _ => b(false),
            },
            _ => b(false),
        })
    }

    fn action(&self, f: &Frame, item: &Item, c: &Call) -> Result<Vec<Value>, Fault> {
        let list = actions(item);
        let at = usize::try_from(c.i32(0)).ok().and_then(|i| list.get(i));
        Ok(match c.member {
            "GetName" | "GetLocalizedName" | "GetDescription" => vec![Value::str(at.map_or("", |a| a.0))],
            "GetKeyBinding" => vec![Value::str("")],
            "GetActions" => vec![Value::Array("(sss)".into(), list.iter().map(|a| Value::Struct(vec![Value::str(a.0), Value::str(a.0), Value::str("")])).collect())],
            "DoAction" => match at {
                Some((_, r)) => {
                    self.link.request(f.key, r.clone());
                    b(true)
                }
                None => b(false),
            },
            _ => return Err(Fault::failed("unknown method")),
        })
    }

    /// The caret of `item`: the field being edited, the focused terminal,
    /// or a terminal's own caret.
    fn caret(f: &Frame, item: &Item) -> Option<crate::Caret> {
        f.snap.as_ref()?.caret.filter(|c| c.node == item.id).or_else(|| item.caret.map(|o| crate::Caret { node: item.id, offset: o, selection: (o, o) }))
    }

    fn text(&self, f: &Frame, item: &Item, c: &Call) -> Result<Vec<Value>, Fault> {
        let s = item.text().unwrap_or("");
        let n = text::char_count(s) as i32;
        let clamp = |v: i32| v.clamp(0, n) as usize;
        // an end of -1 means the end of the text
        let end = |v: i32| if v < 0 { n as usize } else { clamp(v) };
        let piece = |a: usize, b: usize| vec![Value::str(text::slice(s, a, b)), Value::I32(a as i32), Value::I32(b as i32)];
        let geometry: Option<&TextGeometry> = item.geometry.as_ref();
        // the lines as drawn, when the layout is known
        let lines = geometry.map(|g| g.lines(s));
        let range = |o: usize, unit| text::range_in(s, o, unit, lines.as_deref());
        let parent = item.parent.and_then(|p| f.snap.as_ref()?.get(p)).map_or_else(|| f.bounds(), |p| p.bounds);
        let caret = Tree::caret(f, item);
        let selection = caret.map(|c| c.selection).filter(|(a, b)| a != b);
        let field = item.is_text_field() && !item.disabled;
        let select = |from: usize, to: usize| {
            if field {
                self.link.request(f.key, Request::Select(item.id, from, to));
            }
            b(field)
        };
        Ok(match c.member {
            "GetText" => vec![Value::str(text::slice(s, clamp(c.i32(0)), end(c.i32(1))))],
            "GetStringAtOffset" => {
                let (a, b) = range(clamp(c.i32(0)), granularity_unit(c.u32(1)));
                piece(a, b)
            }
            "GetTextAtOffset" => {
                let (a, b) = range(clamp(c.i32(0)), boundary_unit(c.u32(1)));
                piece(a, b)
            }
            "GetTextBeforeOffset" => {
                let unit = boundary_unit(c.u32(1));
                let (a, _) = range(clamp(c.i32(0)), unit);
                if a == 0 { piece(0, 0) } else { piece(range(a - 1, unit).0, a) }
            }
            "GetTextAfterOffset" => {
                let unit = boundary_unit(c.u32(1));
                let (_, b) = range(clamp(c.i32(0)), unit);
                if b as i32 >= n { piece(n as usize, n as usize) } else { piece(b, range(b, unit).1) }
            }
            "GetCharacterAtOffset" => vec![Value::I32(text::slice(s, clamp(c.i32(0)), clamp(c.i32(0)) + 1).chars().next().map_or(0, |ch| ch as i32))],
            "GetAttributeValue" => vec![Value::str("")],
            "GetAttributes" | "GetAttributeRun" => vec![empty_ss(), Value::I32(0), Value::I32(n)],
            "GetDefaultAttributes" | "GetDefaultAttributeSet" => vec![empty_ss()],
            // from the glyphs when the layout is known, else the whole node
            "GetCharacterExtents" => {
                let r = geometry.filter(|_| c.i32(0) >= 0 && c.i32(0) < n).map_or(item.bounds, |g| g.char_rect(s, c.i32(0) as usize));
                i4(f.out(r, c.u32(1), parent))
            }
            "GetRangeExtents" => {
                let (a, z) = (clamp(c.i32(0)), end(c.i32(1)));
                let r = geometry.filter(|_| a < z).map_or(item.bounds, |g| g.range_rect(s, a, z));
                i4(f.out(r, c.u32(2), parent))
            }
            "GetOffsetAtPoint" => {
                let (x, y) = f.point_in(c.i32(0), c.i32(1), c.u32(2), parent);
                let at = match geometry {
                    Some(g) if contains(item.bounds, x, y) => g.offset_at(s, x, y) as i32,
                    _ => -1,
                };
                vec![Value::I32(at)]
            }
            "GetNSelections" => vec![Value::I32(selection.is_some() as i32)],
            "GetSelection" => {
                let (a, b) = selection.unwrap_or((0, 0));
                vec![Value::I32(a as i32), Value::I32(b as i32)]
            }
            "SetCaretOffset" => select(clamp(c.i32(0)), clamp(c.i32(0))),
            "AddSelection" => select(clamp(c.i32(0)), end(c.i32(1))),
            "SetSelection" if c.i32(0) == 0 => select(clamp(c.i32(1)), end(c.i32(2))),
            "RemoveSelection" if c.i32(0) == 0 && selection.is_some() => {
                let o = caret.map_or(0, |c| c.offset);
                select(o, o)
            }
            "GetBoundedRanges" => vec![Value::Array("(iisv)".into(), Vec::new())],
            _ => b(false),
        })
    }

    fn editable(&self, f: &Frame, item: &Item, c: &Call) -> Result<Vec<Value>, Fault> {
        let n = text::char_count(item.text().unwrap_or(""));
        let at = |v: i32| (v.max(0) as usize).min(n);
        let (a, z) = (at(c.i32(0)), at(c.i32(1)));
        let request = match c.member {
            "SetTextContents" => Request::SetText(item.id, c.str(0).to_string()),
            "InsertText" => Request::Edit(item.id, a, a, c.str(1).chars().take(c.i32(2).max(0) as usize).collect()),
            "DeleteText" => Request::Edit(item.id, a.min(z), a.max(z), String::new()),
            // the clipboard is the app's: it gets an action (rf_access::CLIPBOARD)
            "CopyText" => Request::Clipboard(item.id, ClipboardOp::Copy, a.min(z), a.max(z)),
            "CutText" => Request::Clipboard(item.id, ClipboardOp::Cut, a.min(z), a.max(z)),
            "PasteText" => Request::Clipboard(item.id, ClipboardOp::Paste, a, a),
            _ => return Ok(b(false)),
        };
        self.link.request(f.key, request);
        Ok(if c.member == "CopyText" { Vec::new() } else { b(true) })
    }

    fn selection(&self, f: &Frame, item: &Item, c: &Call) -> Result<Vec<Value>, Fault> {
        let Some(snap) = &f.snap else { return Ok(b(false)) };
        let selected = snap.selected_under(item.id);
        let child = usize::try_from(c.i32(0)).ok().and_then(|i| item.children.get(i).copied());
        Ok(match c.member {
            "GetSelectedChild" => vec![usize::try_from(c.i32(0)).ok().and_then(|i| selected.get(i)).map_or_else(Tree::null_ref, |&id| self.node_ref(f.key, id))],
            "IsChildSelected" => b(child.is_some_and(|id| selected.contains(&id))),
            "SelectChild" => match child {
                Some(id) => {
                    self.link.request(f.key, Request::Click(id));
                    b(true)
                }
                None => b(false),
            },
            _ => b(false),
        })
    }

    fn table(&self, f: &Frame, item: &Item, c: &Call) -> Result<Vec<Value>, Fault> {
        let t = f.snap.as_ref().and_then(|s| s.table(item.id)).unwrap_or_default();
        let (r, col) = (c.i32(0).max(0) as u32, c.i32(1).max(0) as u32);
        let cols = t.cols.max(1) as i32;
        let selected = |id: AccessId| f.snap.as_ref().and_then(|s| s.get(id)).is_some_and(|i| i.selected);
        let cell_ref = |id: Option<AccessId>| id.map_or_else(Tree::null_ref, |id| self.node_ref(f.key, id));
        let rows_selected: Vec<i32> = t.row_items.iter().filter(|(_, id)| selected(*id)).map(|(r, _)| *r as i32).collect();
        Ok(match c.member {
            "GetAccessibleAt" => vec![cell_ref(t.cell_at(r, col))],
            "GetIndexAt" => vec![Value::I32(r as i32 * cols + col as i32)],
            "GetRowAtIndex" => vec![Value::I32(c.i32(0).max(0) / cols)],
            "GetColumnAtIndex" => vec![Value::I32(c.i32(0).max(0) % cols)],
            "GetRowDescription" => vec![Value::str("")],
            "GetColumnDescription" => vec![Value::str(t.header(r).and_then(|h| f.snap.as_ref()?.get(h)).map_or("", |h| h.name.as_str()))],
            "GetRowExtentAt" | "GetColumnExtentAt" => vec![Value::I32(1)],
            "GetRowHeader" => vec![Tree::null_ref()],
            "GetColumnHeader" => vec![cell_ref(t.header(r))],
            "GetSelectedRows" => vec![Value::Array("i".into(), rows_selected.iter().map(|&r| Value::I32(r)).collect())],
            "GetSelectedColumns" => vec![Value::Array("i".into(), Vec::new())],
            "IsRowSelected" => b(rows_selected.contains(&(r as i32))),
            "IsSelected" => b(t.cell_at(r, col).is_some_and(selected)),
            "GetRowColumnExtentsAtIndex" => {
                let i = c.i32(0).max(0);
                let (row, column) = ((i / cols) as u32, (i % cols) as u32);
                let cell = t.cell_at(row, column);
                vec![Value::Bool(cell.is_some()), Value::I32(row as i32), Value::I32(column as i32), Value::I32(1), Value::I32(1), Value::Bool(cell.is_some_and(selected))]
            }
            _ => b(false),
        })
    }

    fn table_cell(&self, f: &Frame, item: &Item, c: &Call) -> Result<Vec<Value>, Fault> {
        let (_, pos) = self.cell_place(f, item);
        let (row, col) = pos.unwrap_or((0, 0));
        Ok(match c.member {
            "GetColumnHeaderCells" => {
                let header = f.snap.as_ref().and_then(|s| s.table(s.table_of(item.id)?.id)?.header(col));
                vec![Value::Array("(so)".into(), header.into_iter().filter(|&h| h != item.id).map(|h| self.node_ref(f.key, h)).collect())]
            }
            "GetRowHeaderCells" => vec![Value::Array("(so)".into(), Vec::new())],
            "GetRowColumnSpan" => vec![Value::I32(row as i32), Value::I32(col as i32), Value::I32(1), Value::I32(1)],
            _ => return Err(Fault::failed("unknown method")),
        })
    }

    /// The table of a cell and the cell's (row, column); a column header
    /// is at row -1 (`u32::MAX`).
    fn cell_place(&self, f: &Frame, item: &Item) -> (Option<AccessId>, Option<(u32, u32)>) {
        let Some(s) = &f.snap else { return (None, None) };
        let Some(table) = s.table_of(item.id) else { return (None, None) };
        (Some(table.id), s.table(table.id).and_then(|t| t.position(item.id)))
    }

    fn interfaces_of(&self, t: &Target) -> Vec<&'static Interface> {
        match t {
            Target::Root => vec![&ACCESSIBLE, &APPLICATION],
            Target::Frame(_) => vec![&ACCESSIBLE, &COMPONENT],
            Target::Node(f, i) => {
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
                if i.is_table() {
                    v.push(&TABLE);
                }
                if i.is_cell() && f.snap.as_ref().is_some_and(|s| s.table_of(i.id).is_some()) {
                    v.push(&TABLE_CELL);
                }
                v
            }
        }
    }

    /// The events that announce `changes` in window `key` (from `old` to
    /// the window's current snapshot).
    pub fn events(&self, key: WindowKey, old: &Snapshot, changes: &[Change]) -> Vec<Message> {
        let Some(new) = self.frames.iter().find(|f| f.key == key).and_then(|f| f.snap.as_ref()) else { return Vec::new() };
        let mut out = Vec::new();
        let path = |id: AccessId| node_path(key, id);
        let state = |path: &str, bit: u32, on: bool| event(path, "StateChanged", state_name(bit), on as i32, 0, Value::I32(0));
        for c in changes {
            match c {
                Change::Children { parent, removed, added } => {
                    let at = parent.map_or_else(|| frame_path(key), path);
                    for &(i, id) in removed {
                        out.push(event(&at, "ChildrenChanged", "remove", i as i32, 0, self.node_ref(key, id)));
                    }
                    for &(i, id) in added {
                        out.push(event(&at, "ChildrenChanged", "add", i as i32, 0, self.node_ref(key, id)));
                    }
                }
                Change::Name(id) => {
                    let name = new.get(*id).map_or("", |i| i.name.as_str());
                    out.push(event(&path(*id), "PropertyChange", "accessible-name", 0, 0, Value::str(name)));
                }
                Change::Description(id) => {
                    let d = new.get(*id).map_or("", |i| i.description.as_str());
                    out.push(event(&path(*id), "PropertyChange", "accessible-description", 0, 0, Value::str(d)));
                }
                Change::Role(id) => {
                    let r = new.get(*id).map_or(ROLE_UNKNOWN, role);
                    out.push(event(&path(*id), "PropertyChange", "accessible-role", 0, 0, Value::U32(r)));
                }
                Change::Value(id) => {
                    let (Some(o), Some(n)) = (old.get(*id), new.get(*id)) else { continue };
                    let at = path(*id);
                    if n.text_in_value() {
                        // a field's edit or a terminal's new output: only the changed part
                        let (a, b) = (o.value.as_deref().unwrap_or(""), n.value.as_deref().unwrap_or(""));
                        if let Some((pos, removed, inserted)) = text::edit_between(a, b) {
                            if !removed.is_empty() {
                                out.push(event(&at, "TextChanged", "delete", pos as i32, text::char_count(removed) as i32, Value::str(removed)));
                            }
                            if !inserted.is_empty() {
                                out.push(event(&at, "TextChanged", "insert", pos as i32, text::char_count(inserted) as i32, Value::str(inserted)));
                            }
                        }
                    } else if let Some(r) = n.range {
                        out.push(event(&at, "PropertyChange", "accessible-value", 0, 0, Value::F64(r.value)));
                    }
                }
                Change::States(id) => {
                    let (Some(o), Some(n)) = (old.get(*id), new.get(*id)) else { continue };
                    let (a, b) = (states(o), states(n));
                    let changed = (a ^ b) & !bit(FOCUSED);
                    for s in 0..64 {
                        if changed & (1 << s) != 0 {
                            out.push(state(&path(*id), s, b & (1 << s) != 0));
                        }
                    }
                }
                Change::Selection(id) => out.push(event(&path(*id), "SelectionChanged", "", 0, 0, Value::I32(0))),
                Change::Focus { old: before, new: now } => {
                    if let Some(o) = before.filter(|o| new.get(*o).is_some()) {
                        out.push(state(&path(o), FOCUSED, false));
                    }
                    if let Some(n) = now {
                        out.push(state(&path(*n), FOCUSED, true));
                    }
                }
                Change::Caret(id) => {
                    let offset = new.caret.map_or(0, |c| c.offset);
                    out.push(event(&path(*id), "TextCaretMoved", "", offset as i32, 0, Value::I32(0)));
                }
                Change::TextSelection(id) => out.push(event(&path(*id), "TextSelectionChanged", "", 0, 0, Value::I32(0))),
                // read out by Orca (object:announcement); detail1 is the politeness
                Change::Announce { id, text, live } => {
                    let politeness = if *live == Live::Assertive { LIVE_ASSERTIVE } else { LIVE_POLITE };
                    out.push(event(&path(*id), "Announcement", "", politeness, 0, Value::str(text)));
                }
                Change::Bounds(_) => {}
            }
        }
        out
    }

    /// The events for a window gaining or losing the focus.
    pub fn window_events(&self, key: WindowKey) -> Vec<Message> {
        let Some(f) = self.frames.iter().find(|f| f.key == key) else { return Vec::new() };
        let at = frame_path(key);
        let member = if f.focused { "Activate" } else { "Deactivate" };
        vec![event(&at, "StateChanged", "active", f.focused as i32, 0, Value::I32(0)), Message::signal(&at, EVENT_WINDOW, member).with_args(&event_args("", 0, 0, Value::str(&f.title)))]
    }

    /// The event for a new window title.
    pub fn title_event(&self, key: WindowKey) -> Option<Message> {
        let f = self.frames.iter().find(|f| f.key == key)?;
        Some(event(&frame_path(key), "PropertyChange", "accessible-name", 0, 0, Value::str(&f.title)))
    }

    /// The event for a frame added to (or removed from) the application.
    pub fn frame_event(&self, key: WindowKey, added: bool) -> Message {
        let index = self.frames.iter().position(|f| f.key == key).unwrap_or(self.frames.len());
        event(ROOT_PATH, "ChildrenChanged", if added { "add" } else { "remove" }, index as i32, 0, self.reference(&frame_path(key)))
    }
}

fn event_args(detail: &str, d1: i32, d2: i32, any: Value) -> [Value; 5] {
    [Value::str(detail), Value::I32(d1), Value::I32(d2), Value::variant(any), Value::Dict("s".into(), "v".into(), Vec::new())]
}

/// An `org.a11y.atspi.Event.Object` signal.
fn event(path: &str, member: &str, detail: &str, d1: i32, d2: i32, any: Value) -> Message {
    Message::signal(path, EVENT_OBJECT, member).with_args(&event_args(detail, d1, d2, any))
}

fn contains(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height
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
                let mut v = vec!["root".to_string()];
                for f in &self.frames {
                    v.push(frame_name(f.key));
                    if let Some(s) = &f.snap {
                        v.extend(s.items.iter().map(|i| object_name(f.key, i.id)));
                    }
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
            ("org.a11y.atspi.Action", Target::Node(f, i)) => self.action(f, i, c),
            ("org.a11y.atspi.Text", Target::Node(f, i)) => self.text(f, i, c),
            ("org.a11y.atspi.EditableText", Target::Node(f, i)) => self.editable(f, i, c),
            ("org.a11y.atspi.Selection", Target::Node(f, i)) => self.selection(f, i, c),
            ("org.a11y.atspi.Table", Target::Node(f, i)) => self.table(f, i, c),
            ("org.a11y.atspi.TableCell", Target::Node(f, i)) => self.table_cell(f, i, c),
            _ => Err(Fault::failed("not supported")),
        }
    }

    fn get(&self, path: &str, interface: &str, name: &str) -> Option<Value> {
        let t = self.target(path)?;
        let node = match &t {
            Target::Node(f, i) => Some((*f, *i)),
            _ => None,
        };
        Some(match (interface, name) {
            ("org.a11y.atspi.Accessible", "Name") => Value::str(self.name(&t)),
            ("org.a11y.atspi.Accessible", "Description") => Value::str(node.map_or("", |(_, i)| i.description.as_str())),
            (_, "Locale" | "HelpText") => Value::str(""),
            (_, "Parent") => self.parent(&t),
            (_, "ChildCount") => Value::I32(self.kids(&t).len() as i32),
            (_, "AccessibleId") => Value::str(match &t {
                Target::Node(f, i) => object_name(f.key, i.id),
                Target::Root => "root".into(),
                Target::Frame(f) => frame_name(f.key),
            }),
            (_, "ToolkitName") => Value::str("renderfi"),
            (_, "Version") => Value::str(env!("CARGO_PKG_VERSION")),
            (_, "AtspiVersion") => Value::str("2.1"),
            (_, "Id") => Value::I32(self.app_id),
            ("org.a11y.atspi.Action", "NActions") => Value::I32(node.map_or(0, |(_, i)| actions(i).len() as i32)),
            ("org.a11y.atspi.Value", _) => {
                let (_, i) = node?;
                let r = i.range?;
                match name {
                    "MinimumValue" => Value::F64(r.min),
                    "MaximumValue" => Value::F64(r.max),
                    "MinimumIncrement" => Value::F64(r.step),
                    "CurrentValue" => Value::F64(r.value),
                    _ => Value::str(i.value.clone().unwrap_or_default()),
                }
            }
            ("org.a11y.atspi.Text", "CharacterCount") => Value::I32(text::char_count(node?.1.text().unwrap_or("")) as i32),
            ("org.a11y.atspi.Text", "CaretOffset") => {
                let (f, i) = node?;
                Value::I32(Tree::caret(f, i).map_or(-1, |c| c.offset as i32))
            }
            ("org.a11y.atspi.Selection", "NSelectedChildren") => {
                let (f, i) = node?;
                Value::I32(f.snap.as_ref().map_or(0, |s| s.selected_under(i.id).len()) as i32)
            }
            ("org.a11y.atspi.Table", _) => {
                let (f, i) = node?;
                let t = f.snap.as_ref()?.table(i.id)?;
                match name {
                    "NRows" => Value::I32(t.rows as i32),
                    "NColumns" => Value::I32(t.cols as i32),
                    "Caption" | "Summary" => Tree::null_ref(),
                    "NSelectedRows" => Value::I32(t.row_items.iter().filter(|(_, id)| f.snap.as_ref().and_then(|s| s.get(*id)).is_some_and(|r| r.selected)).count() as i32),
                    _ => Value::I32(0),
                }
            }
            ("org.a11y.atspi.TableCell", _) => {
                let (f, i) = node?;
                let (table, pos) = self.cell_place(f, i);
                match name {
                    "Position" => {
                        let (r, c) = pos.map_or((-1, -1), |(r, c)| (if r == u32::MAX { -1 } else { r as i32 }, c as i32));
                        Value::Struct(vec![Value::I32(r), Value::I32(c)])
                    }
                    "Table" => table.map_or_else(Tree::null_ref, |t| self.node_ref(f.key, t)),
                    _ => Value::I32(1),
                }
            }
            _ => return None,
        })
    }

    fn set(&mut self, path: &str, _interface: &str, name: &str, value: &Value) -> Result<(), Fault> {
        match (self.target(path), name) {
            (Some(Target::Root), "Id") => {
                self.app_id = value.as_i64().unwrap_or(0) as i32;
                Ok(())
            }
            // a new value for a slider or number field: the app sets it (rf_access::SET_VALUE)
            (Some(Target::Node(f, i)), "CurrentValue") => {
                let (Some(r), Some(v)) = (i.range, value.as_f64()) else { return Err(Fault::failed("no value")) };
                // (max then min, not clamp: an app's range can have min above max)
                self.link.request(f.key, Request::SetValue(i.id, v.max(r.min).min(r.max)));
                Ok(())
            }
            _ => Err(Fault::failed("not supported")),
        }
    }
}
