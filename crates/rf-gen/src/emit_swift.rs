//! Swift emitter: a thin wrapper over the C module (`CRenderFi`, a module
//! map over renderfi.h), made by rules like the C++ one, so it stays
//! complete as the spec grows:
//!
//! - every spec enum becomes a Swift enum (`RfInputType` -> `InputType`,
//!   cases without the shared prefix) with `.c` for the C value; flags
//!   become an `OptionSet`;
//! - the functions are sorted into the objects of the spec's groups, with
//!   the model's method names ([`Model::method`]);
//! - `Context` owns an `RfContext` and has the methods of the group `ui`;
//!   each part of it is a computed property that gives a small struct
//!   holding the context (`ui.styles.set(...)`,
//!   `ui.engine.plugins.load(...)`): no allocation;
//! - `Node` is a node handle with its context: the methods of the group
//!   `node` (`node.set("text", "Hi")`, `node.layout()`) and its parts as
//!   computed properties (`node.tree.addItem(...)`). Every node a method of
//!   the context gives back has its context; `Node(handle)` (from a struct
//!   field) has none, and `ui.node(handle)` adds it;
//! - the functions of a group without a handle are static functions of an
//!   enum of the group's name (`Trace.begin(...)`, `Library.getFeatures()`);
//! - a handle the caller owns (`own=caller destroy=` in the spec: `RfApp`,
//!   `RfWindow`) becomes a class that owns it (`App`, `Window`):
//!   its functions are methods without the class name (`rfSetWindowTitle` ->
//!   `window.setTitle`); `App(name:)`, `app.window(ui, title:)`,
//!   `app.run { ... }` (a closure kept alive with `Unmanaged`) and
//!   `app.nextEvent()` are written by hand;
//! - a negative `RfResult` throws `RenderFiError` with the message of
//!   rfGetLastError;
//! - a string + length becomes a `String`; an array + count an array; a
//!   struct pointer the struct; one out pointer the return value (extensible
//!   structs come with their sType set); a returned string + length a
//!   `String`; the two-call idiom an array;
//! - a callback followed by `void* userData` becomes a Swift closure (kept
//!   alive by the context);
//! - a struct taken by pointer gets its sType set by the wrapper; when all
//!   its fields are plain values, strings, enums, flags or nodes it becomes
//!   a Swift struct without the `Rf` prefix whose init takes every field as
//!   a keyword argument with a default (zero, empty, the 0 case):
//!   `RenderToImageInfo(path: "out.png", width: 560, height: 180)`; a
//!   string is a `String`, copied for the call;
//! - an optional byte array out (`const uint8_t** p` + `size_t* n`)
//!   becomes a returned `[UInt8]` (empty when the function gave none);
//! - a u64 handle the caller owns, freed with the context (`RfOwner`),
//!   comes back as a class that frees it in `deinit` (`Owner`);
//! - a function marked `empty` that gives back a struct returns an optional
//!   (nil for RF_EMPTY); a `nullable` string field is a `String?`;
//! - an `async=` function also gets `nameAsync(...) async throws`, which
//!   waits for the event that answers it (`App.nextEvent` and
//!   `Context.nextAction` hand the events to the waiting calls);
//! - a closure for a callback off the owner thread (`thread=any|worker`)
//!   is `@Sendable`;
//! - a function that does not fit the rules is left out: call the C function.

use crate::model::{FieldShape, Member, Model, Recv, Shape, Ty, group_class};
use crate::spec::{CType, Channel, Dir, Func, Own, Spec, Struct};
use std::fmt::Write;

const KEYWORDS: &[&str] = &[
    "default", "true", "false", "in", "is", "as", "self", "Self", "init", "repeat", "return", "case", "class", "func", "struct", "enum", "protocol",
    "var", "let", "if", "else", "for", "while", "do", "switch", "where", "break", "continue", "import", "static", "public", "private", "internal",
    "extension", "operator", "nil", "super", "throw", "throws", "try", "catch", "guard", "defer", "deinit", "subscript", "typealias", "inout", "Any",
];

fn ident(n: &str) -> String {
    if KEYWORDS.contains(&n) { format!("`{n}`") } else { n.to_string() }
}

/// `POINTER_MOVE` -> `pointerMove`.
fn camel(words: &str) -> String {
    let mut o = String::new();
    for (i, w) in words.split('_').filter(|w| !w.is_empty()).enumerate() {
        let w = w.to_ascii_lowercase();
        if i == 0 {
            o.push_str(&w);
        } else {
            let mut c = w.chars();
            if let Some(f) = c.next() {
                o.push(f.to_ascii_uppercase());
                o.push_str(c.as_str());
            }
        }
    }
    if o.starts_with(|c: char| c.is_ascii_digit()) {
        o.insert(0, '_');
    }
    o
}

/// The Swift name of a spec enum: `RfInputType` -> `InputType` (`Result` would hide Swift's).
fn enum_name(n: &str) -> String {
    match n.strip_prefix("Rf").unwrap_or(n) {
        "Result" => "ResultCode".into(),
        s => s.into(),
    }
}

/// The part all value names share, cut after an underscore, keeping a word for each.
fn shared_prefix(names: &[&str]) -> usize {
    let first = names[0];
    let mut n = first.len();
    for other in names {
        n = n.min(first.bytes().zip(other.bytes()).take_while(|(a, b)| a == b).count());
    }
    loop {
        match first[..n].rfind('_') {
            Some(i) if names.iter().all(|x| x.len() > i + 1) => return i + 1,
            Some(i) => n = i,
            None => return 0,
        }
    }
}

/// The Swift type of a C type as Swift imports it from the header.
fn imported(t: &CType, m: &Model) -> Option<String> {
    let base = match m.ty(&t.base) {
        Ty::Prim(p) => p.swift.to_string(),
        _ => t.base.clone(),
    };
    let dispatchable = m.dispatchable(&t.base);
    Some(match (t.ptr, t.base.as_str()) {
        (0, "void") => return None,
        (0, _) if dispatchable => "OpaquePointer?".into(),
        (0, _) => base,
        (1, "void") => if t.is_const { "UnsafeRawPointer?".into() } else { "UnsafeMutableRawPointer?".into() },
        (1, _) if dispatchable => return None,
        (1, _) => format!("{}<{base}>?", if t.is_const { "UnsafePointer" } else { "UnsafeMutablePointer" }),
        _ => return None,
    })
}

fn is_enum(m: &Model, n: &str) -> bool {
    matches!(m.ty(n), Ty::Enum(_))
}

fn stype_of(m: &Model, n: &str) -> Option<String> {
    m.struct_(n).and_then(|s| s.stype.clone())
}

/// One field of a Swift struct: its name, type, default, and the lines
/// that copy it from the Swift struct `$V` into the C struct `$C` (`$K`
/// makes local names unique). Strings are copied into memory that `defer`
/// frees after the call.
struct SwiftField {
    name: String,
    ty: String,
    default: String,
    doc: String,
    copy: Vec<String>,
}

