//! Spec model, parser and binding-rule validation.

use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct Spec {
    pub name: String,
    pub version: (u32, u32, u32),
    pub items: Vec<Item>,
}

#[derive(Debug, Clone)]
pub enum Item {
    Typedef { name: String, ty: CType, doc: String },
    Handle(Handle),
    Enum(Enum),
    Struct(Struct),
    Fn(Func),
    /// A function pointer type the app implements (same shape as a function; no thread).
    Callback(Func),
    Type(NodeType),
    /// An object of the bindings that holds functions (`group` line).
    Group(Group),
}

/// A `group` line: an object of the bindings. A root (`ui`, `node`,
/// `window`, `trace`) wraps a handle or holds free functions; a path with
/// a dot (`ui.styles`, `node.tree`) is a part of its parent
/// (`ui.styles.set(...)`). Functions name their group with `group=`.
#[derive(Debug, Clone)]
pub struct Group {
    /// `ui`, `ui.engine.plugins`, `node.tree`.
    pub path: String,
    /// Roots only: the handle the object wraps. `RfNode` means the
    /// functions take the context and then the node. None: free functions.
    pub handle: Option<String>,
    /// The words a method name drops, tried in order (`words=Plugins,Plugin`:
    /// rfLoadPlugins in the group is `load`).
    pub words: Vec<String>,
    pub doc: String,
}

impl Group {
    /// The last part of the path: `plugins` of `ui.engine.plugins`.
    pub fn leaf(&self) -> &str {
        self.path.rsplit('.').next().unwrap_or(&self.path)
    }
    /// The parent path, None for a root.
    pub fn parent(&self) -> Option<&str> {
        self.path.rsplit_once('.').map(|(p, _)| p)
    }
}

/// Who frees a handle (the `own=` mark of a `handle` line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Own {
    /// `own=caller destroy=<fn>`: the function that makes it gives it to the
    /// caller, who frees it with the destroy function.
    Caller,
    /// `own=callback`: lent to a callback, valid only until it returns.
    Callback,
    /// `own=weak`: a generational id that the library frees; a stale one
    /// gives an error, never a crash, so it may be kept anywhere.
    Weak,
}

impl Own {
    pub fn name(self) -> &'static str {
        match self {
            Own::Caller => "caller",
            Own::Callback => "callback",
            Own::Weak => "weak",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Handle {
    pub name: String,
    pub dispatchable: bool,
    pub own: Own,
    /// For `own=caller`: the function that frees it.
    pub destroy: Option<String>,
    pub doc: String,
}

/// How long memory or a handle that a function gives back stays valid
/// (the `life=` mark of an out parameter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Life {
    /// Until the next call of the same function (or the next event taken).
    Next,
    /// Until the callback that is running returns.
    Callback,
    /// Until the thing it describes changes (the node, the tree, an update).
    Change,
    /// As long as the context.
    Context,
    /// As long as the process.
    Static,
    /// Someone else owns it and frees it: it is lent, not given.
    Borrowed,
}

impl Life {
    pub const ALL: &'static [(&'static str, Life)] = &[
        ("next", Life::Next),
        ("callback", Life::Callback),
        ("change", Life::Change),
        ("context", Life::Context),
        ("static", Life::Static),
        ("borrowed", Life::Borrowed),
    ];
    pub fn name(self) -> &'static str {
        Life::ALL.iter().find(|(_, l)| *l == self).map_or("", |(n, _)| *n)
    }
}

/// Where the answer of an `async=` function arrives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// As an RfAppEvent (rfNextAppEvent).
    AppEvent,
    /// As an RfAction (rfNextAction).
    Action,
    /// To the function's own callback (`key=<callback param>:<event field>`):
    /// the call is done when the callback gets an event whose field is
    /// `done`. Bindings pass a callback of their own and give a future.
    Callback,
}

impl Channel {
    pub fn name(self) -> &'static str {
        match self {
            Channel::AppEvent => "app-event",
            Channel::Action => "action",
            Channel::Callback => "callback",
        }
    }
    /// The function that takes the next event of the channel.
    pub fn take_fn(self) -> &'static str {
        match self {
            Channel::AppEvent => "rfNextAppEvent",
            Channel::Action => "rfNextAction",
            Channel::Callback => "",
        }
    }
    /// The struct the answer comes in, its field that says the kind, and
    /// the enum of that field. Empty for `callback`: the struct is the one
    /// the callback gets (see [`Spec::callback_event`]).
    pub fn event_struct(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Channel::AppEvent => ("RfAppEvent", "type", "RfAppEventType"),
            Channel::Action => ("RfAction", "event", "RfActionEvent"),
            Channel::Callback => ("", "", ""),
        }
    }
}

/// The `async=` mark: the function starts something whose answer comes later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Async {
    pub channel: Channel,
    /// The event value of the answer (None: only a failure is ever told).
    pub done: Option<String>,
    /// The event value of a failure, if there is one.
    pub fail: Option<String>,
    /// The parameter whose value names the answer (`pRequest`, `window`, `name`).
    pub key_param: String,
    /// The field of the event struct that holds that value.
    pub key_field: String,
}

