//! Swift emitter: a thin wrapper over the C module (`CRenderFi`, a module
//! map over renderfi.h), made by rules like the C++ one, so it stays
//! complete as the spec grows:
//!
//! - every spec enum becomes a Swift enum (`RfInputType` -> `InputType`,
//!   cases without the shared prefix) with `.c` for the C value; flags
//!   become an `OptionSet`;
//! - `Node` is a struct over the `RfNode` handle;
//! - `Context` owns an `RfContext`; every function that takes the context
//!   first becomes a method (`rfGetParent(ctx, ...)` -> `ui.getParent(...)`),
//!   and the functions that take no handle become static functions of
//!   `RenderFi`;
//! - a handle made by an `rfCreate` function and freed by an `rfDestroy` one
//!   (`RfApp`, `RfWindow`) becomes a class that owns it (`App`, `Window`):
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
//! - a function that does not fit the rules is left out: call the C function.

use crate::spec::{CType, Dir, Field, Func, Item, Param, Spec, Struct};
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
fn imported(t: &CType, spec: &Spec) -> Option<String> {
    let base = match t.base.as_str() {
        "void" => "Void",
        "char" => "CChar",
        "float" => "Float",
        "double" => "Double",
        "size_t" => "Int",
        "int8_t" => "Int8",
        "uint8_t" => "UInt8",
        "int16_t" => "Int16",
        "uint16_t" => "UInt16",
        "int32_t" => "Int32",
        "uint32_t" => "UInt32",
        "int64_t" => "Int64",
        "uint64_t" => "UInt64",
        other => other,
    }
    .to_string();
    let dispatchable = spec.items.iter().any(|i| matches!(i, Item::Handle(crate::spec::Handle { name, dispatchable: true, .. }) if *name == t.base));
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

fn is_enum(spec: &Spec, n: &str) -> bool {
    spec.enums().any(|e| e.name == n && !e.is_flags)
}

fn is_struct(spec: &Spec, n: &str) -> bool {
    spec.structs().any(|s| s.name == n)
}

fn stype_of(spec: &Spec, n: &str) -> Option<String> {
    spec.structs().find(|s| s.name == n).and_then(|s| s.stype.clone())
}

/// True when field `i` is a string: `const char* x` followed by `size_t xLength`.
fn string_field(fields: &[Field], i: usize) -> bool {
    let f = &fields[i];
    f.ty.base == "char"
        && f.ty.ptr == 1
        && f.array.is_none()
        && fields.get(i + 1).is_some_and(|n| n.name == format!("{}Length", f.name) && n.ty.base == "size_t" && n.ty.ptr == 0)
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
fn swift_struct(spec: &Spec, s: &Struct) -> Option<(String, Vec<SwiftField>)> {
    // plain structs (RfRect) stay C structs: their own init is as good
    if s.stype.is_none() && !(0..s.fields.len()).any(|i| string_field(&s.fields, i)) {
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
        if string_field(&s.fields, i) {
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
        } else if t.ptr == 0 && is_enum(spec, &t.base) {
            let e = spec.enums().find(|e| e.name == t.base)?;
            let (n, _, _) = e.values.iter().find(|(_, v, _)| *v == 0)?;
            let names: Vec<&str> = e.values.iter().map(|(n, _, _)| n.as_str()).collect();
            let case = ident(&camel(&n[shared_prefix(&names)..]));
            (enum_name(&t.base), format!(".{case}"), format!("$V.{name}.c"))
        } else if t.ptr == 0 && spec.enums().any(|e| e.name == t.base && e.is_flags) {
            (enum_name(&t.base), "[]".into(), format!("$V.{name}.rawValue"))
        } else if t.ptr == 1 && t.base == "void" && t.is_const {
            ("UnsafeRawPointer?".into(), "nil".into(), format!("$V.{name}"))
        } else if t.ptr == 0 && !spec.callbacks().any(|c| c.name == t.base) && !is_struct(spec, &t.base) {
            let ty = imported(t, spec)?;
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
fn emit_structs(o: &mut String, spec: &Spec) {
    for s in spec.structs() {
        let taken = spec.funcs().any(|f| f.params.iter().any(|p| p.dir == Dir::In && p.ty.base == s.name && p.ty.ptr == 1 && p.ty.is_const && p.len.is_none()));
        let Some((name, fields)) = taken.then(|| swift_struct(spec, s)).flatten() else { continue };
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
fn wrap(spec: &Spec, f: &Func, skip_first: bool) -> Option<Vec<Arg>> {
    let ps: &[Param] = &f.params[skip_first as usize..];
    let mut args = Vec::new();
    let mut i = 0;
    let count_of = |name: &str| ps.iter().find(|p| p.name == name);
    let mut counts_used: Vec<String> = Vec::new();
    // in arrays: count name -> the array argument
    let mut arrays: Vec<(String, String)> = Vec::new();
    while i < ps.len() {
        let p = &ps[i];
        let next = ps.get(i + 1);
        let name = ident(&p.name);
        let local = format!("{}_", p.name);
        let mut a = Arg::default();
        if counts_used.contains(&p.name) {
            i += 1;
            continue;
        }
        // string in
        if p.dir == Dir::In && p.ty.base == "char" && p.ty.ptr == 1 && p.len.as_deref().is_some_and(|l| next.is_some_and(|n| n.name == l)) {
            a.decl = Some(format!("_ {name}: String"));
            a.pre.push(format!("let {local} = Array({name}.utf8CString)"));
            a.pass = vec![local.clone(), format!("{local}.count - 1")];
            args.push(a);
            i += 2;
            continue;
        }
        // array in with its count
        if p.dir == Dir::In && p.ty.ptr == 1 && p.ty.is_const && p.ty.base != "void" && p.ty.base != "char" {
            if let Some(l) = &p.len {
                let c = count_of(l)?;
                let elem = imported(&CType { is_const: false, base: p.ty.base.clone(), ptr: 0 }, spec)?;
                a.decl = Some(format!("_ {name}: [{elem}]"));
                let n = if c.ty.base == "size_t" { format!("{name}.count") } else { format!("{}(truncatingIfNeeded: {name}.count)", imported(&c.ty, spec)?) };
                // the count goes where its parameter is
                a.pass = vec![name.clone()];
                counts_used.push(l.clone());
                arrays.push((l.clone(), name.clone()));
                args.push(a);
                // put the count argument in place
                args.push(Arg { pass: vec![n], ..Default::default() });
                i += 1;
                // the count must follow the array right away
                if next.map(|x| &x.name) != Some(l) {
                    return None;
                }
                i += 1;
                continue;
            }
            if let Some(s) = spec.structs().find(|s| s.name == p.ty.base) {
                match swift_struct(spec, s) {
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
            return None;
        }
        // string out
        if p.dir == Dir::Out && p.ty.base == "char" && p.ty.ptr == 2 && next.is_some_and(|n| n.dir == Dir::Out && n.ty.base == "size_t" && n.ty.ptr == 1) {
            a.pre.push(format!("var {local}: UnsafePointer<CChar>? = nil"));
            a.pre.push(format!("var {local}n = 0"));
            a.pass = vec![format!("&{local}"), format!("&{local}n")];
            a.ret = Some(("String".into(), format!("String(decoding: UnsafeRawBufferPointer(start: {local}, count: {local}n), as: UTF8.self)")));
            args.push(a);
            i += 2;
            continue;
        }
        // optional byte array out: returned as an array
        if p.dir == Dir::Out
            && p.optional
            && p.ty.ptr == 2
            && p.ty.base == "uint8_t"
            && next.is_some_and(|n| n.dir == Dir::Out && n.ty.base == "size_t" && n.ty.ptr == 1 && p.len.as_deref() == Some(n.name.as_str()))
        {
            a.pre.push(format!("var {local}: UnsafePointer<UInt8>? = nil"));
            a.pre.push(format!("var {local}n = 0"));
            a.pass = vec![format!("&{local}"), format!("&{local}n")];
            a.ret = Some(("[UInt8]".into(), format!("{local} == nil ? [] : Array(UnsafeBufferPointer(start: {local}, count: {local}n))")));
            args.push(a);
            i += 2;
            continue;
        }
        // the two-call idiom
        if p.dir == Dir::InOut && p.ty.ptr == 1 && p.ty.base == "uint32_t" && next.is_some_and(|n| n.dir == Dir::Out && n.len.as_deref() == Some(p.name.as_str())) {
            let n = next.unwrap();
            let raw = imported(&CType { is_const: false, base: n.ty.base.clone(), ptr: 0 }, spec)?;
            a.pre.push(format!("var {local}: UInt32 = 0"));
            a.first_pass = Some(vec![format!("&{local}"), "nil".into()]);
            a.pass = vec![format!("&{local}"), "&buf__".into()];
            a.pre.push(String::new()); // the first call goes here (see emit)
            let init = format!("{raw}()");
            a.post.push(format!("var buf__ = [{raw}](repeating: {init}, count: Int({local}))"));
            let ret = if n.ty.base == "RfNode" { ("[Node]".to_string(), format!("buf__.prefix(Int({local})).map {{ Node($0) }}")) } else { (format!("[{raw}]"), format!("Array(buf__.prefix(Int({local})))")) };
            a.ret = Some(ret);
            args.push(a);
            i += 2;
            continue;
        }
        // an out array sized by an in array's count
        if let Some(l) = p.len.as_ref().filter(|_| p.dir == Dir::Out && p.ty.ptr == 1) {
            let arr = arrays.iter().find(|(c, _)| c == l)?.1.clone();
            let raw = imported(&CType { is_const: false, base: p.ty.base.clone(), ptr: 0 }, spec)?;
            a.pre.push(format!("var {local} = [{raw}](repeating: {raw}(), count: {arr}.count)"));
            a.pass = vec![format!("&{local}")];
            a.ret = Some(if p.ty.base == "RfNode" { ("[Node]".into(), format!("{local}.map {{ Node($0) }}")) } else { (format!("[{raw}]"), local.clone()) });
            args.push(a);
            i += 1;
            continue;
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
            let raw = imported(&CType { is_const: false, base: p.ty.base.clone(), ptr: 0 }, spec)?;
            if raw.ends_with('?') {
                return None; // handles of callbacks (rfWidgetLayoutText): use the C function
            }
            // a C enum comes into Swift without an empty init: start at 0
            let init = if is_enum(spec, &p.ty.base) { format!("{raw}(rawValue: 0)") } else { format!("{raw}()") };
            a.pre.push(format!("var {local} = {init}"));
            if let Some(st) = stype_of(spec, &p.ty.base) {
                a.pre.push(format!("{local}.sType = {st}"));
            }
            a.pass = vec![format!("&{local}")];
            a.ret = Some(if p.ty.base == "RfNode" { ("Node".into(), format!("Node({local})")) } else { (raw, local.clone()) });
            args.push(a);
            i += 1;
            continue;
        }
        // a callback with its user data: a closure
        if p.dir == Dir::In && p.ty.ptr == 0 && spec.callbacks().any(|c| c.name == p.ty.base) && next.is_some_and(|n| n.ty.base == "void" && n.ty.ptr == 1) {
            let cb = spec.callbacks().find(|c| c.name == p.ty.base).unwrap();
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
            a.post.push(format!("callbacks[\"{}\"] = {local}box", f.name));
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
        } else if p.ty.ptr == 0 && is_enum(spec, &p.ty.base) {
            a.decl = Some(format!("_ {name}: {}", enum_name(&p.ty.base)));
            a.pass = vec![format!("{name}.c")];
        } else {
            let t = imported(&p.ty, spec)?;
            if spec.callbacks().any(|c| c.name == p.ty.base) || (p.ty.ptr == 1 && p.ty.base != "void") {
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

fn handler_name(callback: &str) -> String {
    let n = callback.strip_prefix("Rf").unwrap_or(callback);
    format!("{}Handler", n.strip_suffix("Fn").unwrap_or(n))
}

/// One wrapper function. `ctx`: the context argument (or None for free functions).
fn emit_fn(o: &mut String, spec: &Spec, f: &Func, ctx: Option<&str>, lead: &str) -> bool {
    emit_method(o, spec, f, ctx, lead, None)
}

/// [`emit_fn`] for a method of a class that owns its handle: the method
/// name drops the class name (`rfSetWindowTitle` -> `window.setTitle`).
fn emit_method(o: &mut String, spec: &Spec, f: &Func, ctx: Option<&str>, lead: &str, class: Option<&str>) -> bool {
    let Some(args) = wrap(spec, f, ctx.is_some()) else {
        let _ = writeln!(o, "{lead}// {}: not wrapped by the rules, call the C function.", f.name);
        return false;
    };
    let returns_result = f.ret.base == "RfResult" && f.ret.ptr == 0;
    let plain_ret = if returns_result || f.ret.is_void() { None } else { imported(&f.ret, spec) };
    let callback_ret = spec.callbacks().any(|c| c.name == f.ret.base);
    let ret_without_result = !returns_result && args.iter().any(|a| a.ret.is_some());
    if ret_without_result || callback_ret || (!returns_result && !f.ret.is_void() && plain_ret.as_deref().is_none_or(|t| t.ends_with('?'))) {
        let _ = writeln!(o, "{lead}// {}: not wrapped by the rules, call the C function.", f.name);
        return false;
    }
    let name = {
        let n = f.name.strip_prefix("rf").unwrap_or(&f.name);
        let short = class.map(|c| n.replacen(c, "", 1)).filter(|s| !s.is_empty());
        let n = short.as_deref().unwrap_or(n);
        let mut c = n.chars();
        ident(&(c.next().map(|x| x.to_ascii_lowercase().to_string()).unwrap_or_default() + c.as_str()))
    };
    let decls: Vec<String> = args.iter().filter_map(|a| a.decl.clone()).collect();
    let ret = args.iter().find_map(|a| a.ret.clone());
    let mut c_args: Vec<String> = ctx.map(|c| vec![c.to_string()]).unwrap_or_default();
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
    let stat = if ctx.is_some() { "" } else { "static " };
    let _ = writeln!(o, "{lead}{discard}public {stat}func {name}({}){throws}{ret_ty} {{", decls.join(", "));
    let body = format!("{lead}    ");
    let check = |call: String| if ctx.is_some() { format!("try check({call}, \"{}\")", f.name) } else { format!("try RenderFi.check(nil, {call}, \"{}\")", f.name) };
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
    true
}

pub fn binding(spec: &Spec) -> String {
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
    emit_structs(&mut o, spec);

    // closures for callbacks
    // (only those a function takes with its userData)
    let with_user_data = |name: &str| spec.funcs().any(|f| f.params.windows(2).any(|w| w[0].ty.base == name && w[0].ty.ptr == 0 && w[1].ty.base == "void" && w[1].ty.ptr == 1));
    for cb in spec.callbacks() {
        if with_user_data(&cb.name) && cb.params.first().is_some_and(|u| u.ty.base == "void" && u.ty.ptr == 1) {
            let ps: Option<Vec<String>> = cb.params[1..].iter().map(|p| imported(&p.ty, spec)).collect();
            let ret = if cb.ret.is_void() { Some("Void".to_string()) } else { imported(&cb.ret, spec) };
            if let (Some(ps), Some(ret)) = (ps, ret) {
                let _ = writeln!(o, "/// {}\npublic typealias {} = ({}) -> {ret}\n", cb.doc.replace('\n', " "), handler_name(&cb.name), ps.join(", "));
            }
        }
    }

    o.push_str("/// One UI runtime (an RfContext). Made on the thread that owns it.\npublic final class Context {\n    public let handle: OpaquePointer\n    /// Closures given to the C API, kept alive while it may call them.\n    var callbacks: [String: AnyObject] = [:]\n\n");
    o.push_str("    public init(workerThreads: UInt32 = 0, loadDefaultFonts: Bool = true) throws {\n        var ci = RfContextCreateInfo()\n        ci.sType = RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO\n        ci.apiVersion = headerVersion\n        ci.workerThreads = workerThreads\n        ci.loadDefaultFonts = loadDefaultFonts ? 1 : 0\n        var h: OpaquePointer? = nil\n        _ = try RenderFi.check(nil, rfCreateContext(&ci, &h), \"rfCreateContext\")\n        handle = h!\n    }\n\n");
    o.push_str("    deinit {\n        rfDestroyContext(handle) // the destroy callback runs here: release the closures after\n        callbacks.removeAll()\n    }\n\n");
    o.push_str("    func check(_ r: RfResult, _ what: String) throws -> Int32 {\n        try RenderFi.check(handle, r, what)\n    }\n\n");
    for f in spec.funcs() {
        let first_ctx = f.params.first().is_some_and(|p| p.ty.base == "RfContext" && p.ty.ptr == 0);
        if first_ctx && f.name != "rfCreateContext" && f.name != "rfDestroyContext" {
            emit_fn(&mut o, spec, f, Some("handle"), "    ");
        }
    }
    o.push_str("}\n\n");

    // classes for the handles made by an rfCreate function and freed by an
    // rfDestroy one (RfApp, RfWindow): they own the handle
    for item in &spec.items {
        let Item::Handle(crate::spec::Handle { name, dispatchable: true, doc, .. }) = item else { continue };
        let Some(stem) = name.strip_prefix("Rf").filter(|s| *s != "Context") else { continue };
        let destroy = format!("rfDestroy{stem}");
        if !spec.funcs().any(|f| f.name == destroy) || !spec.funcs().any(|f| f.name == format!("rfCreate{stem}")) {
            continue;
        }
        let _ = writeln!(o, "/// {}", doc.replace('\n', " "));
        let _ = writeln!(o, "public final class {stem} {{\n    public let handle: OpaquePointer\n    /// Closures given to the C API, kept alive while it may call them.\n    var callbacks: [String: AnyObject] = [:]\n");
        o.push_str(match stem {
            "App" => APP_CLASS,
            "Window" => WINDOW_CLASS,
            _ => "",
        });
        let _ = writeln!(o, "    deinit {{\n        {destroy}(handle)\n    }}\n");
        o.push_str("    func check(_ r: RfResult, _ what: String) throws -> Int32 {\n        try RenderFi.check(nil, r, what)\n    }\n\n");
        for f in spec.funcs() {
            let first = f.params.first().is_some_and(|p| p.ty.base == *name && p.ty.ptr == 0);
            // hand-written above: rfRun with a Swift closure, rfNextAppEvent as an optional
            if first && f.name != destroy && !HAND_WRITTEN.contains(&f.name.as_str()) {
                emit_method(&mut o, spec, f, Some("handle"), "    ", Some(stem));
            }
        }
        o.push_str("}\n\n");
    }

    o.push_str("/// The functions that take no handle.\nextension RenderFi {\n");
    for f in spec.funcs() {
        let takes_handle = f.params.first().is_some_and(|p| p.ty.ptr == 0 && spec.items.iter().any(|i| matches!(i, Item::Handle(crate::spec::Handle { name, .. }) if *name == p.ty.base)));
        if !takes_handle && f.name != "rfCreateContext" {
            emit_fn(&mut o, spec, f, None, "    ");
        }
    }
    o.push_str("}\n");
    o
}

/// Hand-written once for all functions: errors, nodes, closures, values.
const PRELUDE: &str = r##"/// A failed call: the RfResult code and the message of rfGetLastError.
public struct RenderFiError: Error, CustomStringConvertible {
    public let code: Int32
    public let function: String
    public let message: String
    public var description: String { "\(function) failed (\(code))" + (message.isEmpty ? "" : ": \(message)") }
}

/// A node handle. Node 0 (`Node.null`) is no node: the tree reads give it
/// for "not there".
public struct Node: Hashable {
    public let handle: RfNode
    public init(_ handle: RfNode) { self.handle = handle }
    public static let null = Node(0)
    public var isNull: Bool { handle == 0 }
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

extension Context {
    /// The atom of a name (types and properties are named by atoms).
    public func atom(_ name: String) -> RfAtom { intern(name) }

    /// Set a property from CSS text: "12px", "#ff0000", "column".
    public func set(_ node: Node, _ property: String, _ text: String) throws {
        let bytes = Array(text.utf8CString)
        try bytes.withUnsafeBufferPointer { b in
            var v = RfValue()
            v.type = RF_VALUE_TYPE_STRING
            v.string = b.baseAddress
            v.stringLength = b.count - 1
            try setProperty(node, intern(property), v)
        }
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
        return r == Int32(RF_EMPTY.rawValue) ? nil : e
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
            "public func getChildren(_ node: Node) throws -> [Node] {",
            "public func querySelectorAll(_ scope: Node, _ selectors: String) throws -> [Node] {",
            "public func getText(_ node: Node) throws -> String {",
            "public func setNodesDestroyedCallback(_ callback: NodesDestroyedHandler?) throws -> Int32 {",
            "public func applyCommands(_ pCommands: [RfCommand]) throws -> [Node] {",
            "public func getNodeBox(_ node: Node) throws -> RfNodeBox {",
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