/// The Swift struct of a C struct with an sType or a string, when every
/// field fits the rules; with the fields (sType left out: the wrapper sets
/// it).
fn swift_struct(m: &Model, s: &Struct) -> Option<(String, Vec<SwiftField>)> {
    let shapes = m.fields(s);
    let string_field = |i: usize| matches!(shapes[i], FieldShape::Str { .. });
    // plain structs (RfRect) stay C structs: their own init is as good
    if s.stype.is_none() && !(0..s.fields.len()).any(string_field) {
        return None;
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.fields.len() {
        let f = &s.fields[i];
        let name = ident(&f.name);
        let raw = f.name.clone();
        let doc = f.doc.replace('\n', " ");
        if f.array.is_some() {
            return None;
        }
        if f.name == "sType" && s.stype.is_some() {
            i += 1;
            continue;
        }
        if string_field(i) && f.nullable {
            // NULL means none: nil
            out.push(SwiftField {
                name: name.clone(),
                ty: "String?".into(),
                default: "nil".into(),
                doc,
                copy: vec![
                    format!("let $K{raw}_ = $V.{name}.map {{ copyString($0) }}"),
                    format!("defer {{ $K{raw}_?.0.deallocate() }}"),
                    format!("$C.{raw} = $K{raw}_.map {{ UnsafePointer($0.0) }}"),
                    format!("$C.{raw}Length = $K{raw}_?.1 ?? 0"),
                ],
            });
            i += 2;
            continue;
        }
        if string_field(i) {
            out.push(SwiftField {
                name: name.clone(),
                ty: "String".into(),
                default: "\"\"".into(),
                doc,
                copy: vec![
                    format!("let $K{raw}_ = copyString($V.{name})"),
                    format!("defer {{ $K{raw}_.0.deallocate() }}"),
                    format!("$C.{raw} = UnsafePointer($K{raw}_.0)"),
                    format!("$C.{raw}Length = $K{raw}_.1"),
                ],
            });
            i += 2;
            continue;
        }
        let t = &f.ty;
        let (ty, default, value) = if t.ptr == 0 && t.base == "RfBool32" {
            ("Bool".to_string(), "false".to_string(), format!("$V.{name} ? 1 : 0"))
        } else if t.ptr == 0 && t.base == "RfNode" {
            ("Node".into(), "Node.null".into(), format!("$V.{name}.handle"))
        } else if t.ptr == 0 && is_enum(m, &t.base) {
            let Ty::Enum(e) = m.ty(&t.base) else { return None };
            let (n, _, _) = e.values.iter().find(|(_, v, _)| *v == 0)?;
            let names: Vec<&str> = e.values.iter().map(|(n, _, _)| n.as_str()).collect();
            let case = ident(&camel(&n[shared_prefix(&names)..]));
            (enum_name(&t.base), format!(".{case}"), format!("$V.{name}.c"))
        } else if t.ptr == 0 && matches!(m.ty(&t.base), Ty::Flags(_)) {
            (enum_name(&t.base), "[]".into(), format!("$V.{name}.rawValue"))
        } else if t.ptr == 1 && t.base == "void" && t.is_const {
            ("UnsafeRawPointer?".into(), "nil".into(), format!("$V.{name}"))
        } else if t.ptr == 0 && !matches!(m.ty(&t.base), Ty::Callback(_) | Ty::Struct(_)) {
            let ty = imported(t, m)?;
            let default = if ty.ends_with('?') { "nil" } else { "0" };
            (ty, default.to_string(), format!("$V.{name}"))
        } else {
            return None;
        };
        out.push(SwiftField { name, ty, default, doc, copy: vec![format!("$C.{raw} = {value}")] });
        i += 1;
    }
    Some((s.name.strip_prefix("Rf").unwrap_or(&s.name).to_string(), out))
}

/// The Swift structs of the C structs that functions take by pointer.
fn emit_structs(o: &mut String, m: &Model) {
    for s in m.spec.structs() {
        let taken = m.spec.funcs().any(|f| f.params.iter().any(|p| p.dir == Dir::In && p.ty.base == s.name && p.ty.ptr == 1 && p.ty.is_const && p.len.is_none()));
        let Some((name, fields)) = taken.then(|| swift_struct(m, s)).flatten() else { continue };
        let _ = writeln!(o, "/// {} (the Swift form of {}: sType is set by the functions that take it)\npublic struct {name} {{", s.doc.replace('\n', " "), s.name);
        for f in &fields {
            if !f.doc.is_empty() {
                let _ = writeln!(o, "    /// {}", f.doc);
            }
            let _ = writeln!(o, "    public var {}: {}", f.name, f.ty);
        }
        let params: Vec<String> = fields.iter().map(|f| format!("{}: {} = {}", f.name, f.ty, f.default)).collect();
        let _ = writeln!(o, "\n    public init({}) {{", params.join(", "));
        for f in &fields {
            let _ = writeln!(o, "        self.{0} = {0}", f.name);
        }
        o.push_str("    }\n}\n\n");
    }
}

/// How one wrapped parameter is declared and passed.
#[derive(Default)]
struct Arg {
    /// The Swift parameter, if the caller gives one.
    decl: Option<String>,
    /// Lines before the call.
    pre: Vec<String>,
    /// The C arguments.
    pass: Vec<String>,
    /// The value returned (only one per function).
    ret: Option<(String, String)>,
    /// For the two-call idiom: the first call's arguments.
    first_pass: Option<Vec<String>>,
    /// Lines after the call.
    post: Vec<String>,
}

/// The wrapper of a function by the rules, or None when it does not fit.
fn wrap(m: &Model, f: &Func, skip: usize, ui: bool) -> Option<Vec<Arg>> {
    let all = m.args(f);
    let ps = &all[skip..];
    // a node given back has the context when there is one
    let node = |v: &str| if ui { format!("Node({v}, ui)") } else { format!("Node({v})") };
    let callbacks = if ui { "ui.callbacks" } else { "callbacks" };
    let mut args = Vec::new();
    let mut i = 0;
    // in arrays: count name -> the array argument
    let mut arrays: Vec<(String, String)> = Vec::new();
    while i < ps.len() {
        let (p, shape) = (ps[i].p, ps[i].shape);
        let next = ps.get(i + 1).map(|a| a.p);
        let name = ident(&p.name);
        let local = format!("{}_", p.name);
        let mut a = Arg::default();
        match shape {
            // string in
            Shape::StrIn { .. } => {
                a.decl = Some(format!("_ {name}: String"));
                a.pre.push(format!("let {local} = Array({name}.utf8CString)"));
                a.pass = vec![local.clone(), format!("{local}.count - 1")];
                args.push(a);
                i += 2;
                continue;
            }
            // array in with its count, right after it
            Shape::ArrayIn { count, .. } if p.ty.is_const && p.ty.base != "void" => {
                let crate::model::Count::Param(c) = count else { return None };
                let elem = imported(&CType { is_const: false, base: p.ty.base.clone(), ptr: 0 }, m)?;
                a.decl = Some(format!("_ {name}: [{elem}]"));
                let n = if c.ty.base == "size_t" { format!("{name}.count") } else { format!("{}(truncatingIfNeeded: {name}.count)", imported(&c.ty, m)?) };
                a.pass = vec![name.clone()];
                arrays.push((c.name.clone(), name.clone()));
                args.push(a);
                // the count argument in its place
                args.push(Arg { pass: vec![n], ..Default::default() });
                if next.map(|x| &x.name) != Some(&c.name) {
                    return None;
                }
                i += 2;
                continue;
            }
            Shape::StructIn(s) if p.ty.is_const => {
                match swift_struct(m, s) {
                    // the Swift struct, copied into the C struct for the call
                    Some((swift, fields)) => {
                        a.decl = Some(format!("_ {name}: {swift}"));
                        a.pre.push(format!("var {local} = {}()", s.name));
                        for f in &fields {
                            for line in &f.copy {
                                a.pre.push(line.replace("$V", &name).replace("$C", &local).replace("$K", &local));
                            }
                        }
                    }
                    None => {
                        a.decl = Some(format!("_ {name}: {}", p.ty.base));
                        a.pre.push(format!("var {local} = {name}"));
                    }
                }
                if let Some(st) = &s.stype {
                    a.pre.push(format!("{local}.sType = {st}"));
                }
                a.pass = vec![format!("&{local}")];
                args.push(a);
                i += 1;
                continue;
            }
            Shape::ArrayIn { .. } | Shape::PtrIn if p.ty.is_const && p.ty.base != "void" => return None,
            // string out
            Shape::StrOut { .. } => {
                a.pre.push(format!("var {local}: UnsafePointer<CChar>? = nil"));
                a.pre.push(format!("var {local}n = 0"));
                a.pass = vec![format!("&{local}"), format!("&{local}n")];
                a.ret = Some(("String".into(), format!("String(decoding: UnsafeRawBufferPointer(start: {local}, count: {local}n), as: UTF8.self)")));
                args.push(a);
                i += 2;
                continue;
            }
            // optional byte array out: returned as an array
            Shape::BytesOut { .. } if p.optional && p.ty.base == "uint8_t" => {
                a.pre.push(format!("var {local}: UnsafePointer<UInt8>? = nil"));
                a.pre.push(format!("var {local}n = 0"));
                a.pass = vec![format!("&{local}"), format!("&{local}n")];
                a.ret = Some(("[UInt8]".into(), format!("{local} == nil ? [] : Array(UnsafeBufferPointer(start: {local}, count: {local}n))")));
                args.push(a);
                i += 2;
                continue;
            }
            // the two-call idiom: the count, then its array
            Shape::Partner { of } if matches!(all[of].shape, Shape::TwoCall { .. }) => {
                if p.ty.base != "uint32_t" {
                    return None;
                }
                let n = all[of].p;
                let raw = imported(&CType { is_const: false, base: n.ty.base.clone(), ptr: 0 }, m)?;
                a.pre.push(format!("var {local}: UInt32 = 0"));
                a.first_pass = Some(vec![format!("&{local}"), "nil".into()]);
                a.pass = vec![format!("&{local}"), "&buf__".into()];
                a.pre.push(String::new()); // the first call goes here (see emit)
                let init = format!("{raw}()");
                a.post.push(format!("var buf__ = [{raw}](repeating: {init}, count: Int({local}))"));
                let ret = if n.ty.base == "RfNode" { ("[Node]".to_string(), format!("buf__.prefix(Int({local})).map {{ {} }}", node("$0"))) } else { (format!("[{raw}]"), format!("Array(buf__.prefix(Int({local})))")) };
                a.ret = Some(ret);
                args.push(a);
                i += 2;
                continue;
            }
            // an out array sized by an in array's count
            Shape::ArrayOut { count, .. } => {
                let crate::model::Count::Param(c) = count else { return None };
                let arr = arrays.iter().find(|(n, _)| *n == c.name)?.1.clone();
                let raw = imported(&CType { is_const: false, base: p.ty.base.clone(), ptr: 0 }, m)?;
                a.pre.push(format!("var {local} = [{raw}](repeating: {raw}(), count: {arr}.count)"));
                a.pass = vec![format!("&{local}")];
                a.ret = Some(if p.ty.base == "RfNode" { ("[Node]".into(), format!("{local}.map {{ {} }}", node("$0"))) } else { (format!("[{raw}]"), local.clone()) });
                args.push(a);
                i += 1;
                continue;
            }
            _ => {}
        }
        // one out value
        if p.dir == Dir::Out && !p.optional {
            if p.ty.ptr == 2 && p.ty.base == "void" {
                a.pre.push(format!("var {local}: UnsafeMutableRawPointer? = nil"));
                a.pass = vec![format!("&{local}")];
                a.ret = Some(("UnsafeMutableRawPointer?".into(), local.clone()));
                args.push(a);
                i += 1;
                continue;
            }
            if p.ty.ptr != 1 {
                return None;
            }
            let raw = imported(&CType { is_const: false, base: p.ty.base.clone(), ptr: 0 }, m)?;
            if raw.ends_with('?') {
                return None; // handles of callbacks (rfWidgetLayoutText): use the C function
            }
            // a C enum comes into Swift without an empty init: start at 0
            let init = if is_enum(m, &p.ty.base) { format!("{raw}(rawValue: 0)") } else { format!("{raw}()") };
            a.pre.push(format!("var {local} = {init}"));
            if let Some(st) = stype_of(m, &p.ty.base) {
                a.pre.push(format!("{local}.sType = {st}"));
            }
            a.pass = vec![format!("&{local}")];
            a.ret = Some(match owned_id(m, &p.ty.base) {
                // a u64 handle the caller owns: its class frees it
                Some(class) if p.destroy.is_some() && ui => (class.clone(), format!("{class}({local}, context: ui)")),
                _ if p.ty.base == "RfNode" => ("Node".into(), node(&local)),
                _ => (raw, local.clone()),
            });
            args.push(a);
            i += 1;
            continue;
        }
        // a callback with its user data: a closure
        if p.dir == Dir::In && p.ty.ptr == 0 && m.callback(&p.ty.base).is_some() && next.is_some_and(|n| n.ty.base == "void" && n.ty.ptr == 1) {
            let cb = m.callback(&p.ty.base).unwrap();
            if cb.params.first().is_none_or(|u| u.ty.base != "void" || u.ty.ptr != 1) {
                return None;
            }
            let handler = handler_name(&cb.name);
            let names: Vec<String> = (0..cb.params.len() - 1).map(|k| format!("a{k}")).collect();
            a.decl = Some(format!("_ {name}: {handler}?"));
            a.pre.push(format!("let {local}box = {name}.map {{ CallbackBox($0) }}"));
            // the closure's parameters: the user data, then the others (none
            // for a callback that only gets its user data)
            let params = std::iter::once("u".to_string()).chain(names.iter().cloned()).collect::<Vec<_>>().join(", ");
            a.pre.push(format!(
                "let {local}c: {} = {{ {params} in Unmanaged<CallbackBox<{handler}>>.fromOpaque(u!).takeUnretainedValue().fn({}) }}",
                cb.name,
                names.join(", ")
            ));
            a.pass = vec![format!("{local}box == nil ? nil : {local}c"), format!("{local}box.map {{ Unmanaged.passUnretained($0).toOpaque() }}")];
            // a function that makes a thing (an out handle with destroy=)
            // keeps one closure per thing; any other keeps one
            match f.params.iter().find(|p| p.dir == Dir::Out && p.destroy.is_some() && m.receiver(f).is_some()) {
                Some(made) => a.post.push(format!("{callbacks}[\"{}#\\({}_)\"] = {local}box", f.name, made.name)),
                None => a.post.push(format!("{callbacks}[\"{}\"] = {local}box", f.name)),
            }
            args.push(a);
            i += 2;
            continue;
        }
        if p.dir != Dir::In {
            return None;
        }
        // plain values
        if p.ty.base == "RfNode" && p.ty.ptr == 0 {
            a.decl = Some(format!("_ {name}: Node"));
            a.pass = vec![format!("{name}.handle")];
        } else if p.ty.ptr == 0 && is_enum(m, &p.ty.base) {
            a.decl = Some(format!("_ {name}: {}", enum_name(&p.ty.base)));
            a.pass = vec![format!("{name}.c")];
        } else {
            let t = imported(&p.ty, m)?;
            if m.callback(&p.ty.base).is_some() || (p.ty.ptr == 1 && p.ty.base != "void") {
                return None;
            }
            a.decl = Some(format!("_ {name}: {t}"));
            a.pass = vec![name.clone()];
        }
        args.push(a);
        i += 1;
    }
    if args.iter().filter(|a| a.ret.is_some()).count() > 1 {
        return None;
    }
    Some(args)
}

/// The Swift class of a u64 handle the caller owns, freed with the context
/// (`RfOwner` -> `Owner`).
fn owned_id(m: &Model, ty: &str) -> Option<String> {
    let h = m.handle(ty).filter(|h| !h.dispatchable && h.own == Own::Caller)?;
    let destroy = m.spec.func(h.destroy.as_deref()?)?;
    (destroy.params.len() == 2 && destroy.params[0].ty.base == "RfContext").then(|| h.name.strip_prefix("Rf").unwrap_or(&h.name).to_string())
}

fn handler_name(callback: &str) -> String {
    let n = callback.strip_prefix("Rf").unwrap_or(callback);
    format!("{}Handler", n.strip_suffix("Fn").unwrap_or(n))
}

/// How a method passes what it is called on.
struct SwRecv {
    /// The C arguments before the method's own (`ui.handle`, `node.handle`).
    args: Vec<String>,
    /// How many parameters those are.
    skip: usize,
    /// The method reaches the context as `ui` (check, closures, nodes).
    ui: bool,
    /// A first line of the body (`let ui = try owner()`).
    pre: Option<&'static str>,
}

impl SwRecv {
    /// A free function (a static function).
    fn free() -> SwRecv {
        SwRecv { args: vec![], skip: 0, ui: false, pre: None }
    }
    /// A method of a group, from where the class finds the context and the node.
    fn of(member: &Member, ui: &str, node: &str, pre: Option<&'static str>) -> SwRecv {
        let args = match member.recv {
            Recv::Handle if ui.is_empty() => vec!["handle".to_string()],
            Recv::Handle => vec![format!("{ui}.handle")],
            Recv::Node => vec![format!("{ui}.handle"), node.to_string()],
            Recv::NullNode => vec![format!("{ui}.handle"), "0".to_string()],
            Recv::Free | Recv::Create => vec![],
        };
        SwRecv { skip: Model::recv_params(member.recv), args, ui: !ui.is_empty(), pre }
    }
}

/// The channel whose events `f` takes (rfNextAction, rfNextAppEvent): its
/// wrapper gives each event to the calls that wait for one.
fn takes_events(f: &Func) -> Option<Channel> {
    [Channel::AppEvent, Channel::Action].into_iter().find(|c| c.take_fn() == f.name)
}

/// One wrapper method (or a static function, for a free one) named `name`.
fn emit_method(o: &mut String, m: &Model, f: &Func, recv: &SwRecv, name: &str, lead: &str, class: Option<&str>) -> bool {
    let Some(args) = wrap(m, f, recv.skip, recv.ui) else {
        let _ = writeln!(o, "{lead}// {}: not wrapped by the rules, call the C function.", f.name);
        return false;
    };
    let returns_result = f.ret.base == "RfResult" && f.ret.ptr == 0;
    let plain_ret = if returns_result || f.ret.is_void() { None } else { imported(&f.ret, m) };
    let callback_ret = m.callback(&f.ret.base).is_some();
    let ret_without_result = !returns_result && args.iter().any(|a| a.ret.is_some());
    if ret_without_result || callback_ret || (!returns_result && !f.ret.is_void() && plain_ret.as_deref().is_none_or(|t| t.ends_with('?'))) {
        let _ = writeln!(o, "{lead}// {}: not wrapped by the rules, call the C function.", f.name);
        return false;
    }
    let name = ident(name);
    let decls: Vec<String> = args.iter().filter_map(|a| a.decl.clone()).collect();
    // nothing to give back (RF_EMPTY): a struct comes back as nil
    let optional = f.empty && args.iter().any(|a| a.ret.is_some()) && f.params.iter().any(|p| p.dir == Dir::Out && p.len.is_none() && m.struct_(&p.ty.base).is_some());
    let ret = args.iter().find_map(|a| a.ret.clone()).map(|(t, v)| if optional { (format!("{t}?"), v) } else { (t, v) });
    let mut c_args: Vec<String> = recv.args.clone();
    let mut first_args = c_args.clone();
    for a in &args {
        c_args.extend(a.pass.iter().cloned());
        match &a.first_pass {
            Some(fp) => first_args.extend(fp.iter().cloned()),
            None => first_args.extend(a.pass.iter().cloned()),
        }
    }
    let doc = f.doc.replace('\n', " ");
    if !doc.is_empty() {
        let _ = writeln!(o, "{lead}/// {doc}");
    }
    let throws = if returns_result { " throws" } else { "" };
    let ret_ty = match (&ret, &plain_ret, returns_result) {
        (Some((t, _)), _, _) => format!(" -> {t}"),
        (None, Some(t), _) => format!(" -> {t}"),
        (None, None, true) => " -> Int32".into(),
        _ => String::new(),
    };
    // bytes that are empty when written to a file may be ignored
    let discard = if (ret.is_none() || ret.as_ref().is_some_and(|(t, _)| t == "[UInt8]")) && returns_result { "@discardableResult " } else { "" };
    let stat = if recv.args.is_empty() { "static " } else { "" };
    let _ = writeln!(o, "{lead}{discard}public {stat}func {name}({}){throws}{ret_ty} {{", decls.join(", "));
    let body = format!("{lead}    ");
    if let Some(pre) = recv.pre {
        let _ = writeln!(o, "{body}{pre}");
    }
    let check = |call: String| match (recv.ui, recv.args.is_empty()) {
        (true, _) => format!("try ui.check({call}, \"{}\")", f.name),
        (false, false) => format!("try check({call}, \"{}\")", f.name),
        (false, true) => format!("try RenderFi.check(nil, {call}, \"{}\")", f.name),
    };
    for a in &args {
        for l in &a.pre {
            if l.is_empty() {
                // the first call of the two-call idiom
                let _ = writeln!(o, "{body}_ = {}", check(format!("{}({})", f.name, first_args.join(", "))));
            } else {
                let _ = writeln!(o, "{body}{l}");
            }
        }
    }
    for a in &args {
        for l in a.post.iter().filter(|l| l.starts_with("var buf__")) {
            let _ = writeln!(o, "{body}{l}");
        }
    }
    let call = format!("{}({})", f.name, c_args.join(", "));
    if returns_result {
        let _ = writeln!(o, "{body}let res__ = {}", check(call));
    } else if plain_ret.is_some() {
        let _ = writeln!(o, "{body}let val__ = {call}");
    } else {
        let _ = writeln!(o, "{body}{call}");
    }
    for a in &args {
        for l in a.post.iter().filter(|l| !l.starts_with("var buf__")) {
            let _ = writeln!(o, "{body}{l}");
        }
    }
    match (&ret, plain_ret.is_some(), returns_result) {
        (Some((_, v)), _, _) if optional => {
            let _ = writeln!(o, "{body}if res__ == Int32(RF_EMPTY.rawValue) {{ return nil }}");
            if let Some(c) = takes_events(f) {
                let _ = writeln!(o, "{body}{}.feed({v})", pending_of(c, class, recv.ui));
            }
            let _ = writeln!(o, "{body}return {v}");
        }
        (Some((_, v)), _, _) => {
            let _ = writeln!(o, "{body}_ = res__");
            let _ = writeln!(o, "{body}return {v}");
        }
        (None, true, _) => {
            let _ = writeln!(o, "{body}return val__");
        }
        (None, false, true) => {
            let _ = writeln!(o, "{body}return res__");
        }
        _ => {}
    }
    let _ = writeln!(o, "{lead}}}\n");
    if let Some(a) = f.asyncop.as_ref().filter(|a| a.done.is_some() && a.channel != Channel::Callback) {
        emit_async(o, m, f, a, &name, &args, class, lead, recv);
    }
    true
}

/// Where the calls that wait for events of a channel are kept, from inside
/// the class `class` (None: Context).
fn pending_of(c: Channel, class: Option<&str>, ui: bool) -> &'static str {
    match (c, class) {
        (Channel::AppEvent, Some("Window")) => "app.pending",
        _ if ui => "ui.pending",
        _ => "pending",
    }
}