/// May a callback call the library (the `reenter=` mark)?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reenter {
    /// Any function of its thread.
    All,
    /// Only some (its doc says which; the others return RF_ERROR_BUSY).
    Limited,
    /// None at all.
    None,
}

impl Reenter {
    pub fn name(self) -> &'static str {
        match self {
            Reenter::All => "all",
            Reenter::Limited => "limited",
            Reenter::None => "none",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Enum {
    pub name: String,
    pub ty: String,
    pub doc: String,
    pub is_flags: bool,
    pub values: Vec<(String, i64, String)>,
}

#[derive(Debug, Clone)]
pub struct Struct {
    pub name: String,
    pub stype: Option<String>,
    /// `feature=<name>`: only the functions of this Cargo feature of
    /// rf-capi use the struct (rf-gen checks that).
    pub feature: Option<String>,
    pub doc: String,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone)]
pub struct Field {
    pub ty: CType,
    pub name: String,
    pub array: Option<u32>,
    /// For pointer fields: the field holding the element count.
    pub len: Option<String>,
    /// `nullable`: NULL has a meaning of its own (none, the default),
    /// other than an empty value.
    pub nullable: bool,
    pub doc: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    In,
    Out,
    InOut,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub dir: Dir,
    pub ty: CType,
    pub name: String,
    pub len: Option<String>,
    pub optional: bool,
    /// `nullable` (out): the value given back may be NULL or the null handle.
    pub nullable: bool,
    /// `life=` (out): how long what is given back stays valid.
    pub life: Option<Life>,
    /// `destroy=<fn>` (out): the caller owns what is given back and frees it with fn.
    pub destroy: Option<String>,
    pub doc: String,
}

#[derive(Debug, Clone)]
pub struct Func {
    pub name: String,
    pub ret: CType,
    pub thread: String,
    /// Marked `read`: the function only reads (the tree, layout, reflection)
    /// and changes nothing, so inspectors and test drivers may call it at
    /// any time on its thread.
    pub read: bool,
    /// `feature=<name>`: the function needs this Cargo feature of rf-capi.
    /// Without it the library still exports the function, and it returns
    /// RF_ERROR_FEATURE_NOT_PRESENT (rf-gen writes that stub).
    pub feature: Option<String>,
    /// `empty`: the function may return RF_EMPTY (nothing to give back).
    pub empty: bool,
    /// `nullable` / `nonnull` after a pointer-like return type.
    pub ret_nullable: Option<bool>,
    /// `async=...`: the answer comes later as an event.
    pub asyncop: Option<Async>,
    /// Callbacks only (`reenter=`): may it call the library.
    pub reenter: Option<Reenter>,
    /// `group=<path>`: the object of the bindings it is a method of.
    pub group: Option<String>,
    /// `as=<name>`: its method name in the group, when the rule (the name
    /// without `rf` and the group's words) does not give a good one.
    pub alias: Option<String>,
    /// `also=<path>`: a function of a `node` group that is also a method
    /// of a context group, with node 0 (`ui.querySelector(...)` searches
    /// the whole tree, `node.querySelector(...)` below the node).
    pub also: Option<String>,
    pub doc: String,
    pub params: Vec<Param>,
}

#[derive(Debug, Clone)]
pub struct NodeType {
    pub name: String,
    pub base: Option<String>,
    pub doc: String,
    pub props: Vec<Prop>,
    pub events: Vec<Event>,
}

/// An event a node type sends as an action (`event` line in a `type` block).
#[derive(Debug, Clone)]
pub struct Event {
    /// The action event, as `RfAction.event` names it: "click", "drag-start".
    pub name: String,
    /// The handler property that holds the action name ("on-click").
    pub handler: String,
    /// What `RfAction.payload` holds: "none" or a property kind ("string").
    pub payload: String,
    pub doc: String,
}

#[derive(Debug, Clone)]
pub struct Prop {
    pub name: String,
    pub kind: String,
    pub enum_values: Vec<String>,
    pub default: String,
    pub flags: Vec<String>,
    /// The group the property belongs to in tools (set by a `category` line before it). May be empty.
    pub category: String,
    pub doc: String,
}

/// A C type: optional leading const, a base name, and pointer depth.
/// `const char**` = { is_const: true, base: "char", ptr: 2 } (pointer to pointer to const char).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CType {
    pub is_const: bool,
    pub base: String,
    pub ptr: u8,
}

impl CType {
    pub fn parse(s: &str) -> CType {
        let s = s.trim();
        let (is_const, rest) = match s.strip_prefix("const ") {
            Some(r) => (true, r.trim()),
            None => (false, s),
        };
        let ptr = rest.chars().filter(|&c| c == '*').count() as u8;
        let base = rest.trim_end_matches('*').trim().to_string();
        CType { is_const, base, ptr }
    }
    pub fn c(&self) -> String {
        format!("{}{}{}", if self.is_const { "const " } else { "" }, self.base, "*".repeat(self.ptr as usize))
    }
    pub fn is_void(&self) -> bool {
        self.base == "void" && self.ptr == 0
    }
}

/// Enum values from here up are reserved for extensions (Vulkan style:
/// extension `n` uses `EXTENSION_ENUM_BASE + (n - 1) * 1000 + i`).
pub const EXTENSION_ENUM_BASE: i64 = 1_000_000_000;

