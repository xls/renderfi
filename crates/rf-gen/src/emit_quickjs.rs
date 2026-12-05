//! QuickJS emitter: C++ glue that puts the C API into a QuickJS context as
//! JavaScript objects, and a TypeScript declaration file of the same API.
//! Both come from the spec by rules (no code per function), so a new spec
//! function is in the scripts and in the editor after `cargo run -p rf-gen`.
//!
//! Output (bindings/quickjs/): `renderfi_qjs.h` (what a host calls),
//! `renderfi_qjs.cpp` (the glue and its registration) and `renderfi.d.ts`
//! (the declarations with the docs of the spec, for VS Code and for the
//! completion of a host). The core knows nothing of QuickJS; only a host
//! (examples/quickjs) builds these files, with QuickJS (quickjs-ng).
//!
//! Rules (docs/guide/typescript.md has the long form):
//! - The groups of the spec are objects. The global `ui` is the context
//!   (the group `ui`); its parts are objects in it: `ui.styles.set(...)`,
//!   `ui.engine.plugins.load(...)`. A part holds the context handle, so a
//!   call through it costs what the C call costs.
//! - A node is a `Node` object (the handle inside). It has the methods of
//!   the group `node` and its parts as properties: `node.set("text", "Hi")`,
//!   `node.tree.addItem(...)`. Every method that gives a node gives a Node;
//!   `node.id` is the handle as a number, `a.equals(b)` compares two.
//! - Other u64 handles (`RfOwner`, `RfFetch`, `RfCancelGroup`) are numbers
//!   (a BigInt above 2^53; both are taken). Dispatchable handles are objects
//!   of a class each (`Widget`, `Painter`, `Window`); a handle lent to a
//!   callback (`own=callback`) is checked on every use, so a script that
//!   keeps a `Painter` gets an exception, not a crash.
//! - The functions of a group without a handle are in the global object
//!   `rf`: `rf.trace.begin(id)`, `rf.library.getFeatures()`.
//! - Strings in and out are JS strings (copied). Bytes out are an
//!   ArrayBuffer (copied). Arrays in and out are JS arrays.
//! - Structs are plain objects with the fields of the spec; `sType` and
//!   `pNext` are set by the glue, a field left out is zero, an array field
//!   `pX` is `x`. An RfValue is a plain JS value: a string, a number (an
//!   integer is RF_VALUE_TYPE_INT, else FLOAT), a boolean, null (NULL), a
//!   Node, or an object `{type, integer, number, string, unit}` for the
//!   other types.
//! - Enums are strings: the value names without their common prefix, in
//!   camelCase (`RF_SKIN_HARBOR` is "harbor", `RF_KEY_ARROW_LEFT`
//!   "arrowLeft"); a number is taken too. Flags are numbers, or arrays of
//!   their bit names (`["noCookies"]`).
//! - An `RfAtom` parameter takes a string (interned) or the atom number.
//! - Out parameters: one is the return value, several are returned as an
//!   object of them. A function marked `empty` returns undefined when there
//!   was nothing (RF_EMPTY), or a boolean when it has no outs.
//! - Errors: a negative RfResult throws an Error with the text of
//!   rfGetLastError; `error.code` is the result name.
//! - Callback parameters are JS functions. A function with a free callback
//!   (rfUndoPush, rfFetch) lets the library release it; others are kept per
//!   function and handle until set again (as in the AngelScript glue).
//! - `async=` functions get a second method `<name>Async` that returns a
//!   Promise: `async=callback` resolves at the `done` event of its own
//!   callback; `async=app-event` and `async=action` resolve when the host
//!   gives the answer to `rfqjs::onAppEvent` or `rfqjs::onAction`.
//! - Native widgets: `ui.engine.types.registerWidget(info, Class)` registers
//!   a JS class as a node type. Its methods are the callbacks of
//!   RfNativeWidgetInfo (and the structs chained to it) by field name; a
//!   missing method is a NULL callback. `measure` returns `{width, height}`
//!   or nothing. Registering the type again (a hot reload) moves each
//!   instance to the new class with its own fields.
//! - Signals have short forms: `ui.data.set(path, value)`,
//!   `ui.data.setComputed(path, expression)` and `ui.data.signal(path,
//!   initial)`, a handle with `.value`.
//! - What a script must not call is left out by the rules of the
//!   AngelScript emitter (`ruled_out`, `SKIP`); a test fails when a spec
//!   function is neither bound nor left out with a reason.

use crate::emit_angelscript::{SKIP, ruled_out};
use crate::model::{FieldShape, Model, Recv, Shape, Ty, group_class};
use crate::spec::{Channel, Dir, Enum, Field, Func, Param, Spec, Struct};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;

/// The three generated files, and what was bound.
pub struct Output {
    pub header: String,
    pub source: String,
    pub dts: String,
    /// The C functions that have a binding.
    #[cfg_attr(not(test), allow(dead_code))]
    pub bound: Vec<String>,
    /// Functions left out by a rule on their marks, with the reason.
    #[cfg_attr(not(test), allow(dead_code))]
    pub ruled: Vec<(String, String)>,
    /// Functions that are neither bound nor in SKIP, with the reason.
    #[cfg_attr(not(test), allow(dead_code))]
    pub unbound: Vec<(String, String)>,
}

// ---- names ----

fn sname(c: &str) -> String {
    c.strip_prefix("Rf").unwrap_or(c).to_string()
}

/// The JS name of a parameter or a pointer field: `pNode` -> `node`, `ppData` -> `data`.
fn jname(n: &str) -> String {
    let b = n.as_bytes();
    let skip = if b.len() > 2 && b[0] == b'p' && b[1] == b'p' && b[2].is_ascii_uppercase() {
        2
    } else if b.len() > 1 && b[0] == b'p' && b[1].is_ascii_uppercase() {
        1
    } else {
        0
    };
    if skip == 0 {
        return n.to_string();
    }
    let rest = &n[skip..];
    let mut c = rest.chars();
    c.next().map(|f| f.to_ascii_lowercase().to_string()).unwrap_or_default() + c.as_str()
}

/// Words a TypeScript parameter cannot be called.
const TS_RESERVED: &[&str] = &[
    "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "enum", "export", "extends",
    "false", "finally", "for", "function", "if", "import", "in", "instanceof", "new", "null", "return", "super", "switch", "this",
    "throw", "true", "try", "typeof", "var", "void", "while", "with", "let", "static", "yield", "await", "package", "private",
    "protected", "public", "interface", "implements", "arguments", "eval",
];

fn ts_param(n: &str) -> String {
    let n = jname(n);
    if TS_RESERVED.contains(&n.as_str()) { format!("{n}_") } else { n }
}

fn one_line(doc: &str) -> String {
    doc.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cstr(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n"))
}

/// A doc comment for the declaration file (`indent` before each line).
fn tsdoc(o: &mut String, indent: &str, doc: &str) {
    let d = one_line(doc).replace("*/", "* /");
    if !d.is_empty() {
        let _ = writeln!(o, "{indent}/** {d} */");
    }
}

/// `RF_KEY_ARROW_LEFT` without `prefix` (`RF_KEY_`) in camelCase: `arrowLeft`.
fn camel(rest: &str) -> String {
    let mut out = String::new();
    for (i, w) in rest.split('_').filter(|w| !w.is_empty()).enumerate() {
        let w = w.to_ascii_lowercase();
        if i == 0 {
            out.push_str(&w);
        } else {
            let mut c = w.chars();
            if let Some(f) = c.next() {
                out.push(f.to_ascii_uppercase());
                out.push_str(c.as_str());
            }
        }
    }
    out
}

/// The script names of the values of an enum or of the bits of flags: the
/// value names without the words all of them start with, in camelCase.
pub fn value_names(e: &Enum) -> Vec<String> {
    let strip = |n: &str| if e.is_flags { n.strip_suffix("_BIT").unwrap_or(n).to_string() } else { n.to_string() };
    let names: Vec<String> = e.values.iter().map(|(n, _, _)| strip(n)).collect();
    let words: Vec<Vec<&str>> = names.iter().map(|n| n.split('_').collect()).collect();
    let mut common = 0;
    if let Some(first) = words.first() {
        'outer: for (i, w) in first.iter().enumerate() {
            for other in &words {
                if other.get(i) != Some(w) {
                    break 'outer;
                }
            }
            common = i + 1;
        }
    }
    // keep at least one word of every name
    let shortest = words.iter().map(Vec::len).min().unwrap_or(1);
    if words.len() == 1 || common >= shortest {
        common = shortest.saturating_sub(1);
    }
    let out: Vec<String> = words.iter().map(|w| camel(&w[common..].join("_"))).collect();
    // two values with the same short name (aliases): the later one keeps its long name
    let mut seen = BTreeSet::new();
    out.into_iter().zip(&names).map(|(s, n)| if seen.insert(s.clone()) { s } else { camel(n) }).collect()
}

// ---- types ----

/// What a C type is to the glue.
#[derive(Clone, Debug)]
enum J {
    /// A number (or a typedef of one).
    Num,
    Bool,
    /// `RfAtom`: a string (interned) or a number.
    Atom,
    Enum(String),
    Flags(String),
    Node,
    /// Another u64 handle (`RfOwner`, `RfFetch`): a number.
    U64,
    /// A dispatchable handle: an object of its class.
    Handle { c: String, scoped: bool },
    /// `RfValue`: a plain JS value.
    Value,
    Struct(String),
    Callback(String),
    Void,
    Other,
}

fn j_of(ty: Ty, base: &str) -> J {
    match ty {
        Ty::Prim(p) if p.c == "void" => J::Void,
        Ty::Prim(p) if p.c == "char" => J::Other,
        Ty::Prim(_) => J::Num,
        Ty::Bool => J::Bool,
        Ty::Typedef(_) if base == "RfAtom" => J::Atom,
        Ty::Typedef(_) => J::Num,
        Ty::Flags(e) => J::Flags(e.name.clone()),
        Ty::Enum(e) => J::Enum(e.name.clone()),
        Ty::Handle(h) if h.name == "RfNode" => J::Node,
        Ty::Handle(h) if h.dispatchable => J::Handle { c: h.name.clone(), scoped: h.own == crate::spec::Own::Callback },
        Ty::Handle(_) => J::U64,
        Ty::Struct(s) if s.name == "RfValue" => J::Value,
        Ty::Struct(s) => J::Struct(s.name.clone()),
        Ty::Callback(f) => J::Callback(f.name.clone()),
        Ty::Unknown => J::Other,
    }
}

impl J {
    fn scalar(&self) -> bool {
        matches!(self, J::Num | J::Bool | J::Atom | J::Enum(_) | J::Flags(_) | J::Node | J::U64 | J::Handle { .. })
    }
    /// The C++ statement-expression that reads the JS value `v` into the C lvalue `out` (true on success).
    fn read(&self, v: &str, out: &str) -> String {
        match self {
            J::Num | J::U64 => format!("getNum(js, {v}, &{out})"),
            J::Bool => format!("getBool(js, {v}, &{out})"),
            J::Atom => format!("getAtom(js, {v}, &{out})"),
            J::Enum(c) => format!("getEnum(js, {v}, kE_{c}, &{out})"),
            J::Flags(c) => format!("getFlags(js, {v}, kE_{c}, &{out})"),
            J::Node => format!("getNode(js, {v}, &{out})"),
            J::Handle { c, .. } if c == "RfContext" => format!("getCtx(js, {v}, &{out})"),
            J::Handle { c, scoped } => format!("getHandle(js, {v}, g_class_{c}, \"{}\", {scoped}, &{out})", sname(c)),
            J::Value | J::Struct(_) => format!("toC(js, {v}, {out}, s)"),
            _ => "false".into(),
        }
    }
    /// The C++ expression of the JS value of the C value `v`.
    fn write(&self, v: &str) -> String {
        match self {
            J::Num | J::U64 | J::Flags(_) | J::Atom => format!("newNum(js, {v})"),
            J::Bool => format!("JS_NewBool(js, ({v}) != 0)"),
            J::Enum(c) => format!("newEnum(js, kE_{c}, (int32_t)({v}))"),
            J::Node => format!("newNode(js, {v})"),
            J::Handle { c, .. } if c == "RfContext" => format!("newCtx(js, {v})"),
            J::Handle { c, .. } => format!("newHandle(js, g_class_{c}, (void*)({v}))"),
            J::Value | J::Struct(_) => format!("fromC(js, {v})"),
            _ => "JS_UNDEFINED".into(),
        }
    }
    /// The TypeScript type.
    fn ts(&self, input: bool) -> String {
        match self {
            J::Num | J::U64 => "number".into(),
            J::Bool => "boolean".into(),
            J::Atom => if input { "string | number".into() } else { "number".into() },
            J::Enum(c) | J::Flags(c) => sname(c),
            J::Node => "Node".into(),
            J::Handle { c, .. } => sname(c),
            J::Value => "Value".into(),
            J::Struct(c) => if input { format!("Init<{}>", sname(c)) } else { sname(c) },
            J::Callback(c) => sname(c),
            J::Void => "void".into(),
            J::Other => "unknown".into(),
        }
    }
}

fn j(m: &Model, base: &str) -> J {
    j_of(m.ty(base), base)
}

/// A struct the glue converts (no callback field: callback tables are bound by hand).
fn struct_ok(m: &Model, s: &Struct) -> bool {
    !s.fields.iter().any(|f| f.ty.ptr == 0 && matches!(j(m, &f.ty.base), J::Callback(_)))
}

fn elem_ok(m: &Model, k: &J) -> bool {
    match k {
        J::Struct(c) => m.struct_(c).is_some_and(|s| struct_ok(m, s)),
        J::Handle { .. } => false,
        J::Value => true,
        k => k.scalar(),
    }
}

/// How a struct field is converted.
enum Fp {
    Hidden,
    Scalar(J),
    Nested(J),
    Fixed(J, u32),
    /// A string and its length field (None: NUL terminated).
    Str(Option<String>),
    Array { elem: J, count: String, count_c: String },
    Skip(String),
}

fn field_plans<'a>(m: &Model<'a>, s: &'a Struct) -> Vec<(&'a Field, Fp)> {
    let mut plans: Vec<(&Field, Fp)> = m
        .fields(s)
        .into_iter()
        .zip(&s.fields)
        .map(|(shape, f)| {
            let k = j(m, &f.ty.base);
            let plan = match shape {
                FieldShape::Header => Fp::Hidden,
                _ if f.name == "sType" || f.name == "pNext" => Fp::Hidden,
                FieldShape::Fixed { elem, n } => match j_of(elem, &f.ty.base) {
                    k @ (J::Num | J::Enum(_) | J::Bool | J::Atom | J::Flags(_)) => Fp::Fixed(k, n),
                    _ => Fp::Skip(format!("a fixed array of {}", f.ty.base)),
                },
                FieldShape::Nested(n) if n.name == "RfValue" || struct_ok(m, n) => Fp::Nested(k),
                FieldShape::Nested(_) | FieldShape::Value | FieldShape::Callback | FieldShape::Partner => match k {
                    k if k.scalar() => Fp::Scalar(k),
                    _ => Fp::Skip(format!("{} cannot be converted", f.ty.base)),
                },
                FieldShape::Str { len } => Fp::Str(Some(len.name.clone())),
                FieldShape::CStr => Fp::Str(None),
                FieldShape::Array { elem, count } => match j_of(elem, &f.ty.base) {
                    k if elem_ok(m, &k) => Fp::Array { elem: k, count: count.name.clone(), count_c: count.ty.c() },
                    _ => Fp::Skip(format!("an array of {}", f.ty.base)),
                },
                FieldShape::Ptr if f.ty.base == "void" => Fp::Skip("a void pointer is for native code".into()),
                FieldShape::Ptr => Fp::Skip(format!("a pointer to {} without len=", f.ty.base)),
            };
            (f, plan)
        })
        .collect();
    let mut hidden: BTreeSet<String> = BTreeSet::new();
    for (f, p) in &plans {
        match p {
            Fp::Array { count, .. } => {
                hidden.insert(count.clone());
            }
            Fp::Str(Some(l)) => {
                hidden.insert(l.clone());
            }
            Fp::Skip(_) if f.ty.ptr > 0 => {
                hidden.insert(format!("{}Length", f.name));
            }
            _ => {}
        }
    }
    for (f, p) in plans.iter_mut() {
        if hidden.contains(&f.name) {
            *p = Fp::Hidden;
        }
    }
    plans
}

/// The JS name of a field.
fn field_name(f: &Field) -> String {
    if f.ty.ptr >= 1 && f.len.is_some() { jname(&f.name) } else { f.name.clone() }
}

/// The atoms (property names) the glue uses, by name.
#[derive(Default)]
struct Atoms(BTreeMap<String, usize>);

impl Atoms {
    fn id(&mut self, name: &str) -> String {
        let n = self.0.len();
        let i = *self.0.entry(name.to_string()).or_insert(n);
        format!("{i}")
    }
}

// ---- structs ----