/// `nameAsync(...) async throws -> XAnswer`: the sync wrapper, then a wait
/// for the event that answers it.
#[allow(clippy::too_many_arguments)]
fn emit_async(o: &mut String, m: &Model, f: &Func, a: &crate::spec::Async, name: &str, args: &[Arg], class: Option<&str>, lead: &str, recv: &SwRecv) {
    // app events are read by App, actions by Context
    let fits = match a.channel {
        Channel::AppEvent => matches!(class, Some("App" | "Window")),
        Channel::Action => recv.ui && m.receiver(f).is_some_and(|h| h.name == "RfContext"),
        Channel::Callback => false,
    };
    if !fits {
        return;
    }
    let (event, field, _) = a.channel.event_struct();
    let answer = format!("{}Answer", event.strip_prefix("Rf").unwrap_or(event));
    let decls: Vec<String> = args.iter().filter_map(|x| x.decl.clone()).collect();
    let forward: Vec<String> = decls.iter().map(|d| d.split(':').next().unwrap_or("").trim_start_matches("_ ").to_string()).collect();
    let key_arg = m.args(f).into_iter().find(|x| x.p.name == a.key_param).expect("checked by the spec");
    let key = if key_arg.index == 0 {
        format!("keyBytes({})", recv.args.first().map_or("handle", String::as_str))
    } else if key_arg.p.dir == Dir::Out {
        "keyBytes(r)".to_string()
    } else {
        format!("keyBytes({})", ident(&a.key_param))
    };
    let counted = m.struct_(event).is_some_and(|s| s.fields.iter().any(|x| x.name == format!("{}Length", a.key_field)));
    let kf = &a.key_field;
    let event_key = if counted { format!("keyBytes(String(decoding: UnsafeRawBufferPointer(start: $0.{kf}, count: $0.{kf}Length), as: UTF8.self))") } else { format!("keyBytes($0.{kf})") };
    let value = |v: &str| format!("Int32(truncatingIfNeeded: {v}.rawValue)");
    let done = value(a.done.as_deref().unwrap_or_default());
    let fail = a.fail.as_deref().map_or("-1".to_string(), value);
    let _ = writeln!(o, "{lead}/// {} Waits for the {} event that answers it ({}.{field}).", f.doc.replace('\n', " "), a.done.as_deref().unwrap_or_default(), event);
    let _ = writeln!(o, "{lead}@available(macOS 10.15, iOS 13.0, *)\n{lead}public func {name}Async({}) async throws -> {answer} {{", decls.join(", "));
    let _ = writeln!(o, "{lead}    let r = try {name}({})", forward.join(", "));
    let _ = writeln!(o, "{lead}    _ = r");
    let _ = writeln!(o, "{lead}    return try await {}.wait(done: {done}, fail: {fail}, key: {key}) {{ {event_key} }}", pending_of(a.channel, class, recv.ui));
    let _ = writeln!(o, "{lead}}}\n");
}