pub const PRIMITIVES: &[&str] = &[
    "void", "char", "float", "double", "size_t", "int8_t", "uint8_t", "int16_t", "uint16_t", "int32_t", "uint32_t",
    "int64_t", "uint64_t",
];

/// Split a line into tokens; "quoted strings" are single tokens (quotes kept to mark them).
fn tokenize(line: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            let mut s = String::from("\"");
            loop {
                match chars.next() {
                    Some('"') => break,
                    Some('\\') => {
                        if let Some(n) = chars.next() {
                            s.push(n)
                        }
                    }
                    Some(ch) => s.push(ch),
                    None => return Err("unterminated string".into()),
                }
            }
            out.push(s);
        } else if c == '#' && (out.is_empty() || line[line.len() - chars.clone().count()..].chars().nth(1).is_none_or(char::is_whitespace)) {
            // a comment: '#' at line start or followed by whitespace ("#fff" is a color token)
            break;
        } else {
            let mut s = String::new();
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() {
                    break;
                }
                s.push(ch);
                chars.next();
            }
            out.push(s);
        }
    }
    Ok(out)
}

fn is_quoted(t: &str) -> bool {
    t.starts_with('"')
}
fn unq(t: &str) -> String {
    t.strip_prefix('"').unwrap_or(t).to_string()
}

/// Splits off a trailing quoted doc string if there are more than `min` tokens.
fn take_doc(toks: &mut Vec<String>, min: usize) -> String {
    if toks.len() > min && toks.last().is_some_and(|t| is_quoted(t)) {
        unq(&toks.pop().unwrap())
    } else {
        String::new()
    }
}

/// Join tokens forming a C type and a trailing identifier: ["const", "char*", "name"].
fn split_type_name(toks: &[String]) -> Result<(CType, String, Option<u32>), String> {
    if toks.len() < 2 {
        return Err("expected <type> <name>".into());
    }
    let name_tok = &toks[toks.len() - 1];
    let ty = CType::parse(&toks[..toks.len() - 1].join(" "));
    let (name, array) = match name_tok.find('[') {
        Some(i) => {
            let n: u32 = name_tok[i + 1..].trim_end_matches(']').parse().map_err(|_| "bad array size")?;
            (name_tok[..i].to_string(), Some(n))
        }
        None => (name_tok.clone(), None),
    };
    Ok((ty, name, array))
}