fn struct_glue(m: &Model, s: &Struct, atoms: &mut Atoms, o: &mut String, protos: &mut String, dts: &mut String) {
    let plans = field_plans(m, s);
    let c = &s.name;
    let _ = writeln!(protos, "[[maybe_unused]] bool toC(JSContext* js, JSValueConst v, {c}& c, Scratch& s);\n[[maybe_unused]] JSValue fromC(JSContext* js, const {c}& c);");
    // to C
    let _ = writeln!(o, "// {}\n[[maybe_unused]] bool toC(JSContext* js, JSValueConst v, {c}& c, Scratch& s) {{\n    c = {c}{{}};", one_line(&s.doc));
    if let Some(st) = &s.stype {
        let _ = writeln!(o, "    c.sType = {st};");
    }
    let _ = writeln!(o, "    if (!isObjectArg(js, v, \"{}\")) return JS_IsUndefined(v) || JS_IsNull(v);", sname(c));
    let mut used_s = false;
    for (f, p) in &plans {
        let n = &f.name;
        let read = match p {
            Fp::Hidden | Fp::Skip(_) => continue,
            Fp::Scalar(k) => k.read("f", &format!("c.{n}")),
            Fp::Nested(k) => {
                used_s = true;
                k.read("f", &format!("c.{n}"))
            }
            Fp::Fixed(k, len) => format!("getFixed(js, f, c.{n}, {len}, [&](JSValueConst e, auto& out) {{ return {}; }})", k.read("e", "out")),
            Fp::Str(Some(l)) => {
                used_s = true;
                format!("getStr(js, f, s, &c.{n}, &c.{l})")
            }
            Fp::Str(None) => {
                used_s = true;
                format!("getCStr(js, f, s, &c.{n})")
            }
            Fp::Array { elem, count, count_c } => {
                used_s = true;
                let conv = elem.read("e", "out");
                format!("getArray(js, f, s, &c.{n}, [&](size_t k) {{ c.{count} = ({count_c})k; }}, [&](JSValueConst e, auto& out) {{ return {conv}; }})")
            }
        };
        let a = atoms.id(&field_name(f));
        let _ = writeln!(o, "    if (!field(js, v, {a}, [&](JSValueConst f) {{ return {read}; }})) return false;");
    }
    if !used_s {
        o.push_str("    (void)s;\n");
    }
    o.push_str("    return true;\n}\n\n");
    // from C
    let _ = writeln!(o, "[[maybe_unused]] JSValue fromC(JSContext* js, const {c}& c) {{\n    JSValue o = JS_NewObject(js);");
    for (f, p) in &plans {
        let n = &f.name;
        let value = match p {
            Fp::Hidden | Fp::Skip(_) => continue,
            Fp::Scalar(k) | Fp::Nested(k) => k.write(&format!("c.{n}")),
            Fp::Fixed(k, len) => format!("newFixed(js, c.{n}, {len}, [&](const auto& e) {{ return {}; }})", k.write("e")),
            Fp::Str(Some(l)) => format!("newStr(js, c.{n}, c.{l})"),
            Fp::Str(None) => format!("newCStr(js, c.{n})"),
            Fp::Array { elem, count, .. } => format!("newArray(js, c.{n}, (size_t)c.{count}, [&](const auto& e) {{ return {}; }})", elem.write("e")),
        };
        let a = atoms.id(&field_name(f));
        let _ = writeln!(o, "    put(js, o, {a}, {value});");
    }
    o.push_str("    return o;\n}\n\n");
    // declarations
    tsdoc(dts, "    ", &s.doc);
    let _ = writeln!(dts, "    interface {} {{", sname(c));
    for (f, p) in &plans {
        let ty = match p {
            Fp::Hidden => continue,
            Fp::Skip(why) => {
                let _ = writeln!(dts, "        // {}: not in scripts ({why})", f.name);
                continue;
            }
            Fp::Scalar(k) | Fp::Nested(k) => k.ts(false),
            Fp::Fixed(k, _) | Fp::Array { elem: k, .. } => format!("{}[]", k.ts(false)),
            Fp::Str(_) => if f.nullable { "string | null".into() } else { "string".into() },
        };
        tsdoc(dts, "        ", &f.doc);
        let _ = writeln!(dts, "        {}: {ty};", field_name(f));
    }
    dts.push_str("    }\n\n");
}

// ---- functions ----