pub fn binding(spec: &Spec) -> String {
    let m = &Model::new(spec);
    let (ma, mi, pa) = spec.version;
    let mut o = String::new();
    o.push_str("// RenderFi.swift: generated by rf-gen from spec/renderfi.rfspec. Do not edit.\n");
    o.push_str("// A thin Swift wrapper over the C API (see crates/rf-gen/src/emit_swift.rs for the rules).\n\n");
    o.push_str("@_exported import CRenderFi\n\n");
    let _ = writeln!(o, "/// The version of the header this wrapper was made from (RF_HEADER_VERSION).\npublic let headerVersion: UInt32 = 0x{:08X} // {ma}.{mi}.{pa}\n", (ma << 22) | (mi << 12) | pa);

    // enums and flags
    for e in spec.enums() {
        let names: Vec<&str> = e.values.iter().map(|(n, _, _)| n.as_str()).collect();
        if names.is_empty() {
            continue;
        }
        let cut = shared_prefix(&names);
        let sname = enum_name(&e.name);
        let _ = writeln!(o, "/// {}", e.doc.replace('\n', " "));
        if e.is_flags {
            let _ = writeln!(o, "public struct {sname}: OptionSet {{\n    public let rawValue: UInt32\n    public init(rawValue: UInt32) {{ self.rawValue = rawValue }}");
            for (n, v, _) in &e.values {
                let case = ident(&camel(n[cut..].trim_end_matches("_BIT")));
                let _ = writeln!(o, "    public static let {case} = {sname}(rawValue: {v})");
            }
            o.push_str("}\n\n");
            continue;
        }
        let _ = writeln!(o, "public enum {sname}: Int32 {{");
        let mut seen: Vec<i64> = Vec::new();
        for (n, v, d) in &e.values {
            if seen.contains(v) {
                continue;
            }
            seen.push(*v);
            if !d.is_empty() {
                let _ = writeln!(o, "    /// {}", d.replace('\n', " "));
            }
            let _ = writeln!(o, "    case {} = {v}", ident(&camel(&n[cut..])));
        }
        let _ = writeln!(o, "    /// The C value, for the C functions.\n    public var c: {0} {{ {0}(rawValue: .init(truncatingIfNeeded: rawValue)) }}", e.name);
        let _ = writeln!(o, "    /// The Swift value of a C value; nil for a value this version does not know.\n    public init?(_ c: {}) {{ self.init(rawValue: Int32(truncatingIfNeeded: c.rawValue)) }}\n}}\n", e.name);
    }

    o.push_str(PRELUDE);
    emit_answers(&mut o, m);
    emit_structs(&mut o, m);

    // closures for callbacks
    // (only those a function takes with its userData)
    let with_user_data = |name: &str| spec.funcs().any(|f| f.params.windows(2).any(|w| w[0].ty.base == name && w[0].ty.ptr == 0 && w[1].ty.base == "void" && w[1].ty.ptr == 1));
    for cb in spec.callbacks() {
        if with_user_data(&cb.name) && cb.params.first().is_some_and(|u| u.ty.base == "void" && u.ty.ptr == 1) {
            let ps: Option<Vec<String>> = cb.params[1..].iter().map(|p| imported(&p.ty, m)).collect();
            let ret = if cb.ret.is_void() { Some("Void".to_string()) } else { imported(&cb.ret, m) };
            if let (Some(ps), Some(ret)) = (ps, ret) {
                // a closure called off the owner thread must be safe to send there
                let sendable = if cb.thread == "owner" { "" } else { "@Sendable " };
                let _ = writeln!(o, "/// {}\npublic typealias {} = {sendable}({}) -> {ret}\n", crate::emit_c::callback_doc(cb).replace('\n', " "), handler_name(&cb.name), ps.join(", "));
            }
        }
    }

    o.push_str("/// One UI runtime (an RfContext). Made on the thread that owns it.\npublic final class Context {\n    public let handle: OpaquePointer\n    /// Closures given to the C API, kept alive while it may call them.\n    var callbacks: [String: AnyObject] = [:]\n");
    if m.async_fns().any(|(_, a)| a.channel == Channel::Action && a.done.is_some()) {
        o.push_str("    /// Calls whose answer comes as an action (`...Async`); nextAction() gives them their answers.\n    let pending = Pending<RfAction>()\n");
    }
    o.push('\n');
    o.push_str("    public init(workerThreads: UInt32 = 0, loadDefaultFonts: Bool = true) throws {\n        var ci = RfContextCreateInfo()\n        ci.sType = RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO\n        ci.apiVersion = headerVersion\n        ci.workerThreads = workerThreads\n        ci.loadDefaultFonts = loadDefaultFonts ? 1 : 0\n        var h: OpaquePointer? = nil\n        _ = try RenderFi.check(nil, rfCreateContext(&ci, &h), \"rfCreateContext\")\n        handle = h!\n    }\n\n");
    o.push_str("    deinit {\n        rfDestroyContext(handle) // the destroy callback runs here: release the closures after\n        callbacks.removeAll()\n    }\n\n");
    o.push_str("    func check(_ r: RfResult, _ what: String) throws -> Int32 {\n        try RenderFi.check(handle, r, what)\n    }\n\n");
    o.push_str("    /// The context itself: the methods of the context and of its parts reach it by this name.\n    var ui: Context { self }\n\n");
    if spec.group("node").is_some() {
        o.push_str("    /// The node of a handle (from an action, an event or a struct field), with this context.\n    public func node(_ handle: RfNode) -> Node { Node(handle, self) }\n\n");
    }
    for member in m.members("ui") {
        if member.f.name != "rfCreateContext" && member.f.name != "rfDestroyContext" {
            emit_method(&mut o, m, member.f, &SwRecv::of(&member, "ui", "", None), &member.name, "    ", None);
        }
    }
    for c in m.children("ui") {
        let _ = writeln!(o, "    /// {}\n    public var {}: {} {{ {}(ui: self) }}\n", c.doc.replace('\n', " "), ident(c.leaf()), group_class(&c.path), group_class(&c.path));
    }
    o.push_str("}\n\n");
    // the parts of the context: structs that hold it
    for g in m.descendants("ui") {
        let class = group_class(&g.path);
        let _ = writeln!(o, "/// {} (`ui.{}`)\npublic struct {class} {{\n    let ui: Context\n", g.doc.replace('\n', " "), &g.path[3..]);
        for member in m.members(&g.path) {
            emit_method(&mut o, m, member.f, &SwRecv::of(&member, "ui", "", None), &member.name, "    ", None);
        }
        for c in m.children(&g.path) {
            let _ = writeln!(o, "    /// {}\n    public var {}: {} {{ {}(ui: ui) }}\n", c.doc.replace('\n', " "), ident(c.leaf()), group_class(&c.path), group_class(&c.path));
        }
        o.push_str("}\n\n");
    }
    // Node and its parts
    if spec.group("node").is_some() {
        o.push_str("extension Node {\n");
        for member in m.members("node") {
            emit_method(&mut o, m, member.f, &SwRecv::of(&member, "ui", "handle", Some("let ui = try owner()")), &member.name, "    ", None);
        }
        for c in m.children("node") {
            let _ = writeln!(o, "    /// {}\n    public var {}: {} {{ {}(node: self) }}\n", c.doc.replace('\n', " "), ident(c.leaf()), group_class(&c.path), group_class(&c.path));
        }
        o.push_str("}\n\n");
        for g in m.descendants("node") {
            let class = group_class(&g.path);
            let _ = writeln!(o, "/// {} (`node.{}`)\npublic struct {class} {{\n    public let node: Node\n", g.doc.replace('\n', " "), &g.path[5..]);
            for member in m.members(&g.path) {
                emit_method(&mut o, m, member.f, &SwRecv::of(&member, "ui", "node.handle", Some("let ui = try node.owner()")), &member.name, "    ", None);
            }
            for c in m.children(&g.path) {
                let _ = writeln!(o, "    public var {}: {} {{ {}(node: node) }}\n", ident(c.leaf()), group_class(&c.path), group_class(&c.path));
            }
            o.push_str("}\n\n");
        }
    }

    // classes for the u64 handles the caller owns (RfOwner): freed with their context
    for h in spec.handles() {
        let Some(class) = owned_id(m, &h.name) else { continue };
        let destroy = h.destroy.as_deref().unwrap_or_default();
        let _ = writeln!(
            o,
            "/// {}\n/// Owns the handle: {destroy} frees it when this goes (the context stays alive until then).\npublic final class {class} {{\n    public let handle: {}\n    public let context: Context\n\n    init(_ handle: {}, context: Context) {{\n        self.handle = handle\n        self.context = context\n    }}\n\n    deinit {{\n        {destroy}(context.handle, handle)\n    }}\n}}\n",
            h.doc.replace('\n', " "),
            h.name,
            h.name
        );
    }

    // classes for the handles the caller owns (own=caller destroy=, RfApp,
    // RfWindow): they free the handle
    for h in spec.handles() {
        let Some(destroy) = m.destroy_of(&h.name).filter(|_| h.dispatchable && h.name != "RfContext") else { continue };
        let name = &h.name;
        let stem = name.strip_prefix("Rf").unwrap_or(name);
        let _ = writeln!(o, "/// {}", h.doc.replace('\n', " "));
        let _ = writeln!(o, "public final class {stem} {{\n    public let handle: OpaquePointer\n    /// Closures given to the C API, kept alive while it may call them.\n    var callbacks: [String: AnyObject] = [:]\n");
        let pending = stem == "App" && m.async_fns().any(|(_, a)| a.channel == Channel::AppEvent && a.done.is_some());
        if pending {
            o.push_str("    /// Calls whose answer comes as an app event (`...Async`); nextEvent() gives them their answers.\n    let pending = Pending<RfAppEvent>()\n\n");
        }
        o.push_str(&match stem {
            "App" => APP_CLASS.replace("$FEED", if pending { "        pending.feed(e)\n" } else { "" }),
            "Window" => WINDOW_CLASS.to_string(),
            // the other owned handles (a store, a query...): this class takes
            // over a handle that a create function gave
            _ => "    /// Takes over `handle`: this object frees it when it goes.\n    public init(_ handle: OpaquePointer) {\n        self.handle = handle\n    }\n\n".to_string(),
        });
        let _ = writeln!(o, "    deinit {{\n        {destroy}(handle)\n    }}\n");
        o.push_str("    func check(_ r: RfResult, _ what: String) throws -> Int32 {\n        try RenderFi.check(nil, r, what)\n    }\n\n");
        let root = spec.groups().find(|g| g.parent().is_none() && g.handle.as_deref() == Some(name.as_str()));
        for member in root.map(|g| m.members(&g.path)).unwrap_or_default() {
            // hand-written above: rfRun with a Swift closure, rfNextAppEvent as an optional
            if member.recv == Recv::Handle && member.f.name != destroy && !HAND_WRITTEN.contains(&member.f.name.as_str()) {
                emit_method(&mut o, m, member.f, &SwRecv::of(&member, "", "", None), &member.name, "    ", Some(stem));
            }
        }
        o.push_str("}\n\n");
    }

    for (f, a) in m.async_fns().filter(|(_, a)| a.channel == Channel::Callback) {
        callback_async(&mut o, m, f, a);
    }
    // a property wrapper and a model class for signals (plain Swift, kept in its own file)
    if spec.funcs().any(|f| f.name == "rfWriteSignals") && spec.funcs().any(|f| f.name == "rfCreateWatch") {
        o.push_str(include_str!("signals.swift"));
    }
    // Intl: ui.formatNumber(x, options:) (plain Swift)
    if spec.funcs().any(|f| f.name == "rfFormat") {
        o.push_str(include_str!("intl.swift"));
    }
    // the groups without a handle: static functions of an enum (`Trace.begin(...)`)
    for g in spec.groups().filter(|g| g.parent().is_none() && g.handle.is_none()) {
        let _ = writeln!(o, "/// {}\npublic enum {} {{", g.doc.replace('\n', " "), group_class(&g.path));
        for member in m.members(&g.path) {
            emit_method(&mut o, m, member.f, &SwRecv::free(), &member.name, "    ", None);
        }
        o.push_str("}\n\n");
    }
    o
}