pub fn parse(text: &str) -> Result<Spec, String> {
    let mut spec = Spec { name: String::new(), version: (0, 0, 0), items: Vec::new() };
    let mut open: Option<Item> = None;
    // the `category` line in effect inside a `type` block
    let mut category = String::new();

    for (i, raw) in text.lines().enumerate() {
        let ln = i + 1;
        let err = |m: String| format!("{ln}: {m}");
        let mut t = tokenize(raw).map_err(err)?;
        if t.is_empty() {
            continue;
        }
        let kw = t[0].clone();

        if kw == "end" {
            let item = open.take().ok_or_else(|| err("'end' without block".into()))?;
            spec.items.push(item);
            continue;
        }

        if let Some(item) = open.as_mut() {
            match item {
                Item::Enum(e) => {
                    let doc = take_doc(&mut t, 2);
                    if t.len() != 2 {
                        return Err(err("expected <NAME> <value> \"doc\"".into()));
                    }
                    let v = parse_int(&t[1]).ok_or_else(|| err(format!("bad integer {}", t[1])))?;
                    e.values.push((t[0].clone(), v, doc));
                }
                Item::Struct(s) => {
                    let doc = take_doc(&mut t, 2);
                    let (mut len, mut nullable) = (None, false);
                    while let Some(last) = t.last() {
                        if let Some(l) = last.strip_prefix("len=") {
                            len = Some(l.to_string());
                        } else if last == "nullable" {
                            nullable = true;
                        } else {
                            break;
                        }
                        t.pop();
                    }
                    let (ty, name, array) = split_type_name(&t).map_err(err)?;
                    s.fields.push(Field { ty, name, array, len, nullable, doc });
                }
                Item::Fn(f) | Item::Callback(f) => {
                    let doc = take_doc(&mut t, 3);
                    let dir = match t[0].as_str() {
                        "in" => Dir::In,
                        "out" => Dir::Out,
                        "inout" => Dir::InOut,
                        o => return Err(err(format!("expected in/out/inout, got {o}"))),
                    };
                    let mut rest: Vec<String> = t[1..].to_vec();
                    let (mut len, mut optional, mut nullable, mut life, mut destroy) = (None, false, false, None, None);
                    while let Some(last) = rest.last() {
                        if let Some(l) = last.strip_prefix("len=") {
                            len = Some(l.to_string());
                        } else if last == "optional" {
                            optional = true;
                        } else if last == "nullable" {
                            nullable = true;
                        } else if let Some(l) = last.strip_prefix("life=") {
                            let known = Life::ALL.iter().find(|(n, _)| *n == l).map(|(_, v)| *v);
                            life = Some(known.ok_or_else(|| err(format!("unknown life={l} (next|callback|change|context|static|borrowed)")))?);
                        } else if let Some(d) = last.strip_prefix("destroy=") {
                            destroy = Some(d.to_string());
                        } else {
                            break;
                        }
                        rest.pop();
                    }
                    let (ty, name, _) = split_type_name(&rest).map_err(err)?;
                    f.params.push(Param { dir, ty, name, len, optional, nullable, life, destroy, doc });
                }
                Item::Type(nt) => {
                    if t[0] == "event" {
                        // event <name> handler=<prop> payload=<kind> "doc"
                        let doc = take_doc(&mut t, 2);
                        let (mut handler, mut payload) = (None, None);
                        for extra in &t[2..] {
                            if let Some(h) = extra.strip_prefix("handler=") {
                                handler = Some(h.to_string());
                            } else if let Some(k) = extra.strip_prefix("payload=") {
                                payload = Some(k.to_string());
                            } else {
                                return Err(err(format!("unexpected token {extra}")));
                            }
                        }
                        let (Some(name), Some(handler)) = (t.get(1), handler) else {
                            return Err(err("expected event <name> handler=<prop> [payload=<kind>]".into()));
                        };
                        nt.events.push(Event { name: name.clone(), handler, payload: payload.unwrap_or_else(|| "none".into()), doc });
                        continue;
                    }
                    if t[0] == "category" && t.len() == 2 {
                        category = unq(&t[1]);
                        continue;
                    }
                    if t[0] != "prop" {
                        return Err(err("expected 'prop'".into()));
                    }
                    let doc = take_doc(&mut t, 4);
                    if t.len() < 4 {
                        return Err(err("expected prop <name> <kind> <default> [flags=..]".into()));
                    }
                    let name = t[1].clone();
                    let (kind, enum_values) = if let Some(inner) = t[2].strip_prefix("enum(") {
                        let inner = inner.trim_end_matches(')');
                        ("enum".to_string(), inner.split('|').map(str::to_string).collect())
                    } else {
                        (t[2].clone(), Vec::new())
                    };
                    let default = unq(&t[3]);
                    let mut flags = Vec::new();
                    for extra in &t[4..] {
                        if let Some(f) = extra.strip_prefix("flags=") {
                            flags.extend(f.split(',').filter(|s| !s.is_empty()).map(str::to_string));
                        } else {
                            return Err(err(format!("unexpected token {extra}")));
                        }
                    }
                    nt.props.push(Prop { name, kind, enum_values, default, flags, category: category.clone(), doc });
                }
                _ => unreachable!(),
            }
            continue;
        }

        match kw.as_str() {
            "api" => {
                if t.len() != 3 {
                    return Err(err("expected api <name> <version>".into()));
                }
                spec.name = t[1].clone();
                let v: Vec<u32> = t[2].split('.').filter_map(|p| p.parse().ok()).collect();
                if v.len() != 3 {
                    return Err(err("version must be major.minor.patch".into()));
                }
                spec.version = (v[0], v[1], v[2]);
            }
            "typedef" => {
                let doc = take_doc(&mut t, 3);
                if t.len() < 3 {
                    return Err(err("expected typedef <Name> <c-type>".into()));
                }
                spec.items.push(Item::Typedef { name: t[1].clone(), ty: CType::parse(&t[2..].join(" ")), doc });
            }
            "handle" => {
                let doc = take_doc(&mut t, 3);
                if t.len() < 3 {
                    return Err(err("expected handle <Name> dispatchable|u64 own=caller|callback|weak [destroy=<fn>]".into()));
                }
                let dispatchable = match t[2].as_str() {
                    "dispatchable" => true,
                    "u64" => false,
                    o => return Err(err(format!("unknown handle kind {o}"))),
                };
                let (mut own, mut destroy) = (None, None);
                for extra in &t[3..] {
                    match extra.split_once('=') {
                        Some(("own", "caller")) => own = Some(Own::Caller),
                        Some(("own", "callback")) => own = Some(Own::Callback),
                        Some(("own", "weak")) => own = Some(Own::Weak),
                        Some(("destroy", f)) => destroy = Some(f.to_string()),
                        _ => return Err(err(format!("unexpected token {extra} (own=caller|callback|weak, destroy=<fn>)"))),
                    }
                }
                let Some(own) = own else {
                    return Err(err(format!(
                        "handle {}: say who frees it: own=caller destroy=<fn> (the caller frees it), own=callback (lent to a callback) or own=weak (a generational id)",
                        t[1]
                    )));
                };
                spec.items.push(Item::Handle(Handle { name: t[1].clone(), dispatchable, own, destroy, doc }));
            }
            "enum" | "flags" => {
                let doc = take_doc(&mut t, 3);
                if t.len() != 3 {
                    return Err(err(format!("expected {kw} <Name> <int-type>")));
                }
                open = Some(Item::Enum(Enum {
                    name: t[1].clone(),
                    ty: t[2].clone(),
                    doc,
                    is_flags: kw == "flags",
                    values: Vec::new(),
                }));
            }
            "struct" => {
                let doc = take_doc(&mut t, 2);
                let (mut stype, mut feature) = (None, None);
                for extra in &t[2..] {
                    match extra.split_once('=') {
                        Some(("stype", v)) => stype = Some(v.to_string()),
                        Some(("feature", v)) => feature = Some(v.to_string()),
                        _ => return Err(err(format!("unexpected token {extra}"))),
                    }
                }
                open = Some(Item::Struct(Struct { name: t[1].clone(), stype, feature, doc, fields: Vec::new() }));
            }
            "fn" => {
                let doc = take_doc(&mut t, 4);
                // fn <name> -> <ret...> thread=x
                let arrow = t.iter().position(|s| s == "->").ok_or_else(|| err("expected ->".into()))?;
                let thread_pos = t.iter().position(|s| s.starts_with("thread=")).ok_or_else(|| err("missing thread=".into()))?;
                let (ret, ret_nullable) = parse_ret(&t[arrow + 1..thread_pos]);
                let thread = t[thread_pos]["thread=".len()..].to_string();
                let (mut read, mut feature, mut empty) = (false, None, false);
                let (mut channel, mut done, mut fail, mut key) = (None, None, None, None);
                let (mut group, mut alias, mut also) = (None, None, None);
                for extra in &t[thread_pos + 1..] {
                    match extra.split_once('=') {
                        Some(("group", v)) => group = Some(v.to_string()),
                        Some(("as", v)) => alias = Some(v.to_string()),
                        Some(("also", v)) => also = Some(v.to_string()),
                        None if extra == "read" => read = true,
                        None if extra == "empty" => empty = true,
                        Some(("feature", v)) => feature = Some(v.to_string()),
                        Some(("async", "app-event")) => channel = Some(Channel::AppEvent),
                        Some(("async", "action")) => channel = Some(Channel::Action),
                        Some(("async", "callback")) => channel = Some(Channel::Callback),
                        Some(("done", v)) => done = Some(v.to_string()),
                        Some(("fail", v)) => fail = Some(v.to_string()),
                        Some(("key", v)) => key = Some(v.to_string()),
                        _ => return Err(err(format!("unexpected token {extra}"))),
                    }
                }
                if feature.is_some() && ret.c() != "RfResult" {
                    return Err(err("a function with feature= must return RfResult (its stub returns RF_ERROR_FEATURE_NOT_PRESENT)".into()));
                }
                let asyncop = match (channel, key) {
                    (None, None) if done.is_none() && fail.is_none() => None,
                    (Some(channel), Some(key)) => {
                        let (key_param, key_field) = key.split_once(':').ok_or_else(|| err(format!("key={key}: write key=<param>:<event field>")))?;
                        Some(Async { channel, done, fail, key_param: key_param.into(), key_field: key_field.into() })
                    }
                    _ => return Err(err("an async function says async=app-event|action|callback, key=<param>:<event field>, and done=<event> and/or fail=<event>".into())),
                };
                open = Some(Item::Fn(Func { name: t[1].clone(), ret, thread, read, feature, empty, ret_nullable, asyncop, reenter: None, group, alias, also, doc, params: Vec::new() }));
            }
            "callback" => {
                let doc = take_doc(&mut t, 4);
                // callback <Name> -> <ret...> thread=owner|any|worker reenter=all|limited|none
                if t.get(2).map(String::as_str) != Some("->") || t.len() < 4 {
                    return Err(err("expected callback <Name> -> <c-type> thread=owner|any|worker reenter=all|limited|none".into()));
                }
                let end = t.iter().position(|s| s.contains('=')).unwrap_or(t.len());
                let (ret, ret_nullable) = parse_ret(&t[3..end]);
                let (mut thread, mut reenter) = (None, None);
                for extra in &t[end..] {
                    match extra.split_once('=') {
                        Some(("thread", v)) => thread = Some(v.to_string()),
                        Some(("reenter", "all")) => reenter = Some(Reenter::All),
                        Some(("reenter", "limited")) => reenter = Some(Reenter::Limited),
                        Some(("reenter", "none")) => reenter = Some(Reenter::None),
                        _ => return Err(err(format!("unexpected token {extra}"))),
                    }
                }
                let Some(thread) = thread else {
                    return Err(err(format!("callback {}: say on which thread it is called: thread=owner|any|worker", t[1])));
                };
                let Some(reenter) = reenter else {
                    return Err(err(format!("callback {}: say if it may call the library: reenter=all|limited|none", t[1])));
                };
                open = Some(Item::Callback(Func {
                    name: t[1].clone(),
                    ret,
                    thread,
                    read: false,
                    feature: None,
                    empty: false,
                    ret_nullable,
                    asyncop: None,
                    reenter: Some(reenter),
                    group: None,
                    alias: None,
                    also: None,
                    doc,
                    params: Vec::new(),
                }));
            }
            "group" => {
                let doc = take_doc(&mut t, 2);
                if t.len() < 2 {
                    return Err(err("expected group <path> [handle=<Handle>] [words=<Word>,...] \"doc\"".into()));
                }
                let (mut handle, mut words) = (None, Vec::new());
                for extra in &t[2..] {
                    match extra.split_once('=') {
                        Some(("handle", v)) => handle = Some(v.to_string()),
                        Some(("words", v)) => words = v.split(',').filter(|w| !w.is_empty()).map(str::to_string).collect(),
                        _ => return Err(err(format!("unexpected token {extra} (handle=<Handle>, words=<Word>,...)"))),
                    }
                }
                spec.items.push(Item::Group(Group { path: t[1].clone(), handle, words, doc }));
            }
            "type" => {
                let doc = take_doc(&mut t, 2);
                let base = if t.len() >= 4 && t[2] == ":" { Some(t[3].clone()) } else { None };
                category.clear();
                open = Some(Item::Type(NodeType { name: t[1].clone(), base, doc, props: Vec::new(), events: Vec::new() }));
            }
            o => return Err(err(format!("unknown keyword {o}"))),
        }
    }
    if open.is_some() {
        return Err("unterminated block at end of file".into());
    }
    Ok(spec)
}