/// One parameter (or a pair, like a string and its length) of a function.
enum A<'a> {
    Recv,
    Hidden,
    StrIn { p: &'a Param, len: String },
    ArrIn { p: &'a Param, count: Option<String>, fixed: Option<u32>, elem: J },
    StructIn { p: &'a Param, k: J },
    Scalar { p: &'a Param, k: J },
    Cb { p: &'a Param, cb: &'a Func, ud: String },
    FreeCb { p: &'a Param },
    OutStr { p: &'a Param, len: String },
    OutBytes { p: &'a Param, len: String },
    OutVal { p: &'a Param, k: J },
    OutSized { p: &'a Param, elem: J, count: String },
    OutVec { p: &'a Param, elem: J, count: String },
}

impl A<'_> {
    fn is_out(&self) -> bool {
        matches!(self, A::OutStr { .. } | A::OutBytes { .. } | A::OutVal { .. } | A::OutSized { .. } | A::OutVec { .. })
    }
    fn out_ts(&self) -> String {
        match self {
            A::OutStr { .. } => "string".into(),
            A::OutBytes { .. } => "ArrayBuffer".into(),
            A::OutVal { k, .. } => k.ts(false),
            A::OutSized { elem, .. } | A::OutVec { elem, .. } => format!("{}[]", elem.ts(false)),
            _ => String::new(),
        }
    }
}

fn classify<'a>(m: &Model<'a>, f: &'a Func, skip: usize) -> Result<Vec<A<'a>>, String> {
    let mut items = Vec::new();
    for (i, a) in m.args(f).iter().enumerate() {
        let p = a.p;
        if i < skip {
            items.push(A::Recv);
            continue;
        }
        let k = j(m, &p.ty.base);
        let it = match a.shape {
            Shape::Partner { .. } => A::Hidden,
            Shape::StrIn { len } => A::StrIn { p, len: len.name.clone() },
            Shape::ArrayIn { count, elem } => {
                let e = j_of(elem, &p.ty.base);
                if !elem_ok(m, &e) {
                    return Err(format!("an array of {}", p.ty.base));
                }
                match count {
                    crate::model::Count::Param(c) => A::ArrIn { p, count: Some(c.name.clone()), fixed: None, elem: e },
                    crate::model::Count::Fixed(n) => A::ArrIn { p, count: None, fixed: Some(n), elem: e },
                }
            }
            Shape::StructIn(s) if s.name == "RfValue" || struct_ok(m, s) => A::StructIn { p, k },
            Shape::PtrIn | Shape::StructIn(_) => match &k {
                J::Void => return Err(format!("{}: a void* is for native code", p.name)),
                _ => return Err(format!("{}: a pointer to {} without len=", p.name, p.ty.base)),
            },
            Shape::FreeCallback => A::FreeCb { p },
            Shape::Callback { cb, user_data } => {
                cb_plan(m, cb).map_err(|e| format!("callback {}: {e}", cb.name))?;
                A::Cb { p, cb, ud: user_data.name.clone() }
            }
            Shape::Value(_) if matches!(k, J::Callback(_)) => return Err(format!("{}: a callback without user data", p.name)),
            Shape::Value(_) if k.scalar() => A::Scalar { p, k },
            Shape::Value(_) => return Err(format!("{}: {} cannot be passed", p.name, p.ty.base)),
            Shape::StrOut { len } => A::OutStr { p, len: len.name.clone() },
            Shape::BytesOut { len } if p.ty.base == "uint8_t" => A::OutBytes { p, len: len.name.clone() },
            Shape::TwoCall { elem, count } | Shape::ArrayOut { elem, count: crate::model::Count::Param(count) } => {
                let e = j_of(elem, &p.ty.base);
                if !elem_ok(m, &e) {
                    return Err(format!("an array of {}", p.ty.base));
                }
                if count.dir == Dir::InOut {
                    A::OutVec { p, elem: e, count: count.name.clone() }
                } else {
                    A::OutSized { p, elem: e, count: count.name.clone() }
                }
            }
            Shape::ArrayOut { .. } => return Err(format!("{}: an out array with a fixed count", p.name)),
            Shape::ValueOut(_) => match &k {
                J::Struct(c) if m.struct_(c).is_some_and(|s| struct_ok(m, s)) => A::OutVal { p, k: k.clone() },
                J::Value => A::OutVal { p, k: k.clone() },
                k if k.scalar() => A::OutVal { p, k: k.clone() },
                _ => return Err(format!("{}: {} cannot be returned", p.name, p.ty.c())),
            },
            _ => return Err(format!("{}: {:?} {} cannot be bound", p.name, p.dir, p.ty.c())),
        };
        items.push(it);
    }
    Ok(items)
}

/// What a bound function is a method of.
#[derive(Clone)]
struct Owner {
    /// The group path (`ui.styles`, `node.tree`, `window`, `trace`).
    path: String,
    recv: Recv,
    /// The C handle of the receiver (`RfContext` for the parts of the context, `RfWidget`).
    handle: Option<String>,
}

fn owners(m: &Model, f: &Func) -> Vec<Owner> {
    let mut out = Vec::new();
    if let Some(g) = m.group_of(f) {
        let member = m.members(&g.path).into_iter().find(|x| x.f.name == f.name && x.recv != Recv::NullNode);
        let recv = member.map_or(Recv::Free, |x| x.recv);
        let handle = match recv {
            Recv::Handle => f.params.first().map(|p| p.ty.base.clone()),
            Recv::Node | Recv::NullNode => Some("RfContext".into()),
            _ => None,
        };
        out.push(Owner { path: g.path.clone(), recv, handle });
    }
    if let Some(also) = &f.also {
        out.push(Owner { path: also.clone(), recv: Recv::NullNode, handle: Some("RfContext".into()) });
    }
    out
}

/// One JS function of the glue: its C++ name, its JS name and its arity.
struct Bound {
    group: String,
    name: String,
    gname: String,
    arity: usize,
    feature: Option<String>,
    /// The TypeScript declaration of the method.
    decl: String,
    doc: String,
}

/// A method name, how the JS calls it, and the C++ glue.
#[allow(clippy::too_many_arguments)]
fn render(m: &Model, f: &Func, items: &[A], owner: &Owner, name: &str, gname: &str, atoms: &mut Atoms, slots: &mut Vec<String>) -> Result<(String, String, usize), String> {
    let outs: Vec<usize> = items.iter().enumerate().filter(|(_, i)| i.is_out()).map(|(n, _)| n).collect();
    let returns_result = f.ret.base == "RfResult" && f.ret.ptr == 0;
    let value_ret = if !returns_result && !f.ret.is_void() {
        if f.ret.ptr != 0 {
            return Err(format!("returns {}", f.ret.c()));
        }
        let k = j(m, &f.ret.base);
        if !k.scalar() {
            return Err(format!("returns {}", f.ret.c()));
        }
        if !outs.is_empty() {
            return Err("a returned value and out parameters".into());
        }
        Some(k)
    } else {
        None
    };
    if items.iter().filter(|i| matches!(i, A::OutVec { .. })).count() > 1 {
        return Err("two arrays filled by the two-call idiom".into());
    }
    let has_free = items.iter().any(|i| matches!(i, A::FreeCb { .. }));
    let mut ts_params: Vec<String> = Vec::new();
    let mut pre = String::new();
    let mut on_fail = String::new();
    let mut post = String::new();
    let mut args: HashMap<String, String> = HashMap::new();
    let mut counts: HashMap<String, String> = HashMap::new();
    let mut out_vals: Vec<(String, String, String)> = Vec::new(); // (js name, C++ expr making it, ts type)
    let mut ai = 0usize;
    let mut vec_param: Option<(String, String)> = None;
    let mut uses_scratch = false;
    for (idx, it) in items.iter().enumerate() {
        let arg = format!("argv[{ai}]");
        match it {
            A::Recv => {
                let v = match (idx, owner.recv) {
                    (0, _) => "self",
                    (_, Recv::NullNode) => "0",
                    _ => "node",
                };
                args.insert(f.params[idx].name.clone(), v.into());
            }
            A::Hidden => {}
            A::StrIn { p, len } => {
                uses_scratch = true;
                let opt = p.optional;
                let _ = writeln!(pre, "    const char* s{ai} = nullptr;\n    size_t n{ai} = 0;\n    if (!getStr(js, {arg}, s, &s{ai}, &n{ai}, {opt})) return JS_EXCEPTION;");
                args.insert(p.name.clone(), format!("s{ai}"));
                args.insert(len.clone(), format!("n{ai}"));
                ts_params.push(format!("{}{}: string", ts_param(&p.name), if opt { "?" } else { "" }));
                ai += 1;
            }
            A::ArrIn { p, count, fixed, elem } => {
                uses_scratch = true;
                let base = &p.ty.base;
                let _ = writeln!(pre, "    {base}* a{ai} = nullptr;\n    size_t n{ai} = 0;");
                let _ = writeln!(
                    pre,
                    "    if (!getArray(js, {arg}, s, &a{ai}, [&](size_t k) {{ n{ai} = k; }}, [&](JSValueConst e, auto& out) {{ return {}; }})) return JS_EXCEPTION;",
                    elem.read("e", "out")
                );
                if let Some(n) = fixed {
                    let _ = writeln!(pre, "    if (n{ai} != {n}) return throwArg(js, \"{}: {} needs {n} values\");", f.name, jname(&p.name));
                }
                args.insert(p.name.clone(), format!("a{ai}"));
                if let Some(c) = count
                    && let Some(cp) = f.params.iter().find(|q| &q.name == c)
                {
                    args.insert(c.clone(), format!("({})n{ai}", cp.ty.c()));
                    counts.insert(c.clone(), format!("n{ai}"));
                }
                ts_params.push(format!("{}{}: {}[]", ts_param(&p.name), if p.optional { "?" } else { "" }, elem.ts(true)));
                ai += 1;
            }
            A::StructIn { p, k } => {
                uses_scratch = true;
                let c = &p.ty.base;
                let _ = writeln!(pre, "    {c} c{ai}{{}};\n    if (!{}) return JS_EXCEPTION;", k.read(&arg, &format!("c{ai}")));
                if p.optional {
                    args.insert(p.name.clone(), format!("isNullish({arg}) ? nullptr : &c{ai}"));
                } else {
                    args.insert(p.name.clone(), format!("&c{ai}"));
                }
                ts_params.push(format!("{}{}: {}", ts_param(&p.name), if p.optional { "?" } else { "" }, k.ts(true)));
                ai += 1;
            }
            A::Scalar { p, k } => {
                let _ = writeln!(pre, "    {} v{ai}{{}};\n    if (!{}) return JS_EXCEPTION;", p.ty.c(), k.read(&arg, &format!("v{ai}")));
                args.insert(p.name.clone(), format!("v{ai}"));
                ts_params.push(format!("{}{}: {}", ts_param(&p.name), if p.optional { "?" } else { "" }, k.ts(true)));
                ai += 1;
            }
            A::Cb { p, cb, ud } => {
                let _ = writeln!(pre, "    Callback* cb{ai} = nullptr;\n    if (!getCallback(js, {arg}, &cb{ai})) return JS_EXCEPTION;");
                args.insert(p.name.clone(), format!("cb{ai} ? &t_{} : nullptr", cb.name));
                args.insert(ud.clone(), format!("static_cast<void*>(cb{ai})"));
                let _ = write!(on_fail, "releaseCallback(cb{ai}); ");
                if !slots.contains(&cb.name) {
                    slots.push(cb.name.clone());
                }
                if !has_free {
                    let made = items.iter().enumerate().find_map(|(i, it)| match it {
                        A::OutVal { p, .. } if p.destroy.is_some() => Some(i),
                        _ => None,
                    });
                    let key = match (made, owner.handle.is_some()) {
                        (Some(i), true) => format!("slotKey(self, o{i})"),
                        (_, true) => "static_cast<const void*>(self)".to_string(),
                        _ => "nullptr".to_string(),
                    };
                    let _ = writeln!(post, "    setSlot(js, \"{}\", {key}, cb{ai});", f.name);
                }
                ts_params.push(format!("{}{}: {} | null", ts_param(&p.name), if p.optional { "?" } else { "" }, sname(&cb.name)));
                ai += 1;
            }
            A::FreeCb { p } => {
                args.insert(p.name.clone(), "&freeCallback".into());
            }
            A::OutStr { p, len } => {
                let v = format!("o{idx}");
                let _ = writeln!(pre, "    const char* {v} = nullptr;\n    size_t {v}n = 0;");
                args.insert(p.name.clone(), format!("&{v}"));
                args.insert(len.clone(), format!("&{v}n"));
                out_vals.push((jname(&p.name), format!("newStr(js, {v}, {v}n)"), it.out_ts()));
            }
            A::OutBytes { p, len } => {
                let v = format!("o{idx}");
                let _ = writeln!(pre, "    const uint8_t* {v} = nullptr;\n    size_t {v}n = 0;");
                args.insert(p.name.clone(), format!("&{v}"));
                args.insert(len.clone(), format!("&{v}n"));
                out_vals.push((jname(&p.name), format!("JS_NewArrayBufferCopy(js, {v}, {v}n)"), it.out_ts()));
            }
            A::OutVal { p, k } => {
                let v = format!("o{idx}");
                let st = if let J::Struct(c) = k { m.struct_(c).and_then(|s| s.stype.clone()) } else { None };
                let _ = writeln!(pre, "    {} {v}{{}};", p.ty.base);
                if let Some(st) = st {
                    let _ = writeln!(pre, "    {v}.sType = {st};");
                }
                args.insert(p.name.clone(), format!("&{v}"));
                if let J::Handle { scoped: true, .. } = k {
                    let _ = writeln!(post, "    addLive({v});");
                }
                out_vals.push((jname(&p.name), k.write(&v), it.out_ts()));
            }
            A::OutSized { p, elem, count } => {
                uses_scratch = true;
                let v = format!("o{idx}");
                let n = counts.get(count).cloned().ok_or("an out array sized by a count that no in array gives")?;
                let _ = writeln!(pre, "    {}* {v} = s.alloc<{}>({n});", p.ty.base, p.ty.base);
                args.insert(p.name.clone(), v.clone());
                out_vals.push((jname(&p.name), format!("newArray(js, {v}, {n}, [&](const auto& e) {{ return {}; }})", elem.write("e")), it.out_ts()));
            }
            A::OutVec { p, elem, count } => {
                let v = format!("o{idx}");
                let _ = writeln!(pre, "    uint32_t {v}n = 0;\n    std::vector<{}> {v};", p.ty.base);
                args.insert(count.clone(), format!("&{v}n"));
                args.insert(p.name.clone(), "@VEC@".into());
                vec_param = Some((v.clone(), format!("{v}n")));
                out_vals.push((jname(&p.name), format!("newArray(js, {v}.data(), {v}n, [&](const auto& e) {{ return {}; }})", elem.write("e")), it.out_ts()));
            }
        }
    }
    // the destroy function of a thing made with a callback: the callback goes too
    if owner.handle.is_some()
        && let Some(maker) = m.spec.funcs().find(|g| g.params.iter().any(|p| p.destroy.as_deref() == Some(f.name.as_str())) && g.params.iter().any(|p| m.callback(&p.ty.base).is_some_and(|c| !m.is_free_callback(c))))
        && !maker.params.iter().any(|p| m.callback(&p.ty.base).is_some_and(|c| m.is_free_callback(c)))
        && let Some(h) = f.params.get(1)
        && let Some(v) = args.get(&h.name)
    {
        let _ = writeln!(post, "    setSlot(js, \"{}\", slotKey(self, {v}), nullptr);", maker.name);
    }
    let _ = atoms;
    let call_args: Vec<String> = f.params.iter().map(|p| args.get(&p.name).cloned().ok_or_else(|| format!("{}: no argument for it", p.name))).collect::<Result<_, _>>()?;
    let call_args = call_args.join(", ");
    fix_optional(&mut ts_params);

    let mut g = String::new();
    let _ = writeln!(g, "JSValue {gname}(JSContext* js, JSValueConst this_val, int argc, JSValueConst* argv) {{\n    (void)js;\n    (void)argc;\n    (void)argv;");
    match (owner.recv, owner.handle.as_deref()) {
        (Recv::Node, _) => g.push_str("    RfContext self = nullptr;\n    RfNode node = 0;\n    if (!nodeOf(js, this_val, &self, &node)) return JS_EXCEPTION;\n"),
        (Recv::NullNode, _) | (_, Some("RfContext")) => g.push_str("    RfContext self = ctxOf(js, this_val);\n    if (!self) return JS_EXCEPTION;\n"),
        (_, Some(h)) => {
            let scoped = m.handle(h).is_some_and(|x| x.own == crate::spec::Own::Callback);
            let _ = writeln!(g, "    {h} self = nullptr;\n    if (!getHandle(js, this_val, g_class_{h}, \"{}\", {scoped}, &self)) return JS_EXCEPTION;", sname(h));
        }
        _ => g.push_str("    (void)this_val;\n"),
    }
    if uses_scratch {
        g.push_str("    Scratch s(js);\n");
    }
    g.push_str(&pre);
    let fail = format!("if (r < 0) {{ {on_fail}return fail(js, \"{}\", r); }}", f.name);
    match (&value_ret, &vec_param) {
        (_, Some((v, n))) => {
            let _ = writeln!(g, "    RfResult r = {}({});\n    {fail}", f.name, call_args.replace("@VEC@", "nullptr"));
            let _ = writeln!(g, "    {v}.resize({n});\n    r = {}({});\n    {fail}\n    {v}.resize({n});", f.name, call_args.replace("@VEC@", &format!("{v}.data()")));
        }
        (Some(k), None) => {
            let _ = writeln!(g, "    {} rv = {}({});", f.ret.c(), f.name, call_args);
            g.push_str(&post);
            let _ = writeln!(g, "    return {};\n}}\n", k.write("rv"));
            let ts = format!("{name}({}): {}", ts_params.join(", "), k.ts(false));
            return Ok((g, ts, ai));
        }
        (None, None) if f.ret.is_void() => {
            let _ = writeln!(g, "    {}({});\n    RfResult r = RF_SUCCESS;\n    (void)r;", f.name, call_args);
        }
        _ => {
            let _ = writeln!(g, "    RfResult r = {}({});\n    {fail}", f.name, call_args);
        }
    }
    g.push_str(&post);
    let ret_ts;
    if out_vals.is_empty() {
        if f.empty {
            g.push_str("    return JS_NewBool(js, r == RF_SUCCESS);\n");
            ret_ts = "boolean".to_string();
        } else {
            g.push_str("    return JS_UNDEFINED;\n");
            ret_ts = "void".to_string();
        }
    } else {
        if f.empty {
            g.push_str("    if (r == RF_EMPTY) return JS_UNDEFINED;\n");
        }
        if out_vals.len() == 1 {
            let _ = writeln!(g, "    return {};", out_vals[0].1);
            ret_ts = out_vals[0].2.clone();
        } else {
            g.push_str("    JSValue ro = JS_NewObject(js);\n");
            let mut fields = Vec::new();
            for (n, e, t) in &out_vals {
                let a = atoms.id(n);
                let _ = writeln!(g, "    put(js, ro, {a}, {e});");
                fields.push(format!("{n}: {t}"));
            }
            g.push_str("    return ro;\n");
            ret_ts = format!("{{ {} }}", fields.join("; "));
        }
    }
    g.push_str("}\n\n");
    let ret_ts = if f.empty && !out_vals.is_empty() { format!("{ret_ts} | undefined") } else { ret_ts };
    let ts = format!("{name}({}): {ret_ts}", ts_params.join(", "));
    Ok((g, ts, ai))
}

/// TypeScript has no optional parameter before a required one: such a
/// parameter takes `undefined` instead (`style: Init<TextStyle> | undefined`).
fn fix_optional(ps: &mut [String]) {
    let mut required_after = false;
    for p in ps.iter_mut().rev() {
        match p.find("?: ") {
            Some(i) if required_after => *p = format!("{}: {} | undefined", &p[..i], &p[i + 3..]),
            Some(_) => {}
            None => required_after = true,
        }
    }
}

/// How a callback type is called from C: the JS arguments, the outs, the return.
struct CbPlan {
    /// (C++ expression of the JS argument, TypeScript parameter)
    args: Vec<(String, String)>,
    /// Out parameters (name, C++ type, JS key): read from the returned object.
    outs: Vec<(String, String, String)>,
    ret: Option<J>,
    live: Vec<String>,
    widget: Option<String>,
    ud: String,
}

fn cb_plan(m: &Model, cb: &Func) -> Result<CbPlan, String> {
    let ps = &cb.params;
    let ud = ps.iter().find(|p| p.ty.base == "void" && p.ty.ptr == 1).ok_or("no user data parameter")?.name.clone();
    let lens: BTreeSet<&str> = ps.iter().filter_map(|p| p.len.as_deref()).collect();
    let mut plan = CbPlan { args: vec![], outs: vec![], ret: None, live: vec![], widget: None, ud: ud.clone() };
    for p in ps {
        if p.name == ud || lens.contains(p.name.as_str()) {
            continue;
        }
        let k = j(m, &p.ty.base);
        let n = &p.name;
        match (p.dir, p.ty.ptr) {
            (Dir::In, 0) if k.scalar() => {
                if let J::Handle { scoped: true, .. } = k {
                    plan.live.push(n.clone());
                }
                if p.ty.base == "RfWidget" {
                    plan.widget = Some(n.clone());
                }
                plan.args.push((k.write(n), format!("{}: {}", ts_param(n), k.ts(false))));
            }
            (Dir::In, 1) if p.ty.base == "char" => {
                let l = p.len.as_ref().ok_or("a string without len=")?;
                plan.args.push((format!("newStr(js, {n}, {l})"), format!("{}: string", ts_param(n))));
            }
            (Dir::In, 1) if p.len.is_some() => {
                if !elem_ok(m, &k) {
                    return Err(format!("an array of {}", p.ty.base));
                }
                plan.args.push((format!("newArray(js, {n}, (size_t){}, [&](const auto& e) {{ return {}; }})", p.len.as_ref().unwrap(), k.write("e")), format!("{}: {}[]", ts_param(n), k.ts(false))));
            }
            (Dir::In, 1) => match &k {
                J::Value => plan.args.push((format!("{n} ? fromC(js, *{n}) : JS_NULL"), format!("{}: Value", ts_param(n)))),
                J::Struct(c) if m.struct_(c).is_some_and(|s| struct_ok(m, s)) => {
                    plan.args.push((format!("{n} ? fromC(js, *{n}) : JS_NULL"), format!("{}: {}", ts_param(n), sname(c))));
                }
                _ => return Err(format!("{n}: a pointer to {}", p.ty.base)),
            },
            (Dir::Out, 1) if matches!(k, J::Num) => plan.outs.push((n.clone(), p.ty.base.clone(), jname(n))),
            _ => return Err(format!("{n}: {} cannot be passed to a script", p.ty.c())),
        }
    }
    if !cb.ret.is_void() {
        let k = j(m, &cb.ret.base);
        if cb.ret.ptr != 0 || !matches!(k, J::Num | J::Bool | J::Enum(_) | J::Atom | J::Flags(_)) {
            return Err(format!("returns {}", cb.ret.c()));
        }
        plan.ret = Some(k);
    }
    if !plan.outs.is_empty() && !matches!(plan.ret, Some(J::Bool) | None) {
        return Err("out parameters with a return value that is not a bool".into());
    }
    Ok(plan)
}

/// What a callback returns when the script failed.
fn fail_value(k: &J, c: &str) -> String {
    match k {
        J::Enum(e) if e == "RfResult" => "RF_ERROR_INTERNAL".into(),
        _ => format!("({c})0"),
    }
}

/// The TypeScript type of what a callback returns.
fn cb_ret_ts(plan: &CbPlan) -> String {
    if !plan.outs.is_empty() {
        let fields: Vec<String> = plan.outs.iter().map(|(_, _, k)| format!("{k}: number")).collect();
        return format!("{{ {} }} | null | undefined | false", fields.join("; "));
    }
    match &plan.ret {
        None => "void".into(),
        Some(J::Enum(e)) if e == "RfResult" => "Result | void".into(),
        Some(k) => k.ts(true),
    }
}

/// Code that calls the JS function `fn` with `this` and the plan's
/// arguments, and turns its result into the C return.
fn cb_call(plan: &CbPlan, cb: &Func, this: &str, on_error: &str, free_fn: bool) -> String {
    let mut o = String::new();
    let fail = plan.ret.as_ref().map_or(String::new(), |k| format!(" {}", fail_value(k, &cb.ret.c())));
    if !plan.live.is_empty() {
        let l: Vec<String> = plan.live.iter().map(|n| format!("static_cast<const void*>({n})")).collect();
        let _ = writeln!(o, "    LiveScope live({{{}}});", l.join(", "));
    }
    let n = plan.args.len();
    if n > 0 {
        let _ = writeln!(o, "    JSValue args[{n}] = {{");
        for (e, _) in &plan.args {
            let _ = writeln!(o, "        {e},");
        }
        o.push_str("    };\n");
    }
    let argv = if n > 0 { "args" } else { "nullptr" };
    let _ = writeln!(o, "    JSValue r = callScript(js, fn, {this}, {n}, {argv});");
    if free_fn {
        o.push_str("    JS_FreeValue(js, fn);\n");
    }
    if n > 0 {
        let _ = writeln!(o, "    for (JSValue& a : args) JS_FreeValue(js, a);");
    }
    let _ = writeln!(o, "    if (JS_IsException(r)) {{ {on_error}; return{fail}; }}");
    if !plan.outs.is_empty() {
        o.push_str("    bool given = JS_IsObject(r);\n    if (given) {\n");
        for (name, c, key) in &plan.outs {
            let _ = writeln!(o, "        double v_{name} = 0;\n        readNumberField(js, r, \"{key}\", &v_{name});\n        if ({name}) *{name} = ({c})v_{name};");
        }
        o.push_str("    }\n    JS_FreeValue(js, r);\n    endCall(js);\n");
        if plan.ret.is_some() {
            o.push_str("    return given ? 1 : 0;\n");
        }
        return o;
    }
    match &plan.ret {
        None => o.push_str("    JS_FreeValue(js, r);\n    endCall(js);\n"),
        Some(k) => {
            let c = cb.ret.c();
            let read = match k {
                J::Bool => "JS_ToBool(js, r) > 0 ? 1 : 0".to_string(),
                _ => String::new(),
            };
            if read.is_empty() {
                let default = if matches!(k, J::Enum(e) if e == "RfResult") { "RF_SUCCESS".to_string() } else { format!("({c})0") };
                let _ = writeln!(o, "    {c} rv = {default};\n    if (!JS_IsUndefined(r) && !{}) {{ JS_FreeValue(js, r); {on_error}; return{fail}; }}", k.read("r", "rv"));
                o.push_str("    JS_FreeValue(js, r);\n    endCall(js);\n    return rv;\n");
            } else {
                let _ = writeln!(o, "    {c} rv = ({c})({read});\n    JS_FreeValue(js, r);\n    endCall(js);\n    return rv;");
            }
        }
    }
    o
}

fn c_params(cb: &Func) -> String {
    cb.params.iter().map(|p| format!("{} {}", p.ty.c(), p.name)).collect::<Vec<_>>().join(", ")
}

/// The JS class name of a group (`ui.styles` -> `UiStyles`, `node` -> `Node`).
fn class_of(m: &Model, path: &str) -> String {
    match m.group_handle(path) {
        Some("RfContext") if path == "ui" => "Context".into(),
        Some("RfNode") if path == "node" => "Node".into(),
        Some("RfContext" | "RfNode") => group_class(path),
        Some(h) => sname(h),
        None => group_class(path),
    }
}

pub fn generate(spec: &Spec) -> Output {
    let m = Model::new(spec);
    let mut atoms = Atoms::default();
    let mut o = String::new();
    let mut dts = String::new();
    let mut bound = Vec::new();
    let mut ruled = Vec::new();
    let mut unbound = Vec::new();

    // enums and flags: tables of names, and the union types
    let mut enums = String::new();
    // (the name, its tables): a table that no code reads is taken out at the end
    let mut enum_tables: Vec<(String, String)> = Vec::new();
    for e in spec.enums() {
        let names = value_names(e);
        let mut table = String::new();
        let _ = writeln!(table, "const EnumName kN_{}[] = {{", e.name);
        for ((_, v, _), n) in e.values.iter().zip(&names) {
            let _ = writeln!(table, "    {{\"{n}\", {v}}},");
        }
        let _ = writeln!(table, "}};\nconst EnumTable kE_{0} = {{\"{1}\", kN_{0}, {2}, {3}}};\n", e.name, sname(&e.name), names.len(), e.is_flags);
        enums.push_str(&table);
        enum_tables.push((e.name.clone(), table));
        tsdoc(&mut dts, "    ", &e.doc);
        let items: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
        if e.is_flags {
            let _ = writeln!(dts, "    type {}Bit = {};", sname(&e.name), items.join(" | "));
            let _ = writeln!(dts, "    type {0} = number | {0}Bit[];\n", sname(&e.name));
        } else {
            let _ = writeln!(dts, "    type {} = {};\n", sname(&e.name), items.join(" | "));
        }
    }

    // handles: u64 ones are numbers; dispatchable ones are classes
    let mut handle_classes = Vec::new();
    for h in spec.handles() {
        if h.name == "RfNode" || h.name == "RfContext" {
            continue;
        }
        if h.dispatchable {
            handle_classes.push(h.name.clone());
        } else {
            tsdoc(&mut dts, "    ", &crate::emit_c::handle_doc(h));
            let _ = writeln!(dts, "    type {} = number;\n", sname(&h.name));
        }
    }

    // structs
    let mut structs = String::new();
    let mut protos = String::new();
    let mut struct_dts = String::new();
    for s in spec.structs() {
        if s.name == "RfValue" || !struct_ok(&m, s) {
            continue;
        }
        struct_glue(&m, s, &mut atoms, &mut structs, &mut protos, &mut struct_dts);
    }

    // functions
    let skip: HashMap<&str, &str> = SKIP.iter().copied().collect();
    let mut funcs = String::new();
    let mut methods: Vec<Bound> = Vec::new();
    let mut slots: Vec<String> = Vec::new();
    for f in spec.funcs() {
        if skip.contains_key(f.name.as_str()) {
            continue;
        }
        if let Some(why) = ruled_out(&m, f) {
            ruled.push((f.name.clone(), why));
            continue;
        }
        let name = m.method(f);
        let mut ok = true;
        for (k, owner) in owners(&m, f).iter().enumerate() {
            let items = match classify(&m, f, Model::recv_params(owner.recv)) {
                Ok(i) => i,
                Err(e) => {
                    let _ = writeln!(funcs, "// NOT BOUND: {}: {e}", f.name);
                    unbound.push((f.name.clone(), e));
                    ok = false;
                    break;
                }
            };
            let gname = if k == 0 { format!("g_{}", f.name) } else { format!("g_{}_also", f.name) };
            match render(&m, f, &items, owner, &name, &gname, &mut atoms, &mut slots) {
                Ok((glue, decl, arity)) => {
                    funcs.push_str(&glue);
                    methods.push(Bound { group: owner.path.clone(), name: name.clone(), gname, arity, feature: f.feature.clone(), decl, doc: f.doc.clone() });
                }
                Err(e) => {
                    let _ = writeln!(funcs, "// NOT BOUND: {}: {e}", f.name);
                    unbound.push((f.name.clone(), e));
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            bound.push(f.name.clone());
        }
    }

    // callback trampolines and their types
    let mut tramp = String::new();
    let mut cb_dts = String::new();
    for cb in spec.callbacks() {
        if !slots.contains(&cb.name) {
            continue;
        }
        let plan = cb_plan(&m, cb).expect("checked when the function was bound");
        tsdoc(&mut cb_dts, "    ", &crate::emit_c::callback_doc(cb));
        let ps: Vec<String> = plan.args.iter().map(|(_, t)| t.clone()).collect();
        let _ = writeln!(cb_dts, "    type {} = ({}) => {};\n", sname(&cb.name), ps.join(", "), cb_ret_ts(&plan));
        let fail = plan.ret.as_ref().map_or(String::new(), |k| format!(" {}", fail_value(k, &cb.ret.c())));
        let _ = writeln!(tramp, "// called on thread={}, may call the library: {}", cb.thread, cb.reenter.map_or("", |r| r.name()));
        let _ = writeln!(tramp, "{} RF_CALL t_{}({}) {{", cb.ret.c(), cb.name, c_params(cb));
        // the function may release its own callback (rfFetchRelease in a fetch callback): hold it
        let _ = writeln!(tramp, "    Callback* cb = static_cast<Callback*>({});\n    if (!cb) return{fail};\n    JSContext* js = cb->js;\n    RfContext cbCtx = cb->ctx;\n    JSValue fn = JS_DupValue(js, cb->fn);", plan.ud);
        tramp.push_str(&cb_call(&plan, cb, "JS_UNDEFINED", &format!("callbackError(js, cbCtx, \"{}\")", sname(&cb.name)), true));
        tramp.push_str("}\n\n");
    }

    // async: Promise forms
    let mut extra: Vec<Bound> = Vec::new();
    let asyncs = async_methods(&m, &methods, &mut extra, &mut atoms);
    methods.extend(extra);

    // native widgets
    let (widgets, widget_dts) = widget_glue(&m, &mut methods);
    // signals
    let signals_dts = signal_methods(spec, &mut methods);

    // name clashes would hide a method
    let mut seen: BTreeSet<(String, String)> = BTreeSet::new();
    for b in &methods {
        assert!(seen.insert((b.group.clone(), b.name.clone())), "two methods {} in the group {}", b.name, b.group);
    }

    // the source
    o.push_str("// renderfi_qjs.cpp: generated by rf-gen from spec/renderfi.rfspec. Do not edit.\n");
    o.push_str("// QuickJS bindings for the renderfi C API (rules: crates/rf-gen/src/emit_quickjs.rs).\n");
    o.push_str(RUNTIME_HEAD);
    // atoms
    let _ = writeln!(o, "constexpr size_t kAtomCount = {};\nconst char* const kAtomNames[kAtomCount] = {{", atoms.0.len().max(1));
    let mut by_index: Vec<(&String, &usize)> = atoms.0.iter().collect();
    by_index.sort_by_key(|(_, i)| **i);
    for (n, _) in &by_index {
        let _ = writeln!(o, "    \"{n}\",");
    }
    if by_index.is_empty() {
        o.push_str("    \"\",\n");
    }
    o.push_str("};\n\n");
    o.push_str(RUNTIME_CORE);
    // class ids of the handles
    for h in &handle_classes {
        let _ = writeln!(o, "JSClassID g_class_{h} = 0;");
    }
    o.push('\n');
    o.push_str(&enums);
    o.push_str(RUNTIME_CONVERT);
    o.push_str("// ---- structs ----\n\n");
    o.push_str(&protos);
    o.push('\n');
    o.push_str(RUNTIME_VALUE);
    o.push_str(&structs);
    o.push_str(RUNTIME_PROMISE);
    o.push_str("// ---- callback trampolines ----\n\n");
    o.push_str(&tramp);
    o.push_str("// ---- functions ----\n\n");
    o.push_str(&funcs);
    o.push_str(&asyncs);
    o.push_str(&widgets);
    if spec.funcs().any(|f| f.name == "rfWriteSignals") && spec.funcs().any(|f| f.name == "rfGetSignal") {
        o.push_str(SIGNALS);
    }
    // the groups and their methods
    o.push_str("// ---- the objects ----\n\n");
    let groups: Vec<&crate::spec::Group> = spec.groups().collect();
    let _ = writeln!(o, "constexpr size_t kGroupCount = {};", groups.len());
    o.push_str("const GroupDef kGroups[kGroupCount] = {\n");
    for g in &groups {
        let parent = g.parent().map_or("nullptr".to_string(), cstr);
        let handle = match m.group_handle(&g.path) {
            Some("RfContext") => "HandleKind::Context".to_string(),
            Some("RfNode") => "HandleKind::Node".to_string(),
            Some(_) => "HandleKind::Other".to_string(),
            None => "HandleKind::None".to_string(),
        };
        let class = match m.group_handle(&g.path) {
            Some(h) if h != "RfContext" && h != "RfNode" && g.parent().is_none() => format!("&g_class_{h}"),
            _ => "nullptr".into(),
        };
        let _ = writeln!(o, "    {{{}, {}, {parent}, {handle}, {class}}},", cstr(&g.path), cstr(g.leaf()));
    }
    o.push_str("};\n\n");
    o.push_str("const MethodDef kMethods[] = {\n");
    for b in &methods {
        let gi = groups.iter().position(|g| g.path == b.group).expect("a group of the spec");
        // (cast: MSVC and clang-cl give enum constants the type int, so bit 31
        // is negative and a brace list may not narrow it to the unsigned flags)
        let bit = b.feature.as_deref().map_or("0".to_string(), |f| format!("RfFeatureFlags({})", spec.feature_bit(f).expect("the spec checks feature= tags")));
        let _ = writeln!(o, "    {{{gi}, \"{}\", {}, {}, {bit}}},", b.name, b.arity, b.gname);
    }
    o.push_str("};\n\n");
    o.push_str("struct HandleClass {\n    JSClassID* id;\n    const char* name;\n};\nconst HandleClass kHandleClasses[] = {\n");
    for h in &handle_classes {
        let _ = writeln!(o, "    {{&g_class_{h}, \"{}\"}},", sname(h));
    }
    if handle_classes.is_empty() {
        o.push_str("    {nullptr, nullptr},\n");
    }
    o.push_str("};\n\n");
    o.push_str(RUNTIME_INSTALL);
    o.push_str("} // namespace\n\nnamespace rfqjs {\n\n");
    for s in spec.structs() {
        if s.name == "RfValue" || struct_ok(&m, s) {
            let _ = writeln!(o, "JSValue toJS(JSContext* js, const {0}& value) {{ return ::fromC(js, value); }}", s.name);
        }
    }
    o.push('\n');
    // the declarations, for completion
    let file = dts_file(spec, &m, &dts, &struct_dts, &cb_dts, &methods, &widget_dts, &signals_dts, &handle_classes);
    o.push_str("const char* declarations() {\n    static const char* const kParts[] = {\n");
    for part in chunks(&file, 12000) {
        let _ = writeln!(o, "        {},", cstr(part));
    }
    o.push_str("    };\n    static const std::string all = [] {\n        std::string s;\n        for (const char* p : kParts) s += p;\n        return s;\n    }();\n    return all.c_str();\n}\n\n");
    o.push_str(RUNTIME_TAIL);
    // an unused table is a compiler warning (clang: -Wunused-const-variable)
    for (name, table) in &enum_tables {
        let key = format!("kE_{name}");
        let uses = o.match_indices(&key).filter(|(i, _)| !o[i + key.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')).count();
        if uses == 1 {
            o = o.replacen(table.as_str(), "", 1);
        }
    }
    let header = header(spec, &m);
    Output { header, source: o, dts: file, bound, ruled, unbound }
}

/// Split a text into pieces of at most `n` bytes at line ends (a string
/// literal of MSVC holds about 16 000 bytes).
fn chunks(text: &str, n: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + n).min(text.len());
        if end < text.len() {
            if let Some(nl) = text[start..end].rfind('\n') {
                end = start + nl + 1;
            }
            while !text.is_char_boundary(end) {
                end -= 1;
            }
        }
        out.push(&text[start..end]);
        start = end;
    }
    out
}

/// `<name>Async`: the Promise forms of the `async=` functions.
fn async_methods(m: &Model, methods: &[Bound], extra: &mut Vec<Bound>, atoms: &mut Atoms) -> String {
    let mut o = String::from("// ---- Promise forms of async= functions ----\n\n");
    for (f, a) in m.async_fns() {
        let Some(plain) = methods.iter().find(|b| b.gname == format!("g_{}", f.name)) else { continue };
        let pname = format!("{}Async", plain.name);
        let gname = format!("a_{}", f.name);
        match a.channel {
            Channel::Callback => {
                let Some((cb, event, ev_param)) = m.spec.callback_event(f, a) else { continue };
                let Ok(plan) = cb_plan(m, cb) else { continue };
                let _ = plan;
                // the call without its callback, user data and free callback
                let handle_param = cb.params.iter().find(|p| m.handle(&p.ty.base).is_some_and(|h| !h.dispatchable));
                let done = a.done.as_deref().unwrap_or("-1");
                let free = f.params.iter().find(|p| m.callback(&p.ty.base).is_some_and(|c| m.is_free_callback(c)));
                let Some(free) = free else { continue };
                let items = match classify(m, f, 1) {
                    Ok(i) => i,
                    Err(_) => continue,
                };
                // in params (minus the callback) in order
                let mut pre = String::new();
                let mut call: Vec<String> = Vec::new();
                let mut ts: Vec<String> = Vec::new();
                let mut ai = 0;
                let mut ok = true;
                let mut uses_scratch = false;
                let user = cb.params.iter().find(|p| p.ty.base == "void" && p.ty.ptr == 1).map_or("userData".to_string(), |p| p.name.clone());
                for (idx, it) in items.iter().enumerate() {
                    let p = &f.params[idx];
                    let arg = format!("argv[{ai}]");
                    match it {
                        A::Recv => call.push("self".into()),
                        A::Hidden => {
                            if p.ty.base == "void" && p.ty.ptr == 1 {
                                call.push("pc".into());
                            } else {
                                call.push(format!("@{}", p.name));
                            }
                        }
                        A::StructIn { p, k } => {
                            uses_scratch = true;
                            let _ = writeln!(pre, "    {} c{ai}{{}};\n    if (!{}) return JS_EXCEPTION;", p.ty.base, k.read(&arg, &format!("c{ai}")));
                            call.push(format!("&c{ai}"));
                            ts.push(format!("{}: {}", ts_param(&p.name), k.ts(true)));
                            ai += 1;
                        }
                        A::Scalar { p, k } => {
                            let _ = writeln!(pre, "    {} v{ai}{{}};\n    if (!{}) return JS_EXCEPTION;", p.ty.c(), k.read(&arg, &format!("v{ai}")));
                            call.push(format!("v{ai}"));
                            ts.push(format!("{}: {}", ts_param(&p.name), k.ts(true)));
                            ai += 1;
                        }
                        A::StrIn { p, .. } => {
                            uses_scratch = true;
                            let _ = writeln!(pre, "    const char* s{ai} = nullptr;\n    size_t n{ai} = 0;\n    if (!getStr(js, {arg}, s, &s{ai}, &n{ai}, false)) return JS_EXCEPTION;");
                            call.push(format!("s{ai}"));
                            call.push(format!("n{ai}"));
                            ts.push(format!("{}: string", ts_param(&p.name)));
                            ai += 1;
                        }
                        A::Cb { .. } => call.push(format!("&p_{}", f.name)),
                        A::FreeCb { .. } => call.push("&freePromiseCall".into()),
                        A::OutVal { .. } => {
                            let _ = writeln!(pre, "    {} out{idx}{{}};", p.ty.base);
                            call.push(format!("&out{idx}"));
                        }
                        _ => ok = false,
                    }
                }
                if !ok {
                    continue;
                }
                // a StrIn adds two arguments; drop the length partners
                let call: Vec<String> = call.into_iter().filter(|c| !c.starts_with('@')).collect();
                let _ = free;
                let hv = handle_param.map_or("JS_UNDEFINED".to_string(), |h| format!("newNum(js, {})", h.name));
                let ev_type = &event.name;
                let key_field = &a.key_field;
                let a_h = atoms.id(handle_param.map_or("handle", |h| h.name.as_str()));
                let a_e = atoms.id("event");
                let _ = writeln!(o, "{} RF_CALL p_{}({}) {{", cb.ret.c(), f.name, c_params(cb));
                let _ = writeln!(o, "    PromiseCall* pc = static_cast<PromiseCall*>({user});\n    if (!pc || pc->settled || {ev_param}->{key_field} != {done}) return;\n    pc->settled = true;\n    JSContext* js = pc->js;");
                let _ = writeln!(o, "    JSValue answer = JS_NewObject(js);\n    put(js, answer, {a_h}, {hv});\n    put(js, answer, {a_e}, fromC(js, *static_cast<const {ev_type}*>({ev_param})));");
                o.push_str("    settle(pc, true, answer);\n}\n\n");
                let _ = writeln!(o, "JSValue {gname}(JSContext* js, JSValueConst this_val, int argc, JSValueConst* argv) {{\n    (void)argc;\n    RfContext self = ctxOf(js, this_val);\n    if (!self) return JS_EXCEPTION;");
                if uses_scratch {
                    o.push_str("    Scratch s(js);\n");
                }
                o.push_str(&pre);
                o.push_str("    JSValue promise = JS_UNDEFINED;\n    PromiseCall* pc = newPromiseCall(js, &promise);\n    if (!pc) return JS_EXCEPTION;\n");
                let _ = writeln!(o, "    RfResult r = {}({});", f.name, call.join(", "));
                let _ = writeln!(o, "    if (r < 0) {{\n        JS_FreeValue(js, promise);\n        return fail(js, \"{}\", r);\n    }}\n    return promise;\n}}\n", f.name);
                let handle_ts = handle_param.map_or("undefined".to_string(), |h| sname(&h.ty.base));
                let hkey = handle_param.map_or("handle".to_string(), |h| h.name.clone());
                extra.push(Bound {
                    group: plain.group.clone(),
                    name: pname,
                    gname,
                    arity: ai,
                    feature: plain.feature.clone(),
                    decl: format!("{}Async({}): Promise<{{ {hkey}: {handle_ts}; event: {} }}>", plain.name, ts.join(", "), sname(ev_type)),
                    doc: format!("{} The Promise form: it resolves at {done} with the handle and the event (release the handle as with the plain form).", f.doc),
                });
            }
            Channel::AppEvent | Channel::Action => {
                let (ev_struct, kind_field, _) = a.channel.event_struct();
                let Some(es) = m.struct_(ev_struct) else { continue };
                let Some(kf) = es.fields.iter().find(|x| x.name == a.key_field) else { continue };
                let Some(kp) = f.params.iter().find(|p| p.name == a.key_param) else { continue };
                // the key: a string field (with its length) or a value
                let field_is_str = kf.ty.base == "char" && kf.ty.ptr == 1;
                let channel = if a.channel == Channel::Action { "Channel::Action" } else { "Channel::AppEvent" };
                let done = a.done.as_deref().unwrap_or("-1");
                let fail = a.fail.as_deref().unwrap_or("-1");
                let key_expr = if field_is_str {
                    format!("std::string(e.{0} ? e.{0} : \"\", e.{0} ? e.{0}Length : 0)", kf.name)
                } else if kf.ty.ptr > 0 || m.dispatchable(&kf.ty.base) {
                    format!("keyBytes((const void*)e.{})", kf.name)
                } else {
                    format!("keyBytes((uint64_t)e.{})", kf.name)
                };
                let _ = writeln!(o, "bool k_{}(const void* event, const std::string& key) {{\n    const {ev_struct}& e = *static_cast<const {ev_struct}*>(event);\n    return {key_expr} == key;\n}}\n", f.name);
                // the plain call, then a pending answer with the key the call used
                // where the key is: an out (a request id the plain call returns),
                // the receiver (a window), or an argument (a timer's name)
                let skip = owners(m, f).first().map_or(0, |o| Model::recv_params(o.recv));
                let Ok(items) = classify(m, f, skip) else { continue };
                let (mut ai, mut at) = (0usize, None);
                for (idx, it) in items.iter().enumerate() {
                    if f.params[idx].name == kp.name {
                        at = Some((idx < skip, ai));
                    }
                    if matches!(it, A::StrIn { .. } | A::ArrIn { .. } | A::StructIn { .. } | A::Scalar { .. } | A::Cb { .. }) {
                        ai += 1;
                    }
                }
                let mine = match (kp.dir, at) {
                    (Dir::Out, _) => "    std::string key = keyOfResult(js, result);\n".to_string(),
                    (_, Some((true, _))) => "    std::string key = keyOfThis(js, this_val);\n".to_string(),
                    (_, Some((false, i))) if kp.ty.base == "char" => format!("    std::string key = keyOfString(js, argv[{i}]);\n"),
                    (_, Some((false, i))) => format!("    std::string key = keyOfNumber(js, argv[{i}]);\n"),
                    (_, None) => continue,
                };
                let _ = writeln!(o, "JSValue {gname}(JSContext* js, JSValueConst this_val, int argc, JSValueConst* argv) {{");
                let _ = writeln!(o, "    JSValue result = {}(js, this_val, argc, argv);\n    if (JS_IsException(result)) return result;", plain.gname);
                o.push_str(&mine);
                let _ = writeln!(o, "    JS_FreeValue(js, result);\n    return pendingAnswer(js, {channel}, (int32_t){done}, (int32_t){fail}, std::move(key), &k_{});\n}}\n", f.name);
                let _ = kind_field;
                let decl_params = plain.decl.split_once('(').map(|(_, r)| r.rsplit_once(')').map_or("", |(p, _)| p)).unwrap_or("");
                extra.push(Bound {
                    group: plain.group.clone(),
                    name: pname,
                    gname,
                    arity: plain.arity,
                    feature: plain.feature.clone(),
                    decl: format!("{}Async({decl_params}): Promise<{}>", plain.name, sname(ev_struct)),
                    doc: format!("{} The Promise form: it resolves with the {} of the answer (the host gives them to rfqjs::on{}).", f.doc, sname(ev_struct), if a.channel == Channel::Action { "Action" } else { "AppEvent" }),
                });
            }
        }
    }
    o
}

/// The glue of native widgets written in script: one trampoline per
/// callback field of RfNativeWidgetInfo and the structs chained to it, and
/// `registerWidget`. Returns the code and the `NativeWidget` interface.
fn widget_glue(m: &Model, methods: &mut Vec<Bound>) -> (String, String) {
    let spec = m.spec;
    let is_cb = |f: &Field| f.ty.ptr == 0 && m.callback(&f.ty.base).is_some();
    let Some(main) = spec.structs().find(|s| s.fields.iter().any(|f| f.name == "create" && is_cb(f)) && s.fields.iter().any(|f| f.name == "destroy" && is_cb(f))) else {
        return (String::new(), String::new());
    };
    let instance_cb = |f: &Field| spec.callbacks().find(|c| c.name == f.ty.base).filter(|c| c.params.first().is_some_and(|p| p.name == "instance"));
    let chained: Vec<&Struct> = spec
        .structs()
        .filter(|s| {
            let fields: Vec<&Field> = s.fields.iter().filter(|f| f.name != "sType" && f.name != "pNext").collect();
            s.name != main.name && s.stype.is_some() && !fields.is_empty() && fields.iter().all(|f| instance_cb(f).is_some())
        })
        .collect();
    let tables: Vec<&Struct> = std::iter::once(main).chain(chained.iter().copied()).collect();
    let mut o = String::new();
    let mut names = Vec::new();
    let mut fill = String::from("void fillWidgetTables(WidgetTables& t, TypeSlot* slot) {\n");
    let mut dts = String::from("    /** The methods a native widget class may have (see registerWidget of ui.engine.types). All are optional. */\n    interface NativeWidget {\n");
    dts.push_str("        /** Runs once for each new node of the type, before its first callback: read the node's properties into fields here. */\n        create?(widget: Widget): void;\n");
    let mut idx = 0usize;
    for (ti, s) in tables.iter().enumerate() {
        let var = if ti == 0 { "t.main".to_string() } else { format!("t.c{ti}") };
        let _ = writeln!(fill, "    {var} = {{}};\n    {var}.sType = {};", s.stype.clone().unwrap_or_default());
        if ti == 0 {
            if let Some(u) = s.fields.iter().find(|f| f.name != "pNext" && f.ty.base == "void" && f.ty.ptr == 1) {
                let _ = writeln!(fill, "    {var}.{} = slot;", u.name);
            }
            let _ = writeln!(fill, "    {var}.create = &w_create;\n    {var}.destroy = &w_destroy;");
        }
        for f in &s.fields {
            let Some(cb) = instance_cb(f) else { continue };
            let Ok(plan) = cb_plan(m, cb) else { continue };
            let ps: Vec<String> = plan.args.iter().map(|(_, t)| t.clone()).collect();
            tsdoc(&mut dts, "        ", &format!("{} {}", cb.doc, f.doc));
            let _ = writeln!(dts, "        {}?({}): {};", f.name, ps.join(", "), cb_ret_ts(&plan));
            names.push(f.name.clone());
            let fail = plan.ret.as_ref().map_or(String::new(), |k| format!(" {}", fail_value(k, &cb.ret.c())));
            let w = plan.widget.clone().unwrap_or("nullptr".into());
            let _ = writeln!(o, "{} RF_CALL w_{}({}) {{", cb.ret.c(), f.name, c_params(cb));
            let _ = writeln!(o, "    WidgetBox* box = static_cast<WidgetBox*>({});\n    JSValue fn = widgetMethod(box, {w}, {idx});\n    if (JS_IsUndefined(fn)) return{fail};\n    JSContext* js = box->slot->js;", plan.ud);
            o.push_str(&cb_call(&plan, cb, "box->obj", &format!("widgetError(box, {w}, \"{}\")", f.name), true));
            o.push_str("}\n\n");
            let _ = writeln!(fill, "    {var}.{} = slot->has[{idx}] ? &w_{} : nullptr;", f.name, f.name);
            idx += 1;
        }
    }
    fill.push_str("    const void** next = &t.main.pNext;\n");
    for (ti, s) in tables.iter().enumerate().skip(1) {
        let set: Vec<String> = s.fields.iter().filter(|f| instance_cb(f).is_some()).map(|f| format!("t.c{ti}.{}", f.name)).collect();
        let _ = writeln!(fill, "    if ({}) {{ *next = &t.c{ti}; next = &t.c{ti}.pNext; }}", set.join(" || "));
    }
    fill.push_str("    (void)next;\n}\n\n");
    dts.push_str("    }\n\n");
    let mut head = String::from("// ---- native widgets written in script ----\n\n");
    let _ = writeln!(head, "constexpr size_t kWidgetMethodCount = {idx};\nconst char* const kWidgetMethods[kWidgetMethodCount] = {{");
    for n in &names {
        let _ = writeln!(head, "    \"{n}\",");
    }
    head.push_str("};\n\nstruct WidgetTables {\n");
    for (ti, s) in tables.iter().enumerate() {
        let _ = writeln!(head, "    {} {};", s.name, if ti == 0 { "main".to_string() } else { format!("c{ti}") });
    }
    head.push_str("};\n\n#define RFQJS_HAS_WIDGETS 1\n\n");
    head.push_str(WIDGET_RUNTIME);
    let owner = if spec.group("ui.engine.types").is_some() { "ui.engine.types" } else { "ui" };
    methods.push(Bound {
        group: owner.into(),
        name: "registerWidget".into(),
        gname: "g_registerWidget".into(),
        arity: 2,
        feature: None,
        decl: "registerWidget(info: Init<TypeCreateInfo>, widgetClass: new () => NativeWidget): number".into(),
        doc: "Register a JS class as the node type info.name (a native widget). Its methods are the callbacks (see NativeWidget); an optional create(widget) runs for each new node. Registering the same name again (a hot reload) moves the existing nodes to the new class and keeps their own fields.".into(),
    });
    (format!("{head}{o}{fill}{REGISTER_WIDGET}"), dts)
}

/// The short forms of signals: `ui.data.set`, `ui.data.setComputed`,
/// `ui.data.signal` (a handle with `.value`).
fn signal_methods(spec: &Spec, methods: &mut Vec<Bound>) -> String {
    if !(spec.funcs().any(|f| f.name == "rfWriteSignals") && spec.funcs().any(|f| f.name == "rfGetSignal")) {
        return String::new();
    }
    let owner = if spec.group("ui.data").is_some() { "ui.data" } else { "ui" };
    let b = |name: &str, gname: &str, arity: usize, decl: &str, doc: &str| Bound { group: owner.into(), name: name.into(), gname: gname.into(), arity, feature: None, decl: decl.into(), doc: doc.into() };
    methods.push(b("set", "g_setSignal", 2, "set(path: string, value: Value): void", "Write one signal: the short form of write with one RF_SIGNAL_OP_SET. Its readers follow at the next update."));
    methods.push(b("setComputed", "g_setComputed", 2, "setComputed(path: string, expression: string): void", "Make path a computed signal of an expression ('cart.price * cart.qty'). It finds what it reads by itself, and it is computed only when it is read and stale."));
    methods.push(b("signal", "g_signal", 2, "signal<T extends Value = Value>(path: string, initial?: T): Signal<T>", "A handle of the signal at path: read and write it with .value. A signal that has a value keeps it (also over a hot reload); one with no value gets initial."));
    String::from(
        "    /** A handle of one signal (ui.data.signal): read and write it with .value. The markup that reads the signal follows at the next update. */
    interface Signal<T extends Value = Value> {
        /** The value now (a computed signal is computed when it is stale). undefined: the signal has no value. */
        value: T;
        /** The path of the signal. */
        readonly path: string;
        /** The value now. */
        get(): T;
        /** Write the value. An equal value does nothing. */
        set(value: T): void;
    }

",
    )
}

#[allow(clippy::too_many_arguments)]
fn dts_file(spec: &Spec, m: &Model, enums: &str, structs: &str, cbs: &str, methods: &[Bound], widget: &str, signals: &str, handles: &[String]) -> String {
    let mut o = String::from(DTS_HEAD);
    o.push_str(enums);
    o.push_str(structs);
    o.push_str(cbs);
    o.push_str(widget);
    o.push_str(signals);
    // the objects
    for g in spec.groups() {
        let class = class_of(m, &g.path);
        tsdoc(&mut o, "    ", &g.doc);
        let _ = writeln!(o, "    interface {class} {{");
        for c in m.children(&g.path) {
            tsdoc(&mut o, "        ", &c.doc);
            let _ = writeln!(o, "        readonly {}: {};", c.leaf(), class_of(m, &c.path));
        }
        if g.path == "node" {
            o.push_str(NODE_EXTRAS);
        }
        for b in methods.iter().filter(|b| b.group == g.path) {
            let doc = match b.feature.as_deref() {
                Some(f) => format!("{} (Only in a library with the feature {f}.)", b.doc),
                None => b.doc.clone(),
            };
            tsdoc(&mut o, "        ", &doc);
            let _ = writeln!(o, "        {};", b.decl);
        }
        o.push_str("    }\n\n");
    }
    for h in handles {
        if spec.groups().any(|g| g.parent().is_none() && g.handle.as_deref() == Some(h.as_str())) {
            continue;
        }
        if let Some(hd) = spec.handle(h) {
            tsdoc(&mut o, "    ", &crate::emit_c::handle_doc(hd));
        }
        let _ = writeln!(o, "    interface {} {{}}\n", sname(h));
    }
    // the free groups are objects of `rf`
    for g in spec.groups().filter(|g| g.parent().is_none() && g.handle.is_none()) {
        tsdoc(&mut o, "    ", &g.doc);
        let _ = writeln!(o, "    const {}: {};", g.path, class_of(m, &g.path));
    }
    o.push_str("}\n\n/** The context of the host: the UI that scripts change (the group `ui` of the spec). */\ndeclare const ui: rf.Context;\n");
    o
}

fn header(spec: &Spec, m: &Model) -> String {
    let mut o = String::from(HEADER_HEAD);
    for s in spec.structs() {
        if s.name == "RfValue" || struct_ok(m, s) {
            let _ = writeln!(o, "JSValue toJS(JSContext* js, const {}& value);", s.name);
        }
    }
    o.push_str("\n} // namespace rfqjs\n");
    o
}

const HEADER_HEAD: &str = r#"// renderfi_qjs.h: generated by rf-gen from spec/renderfi.rfspec. Do not edit.
// QuickJS bindings for the renderfi C API. Build renderfi_qjs.cpp into the
// host together with QuickJS (quickjs-ng; examples/quickjs shows how). Rules
// and limits: crates/rf-gen/src/emit_quickjs.rs and docs/guide/typescript.md.
#pragma once
#include <quickjs.h>
#include <renderfi/renderfi.h>
#include <string>

namespace rfqjs {

/// Which functions install puts into the objects.
enum class Features {
    /// Only the functions of the parts this library has (rfGetFeatures): a
    /// script that calls a function of a part that is left out gets a
    /// TypeError (the method is not there).
    Present,
    /// Every function. One of a part that is left out throws
    /// (RF_ERROR_FEATURE_NOT_PRESENT) when it is called.
    All,
};

/// Put the API into a JS context: the global `ui` (the context `ui` with
/// its parts) and the global `rf` (the groups without a handle, such as
/// `rf.trace`). Call it once for each JSContext, before scripts run. A
/// negative result: the context could not be made ready.
int install(JSContext* js, RfContext ui, Features features = Features::Present);

/// Release what the bindings keep for a JS context: the callbacks given to
/// the library, the classes of script widgets and the answers that are
/// waiting. Call it after the renderfi context is destroyed and before the
/// JS context is freed.
void shutdown(JSContext* js);

/// The renderfi context a JS context was installed with.
RfContext context(JSContext* js);

/// A host's own pointer in the JS context (the bindings use the context's
/// opaque pointer themselves).
void setHostData(JSContext* js, void* data);
void* hostData(JSContext* js);

/// A Node object of a node handle.
JSValue node(JSContext* js, RfNode node);

/// The node handle of a Node object (0 for anything else).
RfNode toNode(JSContext* js, JSValueConst value);

/// "file:line: message" of an exception value (its stack names the place).
std::string describe(JSContext* js, JSValueConst exception);

/// Called when a script callback (a method of a script widget, a callback
/// function) threw, before the bindings report it. `exception` is the
/// thrown value, so a host that knows where the code came from (a script
/// section of markup) can add a report of its own with the line.
typedef void (*ErrorHook)(JSContext* js, JSValueConst exception, RfContext context, void* user);

/// Set the error hook of the process (NULL: none).
void setErrorHook(ErrorHook hook, void* user);

/// Called after every callback from the library into script that is not
/// inside another script call: the host runs its jobs (Promise
/// reactions) there. NULL: the bindings run the pending jobs themselves.
typedef void (*AfterCallHook)(JSContext* js, void* user);
void setAfterCallHook(AfterCallHook hook, void* user);

/// Give an action to the Promise forms of `async=action` functions
/// (`ui.setTimerAsync`): the host calls it for every action it takes.
void onAction(JSContext* js, const RfAction& action);

/// Give an app event to the Promise forms of `async=app-event` functions.
void onAppEvent(JSContext* js, const RfAppEvent& event);

/// The API as TypeScript declarations (the text of renderfi.d.ts), for
/// the completion of a host.
const char* declarations();

/// A JS object of a C struct (a copy: strings are copied).
"#;

const DTS_HEAD: &str = r#"// renderfi.d.ts: generated by rf-gen from spec/renderfi.rfspec. Do not edit.
// The renderfi API as the QuickJS bindings give it to scripts (rules:
// crates/rf-gen/src/emit_quickjs.rs, docs/guide/typescript.md). Put this file
// in the `include` (or `files`) of a tsconfig.json: VS Code then types `ui`,
// the nodes and every struct, with the docs of the spec. Use a `lib`
// without DOM: renderfi has its own Node and Window.

declare namespace rf {
    /** What you pass for a struct: a plain object; a field left out is zero (the default). */
    type Init<T> = { [K in keyof T]?: T[K] extends Node ? T[K] : T[K] extends (infer U)[] ? Init<U>[] : T[K] extends object ? Init<T[K]> : T[K] };

    /** An RfValue: a string, a number (an integer is INT, else FLOAT), a boolean, null (NULL), a Node, or an object for the other types (COLOR, LENGTH, EDGES, ATOM). Read back: COLOR and ATOM are numbers, EDGES an array of four. */
    type Value = string | number | boolean | null | undefined | Node | number[] | { type: ValueType; integer?: number; number?: number[]; string?: string; unit?: LengthUnit };

"#;

const NODE_EXTRAS: &str = r#"        /** The node handle as a number (a BigInt above 2^53). */
        readonly id: number;
        /** The same node as other. Two Node objects of one node are not ===. */
        equals(other: Node | null | undefined): boolean;
        /** True for the null node (0). */
        isNull(): boolean;
"#;

const RUNTIME_HEAD: &str = r#"#include "renderfi_qjs.h"
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <initializer_list>
#include <map>
#include <string>
#include <utility>
#include <vector>

namespace {

"#;

const RUNTIME_CORE: &str = r#"// ---- runtime ----

// The names of an enum or of the bits of flags.
struct EnumName {
    const char* name;
    int64_t value;
};
struct EnumTable {
    const char* type;
    const EnumName* items;
    size_t count;
    bool flags;
};


// What the bindings keep for one JS context (its opaque pointer).
struct Callback;
struct TypeSlot;
struct PromiseCall;
enum class Channel { Action, AppEvent };
struct Pending {
    Channel channel;
    int32_t done;
    int32_t fail;
    std::string key;
    bool (*matches)(const void* event, const std::string& key);
    JSValue resolve;
    JSValue reject;
};
struct Rt {
    RfContext ui = nullptr;
    void* host = nullptr;
    JSAtom atoms[kAtomCount] = {};
    JSAtom widgetAtoms[64] = {};
    JSValue nodeProto = JS_UNDEFINED;
    std::map<std::string, JSValue> partProtos; // node parts by path
    JSValue signalProto = JS_UNDEFINED;
    std::map<std::pair<std::string, const void*>, Callback*> slots;
    std::map<std::string, TypeSlot*> widgetTypes;
    std::vector<Pending> pending;
    std::vector<PromiseCall*> calls;
    int depth = 0;
};

JSClassID g_classCtx = 0;    // the context and its parts: the opaque is the RfContext
JSClassID g_classNode = 0;   // a node and its parts: the opaque is the node (or a box of it)
JSClassID g_classSignal = 0; // a signal handle

Rt* rt(JSContext* js) { return static_cast<Rt*>(JS_GetContextOpaque(js)); }

inline JSAtom atomOf(JSContext* js, int idx) { return rt(js)->atoms[idx]; }

// The host's error hook and after-call hook.
rfqjs::ErrorHook g_errorHook = nullptr;
void* g_errorUser = nullptr;
rfqjs::AfterCallHook g_afterHook = nullptr;
void* g_afterUser = nullptr;

const char* resultName(RfResult r);

JSValue throwArg(JSContext* js, const std::string& msg) { return JS_ThrowTypeError(js, "%s", msg.c_str()); }

// A C function failed: an Error with the library's message, and `code`.
JSValue fail(JSContext* js, const char* fn, RfResult r) {
    const char* m = nullptr;
    size_t n = 0;
    rfGetLastError(nullptr, &m, &n);
    std::string msg = std::string(fn) + " failed (" + resultName(r) + ")";
    if (m && n) msg += ": " + std::string(m, n);
    JSValue e = JS_NewError(js);
    JS_SetPropertyStr(js, e, "message", JS_NewStringLen(js, msg.data(), msg.size()));
    JS_SetPropertyStr(js, e, "code", JS_NewString(js, resultName(r)));
    return JS_Throw(js, e);
}

bool isNullish(JSValueConst v) { return JS_IsUndefined(v) || JS_IsNull(v); }

// Memory for the C copies of JS values during one call.
struct Scratch {
    JSContext* js;
    std::vector<void*> blocks;
    std::vector<const char*> strings;
    explicit Scratch(JSContext* c) : js(c) {}
    Scratch(const Scratch&) = delete;
    Scratch& operator=(const Scratch&) = delete;
    ~Scratch() {
        for (void* b : blocks) std::free(b);
        for (const char* s : strings) JS_FreeCString(js, s);
    }
    template <class T> T* alloc(size_t n) {
        void* p = std::calloc(n ? n : 1, sizeof(T));
        if (!p) std::abort();
        blocks.push_back(p);
        return static_cast<T*>(p);
    }
};

// Handles that are valid only during a callback (Widget, Painter, ...):
// the ones of the running callbacks. Checked before every use.
thread_local std::vector<const void*> t_live;

struct LiveScope {
    size_t mark;
    explicit LiveScope(std::initializer_list<const void*> hs) : mark(t_live.size()) { t_live.insert(t_live.end(), hs); }
    ~LiveScope() { t_live.resize(mark); }
    LiveScope(const LiveScope&) = delete;
    LiveScope& operator=(const LiveScope&) = delete;
};

bool isLive(const void* h) {
    for (size_t i = t_live.size(); h && i-- > 0;)
        if (t_live[i] == h) return true;
    return false;
}

// A handle made during a callback (a text layout) lives as long as that callback.
void addLive(const void* h) {
    if (h) t_live.push_back(h);
}

// A script function given to the library as a callback (the user data).
struct Callback {
    JSContext* js;
    JSValue fn;
    RfContext ctx; // where errors are reported
};

Callback* newCallback(JSContext* js, JSValueConst fn) {
    return new Callback{js, JS_DupValue(js, fn), rt(js)->ui};
}

void releaseCallback(Callback* c) {
    if (!c) return;
    JS_FreeValue(c->js, c->fn);
    delete c;
}

void RF_CALL freeCallback(void* p) { releaseCallback(static_cast<Callback*>(p)); }

// The slot key of a thing that a function made for a handle (a watch of a
// context): the handle's address moved by the thing's id.
const void* slotKey(const void* self, uint64_t id) { return static_cast<const char*>(self) + id; }

// The callback a function keeps (per function and handle) until it is set again.
void setSlot(JSContext* js, const char* fn, const void* key, Callback* cb) {
    Callback*& slot = rt(js)->slots[{fn, key}];
    releaseCallback(slot);
    slot = cb;
}

// Run the Promise jobs after a call from the library into script that is
// not inside another script call (as a browser runs microtasks after a task).
void endCall(JSContext* js) {
    Rt* r = rt(js);
    if (r->depth > 0) return;
    if (g_afterHook) {
        g_afterHook(js, g_afterUser);
        return;
    }
    JSContext* c = nullptr;
    while (JS_IsJobPending(JS_GetRuntime(js)))
        if (JS_ExecutePendingJob(JS_GetRuntime(js), &c) < 0) break;
}

JSValue callScript(JSContext* js, JSValueConst fn, JSValueConst self, int argc, JSValue* argv) {
    Rt* r = rt(js);
    r->depth++;
    JSValue v = JS_Call(js, fn, self, argc, argv);
    r->depth--;
    return v;
}

std::string describe(JSContext* js, JSValueConst e);

void report(RfContext ctx, RfSeverity severity, const std::string& msg) {
    if (!ctx) {
        std::fprintf(stderr, "renderfi script: %s\n", msg.c_str());
        return;
    }
    RfDiagnostic d{};
    d.sType = RF_STRUCTURE_TYPE_DIAGNOSTIC;
    d.severity = severity;
    d.message = msg.data();
    d.messageLength = msg.size();
    rfReportDiagnostic(ctx, &d);
}

void callbackError(JSContext* js, RfContext ctx, const char* what) {
    JSValue e = JS_GetException(js);
    if (g_errorHook) g_errorHook(js, e, ctx, g_errorUser);
    report(ctx, RF_SEVERITY_ERROR, std::string(what) + ": " + describe(js, e));
    JS_FreeValue(js, e);
}

// "file:line: message" of an exception: the first place of its stack.
std::string describe(JSContext* js, JSValueConst e) {
    std::string msg;
    if (const char* s = JS_ToCString(js, e)) {
        msg = s;
        JS_FreeCString(js, s);
    }
    if (!JS_IsObject(e)) return msg;
    JSValue st = JS_GetPropertyStr(js, e, "stack");
    std::string where;
    if (const char* s = JS_IsString(st) ? JS_ToCString(js, st) : nullptr) {
        std::string stack = s;
        JS_FreeCString(js, s);
        // "    at f (file:12:5)" or "    at file:12:5"
        size_t at = stack.find("at ");
        if (at != std::string::npos) {
            size_t end = stack.find('\n', at);
            std::string line = stack.substr(at + 3, end == std::string::npos ? std::string::npos : end - at - 3);
            size_t open = line.rfind('(');
            if (open != std::string::npos) line = line.substr(open + 1, line.size() - open - 2);
            // file:line:column -> file:line
            size_t c2 = line.rfind(':');
            size_t c1 = c2 == std::string::npos ? std::string::npos : line.rfind(':', c2 - 1);
            where = c1 == std::string::npos ? line : line.substr(0, c2);
        }
    }
    JS_FreeValue(js, st);
    return where.empty() ? msg : where + ": " + msg;
}

"#;

const RUNTIME_CONVERT: &str = r#"// ---- JS values to C values and back ----

bool getNumber(JSContext* js, JSValueConst v, double* out) {
    if (JS_IsNumber(v)) return JS_ToFloat64(js, out, v) == 0;
    if (JS_IsBool(v)) {
        *out = JS_ToBool(js, v) > 0 ? 1 : 0;
        return true;
    }
    if (JS_IsBigInt(v)) {
        int64_t i = 0;
        if (JS_ToBigInt64(js, &i, v) < 0) return false;
        *out = (double)i;
        return true;
    }
    if (isNullish(v)) {
        *out = 0;
        return true;
    }
    JS_ThrowTypeError(js, "expected a number");
    return false;
}

template <class T> bool getNum(JSContext* js, JSValueConst v, T* out) {
    if constexpr (sizeof(T) == 8 && !std::is_floating_point_v<T>) {
        if (JS_IsBigInt(v)) {
            int64_t i = 0;
            if (JS_ToBigInt64(js, &i, v) < 0) return false;
            *out = (T)i;
            return true;
        }
        if (JS_IsNumber(v)) {
            int64_t i = 0;
            if (JS_ToInt64(js, &i, v) < 0) return false;
            *out = (T)i;
            return true;
        }
    }
    if constexpr (std::is_same_v<T, int32_t>) {
        if (JS_VALUE_GET_TAG(v) == JS_TAG_INT) {
            *out = JS_VALUE_GET_INT(v);
            return true;
        }
    }
    double d = 0;
    if (!getNumber(js, v, &d)) return false;
    if constexpr (std::is_floating_point_v<T>)
        *out = (T)d;
    else if constexpr (std::is_signed_v<T>)
        *out = (T)(int64_t)d;
    else
        *out = d < 0 ? (T)(int64_t)d : (T)(uint64_t)d;
    return true;
}

template <class T> JSValue newNum(JSContext* js, T v) {
    if constexpr (std::is_floating_point_v<T>)
        return JS_NewFloat64(js, (double)v);
    else if constexpr (sizeof(T) <= 4 && std::is_signed_v<T>)
        return JS_NewInt32(js, (int32_t)v);
    else if constexpr (sizeof(T) <= 4)
        return JS_NewUint32(js, (uint32_t)v);
    else if constexpr (std::is_signed_v<T>)
        return (v >= -(int64_t(1) << 53) && v <= (int64_t(1) << 53)) ? JS_NewInt64(js, (int64_t)v) : JS_NewBigInt64(js, (int64_t)v);
    else
        return v <= (uint64_t(1) << 53) ? JS_NewInt64(js, (int64_t)v) : JS_NewBigUint64(js, (uint64_t)v);
}

bool getBool(JSContext* js, JSValueConst v, RfBool32* out) {
    int b = JS_ToBool(js, v);
    if (b < 0) return false;
    *out = b ? 1 : 0;
    return true;
}

// A string: a pointer and a length (freed with the scratch). Optional:
// undefined and null give NULL.
bool getStr(JSContext* js, JSValueConst v, Scratch& s, const char** p, size_t* n, bool optional = true) {
    if (isNullish(v)) {
        if (!optional) {
            JS_ThrowTypeError(js, "expected a string");
            return false;
        }
        *p = nullptr;
        *n = 0;
        return true;
    }
    size_t len = 0;
    const char* c = JS_ToCStringLen(js, &len, v);
    if (!c) return false;
    s.strings.push_back(c);
    *p = c;
    *n = len;
    return true;
}

bool getCStr(JSContext* js, JSValueConst v, Scratch& s, const char** p) {
    size_t n = 0;
    return getStr(js, v, s, p, &n);
}

JSValue newStr(JSContext* js, const char* p, size_t n) { return p ? JS_NewStringLen(js, p, n) : JS_NULL; }
JSValue newCStr(JSContext* js, const char* p) { return p ? JS_NewString(js, p) : JS_NULL; }

bool getAtom(JSContext* js, JSValueConst v, RfAtom* out) {
    if (JS_IsString(v)) {
        size_t n = 0;
        const char* c = JS_ToCStringLen(js, &n, v);
        if (!c) return false;
        *out = rfIntern(rt(js)->ui, c, n);
        JS_FreeCString(js, c);
        return true;
    }
    return getNum(js, v, out);
}

template <class T> bool getEnum(JSContext* js, JSValueConst v, const EnumTable& t, T* out) {
    if (JS_IsString(v)) {
        const char* c = JS_ToCString(js, v);
        if (!c) return false;
        for (size_t i = 0; i < t.count; i++) {
            if (std::strcmp(t.items[i].name, c) == 0) {
                *out = (T)t.items[i].value;
                JS_FreeCString(js, c);
                return true;
            }
        }
        std::string msg = std::string("'") + c + "' is not a value of " + t.type + " (";
        for (size_t i = 0; i < t.count && i < 12; i++) msg += std::string(i ? ", " : "") + t.items[i].name;
        msg += t.count > 12 ? ", ...)" : ")";
        JS_FreeCString(js, c);
        JS_ThrowTypeError(js, "%s", msg.c_str());
        return false;
    }
    int64_t i = 0;
    if (!getNum(js, v, &i)) return false;
    *out = (T)i;
    return true;
}

template <class T> bool getFlags(JSContext* js, JSValueConst v, const EnumTable& t, T* out) {
    if (JS_IsArray(v)) {
        int64_t n = 0;
        if (JS_GetLength(js, v, &n) < 0) return false;
        uint64_t bits = 0;
        for (int64_t i = 0; i < n; i++) {
            JSValue e = JS_GetPropertyInt64(js, v, i);
            int64_t b = 0;
            bool ok = getEnum(js, e, t, &b);
            JS_FreeValue(js, e);
            if (!ok) return false;
            bits |= (uint64_t)b;
        }
        *out = (T)bits;
        return true;
    }
    if (JS_IsString(v)) {
        int64_t b = 0;
        if (!getEnum(js, v, t, &b)) return false;
        *out = (T)b;
        return true;
    }
    return getNum(js, v, out);
}

JSValue newEnum(JSContext* js, const EnumTable& t, int32_t v) {
    for (size_t i = 0; i < t.count; i++)
        if (t.items[i].value == v) return JS_NewString(js, t.items[i].name);
    return JS_NewInt32(js, v); // a value of an extension
}

// Nodes: the handle is in the opaque pointer (in a box on 32-bit CPUs).
#if UINTPTR_MAX >= UINT64_MAX
void* nodeBox(RfNode n) { return reinterpret_cast<void*>((uintptr_t)n); }
RfNode nodeOfBox(void* p) { return (RfNode)(uintptr_t)p; }
void freeNodeBox(void*) {}
#else
void* nodeBox(RfNode n) { return new RfNode(n); }
RfNode nodeOfBox(void* p) { return p ? *static_cast<RfNode*>(p) : 0; }
void freeNodeBox(void* p) { delete static_cast<RfNode*>(p); }
#endif

JSValue newNodeWith(JSContext* js, RfNode n, JSValueConst proto) {
    JSValue o = JS_NewObjectProtoClass(js, proto, g_classNode);
    if (JS_IsException(o)) return o;
    JS_SetOpaque(o, nodeBox(n));
    return o;
}

JSValue newNode(JSContext* js, RfNode n) { return newNodeWith(js, n, rt(js)->nodeProto); }

bool getNode(JSContext* js, JSValueConst v, RfNode* out) {
    if (isNullish(v)) {
        *out = 0;
        return true;
    }
    if (JS_GetClassID(v) == g_classNode) {
        *out = nodeOfBox(JS_GetOpaque(v, g_classNode));
        return true;
    }
    if (JS_IsNumber(v) || JS_IsBigInt(v)) return getNum(js, v, out);
    JS_ThrowTypeError(js, "expected a Node");
    return false;
}

bool nodeOf(JSContext* js, JSValueConst self, RfContext* ctx, RfNode* node) {
    if (JS_GetClassID(self) != g_classNode) {
        JS_ThrowTypeError(js, "a Node method called on something that is not a Node");
        return false;
    }
    *node = nodeOfBox(JS_GetOpaque(self, g_classNode));
    *ctx = rt(js)->ui;
    return true;
}

RfContext ctxOf(JSContext* js, JSValueConst self) {
    void* p = JS_GetOpaque(self, g_classCtx);
    if (!p) JS_ThrowTypeError(js, "a method of ui called on something that is not ui or one of its parts");
    return static_cast<RfContext>(p);
}

template <class T> bool getHandle(JSContext* js, JSValueConst v, JSClassID id, const char* type, bool scoped, T* out) {
    if (isNullish(v)) {
        *out = nullptr;
        return true;
    }
    void* p = JS_GetOpaque(v, id);
    if (!p) {
        JS_ThrowTypeError(js, "expected a %s", type);
        return false;
    }
    if (scoped && !isLive(p)) {
        JS_ThrowTypeError(js, "%s used outside the callback that gave it (it is valid only during that callback)", type);
        return false;
    }
    *out = static_cast<T>(p);
    return true;
}

JSValue newHandle(JSContext* js, JSClassID id, void* p) {
    if (!p) return JS_NULL;
    JSValue o = JS_NewObjectClass(js, (int)id);
    if (JS_IsException(o)) return o;
    JS_SetOpaque(o, p);
    return o;
}

bool getCallback(JSContext* js, JSValueConst v, Callback** out) {
    if (isNullish(v)) {
        *out = nullptr;
        return true;
    }
    if (!JS_IsFunction(js, v)) {
        JS_ThrowTypeError(js, "expected a function");
        return false;
    }
    *out = newCallback(js, v);
    return true;
}

typedef JSValue (*Getter)(JSContext*, JSValueConst);
typedef JSValue (*Setter)(JSContext*, JSValueConst, JSValueConst);

void defineFn(JSContext* js, JSValueConst obj, const char* name, JSCFunction* fn, int arity) {
    JS_DefinePropertyValueStr(js, obj, name, JS_NewCFunction2(js, fn, name, arity, JS_CFUNC_generic, 0), JS_PROP_WRITABLE | JS_PROP_CONFIGURABLE);
}

void defineAccessor(JSContext* js, JSValueConst obj, const char* name, JSValue getter, JSValue setter) {
    JSAtom a = JS_NewAtom(js, name);
    int flags = JS_PROP_HAS_GET | JS_PROP_CONFIGURABLE | (JS_IsUndefined(setter) ? 0 : JS_PROP_HAS_SET);
    JS_DefineProperty(js, obj, a, JS_UNDEFINED, getter, setter, flags);
    JS_FreeValue(js, getter);
    JS_FreeValue(js, setter);
    JS_FreeAtom(js, a);
}

void defineGetSet(JSContext* js, JSValueConst obj, const char* name, Getter get, Setter set) {
    JSCFunctionType g;
    g.getter = get;
    JSValue sf = JS_UNDEFINED;
    if (set) {
        JSCFunctionType st;
        st.setter = set;
        sf = JS_NewCFunction2(js, st.generic, name, 1, JS_CFUNC_setter, 0);
    }
    defineAccessor(js, obj, name, JS_NewCFunction2(js, g.generic, name, 0, JS_CFUNC_getter, 0), sf);
}

JSValue newCtx(JSContext* js, RfContext c) {
    if (!c || c != rt(js)->ui) return JS_NULL; // scripts see only their own context
    JSValue g = JS_GetGlobalObject(js);
    JSValue u = JS_GetPropertyStr(js, g, "ui");
    JS_FreeValue(js, g);
    return u;
}

bool getCtx(JSContext* js, JSValueConst v, RfContext* out) {
    if (isNullish(v)) {
        *out = nullptr;
        return true;
    }
    void* p = JS_GetOpaque(v, g_classCtx);
    if (!p) {
        JS_ThrowTypeError(js, "expected ui (the context)");
        return false;
    }
    *out = static_cast<RfContext>(p);
    return true;
}

bool isObjectArg(JSContext* js, JSValueConst v, const char* type) {
    if (JS_IsObject(v)) return true;
    if (!isNullish(v)) JS_ThrowTypeError(js, "expected an object for %s", type);
    return false;
}

// Read the field `atom` of an object, when it is there.
template <class F> bool field(JSContext* js, JSValueConst obj, int atom, F&& read) {
    JSValue f = JS_GetProperty(js, obj, atomOf(js, atom));
    if (JS_IsException(f)) return false;
    bool ok = JS_IsUndefined(f) || read(f);
    JS_FreeValue(js, f);
    return ok;
}

void put(JSContext* js, JSValueConst obj, int atom, JSValue v) { JS_DefinePropertyValue(js, obj, atomOf(js, atom), v, JS_PROP_C_W_E); }

bool readNumberField(JSContext* js, JSValueConst obj, const char* name, double* out) {
    JSValue f = JS_GetPropertyStr(js, obj, name);
    bool ok = getNumber(js, f, out);
    JS_FreeValue(js, f);
    if (!ok) JS_FreeValue(js, JS_GetException(js));
    return ok;
}

// A JS array (or a typed array of numbers) into C values; `count` gets the length.
template <class T, class N, class F> bool getArray(JSContext* js, JSValueConst v, Scratch& s, T** out, N&& count, F&& read) {
    *out = nullptr;
    count(0);
    if (isNullish(v)) return true;
    int64_t n = 0;
    if (JS_GetLength(js, v, &n) < 0) return false;
    T* p = s.alloc<std::remove_const_t<T>>((size_t)n);
    for (int64_t i = 0; i < n; i++) {
        JSValue e = JS_GetPropertyInt64(js, v, i);
        bool ok = read(e, const_cast<std::remove_const_t<T>&>(p[i]));
        JS_FreeValue(js, e);
        if (!ok) return false;
    }
    *out = p;
    count((size_t)n);
    return true;
}

template <class T, size_t N, class F> bool getFixed(JSContext* js, JSValueConst v, T (&out)[N], size_t n, F&& read) {
    int64_t len = 0;
    if (JS_GetLength(js, v, &len) < 0) return false;
    for (int64_t i = 0; i < len && (size_t)i < n; i++) {
        JSValue e = JS_GetPropertyInt64(js, v, i);
        bool ok = read(e, out[i]);
        JS_FreeValue(js, e);
        if (!ok) return false;
    }
    return true;
}

template <class T, class F> JSValue newArray(JSContext* js, const T* p, size_t n, F&& make) {
    JSValue a = JS_NewArray(js);
    for (size_t i = 0; p && i < n; i++) JS_SetPropertyInt64(js, a, (int64_t)i, make(p[i]));
    return a;
}

template <class T, class F> JSValue newFixed(JSContext* js, const T* p, size_t n, F&& make) { return newArray(js, p, n, make); }

// The bytes of a value, for the key of an answer.
template <class T> std::string keyBytes(const T& v) { return std::string(reinterpret_cast<const char*>(&v), sizeof v); }

"#;

const RUNTIME_PROMISE: &str = r#"// ---- Promises: async=callback forms and answers of the host ----

struct PromiseCall {
    JSContext* js;
    JSValue resolve;
    JSValue reject;
    bool settled = false;
};

PromiseCall* newPromiseCall(JSContext* js, JSValue* promise) {
    JSValue funcs[2];
    *promise = JS_NewPromiseCapability(js, funcs);
    if (JS_IsException(*promise)) return nullptr;
    PromiseCall* pc = new PromiseCall{js, funcs[0], funcs[1]};
    rt(js)->calls.push_back(pc);
    return pc;
}

void dropPromiseCall(PromiseCall* pc) {
    JSContext* js = pc->js;
    if (Rt* r = rt(js)) {
        for (size_t i = 0; i < r->calls.size(); i++)
            if (r->calls[i] == pc) {
                r->calls.erase(r->calls.begin() + (long)i);
                break;
            }
    }
    JS_FreeValue(js, pc->resolve);
    JS_FreeValue(js, pc->reject);
    delete pc;
}

void settle(PromiseCall* pc, bool ok, JSValue value) {
    JSContext* js = pc->js;
    JSValue r = JS_Call(js, ok ? pc->resolve : pc->reject, JS_UNDEFINED, 1, &value);
    JS_FreeValue(js, value);
    JS_FreeValue(js, r);
    endCall(js);
}

void RF_CALL freePromiseCall(void* p) {
    PromiseCall* pc = static_cast<PromiseCall*>(p);
    if (!pc->settled) {
        pc->settled = true;
        JSContext* js = pc->js;
        JSValue e = JS_NewError(js);
        JS_SetPropertyStr(js, e, "message", JS_NewString(js, "the request was released before it ended"));
        settle(pc, false, e);
    }
    dropPromiseCall(pc);
}

std::string keyOfResult(JSContext* js, JSValueConst v) {
    uint64_t k = 0;
    getNum(js, v, &k);
    return keyBytes(k);
}

std::string keyOfString(JSContext* js, JSValueConst v) {
    size_t n = 0;
    const char* c = JS_ToCStringLen(js, &n, v);
    std::string s(c ? c : "", c ? n : 0);
    if (c) JS_FreeCString(js, c);
    return s;
}

std::string keyOfThis(JSContext*, JSValueConst self) {
    // a handle object: its pointer
    return keyBytes((const void*)JS_GetOpaque(self, JS_GetClassID(self)));
}

[[maybe_unused]] std::string keyOfNumber(JSContext* js, JSValueConst v) {
    uint64_t k = 0;
    getNum(js, v, &k);
    return keyBytes(k);
}

JSValue pendingAnswer(JSContext* js, Channel channel, int32_t done, int32_t failed, std::string key, bool (*matches)(const void*, const std::string&)) {
    JSValue funcs[2];
    JSValue promise = JS_NewPromiseCapability(js, funcs);
    if (JS_IsException(promise)) return promise;
    rt(js)->pending.push_back(Pending{channel, done, failed, std::move(key), matches, funcs[0], funcs[1]});
    return promise;
}

void answer(JSContext* js, Channel channel, int32_t kind, const void* event, JSValue (*make)(JSContext*, const void*)) {
    Rt* r = rt(js);
    if (!r) return;
    for (size_t i = 0; i < r->pending.size();) {
        Pending& p = r->pending[i];
        bool hit = p.channel == channel && (kind == p.done || kind == p.fail) && p.matches(event, p.key);
        if (!hit) {
            i++;
            continue;
        }
        Pending taken = p;
        r->pending.erase(r->pending.begin() + (long)i);
        JSValue v = make(js, event);
        JSValue res = JS_Call(js, kind == taken.done ? taken.resolve : taken.reject, JS_UNDEFINED, 1, &v);
        JS_FreeValue(js, res);
        JS_FreeValue(js, v);
        JS_FreeValue(js, taken.resolve);
        JS_FreeValue(js, taken.reject);
    }
}

enum class HandleKind { None, Context, Node, Other };

struct GroupDef {
    const char* path;
    const char* leaf;
    const char* parent;
    HandleKind kind;
    JSClassID* handleClass;
};

struct MethodDef {
    size_t group;
    const char* name;
    int arity;
    JSCFunction* fn;
    RfFeatureFlags feature;
};

"#;

const RUNTIME_VALUE: &str = r#"// RfValue: a plain JS value.
bool toC(JSContext* js, JSValueConst v, RfValue& c, Scratch& s) {
    c = RfValue{};
    if (isNullish(v)) {
        c.type = RF_VALUE_TYPE_NULL;
        return true;
    }
    if (JS_IsString(v)) {
        c.type = RF_VALUE_TYPE_STRING;
        return getStr(js, v, s, &c.string, &c.stringLength);
    }
    if (JS_IsBool(v)) {
        c.type = RF_VALUE_TYPE_BOOL;
        c.integer = JS_ToBool(js, v) > 0 ? 1 : 0;
        return true;
    }
    if (JS_VALUE_GET_TAG(v) == JS_TAG_INT) {
        c.type = RF_VALUE_TYPE_INT;
        c.integer = JS_VALUE_GET_INT(v);
        return true;
    }
    if (JS_IsNumber(v)) {
        double d = 0;
        JS_ToFloat64(js, &d, v);
        if (std::isfinite(d) && d == std::floor(d) && std::fabs(d) < 9007199254740992.0) {
            c.type = RF_VALUE_TYPE_INT;
            c.integer = (int64_t)d;
        } else {
            c.type = RF_VALUE_TYPE_FLOAT;
            c.number[0] = d;
        }
        return true;
    }
    if (JS_IsBigInt(v)) {
        c.type = RF_VALUE_TYPE_INT;
        return JS_ToBigInt64(js, &c.integer, v) == 0;
    }
    if (JS_GetClassID(v) == g_classNode) {
        c.type = RF_VALUE_TYPE_NODE;
        c.integer = (int64_t)nodeOfBox(JS_GetOpaque(v, g_classNode));
        return true;
    }
    if (JS_IsArray(v)) {
        c.type = RF_VALUE_TYPE_EDGES;
        return getFixed(js, v, c.number, 4, [&](JSValueConst e, double& out) { return getNumber(js, e, &out); });
    }
    if (JS_IsObject(v)) {
        JSValue t = JS_GetPropertyStr(js, v, "type");
        bool ok = getEnum(js, t, kE_RfValueType, &c.type);
        JS_FreeValue(js, t);
        if (!ok) return false;
        JSValue f = JS_GetPropertyStr(js, v, "integer");
        ok = getNum(js, f, &c.integer);
        JS_FreeValue(js, f);
        if (!ok) return false;
        f = JS_GetPropertyStr(js, v, "number");
        if (JS_IsNumber(f))
            ok = getNumber(js, f, &c.number[0]);
        else if (!isNullish(f))
            ok = getFixed(js, f, c.number, 4, [&](JSValueConst e, double& out) { return getNumber(js, e, &out); });
        JS_FreeValue(js, f);
        if (!ok) return false;
        f = JS_GetPropertyStr(js, v, "unit");
        ok = getEnum(js, f, kE_RfLengthUnit, &c.unit);
        JS_FreeValue(js, f);
        if (!ok) return false;
        f = JS_GetPropertyStr(js, v, "string");
        ok = getStr(js, f, s, &c.string, &c.stringLength);
        JS_FreeValue(js, f);
        return ok;
    }
    JS_ThrowTypeError(js, "cannot make a Value of this");
    return false;
}

JSValue fromC(JSContext* js, const RfValue& c) {
    switch (c.type) {
    case RF_VALUE_TYPE_NULL: return JS_NULL;
    case RF_VALUE_TYPE_BOOL: return JS_NewBool(js, c.integer != 0);
    case RF_VALUE_TYPE_INT:
    case RF_VALUE_TYPE_COLOR:
    case RF_VALUE_TYPE_ATOM: return newNum(js, c.integer);
    case RF_VALUE_TYPE_NODE: return newNode(js, (RfNode)c.integer);
    case RF_VALUE_TYPE_FLOAT:
    case RF_VALUE_TYPE_LENGTH: return JS_NewFloat64(js, c.number[0]);
    case RF_VALUE_TYPE_STRING: return JS_NewStringLen(js, c.string ? c.string : "", c.string ? c.stringLength : 0);
    case RF_VALUE_TYPE_EDGES: return newArray(js, c.number, 4, [&](double d) { return JS_NewFloat64(js, d); });
    default: return newNum(js, c.integer);
    }
}

"#;

const WIDGET_RUNTIME: &str = r#"// A JS class registered as a native widget type. The library keeps a
// pointer to it (the user data of the type), so it lives until shutdown;
// a hot reload changes the class and bumps the generation.
struct TypeSlot {
    JSContext* js = nullptr;
    RfContext ctx = nullptr;
    JSValue ctor = JS_UNDEFINED;
    bool hasCreate = false;
    bool has[kWidgetMethodCount > 0 ? kWidgetMethodCount : 1] = {};
    uint32_t generation = 0;
};

// The instance of one node: its JS object, of the class of a generation.
struct WidgetBox {
    TypeSlot* slot;
    JSValue obj;
    uint32_t generation;
};

void widgetError(WidgetBox* box, RfWidget w, const char* what) {
    JSContext* js = box->slot->js;
    JSValue e = JS_GetException(js);
    if (g_errorHook) g_errorHook(js, e, box->slot->ctx, g_errorUser);
    std::string msg = std::string(what) + ": " + describe(js, e);
    JS_FreeValue(js, e);
    if (w)
        rfWidgetFail(w, msg.data(), msg.size());
    else
        report(box->slot->ctx, RF_SEVERITY_ERROR, msg);
}

// Copy the own fields of one object into another (a hot reload of a widget class).
void copyFields(JSContext* js, JSValueConst from, JSValueConst to) {
    JSPropertyEnum* props = nullptr;
    uint32_t n = 0;
    if (JS_GetOwnPropertyNames(js, &props, &n, from, JS_GPN_STRING_MASK | JS_GPN_ENUM_ONLY) < 0) return;
    for (uint32_t i = 0; i < n; i++) {
        JSValue v = JS_GetProperty(js, from, props[i].atom);
        if (!JS_IsFunction(js, v))
            JS_SetProperty(js, to, props[i].atom, v);
        else
            JS_FreeValue(js, v);
    }
    JS_FreePropertyEnum(js, props, n);
}

JSValue makeInstance(TypeSlot* s) {
    JSValue obj = JS_CallConstructor(s->js, s->ctor, 0, nullptr);
    return obj;
}

// Move an instance to the class of the slot's generation (after a hot reload).
void migrate(WidgetBox* b, RfWidget w) {
    TypeSlot* s = b->slot;
    JSContext* js = s->js;
    b->generation = s->generation;
    JSValue fresh = makeInstance(s);
    if (JS_IsException(fresh)) {
        widgetError(b, w, "constructor");
        return;
    }
    copyFields(js, b->obj, fresh);
    JS_FreeValue(js, b->obj);
    b->obj = fresh;
}

// The method `idx` of the instance (a new reference), or undefined.
JSValue widgetMethod(WidgetBox* b, RfWidget w, size_t idx) {
    TypeSlot* s = b->slot;
    if (b->generation != s->generation) migrate(b, w);
    if (idx >= kWidgetMethodCount || !s->has[idx] || !JS_IsObject(b->obj)) return JS_UNDEFINED;
    JSContext* js = s->js;
    JSValue fn = JS_GetProperty(js, b->obj, rt(js)->widgetAtoms[idx]);
    if (!JS_IsFunction(js, fn)) {
        JS_FreeValue(js, fn);
        return JS_UNDEFINED;
    }
    return fn;
}

void* RF_CALL w_create(void* userData, RfWidget w) {
    TypeSlot* s = static_cast<TypeSlot*>(userData);
    WidgetBox* b = new WidgetBox{s, JS_UNDEFINED, s->generation};
    JSContext* js = s->js;
    rt(js)->depth++;
    b->obj = makeInstance(s);
    rt(js)->depth--;
    if (JS_IsException(b->obj)) {
        b->obj = JS_UNDEFINED;
        widgetError(b, w, "constructor");
        return b;
    }
    if (s->hasCreate) {
        LiveScope live({static_cast<const void*>(w)});
        JSValue fn = JS_GetPropertyStr(js, b->obj, "create");
        JSValue arg = newHandle(js, g_class_RfWidget, w);
        JSValue r = callScript(js, fn, b->obj, 1, &arg);
        JS_FreeValue(js, arg);
        JS_FreeValue(js, fn);
        if (JS_IsException(r))
            widgetError(b, w, "create");
        else
            JS_FreeValue(js, r);
        endCall(js);
    }
    return b;
}

void RF_CALL w_destroy(void*, void* instance) {
    WidgetBox* b = static_cast<WidgetBox*>(instance);
    JS_FreeValue(b->slot->js, b->obj);
    delete b;
}

"#;

const REGISTER_WIDGET: &str = r#"// ui.engine.types.registerWidget(info, Class)
JSValue g_registerWidget(JSContext* js, JSValueConst this_val, int, JSValueConst* argv) {
    RfContext self = ctxOf(js, this_val);
    if (!self) return JS_EXCEPTION;
    Scratch s(js);
    RfTypeCreateInfo c{};
    if (!toC(js, argv[0], c, s)) return JS_EXCEPTION;
    if (!JS_IsConstructor(js, argv[1])) return throwArg(js, "registerWidget: the second argument must be a class");
    std::string name(c.name ? c.name : "", c.name ? c.nameLength : 0);
    Rt* r = rt(js);
    TypeSlot*& slot = r->widgetTypes[name];
    if (!slot) {
        slot = new TypeSlot();
        slot->js = js;
        slot->ctx = self;
    }
    TypeSlot old = *slot;
    JSValue proto = JS_GetPropertyStr(js, argv[1], "prototype");
    if (!JS_IsSameValue(js, slot->ctor, argv[1])) {
        slot->ctor = JS_DupValue(js, argv[1]);
        slot->generation++;
    }
    auto has = [&](JSAtom a) {
        JSValue f = JS_GetProperty(js, proto, a);
        bool ok = JS_IsFunction(js, f);
        JS_FreeValue(js, f);
        return ok;
    };
    for (size_t i = 0; i < kWidgetMethodCount; i++) slot->has[i] = has(r->widgetAtoms[i]);
    JSAtom create = JS_NewAtom(js, "create");
    slot->hasCreate = has(create);
    JS_FreeAtom(js, create);
    JS_FreeValue(js, proto);
    WidgetTables tables;
    fillWidgetTables(tables, slot);
    c.pNext = &tables.main;
    RfTypeId id = 0;
    RfResult res = rfRegisterType(self, &c, &id);
    if (res < 0) {
        if (!JS_IsSameValue(js, slot->ctor, old.ctor)) JS_FreeValue(js, slot->ctor);
        *slot = old;
        return fail(js, "rfRegisterType", res);
    }
    if (!JS_IsSameValue(js, old.ctor, slot->ctor)) JS_FreeValue(js, old.ctor);
    return JS_NewUint32(js, id);
}

"#;

const SIGNALS: &str = r#"// ---- signals: short forms and handles ----

void signalWrite(RfContext ctx, const char* path, size_t n, RfSignalOp op, const RfValue& v, RfResult* r) {
    RfSignalWrite w{};
    w.sType = RF_STRUCTURE_TYPE_SIGNAL_WRITE;
    w.op = op;
    w.path = path;
    w.pathLength = n;
    w.value = v;
    *r = rfWriteSignals(ctx, &w, 1);
}

// ui.data.set(path, value)
JSValue g_setSignal(JSContext* js, JSValueConst this_val, int, JSValueConst* argv) {
    RfContext self = ctxOf(js, this_val);
    if (!self) return JS_EXCEPTION;
    Scratch s(js);
    const char* p = nullptr;
    size_t n = 0;
    RfValue v{};
    if (!getStr(js, argv[0], s, &p, &n, false) || !toC(js, argv[1], v, s)) return JS_EXCEPTION;
    RfResult r = RF_SUCCESS;
    signalWrite(self, p, n, RF_SIGNAL_OP_SET, v, &r);
    return r < 0 ? fail(js, "rfWriteSignals", r) : JS_UNDEFINED;
}

// ui.data.setComputed(path, expression)
JSValue g_setComputed(JSContext* js, JSValueConst this_val, int, JSValueConst* argv) {
    RfContext self = ctxOf(js, this_val);
    if (!self) return JS_EXCEPTION;
    Scratch s(js);
    const char* p = nullptr;
    size_t n = 0;
    RfValue v{};
    v.type = RF_VALUE_TYPE_STRING;
    if (!getStr(js, argv[0], s, &p, &n, false) || !getStr(js, argv[1], s, &v.string, &v.stringLength, false)) return JS_EXCEPTION;
    RfResult r = RF_SUCCESS;
    signalWrite(self, p, n, RF_SIGNAL_OP_DEFINE_COMPUTED, v, &r);
    return r < 0 ? fail(js, "rfWriteSignals", r) : JS_UNDEFINED;
}

// A signal handle: the path, in a box.
struct SignalBox {
    std::string path;
};

SignalBox* signalOf(JSContext* js, JSValueConst self) {
    auto* b = static_cast<SignalBox*>(JS_GetOpaque(self, g_classSignal));
    if (!b) JS_ThrowTypeError(js, "not a signal handle");
    return b;
}

JSValue signalValue(JSContext* js, JSValueConst this_val) {
    SignalBox* b = signalOf(js, this_val);
    if (!b) return JS_EXCEPTION;
    RfValue v{};
    RfResult r = rfGetSignal(rt(js)->ui, b->path.data(), b->path.size(), &v);
    if (r < 0) return fail(js, "rfGetSignal", r);
    return r == RF_SUCCESS ? fromC(js, v) : JS_UNDEFINED;
}

JSValue signalGet(JSContext* js, JSValueConst this_val, int, JSValueConst*) { return signalValue(js, this_val); }

JSValue signalAssign(JSContext* js, JSValueConst this_val, JSValueConst value) {
    SignalBox* b = signalOf(js, this_val);
    if (!b) return JS_EXCEPTION;
    Scratch s(js);
    RfValue v{};
    if (!toC(js, value, v, s)) return JS_EXCEPTION;
    RfResult r = RF_SUCCESS;
    signalWrite(rt(js)->ui, b->path.data(), b->path.size(), RF_SIGNAL_OP_SET, v, &r);
    return r < 0 ? fail(js, "rfWriteSignals", r) : JS_UNDEFINED;
}

JSValue signalSet(JSContext* js, JSValueConst this_val, int, JSValueConst* argv) { return signalAssign(js, this_val, argv[0]); }

JSValue signalPath(JSContext* js, JSValueConst this_val) {
    SignalBox* b = signalOf(js, this_val);
    if (!b) return JS_EXCEPTION;
    return JS_NewStringLen(js, b->path.data(), b->path.size());
}

// ui.data.signal(path, initial)
JSValue g_signal(JSContext* js, JSValueConst this_val, int, JSValueConst* argv) {
    RfContext self = ctxOf(js, this_val);
    if (!self) return JS_EXCEPTION;
    Scratch s(js);
    const char* p = nullptr;
    size_t n = 0;
    if (!getStr(js, argv[0], s, &p, &n, false)) return JS_EXCEPTION;
    RfValue now{};
    RfResult r = rfGetSignal(self, p, n, &now);
    if (r < 0) return fail(js, "rfGetSignal", r);
    if (r != RF_SUCCESS && !JS_IsUndefined(argv[1])) {
        RfValue v{};
        if (!toC(js, argv[1], v, s)) return JS_EXCEPTION;
        signalWrite(self, p, n, RF_SIGNAL_OP_SET, v, &r);
        if (r < 0) return fail(js, "rfWriteSignals", r);
    }
    JSValue o = JS_NewObjectProtoClass(js, rt(js)->signalProto, g_classSignal);
    if (JS_IsException(o)) return o;
    JS_SetOpaque(o, new SignalBox{std::string(p, n)});
    return o;
}

void defineSignalProto(JSContext* js, JSValueConst proto) {
    defineGetSet(js, proto, "value", signalValue, signalAssign);
    defineFn(js, proto, "get", signalGet, 0);
    defineFn(js, proto, "set", signalSet, 1);
    defineGetSet(js, proto, "path", signalPath, nullptr);
}

#define RFQJS_HAS_SIGNALS 1

void signalFinalizer(JSRuntime*, JSValueConst v) { delete static_cast<SignalBox*>(JS_GetOpaque(v, g_classSignal)); }

"#;

const RUNTIME_INSTALL: &str = r#"// ---- the objects: groups with their methods ----

const char* resultName(RfResult r) {
    return kE_RfResult.count ? [&]() -> const char* {
        for (size_t i = 0; i < kE_RfResult.count; i++)
            if (kE_RfResult.items[i].value == r) return kE_RfResult.items[i].name;
        return "unknown";
    }() : "unknown";
}

void nodeFinalizer(JSRuntime*, JSValueConst v) { freeNodeBox(JS_GetOpaque(v, g_classNode)); }

JSValue nodeId(JSContext* js, JSValueConst this_val) {
    RfContext c = nullptr;
    RfNode n = 0;
    if (!nodeOf(js, this_val, &c, &n)) return JS_EXCEPTION;
    return newNum(js, (uint64_t)n);
}

JSValue nodeEquals(JSContext* js, JSValueConst this_val, int, JSValueConst* argv) {
    RfContext c = nullptr;
    RfNode a = 0, b = 0;
    if (!nodeOf(js, this_val, &c, &a)) return JS_EXCEPTION;
    if (JS_GetClassID(argv[0]) == g_classNode) b = nodeOfBox(JS_GetOpaque(argv[0], g_classNode));
    return JS_NewBool(js, a == b);
}

JSValue nodeIsNull(JSContext* js, JSValueConst this_val, int, JSValueConst*) {
    RfContext c = nullptr;
    RfNode n = 0;
    if (!nodeOf(js, this_val, &c, &n)) return JS_EXCEPTION;
    return JS_NewBool(js, n == 0);
}

JSValue nodeToString(JSContext* js, JSValueConst this_val, int, JSValueConst*) {
    RfContext c = nullptr;
    RfNode n = 0;
    if (!nodeOf(js, this_val, &c, &n)) return JS_EXCEPTION;
    std::string s = "Node(" + std::to_string((unsigned long long)n) + ")";
    return JS_NewString(js, s.c_str());
}

// node.tree and the other parts: a Node object with the part's methods
JSValue nodePart(JSContext* js, JSValueConst this_val, int magic) {
    RfContext c = nullptr;
    RfNode n = 0;
    if (!nodeOf(js, this_val, &c, &n)) return JS_EXCEPTION;
    Rt* r = rt(js);
    size_t i = 0;
    for (auto& p : r->partProtos) {
        if ((int)i++ == magic) return newNodeWith(js, n, p.second);
    }
    return JS_UNDEFINED;
}

int defineMethods(JSContext* js, JSValueConst obj, size_t group, RfFeatureFlags features) {
    for (const MethodDef& m : kMethods) {
        if (m.group != group) continue;
        if (m.feature && !(features & m.feature)) continue;
        defineFn(js, obj, m.name, m.fn, m.arity);
    }
    return 0;
}

int installAll(JSContext* js, RfContext ui, RfFeatureFlags features) {
    JSRuntime* jrt = JS_GetRuntime(js);
    if (!g_classCtx) JS_NewClassID(jrt, &g_classCtx);
    if (!g_classNode) JS_NewClassID(jrt, &g_classNode);
    if (!g_classSignal) JS_NewClassID(jrt, &g_classSignal);
    for (const HandleClass& h : kHandleClasses)
        if (h.id && !*h.id) JS_NewClassID(jrt, h.id);
    if (!JS_IsRegisteredClass(jrt, g_classCtx)) {
        JSClassDef ctxDef{};
        ctxDef.class_name = "Context";
        JS_NewClass(jrt, g_classCtx, &ctxDef);
        JSClassDef nodeDef{};
        nodeDef.class_name = "Node";
        nodeDef.finalizer = nodeFinalizer;
        JS_NewClass(jrt, g_classNode, &nodeDef);
#ifdef RFQJS_HAS_SIGNALS
        JSClassDef sigDef{};
        sigDef.class_name = "Signal";
        sigDef.finalizer = signalFinalizer;
        JS_NewClass(jrt, g_classSignal, &sigDef);
#endif
        for (const HandleClass& h : kHandleClasses) {
            if (!h.id) continue;
            JSClassDef d{};
            d.class_name = h.name;
            JS_NewClass(jrt, *h.id, &d);
        }
    }
    Rt* r = new Rt();
    r->ui = ui;
    JS_SetContextOpaque(js, r);
    for (size_t i = 0; i < kAtomCount; i++) r->atoms[i] = JS_NewAtom(js, kAtomNames[i]);
#ifdef RFQJS_HAS_WIDGETS
    for (size_t i = 0; i < kWidgetMethodCount && i < 64; i++) r->widgetAtoms[i] = JS_NewAtom(js, kWidgetMethods[i]);
#endif
    // the objects of the groups
    std::vector<JSValue> objs(kGroupCount, JS_UNDEFINED);
    JSValue global = JS_GetGlobalObject(js);
    JSValue rf = JS_NewObject(js);
    int nodeParts = 0;
    for (size_t g = 0; g < kGroupCount; g++) {
        const GroupDef& d = kGroups[g];
        switch (d.kind) {
        case HandleKind::Context: {
            JSValue proto = JS_NewObject(js);
            defineMethods(js, proto, g, features);
            JSValue o = JS_NewObjectProtoClass(js, proto, g_classCtx);
            JS_FreeValue(js, proto);
            JS_SetOpaque(o, ui);
            objs[g] = o;
            break;
        }
        case HandleKind::Node: {
            JSValue proto = JS_NewObject(js);
            defineMethods(js, proto, g, features);
            if (!d.parent) {
                defineGetSet(js, proto, "id", nodeId, nullptr);
                defineFn(js, proto, "equals", nodeEquals, 1);
                defineFn(js, proto, "isNull", nodeIsNull, 0);
                defineFn(js, proto, "toString", nodeToString, 0);
                r->nodeProto = proto;
                JS_SetClassProto(js, g_classNode, JS_DupValue(js, proto));
            } else {
                r->partProtos[d.path] = proto;
            }
            break;
        }
        case HandleKind::Other: {
            JSValue proto = JS_NewObject(js);
            defineMethods(js, proto, g, features);
            if (d.handleClass) JS_SetClassProto(js, *d.handleClass, proto);
            else JS_FreeValue(js, proto);
            break;
        }
        case HandleKind::None: {
            JSValue o = JS_NewObject(js);
            defineMethods(js, o, g, features);
            objs[g] = o;
            break;
        }
        }
    }
    // node parts: getters on the node's prototype, in the order of partProtos
    for (auto& p : r->partProtos) {
        const char* leaf = std::strrchr(p.first.c_str(), '.');
        leaf = leaf ? leaf + 1 : p.first.c_str();
        JSCFunctionType ft;
        ft.getter_magic = nodePart;
        defineAccessor(js, r->nodeProto, leaf, JS_NewCFunction2(js, ft.generic, leaf, 0, JS_CFUNC_getter_magic, nodeParts), JS_UNDEFINED);
        nodeParts++;
    }
    // parts of the context into their parents; roots into the globals
    for (size_t g = kGroupCount; g-- > 0;) {
        const GroupDef& d = kGroups[g];
        if (JS_IsUndefined(objs[g])) continue;
        if (d.parent) {
            for (size_t p = 0; p < kGroupCount; p++) {
                if (std::strcmp(kGroups[p].path, d.parent) == 0 && !JS_IsUndefined(objs[p])) {
                    JS_DefinePropertyValueStr(js, objs[p], d.leaf, objs[g], JS_PROP_ENUMERABLE);
                    objs[g] = JS_UNDEFINED;
                    break;
                }
            }
        }
    }
    for (size_t g = 0; g < kGroupCount; g++) {
        const GroupDef& d = kGroups[g];
        if (JS_IsUndefined(objs[g])) continue;
        if (d.kind == HandleKind::Context)
            JS_DefinePropertyValueStr(js, global, "ui", objs[g], JS_PROP_ENUMERABLE);
        else
            JS_DefinePropertyValueStr(js, rf, d.path, objs[g], JS_PROP_ENUMERABLE);
        objs[g] = JS_UNDEFINED;
    }
    JS_DefinePropertyValueStr(js, global, "rf", rf, JS_PROP_ENUMERABLE | JS_PROP_CONFIGURABLE);
#ifdef RFQJS_HAS_SIGNALS
    r->signalProto = JS_NewObject(js);
    defineSignalProto(js, r->signalProto);
#endif
    JS_FreeValue(js, global);
    return 0;
}

"#;

const RUNTIME_TAIL: &str = r#"int install(JSContext* js, RfContext ui, Features which) {
    RfFeatureFlags features = ~RfFeatureFlags(0);
    if (which == Features::Present && rfGetFeatures(&features) != RF_SUCCESS) features = 0;
    return installAll(js, ui, features);
}

void shutdown(JSContext* js) {
    Rt* r = rt(js);
    if (!r) return;
    for (auto& s : r->slots) releaseCallback(s.second);
    for (auto& t : r->widgetTypes) {
        JS_FreeValue(js, t.second->ctor);
        delete t.second;
    }
    for (Pending& p : r->pending) {
        JS_FreeValue(js, p.resolve);
        JS_FreeValue(js, p.reject);
    }
    while (!r->calls.empty()) dropPromiseCall(r->calls.back());
    for (JSAtom a : r->atoms) JS_FreeAtom(js, a);
    for (JSAtom a : r->widgetAtoms)
        if (a) JS_FreeAtom(js, a);
    JS_FreeValue(js, r->nodeProto);
    for (auto& p : r->partProtos) JS_FreeValue(js, p.second);
    JS_FreeValue(js, r->signalProto);
    JS_SetContextOpaque(js, nullptr);
    delete r;
}

RfContext context(JSContext* js) { return rt(js) ? rt(js)->ui : nullptr; }

void setHostData(JSContext* js, void* data) {
    if (Rt* r = rt(js)) r->host = data;
}

void* hostData(JSContext* js) { return rt(js) ? rt(js)->host : nullptr; }

JSValue node(JSContext* js, RfNode n) { return newNode(js, n); }

RfNode toNode(JSContext* js, JSValueConst v) {
    RfNode n = 0;
    if (JS_GetClassID(v) == g_classNode) n = nodeOfBox(JS_GetOpaque(v, g_classNode));
    (void)js;
    return n;
}

std::string describe(JSContext* js, JSValueConst exception) { return ::describe(js, exception); }

void setErrorHook(ErrorHook hook, void* user) {
    g_errorHook = hook;
    g_errorUser = user;
}

void setAfterCallHook(AfterCallHook hook, void* user) {
    g_afterHook = hook;
    g_afterUser = user;
}

void onAction(JSContext* js, const RfAction& action) {
    if (!rt(js) || rt(js)->pending.empty()) return;
    answer(js, Channel::Action, (int32_t)action.event, &action, [](JSContext* c, const void* e) { return ::fromC(c, *static_cast<const RfAction*>(e)); });
}

void onAppEvent(JSContext* js, const RfAppEvent& event) {
    if (!rt(js) || rt(js)->pending.empty()) return;
    answer(js, Channel::AppEvent, (int32_t)event.type, &event, [](JSContext* c, const void* e) { return ::fromC(c, *static_cast<const RfAppEvent*>(e)); });
}

} // namespace rfqjs
"#;

#[cfg(test)]
mod tests {
    use super::*;

    /// Every spec function is bound or left out with a reason (the same
    /// rules and SKIP list as the AngelScript bindings).
    #[test]
    fn every_function_is_bound_or_skipped() {
        let root = crate::workspace_root();
        let spec = crate::load_spec(&root).unwrap();
        let out = generate(&spec);
        let missing: Vec<String> = out.unbound.iter().map(|(n, e)| format!("{n}: {e}")).collect();
        assert!(
            missing.is_empty(),
            "functions with no QuickJS binding (bind them by a rule in emit_quickjs.rs, or add them to SKIP of emit_angelscript.rs with a reason):\n{}",
            missing.join("\n")
        );
        let names: BTreeSet<&str> = spec.funcs().map(|f| f.name.as_str()).collect();
        assert_eq!(out.bound.len() + SKIP.len() + out.ruled.len(), names.len());
        eprintln!("quickjs: {} functions bound, {} skipped, {} left out by their marks", out.bound.len(), SKIP.len(), out.ruled.len());
    }

    /// Enum values lose the words they share, in camelCase.
    #[test]
    fn value_names_drop_the_common_words() {
        let spec = crate::spec::parse(
            "api t 0.1.0\nenum RfSkin int32_t \"\"\n  RF_SKIN_DEFAULT 0 \"\"\n  RF_SKIN_HARBOR 1 \"\"\n  RF_SKIN_SLATE_DARK 2 \"\"\nend\nflags RfFetchFlags uint32_t \"\"\n  RF_FETCH_NO_COOKIES_BIT 1 \"\"\n  RF_FETCH_STREAM_BIT 2 \"\"\nend\nenum RfOne int32_t \"\"\n  RF_ONE_ONLY 0 \"\"\nend\n",
        )
        .unwrap();
        let e: Vec<&Enum> = spec.enums().collect();
        assert_eq!(value_names(e[0]), ["default", "harbor", "slateDark"]);
        assert_eq!(value_names(e[1]), ["noCookies", "stream"]);
        assert_eq!(value_names(e[2]), ["only"]);
    }

    /// A string, an array, outs, a callback and the declarations map as the rules say.
    #[test]
    fn rules() {
        let spec = crate::spec::parse(
            r#"api t 0.1.0
group ui handle=RfContext "The context."
group node handle=RfNode words=Node "A node."
handle RfContext dispatchable own=caller destroy=rfDestroyContext ""
handle RfNode u64 own=weak ""
enum RfResult int32_t ""
  RF_SUCCESS 0 ""
  RF_EMPTY 3 ""
end
callback RfTickFn -> void thread=owner reenter=all "Tick."
  in void* userData ""
  in uint32_t count ""
end
fn rfCreateContext -> RfResult thread=free group=ui ""
  out RfContext* pContext destroy=rfDestroyContext ""
end
fn rfDestroyContext -> void thread=owner group=ui ""
  in RfContext context ""
end
fn rfFind -> RfResult thread=owner empty group=ui "Node 0 and RF_EMPTY when there is none."
  in RfContext context ""
  in const char* name len=nameLength ""
  in size_t nameLength ""
  out RfNode* pNode nullable ""
end
fn rfSum -> RfResult thread=owner group=ui ""
  in RfContext context ""
  in const float* pValues len=valueCount ""
  in uint32_t valueCount ""
  out double* pSum ""
  out double* pMax ""
end
fn rfOnTick -> RfResult thread=owner group=ui ""
  in RfContext context ""
  in RfTickFn callback optional ""
  in void* userData optional ""
end
"#,
        )
        .unwrap();
        let out = generate(&spec);
        assert!(out.dts.contains("find(name: string): Node | undefined;"), "{}", out.dts);
        assert!(out.dts.contains("sum(values: number[]): { sum: number; max: number };"), "{}", out.dts);
        assert!(out.dts.contains("onTick(callback?: TickFn | null): void;"), "{}", out.dts);
        assert!(out.dts.contains("type TickFn = (count: number) => void;"), "{}", out.dts);
        assert!(out.source.contains("t_RfTickFn"));
        assert!(out.source.contains("{0, \"find\", 1, g_rfFind, 0},"), "{}", out.source);
    }
}