/// `async=callback`: an extension of the receiver's class with
/// `nameAsync(...) async throws -> XAnswer`. It passes a C callback of its
/// own; the continuation lives behind userData until the free callback.
fn callback_async(o: &mut String, m: &Model, f: &Func, a: &crate::spec::Async) {
    let Some((cb, event, ev_param)) = m.spec.callback_event(f, a) else { return };
    if !m.receiver(f).is_some_and(|h| h.name == "RfContext") {
        return;
    }
    let free = f.params.iter().find(|p| p.name != a.key_param && m.callback(&p.ty.base).is_some_and(|c| m.is_free_callback(c)));
    let Some(free) = free else { return };
    let answer = format!("{}Answer", event.name.strip_prefix("Rf").unwrap_or(&event.name));
    let handle = cb.params.iter().find(|p| m.handle(&p.ty.base).is_some());
    let strings = m.string_fields(event);
    let _ = writeln!(o, "/// The answer of {}Async: the {} it ended with and its strings, copied.\npublic struct {answer} {{", crate::emit_cpp::method_name(f, "rf"), event.name);
    if let Some(h) = handle {
        let _ = writeln!(o, "    public let handle: {}", h.ty.base);
    }
    let _ = writeln!(o, "    public let event: {}", event.name);
    for x in &strings {
        let _ = writeln!(o, "    public let {}: String", x.name);
    }
    o.push_str("}\n\n");
    let (mut decls, mut pass, mut pre) = (Vec::new(), Vec::new(), Vec::new());
    for p in f.params.iter().skip(1) {
        if p.name == a.key_param {
            pass.push("done".to_string());
        } else if p.name == free.name {
            pass.push("release".to_string());
        } else if p.ty.base == "void" && p.ty.ptr == 1 {
            pass.push("user".to_string());
        } else if p.dir == Dir::Out {
            pre.push(format!("var {}: {} = 0", p.name, p.ty.base));
            pass.push(format!("&{}", p.name));
        } else if p.ty.ptr == 1 {
            decls.push(format!("_ {}: UnsafePointer<{}>", p.name, p.ty.base));
            pass.push(p.name.clone());
        } else {
            decls.push(format!("_ {}: {}", p.name, p.ty.base));
            pass.push(p.name.clone());
        }
    }
    let done = a.done.as_deref().unwrap_or_default();
    let cb_args: Vec<String> = cb.params.iter().map(|p| p.name.clone()).collect();
    let user = cb.params.iter().find(|p| p.ty.base == "void" && p.ty.ptr == 1).map_or("userData".to_string(), |p| p.name.clone());
    // a method of the group's object (`ui.net.fetchAsync(...)`)
    let class = match m.group_of(f) {
        Some(g) if g.path == "ui" => "Context".to_string(),
        Some(g) if g.path.starts_with("ui.") => group_class(&g.path),
        _ => return,
    };
    let _ = writeln!(o, "extension {class} {{\n    /// {} Waits until the callback gets {done}. Events come in rfUpdate (rfRun calls it).", f.doc.replace('\n', " "));
    let _ = writeln!(o, "    @available(macOS 10.15, iOS 13.0, *)\n    public func {}Async({}) async throws -> {answer} {{", m.method(f), decls.join(", "));
    let _ = writeln!(o, "        final class Call {{ var cont: CheckedContinuation<{answer}, Error>? }}\n        let call = Call()\n        let context = ui.handle");
    let _ = writeln!(o, "        return try await withCheckedThrowingContinuation {{ (cont: CheckedContinuation<{answer}, Error>) in\n            call.cont = cont\n            let user = Unmanaged.passRetained(call).toOpaque()");
    let _ = writeln!(o, "            let done: {} = {{ {} in\n                guard let u = {user}, let e = {ev_param} else {{ return }}\n                let c = Unmanaged<Call>.fromOpaque(u).takeUnretainedValue()\n                guard e.pointee.{} == {done}, let k = c.cont else {{ return }}\n                c.cont = nil", cb.name, cb_args.join(", "), a.key_field);
    let mut fields = Vec::new();
    if let Some(h) = handle {
        fields.push(format!("handle: {}", h.name));
    }
    fields.push("event: e.pointee".to_string());
    for x in &strings {
        fields.push(format!("{0}: String(decoding: UnsafeRawBufferPointer(start: e.pointee.{0}, count: e.pointee.{0}Length), as: UTF8.self)", x.name));
    }
    let _ = writeln!(o, "                k.resume(returning: {answer}({}))\n            }}", fields.join(", "));
    let _ = writeln!(o, "            let release: {} = {{ u in\n                if let u = u {{ Unmanaged<Call>.fromOpaque(u).release() }}\n            }}", free.ty.base);
    for l in &pre {
        let _ = writeln!(o, "            {l}");
    }
    let _ = writeln!(o, "            let r = {}(context, {})\n            if Int32(truncatingIfNeeded: r.rawValue) < 0 {{\n                Unmanaged<Call>.fromOpaque(user).release()\n                call.cont = nil\n                do {{ _ = try RenderFi.check(context, r, \"{}\") }} catch {{ cont.resume(throwing: error) }}\n            }}\n        }}\n    }}\n}}\n", f.name, pass.join(", "), f.name);
}