/// A return type with an optional `nullable` / `nonnull` mark after it.
fn parse_ret(toks: &[String]) -> (CType, Option<bool>) {
    let mut toks = toks.to_vec();
    let mark = match toks.last().map(String::as_str) {
        Some("nullable") => Some(true),
        Some("nonnull") => Some(false),
        _ => None,
    };
    if mark.is_some() {
        toks.pop();
    }
    (CType::parse(&toks.join(" ")), mark)
}

fn parse_int(s: &str) -> Option<i64> {
    if let Some(h) = s.strip_prefix("0x") {
        i64::from_str_radix(h, 16).ok()
    } else {
        s.parse().ok()
    }
}

/// Binding rules: every language must be able to bind the result.
pub fn validate(spec: &Spec) -> Result<(), String> {
    let mut known: HashSet<String> = PRIMITIVES.iter().map(|s| s.to_string()).collect();
    let mut structs: HashSet<String> = HashSet::new();
    let mut callbacks: HashSet<String> = HashSet::new();
    let mut enum_values: HashSet<String> = HashSet::new();
    let mut names: HashMap<String, ()> = HashMap::new();
    // node type -> its property names, inherited ones included
    let mut node_types: HashMap<String, HashSet<String>> = HashMap::new();

    let mut def = |n: &str| -> Result<(), String> {
        if names.insert(n.to_string(), ()).is_some() {
            return Err(format!(" duplicate definition {n}"));
        }
        Ok(())
    };

    for item in &spec.items {
        match item {
            // checked with the functions in marks.rs
            Item::Group(_) => {}
            Item::Typedef { name, ty, .. } => {
                def(name)?;
                if ty.ptr > 0 || !PRIMITIVES.contains(&ty.base.as_str()) {
                    return Err(format!(" typedef {name}: only plain integer/float typedefs are allowed"));
                }
                known.insert(name.clone());
            }
            Item::Handle(h) => {
                def(&h.name)?;
                known.insert(h.name.clone());
            }
            Item::Enum(e) => {
                def(&e.name)?;
                let ok = if e.is_flags { e.ty == "uint32_t" } else { e.ty == "int32_t" };
                if !ok {
                    return Err(format!(" {}: enums must be int32_t, flags uint32_t", e.name));
                }
                for (v, n, _) in &e.values {
                    if !enum_values.insert(v.clone()) {
                        return Err(format!(" duplicate enum value {v}"));
                    }
                    if *n < i32::MIN as i64 || *n > u32::MAX as i64 {
                        return Err(format!(" {v}: does not fit 32 bits"));
                    }
                    // the range from EXTENSION_ENUM_BASE up is kept for extensions
                    if !e.is_flags && *n >= EXTENSION_ENUM_BASE {
                        return Err(format!(" {v}: values from {EXTENSION_ENUM_BASE} up are reserved for extensions"));
                    }
                }
                known.insert(e.name.clone());
            }
            Item::Struct(s) => {
                def(&s.name)?;
                for f in &s.fields {
                    if !known.contains(&f.ty.base) {
                        return Err(format!(" {}.{}: unknown type {}", s.name, f.name, f.ty.base));
                    }
                    if f.ty.base == "void" && f.ty.ptr == 0 {
                        return Err(format!(" {}.{}: void field", s.name, f.name));
                    }
                }
                // a string field is followed by its length (`name` + `nameLength`), so
                // generators can pair them without reading docs; NUL-terminated text says so
                for (i, f) in s.fields.iter().enumerate() {
                    if f.ty.base == "char" && f.ty.ptr == 1 && !f.doc.contains("NUL terminated") {
                        let want = format!("{}Length", f.name);
                        if s.fields.get(i + 1).is_none_or(|n| n.name != want || n.ty.base != "size_t") {
                            return Err(format!(" {}.{}: a string field is followed by size_t {want} (or its doc says NUL terminated)", s.name, f.name));
                        }
                    }
                }
                for f in &s.fields {
                    if let Some(l) = &f.len
                        && (f.ty.ptr == 0 || !s.fields.iter().any(|g| &g.name == l)) {
                            return Err(format!(" {}.{}: len= needs a pointer field and an existing count field", s.name, f.name));
                        }
                }
                if let Some(st) = &s.stype {
                    if !enum_values.contains(st) {
                        return Err(format!(" {}: unknown stype {st}", s.name));
                    }
                    let f0 = s.fields.first().map(|f| (f.name.as_str(), f.ty.base.as_str()));
                    let f1 = s.fields.get(1).map(|f| (f.name.as_str(), f.ty.c()));
                    if f0 != Some(("sType", "RfStructureType")) || f1 != Some(("pNext", "const void*".to_string())) {
                        return Err(format!(" {}: extensible structs start with sType, pNext", s.name));
                    }
                }
                known.insert(s.name.clone());
                structs.insert(s.name.clone());
            }
            Item::Fn(f) | Item::Callback(f) => {
                def(&f.name)?;
                let callback = matches!(item, Item::Callback(_));
                if !callback && !["free", "any", "owner"].contains(&f.thread.as_str()) {
                    return Err(format!(" {}: thread must be free|any|owner", f.name));
                }
                if callback && !["owner", "any", "worker"].contains(&f.thread.as_str()) {
                    return Err(format!(" {}: a callback's thread must be owner|any|worker", f.name));
                }
                if f.read && f.thread == "any" {
                    return Err(format!(" {}: a read is never queued: thread must be free or owner", f.name));
                }
                if !known.contains(&f.ret.base) || (f.ret.ptr == 0 && structs.contains(&f.ret.base)) {
                    return Err(format!(" {}: return type must be a scalar, handle or void", f.name));
                }
                let pnames: HashSet<&str> = f.params.iter().map(|p| p.name.as_str()).collect();
                for p in &f.params {
                    if !known.contains(&p.ty.base) {
                        return Err(format!(" {}({}): unknown type {}", f.name, p.name, p.ty.base));
                    }
                    if p.ty.ptr == 0 && structs.contains(&p.ty.base) {
                        return Err(format!(" {}({}): structs are passed by pointer", f.name, p.name));
                    }
                    if p.dir != Dir::In && p.ty.ptr == 0 {
                        return Err(format!(" {}({}): out parameters must be pointers", f.name, p.name));
                    }
                    // len= names the count parameter, or gives a fixed count (`len=6`)
                    if let Some(l) = &p.len
                        && !pnames.contains(l.as_str())
                        && l.parse::<u32>().is_err() {
                            return Err(format!(" {}({}): len refers to unknown parameter {l}", f.name, p.name));
                        }
                    if p.ty.base == "char" && p.ty.ptr == 1 && p.dir == Dir::In && p.len.is_none() {
                        return Err(format!(" {}({}): strings are pointer + length (add len=)", f.name, p.name));
                    }
                    // a returned string names its length too
                    if p.ty.base == "char" && p.ty.ptr == 2 && p.dir == Dir::Out && p.len.is_none() {
                        return Err(format!(" {}({}): a returned string names its length (add len=)", f.name, p.name));
                    }
                }
                // a callback parameter is followed by the user data it gets back (or
                // shares the one of an earlier callback), so a binding can route the
                // call to a closure of its language
                if !callback {
                    let user_data = |p: &Param| p.ty.base == "void" && p.ty.ptr == 1 && p.name.to_lowercase().ends_with("userdata");
                    for (i, p) in f.params.iter().enumerate() {
                        let is_callback = callbacks.contains(&p.ty.base) && p.ty.ptr == 0;
                        if is_callback && !f.params.get(i + 1).is_some_and(user_data) && !f.params[..i].iter().any(user_data) {
                            return Err(format!(" {}({}): a callback is followed by its void* userData", f.name, p.name));
                        }
                    }
                }
                if callback {
                    // usable as a struct field from here on
                    known.insert(f.name.clone());
                    callbacks.insert(f.name.clone());
                }
            }
            Item::Type(t) => {
                if node_types.contains_key(&t.name) {
                    return Err(format!(" duplicate node type {}", t.name));
                }
                let mut props: HashSet<String> = match &t.base {
                    Some(b) => node_types.get(b).ok_or_else(|| format!(" type {}: base {b} must be defined first", t.name))?.clone(),
                    None => HashSet::new(),
                };
                props.extend(t.props.iter().map(|p| p.name.clone()));
                for e in &t.events {
                    if !props.contains(&e.handler) {
                        return Err(format!(" {} event {}: handler {} is not a property of the type", t.name, e.name, e.handler));
                    }
                    if e.payload != "none" && !["bool", "int", "float", "string", "color", "length", "edges"].contains(&e.payload.as_str()) {
                        return Err(format!(" {} event {}: unknown payload kind {}", t.name, e.name, e.payload));
                    }
                }
                node_types.insert(t.name.clone(), props);
                let kinds = ["bool", "int", "float", "string", "color", "length", "edges", "enum"];
                let flag_names = ["layout", "paint", "inherited", "animatable", "read-only"];
                for p in &t.props {
                    if !kinds.contains(&p.kind.as_str()) {
                        return Err(format!(" {}.{}: unknown kind {}", t.name, p.name, p.kind));
                    }
                    if p.kind == "enum" && !p.enum_values.contains(&p.default) {
                        return Err(format!(" {}.{}: default {} is not an allowed value", t.name, p.name, p.default));
                    }
                    for f in &p.flags {
                        if !flag_names.contains(&f.as_str()) {
                            return Err(format!(" {}.{}: unknown flag {f}", t.name, p.name));
                        }
                    }
                }
            }
        }
    }
    validate_features(spec)?;
    crate::marks::validate(spec)
}