/// The answer types of the async calls: the event and its strings, copied.
fn emit_answers(o: &mut String, m: &Model) {
    let mut done: Vec<Channel> = Vec::new();
    for (_, a) in m.async_fns().filter(|(_, a)| a.done.is_some() && a.channel != Channel::Callback) {
        if done.contains(&a.channel) {
            continue;
        }
        done.push(a.channel);
        let (event, _, _) = a.channel.event_struct();
        let answer = format!("{}Answer", event.strip_prefix("Rf").unwrap_or(event));
        let strings = m.struct_(event).map(|s| m.string_fields(s)).unwrap_or_default();
        let _ = writeln!(o, "/// The answer to a call whose result comes later: the {event} and its text, copied\n/// (the pointers in `event` are valid only until the next event is taken).\npublic struct {answer} {{\n    public let event: {event}");
        for f in &strings {
            let _ = writeln!(o, "    public let {}: String", ident(&f.name));
        }
        let _ = writeln!(o, "\n    init(_ e: {event}) {{\n        event = e");
        for f in &strings {
            let _ = writeln!(o, "        {0} = String(decoding: UnsafeRawBufferPointer(start: e.{1}, count: e.{1}Length), as: UTF8.self)", ident(&f.name), f.name);
        }
        o.push_str("    }\n}\n\n");
        let (_, field, _) = a.channel.event_struct();
        let text = strings.first().map_or("\"failed\"".to_string(), |f| format!("a.{}", ident(&f.name)));
        let _ = writeln!(
            o,
            "extension Pending where Event == {event} {{\n    /// Settle the call this event answers, if one waits for it.\n    func feed(_ e: {event}) {{\n        let a = {answer}(e)\n        settle(e, kind: Int32(truncatingIfNeeded: e.{field}.rawValue), answer: a, failure: {text})\n    }}\n\n    @available(macOS 10.15, iOS 13.0, *)\n    func wait(done: Int32, fail: Int32, key: [UInt8], field: @escaping ({event}) -> [UInt8]) async throws -> {answer} {{\n        let any = try await waitAny(done: done, fail: fail, key: key, field: field)\n        return any as! {answer}\n    }}\n}}\n"
        );
    }
}