/// The `feature=` tags: each one has its bit in RfFeatureFlags (so a
/// binding can ask rfGetFeatures), and a function uses a struct of a
/// feature only when it has that feature too. (main.rs checks that each
/// name is a Cargo feature of rf-capi.)
fn validate_features(spec: &Spec) -> Result<(), String> {
    let tags = spec.funcs().filter_map(|f| f.feature.as_deref().map(|t| (f.name.as_str(), t)));
    let tags = tags.chain(spec.structs().filter_map(|s| s.feature.as_deref().map(|t| (s.name.as_str(), t))));
    for (name, feature) in tags {
        if spec.feature_bit(feature).is_none() {
            return Err(format!(" {name}: feature={feature} has no bit in RfFeatureFlags (a bit whose doc says \"feature {feature}\")"));
        }
    }
    let feature_of = |base: &str| spec.structs().find(|s| s.name == base).and_then(|s| s.feature.as_deref());
    for f in spec.funcs().chain(spec.callbacks()) {
        for p in &f.params {
            if let Some(need) = feature_of(&p.ty.base)
                && f.feature.as_deref() != Some(need)
            {
                return Err(format!(" {}({}): {} belongs to the feature {need}: the function needs feature={need}", f.name, p.name, p.ty.base));
            }
        }
    }
    for s in spec.structs() {
        for field in &s.fields {
            if let Some(need) = feature_of(&field.ty.base)
                && s.feature.as_deref() != Some(need)
            {
                return Err(format!(" {}.{}: {} belongs to the feature {need}: the struct needs feature={need}", s.name, field.name, field.ty.base));
            }
        }
    }
    Ok(())
}