/// Hand-written once for all functions: errors, nodes, closures, values.
const PRELUDE: &str = r##"/// A failed call: the RfResult code and the message of rfGetLastError.
public struct RenderFiError: Error, CustomStringConvertible {
    public let code: Int32
    public let function: String
    public let message: String
    public var description: String { "\(function) failed (\(code))" + (message.isEmpty ? "" : ": \(message)") }
}

/// A node handle with its context. Node 0 (`Node.null`) is no node: the
/// tree reads give it for "not there". `Node(handle)` has no context (a
/// node of a struct field); `ui.node(handle)` is one with the context.
public struct Node: Hashable {
    public let handle: RfNode
    /// The context of the node (nil for `Node(handle)`).
    public let context: Context?
    public init(_ handle: RfNode) { self.handle = handle; self.context = nil }
    public init(_ handle: RfNode, _ context: Context) { self.handle = handle; self.context = context }
    public static let null = Node(0)
    public var isNull: Bool { handle == 0 }
    public static func == (a: Node, b: Node) -> Bool { a.handle == b.handle }
    public func hash(into h: inout Hasher) { h.combine(handle) }
    /// The context, or an error for a node without one.
    func owner() throws -> Context {
        guard let c = context else {
            throw RenderFiError(code: Int32(RF_ERROR_INVALID_HANDLE.rawValue), function: "Node", message: "this Node has no context: make it with ui.node(handle)")
        }
        return c
    }
}

/// A C copy of a string for a struct field: the pointer (free it with
/// `deallocate()`) and the length in bytes.
func copyString(_ s: String) -> (UnsafeMutablePointer<CChar>, Int) {
    let bytes = Array(s.utf8CString)
    let p = UnsafeMutablePointer<CChar>.allocate(capacity: bytes.count)
    p.initialize(from: bytes, count: bytes.count)
    return (p, bytes.count - 1)
}

/// Keeps a Swift closure behind a C callback's userData.
final class CallbackBox<F> {
    let fn: F
    init(_ fn: F) { self.fn = fn }
}

/// The namespace of the functions that take no handle.
public enum RenderFi {
    /// Throw for a negative result. Returns the result (RF_EMPTY, RF_QUEUED... are not errors).
    static func check(_ context: OpaquePointer?, _ r: RfResult, _ what: String) throws -> Int32 {
        let code = Int32(truncatingIfNeeded: r.rawValue)
        if code >= 0 { return code }
        var p: UnsafePointer<CChar>? = nil
        var n = 0
        _ = rfGetLastError(context, &p, &n)
        let message = p == nil ? "" : String(decoding: UnsafeRawBufferPointer(start: p, count: n), as: UTF8.self)
        throw RenderFiError(code: code, function: what, message: message)
    }
}

/// A call whose answer came as a failure event: its text says why.
public struct AnswerFailure: Error {
    public let text: String
}

/// The calls whose answer comes later (`async=` in the spec) wait here until
/// the event that answers them is taken (App.nextEvent, Context.nextAction).
final class Pending<Event> {
    struct Wait {
        let done: Int32
        let fail: Int32
        let key: [UInt8]
        let field: (Event) -> [UInt8]
        let resume: (Result<Any, Error>) -> Void
    }
    var waits: [Wait] = []

    func settle(_ e: Event, kind: Int32, answer: Any, failure: String) {
        guard let i = waits.firstIndex(where: { ($0.done == kind || $0.fail == kind) && $0.field(e) == $0.key }) else { return }
        let w = waits.remove(at: i)
        w.resume(kind == w.done ? .success(answer) : .failure(AnswerFailure(text: failure)))
    }

    @available(macOS 10.15, iOS 13.0, *)
    func waitAny(done: Int32, fail: Int32, key: [UInt8], field: @escaping (Event) -> [UInt8]) async throws -> Any {
        try await withCheckedThrowingContinuation { (c: CheckedContinuation<Any, Error>) in
            waits.append(Wait(done: done, fail: fail, key: key, field: field, resume: { c.resume(with: $0) }))
        }
    }
}