#[allow(dead_code)]
impl Spec {
    pub fn enums(&self) -> impl Iterator<Item = &Enum> {
        self.items.iter().filter_map(|i| if let Item::Enum(e) = i { Some(e) } else { None })
    }
    pub fn structs(&self) -> impl Iterator<Item = &Struct> {
        self.items.iter().filter_map(|i| if let Item::Struct(s) = i { Some(s) } else { None })
    }
    pub fn funcs(&self) -> impl Iterator<Item = &Func> {
        self.items.iter().filter_map(|i| if let Item::Fn(f) = i { Some(f) } else { None })
    }
    pub fn callbacks(&self) -> impl Iterator<Item = &Func> {
        self.items.iter().filter_map(|i| if let Item::Callback(f) = i { Some(f) } else { None })
    }
    pub fn handles(&self) -> impl Iterator<Item = &Handle> {
        self.items.iter().filter_map(|i| if let Item::Handle(h) = i { Some(h) } else { None })
    }
    pub fn handle(&self, name: &str) -> Option<&Handle> {
        self.handles().find(|h| h.name == name)
    }
    pub fn groups(&self) -> impl Iterator<Item = &Group> {
        self.items.iter().filter_map(|i| if let Item::Group(g) = i { Some(g) } else { None })
    }
    pub fn group(&self, path: &str) -> Option<&Group> {
        self.groups().find(|g| g.path == path)
    }
    /// For `async=callback`: the callback type of the key param, the
    /// struct its events come in (its `const X*` param) and the name of
    /// that param.
    pub fn callback_event(&self, f: &Func, a: &Async) -> Option<(&Func, &Struct, &str)> {
        let key = f.params.iter().find(|p| p.name == a.key_param)?;
        let cb = self.callbacks().find(|c| c.name == key.ty.base)?;
        let ev = cb.params.iter().find(|p| p.ty.ptr == 1 && self.struct_(&p.ty.base).is_some())?;
        Some((cb, self.struct_(&ev.ty.base)?, ev.name.as_str()))
    }