/// The bytes of a key that ties an answer to its call.
func keyBytes<T>(_ v: T) -> [UInt8] { withUnsafeBytes(of: v) { Array($0) } }
func keyBytes(_ s: String) -> [UInt8] { Array(s.utf8) }

extension Context {
    /// The atom of a name (types and properties are named by atoms).
    public func atom(_ name: String) -> RfAtom { engine.types.intern(name) }
}

extension Node {
    /// Set a property from CSS text: "12px", "#ff0000", "column".
    public func set(_ property: String, _ text: String) throws {
        let ui = try owner()
        let bytes = Array(text.utf8CString)
        try bytes.withUnsafeBufferPointer { b in
            var v = RfValue()
            v.type = RF_VALUE_TYPE_STRING
            v.string = b.baseAddress
            v.stringLength = b.count - 1
            try set(ui.atom(property), v)
        }
    }

    /// Read a property by its name.
    public func get(_ property: String) throws -> RfValue {
        try get(owner().atom(property))
    }
}

extension RfAction {
    /// The action name (the handler property's value), copied.
    public var nameText: String { name == nil ? "" : String(decoding: UnsafeRawBufferPointer(start: name, count: nameLength), as: UTF8.self) }
}

"##;

/// Functions of the owning classes that are written by hand below.
const HAND_WRITTEN: &[&str] = &["rfRun", "rfNextAppEvent"];

/// Hand-written parts of `App`: making it, windows, and the run loop with a
/// Swift closure (kept alive with `Unmanaged` while rfRun runs).
const APP_CLASS: &str = r#"    /// Connect to the window system (rfCreateApp). On macOS call it on the
    /// main thread (the top level of main.swift is).
    public init(name: String, id: String = "", flags: AppFlags = [], renderer: RendererPreference = .auto) throws {
        let name_ = Array(name.utf8CString)
        let id_ = Array(id.utf8CString)
        var h: OpaquePointer? = nil
        let r: RfResult = name_.withUnsafeBufferPointer { n in
            id_.withUnsafeBufferPointer { i in
                var ci = RfAppCreateInfo()
                ci.sType = RF_STRUCTURE_TYPE_APP_CREATE_INFO
                ci.apiVersion = headerVersion
                ci.name = n.baseAddress
                ci.nameLength = n.count - 1
                ci.id = i.baseAddress
                ci.idLength = i.count - 1
                ci.renderer = renderer.c
                ci.flags = flags.rawValue
                return rfCreateApp(&ci, &h)
            }
        }
        _ = try RenderFi.check(nil, r, "rfCreateApp")
        handle = h!
    }

    /// Open a window that shows `ui` (rfCreateWindow). With `quitOnClose`
    /// the close button ends `run`.
    public func window(_ ui: Context, title: String, width: UInt32 = 800, height: UInt32 = 600, resizable: Bool = true, decorations: Bool = true, quitOnClose: Bool = true) throws -> Window {
        let title_ = Array(title.utf8CString)
        var h: OpaquePointer? = nil
        let r: RfResult = title_.withUnsafeBufferPointer { t in
            var wi = RfWindowCreateInfo()
            wi.sType = RF_STRUCTURE_TYPE_WINDOW_CREATE_INFO
            wi.context = ui.handle
            wi.title = t.baseAddress
            wi.titleLength = t.count - 1
            wi.width = width
            wi.height = height
            wi.resizable = resizable ? 1 : 0
            wi.decorations = decorations ? 1 : 0
            wi.quitOnClose = quitOnClose ? 1 : 0
            return rfCreateWindow(handle, &wi, &h)
        }
        _ = try check(r, "rfCreateWindow")
        return Window(h!, app: self, context: ui)
    }

    /// Run the app (rfRun): `body` is called once per turn of the loop,
    /// after the events and before the windows draw. Return false to stop.
    /// The thread sleeps while nothing changes.
    @discardableResult public func run(_ body: @escaping () -> Bool) throws -> Int32 {
        let user = Unmanaged.passRetained(CallbackBox(body)).toOpaque()
        defer { Unmanaged<CallbackBox<() -> Bool>>.fromOpaque(user).release() }
        let frame: RfFrameFn = { user, _ in
            Unmanaged<CallbackBox<() -> Bool>>.fromOpaque(user!).takeUnretainedValue().fn() ? 1 : 0
        }
        return try check(rfRun(handle, frame, user), "rfRun")
    }

    /// The next app or window event (rfNextAppEvent), or nil when there is none.
    /// Its text is valid until the next call.
    public func nextEvent() throws -> RfAppEvent? {
        var e = RfAppEvent()
        e.sType = RF_STRUCTURE_TYPE_APP_EVENT
        let r = try check(rfNextAppEvent(handle, &e), "rfNextAppEvent")
        if r == Int32(RF_EMPTY.rawValue) { return nil }
$FEED        return e
    }

"#;

/// Hand-written part of `Window`: it keeps its app and context alive.
const WINDOW_CLASS: &str = r#"    /// The app and the UI it shows: kept alive as long as the window.
    public let app: App
    public let context: Context

    init(_ handle: OpaquePointer, app: App, context: Context) {
        self.handle = handle
        self.app = app
        self.context = context
    }

"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_rules() {
        assert_eq!(camel("POINTER_MOVE"), "pointerMove");
        assert_eq!(shared_prefix(&["RF_INPUT_POINTER_MOVE", "RF_INPUT_WHEEL"]), "RF_INPUT_".len());
        assert_eq!(shared_prefix(&["RF_KEY_UNKNOWN", "RF_KEY_UP"]), "RF_KEY_".len());
        assert_eq!(enum_name("RfResult"), "ResultCode");
        assert_eq!(handler_name("RfNodesDestroyedFn"), "NodesDestroyedHandler");
    }

    #[test]
    fn the_wrapper_has_what_the_example_uses() {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/renderfi.rfspec")).unwrap();
        let spec = crate::spec::parse(&text).unwrap();
        let s = binding(&spec);
        for want in [
            "public func getRoot() throws -> Node {",
            "public func children() throws -> [Node] {",
            "public func querySelectorAll(_ selectors: String) throws -> [Node] {",
            "public func text() throws -> String {",
            "public var styles: UiStyles { UiStyles(ui: self) }",
            "public struct UiEnginePlugins {",
            "public var tree: NodeTree { NodeTree(node: self) }",
            "let ui = try owner()",
            "public enum Trace {",
            "public func setNodesDestroyedCallback(_ callback: NodesDestroyedHandler?) throws -> Int32 {",
            "public func applyCommands(_ pCommands: [RfCommand]) throws -> [Node] {",
            "public func box() throws -> RfNodeBox? {",
            "public func nextAction() throws -> RfAction? {",
            "public func create(_ name: String) throws -> Owner {",
            "public func showFileDialogAsync(_ pInfo: FileDialogInfo) async throws -> AppEventAnswer {",
            "public func setTimerAsync(",
            "public typealias WakeHandler = @Sendable () -> Void",
            "pBox_.sType = RF_STRUCTURE_TYPE_NODE_BOX",
            "public func input(_ pEvent: InputEvent) throws -> Int32 {",
            "pEvent_.sType = RF_STRUCTURE_TYPE_INPUT_EVENT",
            "public struct RenderToImageInfo {",
            "public func renderToImage(_ pInfo: RenderToImageInfo) throws -> [UInt8] {",
            "public enum InputType: Int32 {",
            "case pointerMove = 0",
            "public struct ModifierFlags: OptionSet {",
            "public final class App {",
            "public final class Window {",
            "public func window(_ ui: Context, title: String",
            "public func run(_ body: @escaping () -> Bool) throws -> Int32 {",
            "Unmanaged.passRetained(CallbackBox(body)).toOpaque()",
            "public func nextEvent() throws -> RfAppEvent? {",
            "public func setTitle(_ title: String) throws -> Int32 {",
            "public func getState() throws -> RfWindowState {",
            "public func enableWidgets() throws -> Int32 {",
        ] {
            assert!(s.contains(want), "missing: {want}");
        }
    }
}