    pub fn func(&self, name: &str) -> Option<&Func> {
        self.funcs().find(|f| f.name == name)
    }
    pub fn struct_(&self, name: &str) -> Option<&Struct> {
        self.structs().find(|s| s.name == name)
    }
    pub fn node_types(&self) -> impl Iterator<Item = &NodeType> {
        self.items.iter().filter_map(|i| if let Item::Type(t) = i { Some(t) } else { None })
    }
    pub fn is_flags(&self, name: &str) -> bool {
        self.enums().any(|e| e.is_flags && e.name == name)
    }
    /// The RfFeatureFlags bit of a Cargo feature of rf-capi: the bit whose
    /// doc says "feature \<name>" (`RF_FEATURE_WIDGETS_BIT`, "... (feature
    /// widgets)."). rfGetFeatures sets it when the library has the feature.
    pub fn feature_bit(&self, feature: &str) -> Option<&str> {
        let flags = self.enums().find(|e| e.name == "RfFeatureFlags")?;
        let names = |doc: &str| -> Vec<String> {
            doc.match_indices("feature ").map(|(i, w)| doc[i + w.len()..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect()).collect()
        };
        flags.values.iter().find(|(_, _, doc)| names(doc).iter().any(|n| n == feature)).map(|(n, _, _)| n.as_str())
    }
}

/// `RfPropertyFlags` -> `RfPropertyFlagBits` (Vulkan naming).
pub fn flag_bits_name(flags: &str) -> String {
    match flags.strip_suffix("Flags") {
        Some(stem) => format!("{stem}FlagBits"),
        None => format!("{flags}Bits"),
    }
}
