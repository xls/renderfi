//! Plugins: what rf-gen writes for them.
//!
//! - `include/renderfi/renderfi_plugin.h` (with the core outputs): the
//!   header a plugin written in C or C++ includes. Built with
//!   `RF_PLUGIN_DYNAMIC` (a shared library), every `rf*` call goes through
//!   a table that the entry loads with `getProcAddress`; built without it
//!   (a static library), the calls are plain calls. The same source.
//! - For a plugin's own spec (`rf-gen --plugin x.rfspec`): its C header
//!   (types, prototypes, the call of each function with values, the
//!   registration of the functions, and a loader for apps), and for a
//!   plugin written in Rust the same calls and registration in Rust.
//! - `rf-gen --merge x.rfspec ...`: the core and the plugins' specs as one
//!   header and one binding set (static mode).
//! - `rf-gen --static-plugins a.rfplugin ...`: the table that installs the
//!   plugins linked into an app.
//!
//! A plugin spec has the syntax and the marks of the core spec. Its
//! functions start with `rf`, and its types may use the core's types.

use crate::emit_c;
use crate::spec::{Dir, Func, Item, Spec};
use std::fmt::Write;

/// A plugin's spec, checked together with the core spec.
#[derive(Debug)]
pub struct PluginSpec {
    /// The plugin's own items.
    pub own: Spec,
    /// The core items, then the plugin's.
    pub merged: Spec,
}

/// Parse a plugin's spec and check it with the core spec.
pub fn load(core: &Spec, text: &str) -> Result<PluginSpec, String> {
    let own = crate::spec::parse(text)?;
    if own.items.iter().any(|i| matches!(i, Item::Type(_))) {
        return Err(" a plugin spec has no `type` blocks: a plugin registers its widget types when it runs (rfRegisterType)".into());
    }
    if let Some(f) = own.funcs().find(|f| !f.name.starts_with("rf")) {
        return Err(format!(" {}: the functions of a plugin start with 'rf' like the core's (rf{}{})", f.name, f.name[..1].to_uppercase(), &f.name[1..]));
    }
    let merged = Spec { name: core.name.clone(), version: core.version, items: core.items.iter().chain(&own.items).cloned().collect() };
    crate::spec::validate(&merged)?;
    Ok(PluginSpec { own, merged })
}

/// `gauge` -> `Gauge`, `my_tool` -> `MyTool`.
fn camel(name: &str) -> String {
    name.split(['_', '-']).filter(|w| !w.is_empty()).map(|w| w[..1].to_uppercase() + &w[1..]).collect()
}

/// The type of a value a script gives or gets.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum V {
    Bool,
    Int,
    Float,
    Str,
    Node,
}

impl V {
    fn c(self) -> &'static str {
        match self {
            V::Bool => "RF_VALUE_TYPE_BOOL",
            V::Int => "RF_VALUE_TYPE_INT",
            V::Float => "RF_VALUE_TYPE_FLOAT",
            V::Str => "RF_VALUE_TYPE_STRING",
            V::Node => "RF_VALUE_TYPE_NODE",
        }
    }
}

/// How one parameter is given in a call with values.
enum Arg {
    /// The context of the call.
    Context,
    /// A value of the argument array (its index, its type, the C type).
    Value(usize, V, String),
    /// The string at that index: pointer then length (the length parameter
    /// is the next one, `Partner`).
    Str(usize),
    /// The length of the string before.
    Partner,
    /// The one out parameter: the result (its C type).
    Out(String),
}

/// How a function is called with values: its arguments and its result.
struct Sig {
    args: Vec<Arg>,
    params: Vec<V>,
    result: Option<V>,
    /// The function returns RfResult (else the result is its return value).
    returns_result: bool,
}

fn value_of(spec: &Spec, base: &str) -> Option<V> {
    match base {
        "RfNode" => Some(V::Node),
        "RfBool32" => Some(V::Bool),
        "float" | "double" => Some(V::Float),
        "int8_t" | "uint8_t" | "int16_t" | "uint16_t" | "int32_t" | "uint32_t" | "int64_t" | "uint64_t" | "RfAtom" => Some(V::Int),
        _ if spec.enums().any(|e| e.name == base) => Some(V::Int),
        _ => None,
    }
}

/// The call with values of `f`, or `None` when a parameter is not one a
/// script can give (then only the typed function exists).
fn signature(spec: &Spec, f: &Func) -> Option<Sig> {
    let partners: Vec<&str> = f.params.iter().filter_map(|p| p.len.as_deref()).collect();
    let mut sig = Sig { args: Vec::new(), params: Vec::new(), result: None, returns_result: f.ret.base == "RfResult" && f.ret.ptr == 0 };
    for (i, p) in f.params.iter().enumerate() {
        let t = &p.ty;
        if partners.contains(&p.name.as_str()) {
            // the length of the string before it
            if !matches!(sig.args.last(), Some(Arg::Str(_))) || p.dir != Dir::In {
                return None;
            }
            sig.args.push(Arg::Partner);
            continue;
        }
        match p.dir {
            Dir::In if i == 0 && t.base == "RfContext" && t.ptr == 0 => sig.args.push(Arg::Context),
            Dir::In if t.ptr == 0 => {
                let v = value_of(spec, &t.base)?;
                sig.args.push(Arg::Value(sig.params.len(), v, t.base.clone()));
                sig.params.push(v);
            }
            Dir::In if t.base == "char" && t.ptr == 1 && t.is_const && p.len.is_some() => {
                sig.args.push(Arg::Str(sig.params.len()));
                sig.params.push(V::Str);
            }
            Dir::Out if t.ptr == 1 && sig.result.is_none() && sig.returns_result => {
                sig.result = Some(value_of(spec, &t.base)?);
                sig.args.push(Arg::Out(t.base.clone()));
            }
            _ => return None,
        }
    }
    if !sig.returns_result && !f.ret.is_void() {
        if f.ret.ptr != 0 {
            return None;
        }
        sig.result = Some(value_of(spec, &f.ret.base)?);
    }
    Some(sig)
}

/// The C code that sets `pResult` from the variable `v_`.
fn c_store(v: V) -> &'static str {
    match v {
        V::Float => "pResult->type = RF_VALUE_TYPE_FLOAT; pResult->number[0] = (double)v_;",
        V::Bool => "pResult->type = RF_VALUE_TYPE_BOOL; pResult->integer = v_ != 0;",
        V::Int => "pResult->type = RF_VALUE_TYPE_INT; pResult->integer = (int64_t)v_;",
        V::Node => "pResult->type = RF_VALUE_TYPE_NODE; pResult->integer = (int64_t)v_;",
        V::Str => unreachable!("string results are not made"),
    }
}

/// The header for the code of plugins written in C or C++
/// (include/renderfi/renderfi_plugin.h).
pub fn dispatch_header(spec: &Spec) -> String {
    let mut o = String::new();
    o.push_str("/* renderfi_plugin.h: generated by rf-gen from spec/renderfi.rfspec. Do not edit.\n");
    o.push_str(" *\n * The header for the code of a plugin written in C or C++. Include it in place\n");
    o.push_str(" * of renderfi.h, and write the entry with RF_PLUGIN_INSTALL(name) { ... }.\n *\n");
    o.push_str(" * - Built as a static library (no RF_PLUGIN_DYNAMIC): every rf* call is a plain\n");
    o.push_str(" *   call into the library the app links. The app's table of static plugins\n");
    o.push_str(" *   (rf-gen --static-plugins) calls the entry.\n");
    o.push_str(" * - Built as a shared library with -DRF_PLUGIN_DYNAMIC: every rf* call goes\n");
    o.push_str(" *   through a table that the entry loads with pContext->getProcAddress, so the\n");
    o.push_str(" *   plugin needs no renderfi library to link with. rfLoadPlugins calls the entry.\n");
    o.push_str(" *\n * The same source builds both ways. docs/guide/plugins.md. */\n");
    o.push_str("#ifndef RENDERFI_PLUGIN_H_\n#define RENDERFI_PLUGIN_H_ 1\n\n#include \"renderfi.h\"\n\n");
    o.push_str("#if defined(RF_PLUGIN_DYNAMIC)\n#  if defined(_WIN32)\n#    define RF_PLUGIN_EXPORT __declspec(dllexport)\n#  else\n#    define RF_PLUGIN_EXPORT __attribute__((visibility(\"default\")))\n#  endif\n#else\n#  define RF_PLUGIN_EXPORT\n#endif\n\n");
    o.push_str("#ifdef __cplusplus\n#  define RF_PLUGIN_C_ extern \"C\"\n#  define RF_PLUGIN_C_BEGIN_ extern \"C\" {\n#  define RF_PLUGIN_C_END_ }\n#else\n#  define RF_PLUGIN_C_\n#  define RF_PLUGIN_C_BEGIN_\n#  define RF_PLUGIN_C_END_\n#endif\n\n");
    o.push_str("#if defined(RF_PLUGIN_DYNAMIC)\n\n");
    o.push_str("/* Every function of the library, as a pointer. */\ntypedef struct RfPluginApi {\n");
    for f in spec.funcs() {
        let _ = writeln!(o, "    PFN_{0} {0};", f.name);
    }
    o.push_str("} RfPluginApi;\n\n");
    o.push_str("/* The table of this plugin (RF_PLUGIN_INSTALL defines it). */\n#ifdef __cplusplus\nextern \"C\" RfPluginApi rf_plugin_api;\n#else\nextern RfPluginApi rf_plugin_api;\n#endif\n\n");
    o.push_str("/* Load the table: the entry does it first. A function the library lacks stays NULL. */\n");
    o.push_str("static inline RfResult rf_plugin_load_api(const RfPluginContext* pContext) {\n");
    o.push_str("    if (!pContext || !pContext->getProcAddress) return RF_ERROR_INVALID_ARGUMENT;\n");
    for f in spec.funcs() {
        let _ = writeln!(o, "    rf_plugin_api.{0} = (PFN_{0})pContext->getProcAddress(\"{0}\", {1});", f.name, f.name.len());
    }
    o.push_str("    return RF_SUCCESS;\n}\n\n");
    o.push_str("/* From here on, a call of an rf* function is a call through the table. */\n");
    for f in spec.funcs() {
        let _ = writeln!(o, "#define {0} rf_plugin_api.{0}", f.name);
    }
    o.push_str("\n#define RF_PLUGIN_API_DEFINE_ RF_PLUGIN_C_BEGIN_ RfPluginApi rf_plugin_api; RF_PLUGIN_C_END_\n");
    o.push_str("#define RF_PLUGIN_API_LOAD_(c) do { RfResult r_ = rf_plugin_load_api(c); if (r_ < 0) return r_; } while (0)\n\n");
    o.push_str("#else\n\n#define RF_PLUGIN_API_DEFINE_\n#define RF_PLUGIN_API_LOAD_(c) (void)(c)\n\n#endif\n\n");
    o.push_str("/* The entry of a plugin: rf_plugin_<name>_install. Write its body after it:\n");
    o.push_str(" *     RF_PLUGIN_INSTALL(gauge) { ... register types, providers, functions ...; return RF_SUCCESS; }\n");
    o.push_str(" * pContext is the RfPluginContext. Use it once per plugin, in one source file. */\n");
    o.push_str("#define RF_PLUGIN_INSTALL(name) \\\n");
    o.push_str("    static RfResult rf_plugin_install_body_(const RfPluginContext* pContext); \\\n");
    o.push_str("    RF_PLUGIN_API_DEFINE_ \\\n");
    o.push_str("    RF_PLUGIN_C_ RF_PLUGIN_EXPORT RfResult RF_CALL rf_plugin_##name##_install(const RfPluginContext* pContext) { \\\n");
    o.push_str("        RF_PLUGIN_API_LOAD_(pContext); \\\n");
    o.push_str("        return rf_plugin_install_body_(pContext); \\\n");
    o.push_str("    } \\\n");
    o.push_str("    static RfResult rf_plugin_install_body_(const RfPluginContext* pContext)\n\n");
    o.push_str("/* The exit of a plugin (optional): rf_plugin_<name>_uninstall. Say `uninstall yes`\n");
    o.push_str(" * in the manifest when the plugin has one, so the table of static plugins knows.\n");
    o.push_str(" *     RF_PLUGIN_UNINSTALL(gauge) { ... }  */\n");
    o.push_str("#define RF_PLUGIN_UNINSTALL(name) \\\n    RF_PLUGIN_C_ RF_PLUGIN_EXPORT void RF_CALL rf_plugin_##name##_uninstall(const RfPluginContext* pContext)\n\n");
    o.push_str("#endif /* RENDERFI_PLUGIN_H_ */\n");
    o
}

/// The C header of a plugin, from its spec.
pub fn header(p: &PluginSpec) -> String {
    let name = &p.own.name;
    let up = name.to_uppercase();
    let camel = camel(name);
    let mut body = emit_c::header(&p.own);
    // the plugin's header includes the core one, and has no versions of its own
    let start = body.find("/* Enum values from RF_EXTENSION_ENUM_BASE").and_then(|i| body[i..].find("\n\n").map(|j| i + j + 2)).unwrap_or(0);
    let end = body.rfind("#ifdef __cplusplus\n}").unwrap_or(body.len());
    let items = body[start..end].replace("RF_API ", &format!("RF_{up}_API "));
    body.clear();
    let _ = writeln!(body, "/* {name}.h: generated by rf-gen from {name}.rfspec, a renderfi plugin spec. Do not edit. */");
    let _ = writeln!(body, "#ifndef RF_PLUGIN_{up}_H_\n#define RF_PLUGIN_{up}_H_ 1\n");
    body.push_str("#include \"renderfi/renderfi.h\"\n\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n\n");
    let _ = writeln!(body, "#ifndef RF_{up}_API\n#  define RF_{up}_API\n#endif\n");
    body.push_str(&items);
    // the calls with values and the registration: in the plugin's own code
    let funcs: Vec<(&Func, Option<Sig>)> = p.own.funcs().map(|f| (f, signature(&p.merged, f))).collect();
    let _ = writeln!(body, "/* ---- the run-time registry ------------------------------------------------ */\n");
    let _ = writeln!(body, "/* In the plugin's own code: #define RF_PLUGIN_{up}_IMPLEMENTATION before the include,\n * and call rf_plugin_{name}_register_functions(pContext->context) in the entry. */");
    let _ = writeln!(body, "#ifdef RF_PLUGIN_{up}_IMPLEMENTATION\n");
    for (f, sig) in &funcs {
        let Some(sig) = sig else {
            let _ = writeln!(body, "/* {}: not in the registry (a parameter a script cannot give). */\n", f.name);
            continue;
        };
        let _ = writeln!(body, "static RfResult RF_CALL {}_call_(RfContext context, const RfValue* pArgs, uint32_t argCount, RfValue* pResult) {{", f.name);
        let _ = writeln!(body, "    if (argCount != {} || (argCount > 0 && !pArgs) || !pResult) return RF_ERROR_INVALID_ARGUMENT;", sig.params.len());
        body.push_str("    (void)context; (void)pArgs;\n");
        let mut args = Vec::new();
        for a in &sig.args {
            match a {
                Arg::Context => args.push("context".to_string()),
                Arg::Value(i, V::Float, t) => args.push(format!("({t})pArgs[{i}].number[0]")),
                Arg::Value(i, V::Bool, t) => args.push(format!("({t})(pArgs[{i}].integer != 0)")),
                Arg::Value(i, _, t) => args.push(format!("({t})pArgs[{i}].integer")),
                Arg::Str(i) => args.push(format!("pArgs[{i}].string, pArgs[{i}].stringLength")),
                Arg::Partner => {}
                Arg::Out(t) => {
                    let _ = writeln!(body, "    {t} v_ = 0;");
                    args.push("&v_".into());
                }
            }
        }
        let call = format!("{}({})", f.name, args.join(", "));
        match (sig.returns_result, sig.result) {
            (true, Some(v)) => {
                let _ = writeln!(body, "    RfResult r_ = {call};\n    if (r_ < 0) return r_;\n    {}\n    return r_;", c_store(v));
            }
            (true, None) => {
                let _ = writeln!(body, "    return {call};");
            }
            (false, Some(v)) => {
                let _ = writeln!(body, "    {} v_ = {call};\n    {}\n    return RF_SUCCESS;", f.ret.c(), c_store(v));
            }
            (false, None) => {
                let _ = writeln!(body, "    {call};\n    return RF_SUCCESS;");
            }
        }
        body.push_str("}\n\n");
    }
    let _ = writeln!(body, "/* Put the functions of the plugin in the registry (rfRegisterFunction), for script hosts. */");
    let _ = writeln!(body, "static RfResult rf_plugin_{name}_register_functions(RfContext context) {{");
    body.push_str("    RfResult r_ = RF_SUCCESS;\n");
    for (f, sig) in &funcs {
        let Some(sig) = sig else { continue };
        let params = if sig.params.is_empty() {
            "NULL".to_string()
        } else {
            let _ = writeln!(body, "    static const RfValueType {}_params_[] = {{{}}};", f.name, sig.params.iter().map(|v| v.c()).collect::<Vec<_>>().join(", "));
            format!("{}_params_", f.name)
        };
        let doc = f.doc.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = writeln!(body, "    {{");
        let _ = writeln!(body, "        RfFunctionInfo info = {{RF_STRUCTURE_TYPE_FUNCTION_INFO, NULL, \"{0}\", {1}, \"{doc}\", {2}, {params}, {3}, {4}, {0}_call_, (RfVoidFunction){0}, 0}};", f.name, f.name.len(), f.doc.len(), sig.params.len(), sig.result.map_or("RF_VALUE_TYPE_NULL", V::c));
        body.push_str("        r_ = rfRegisterFunction(context, &info);\n        if (r_ < 0) return r_;\n    }\n");
    }
    body.push_str("    (void)context;\n    return r_;\n}\n\n");
    let _ = writeln!(body, "#endif /* RF_PLUGIN_{up}_IMPLEMENTATION */\n");
    // the loader for apps that load the plugin at run time
    let _ = writeln!(body, "/* For C and C++ apps that load the plugin at run time (rfLoadPlugins): its typed\n * functions from the registry. RF_EMPTY when one is not there (the plugin is not loaded). */");
    let _ = writeln!(body, "typedef struct Rf{camel}Functions {{");
    for (f, _) in &funcs {
        let _ = writeln!(body, "    PFN_{0} {0};", f.name);
    }
    if funcs.is_empty() {
        body.push_str("    int unused_;\n");
    }
    let _ = writeln!(body, "}} Rf{camel}Functions;\n");
    let _ = writeln!(body, "static inline RfResult rf_plugin_{name}_find_functions(RfContext context, Rf{camel}Functions* pOut) {{");
    body.push_str("    RfFunctionInfo info;\n    (void)context; (void)info;\n");
    for (f, _) in &funcs {
        let _ = writeln!(body, "    if (rfFindFunction(context, \"{0}\", {1}, &info) != RF_SUCCESS || !info.function) return RF_EMPTY;\n    pOut->{0} = (PFN_{0})info.function;", f.name, f.name.len());
    }
    body.push_str("    return RF_SUCCESS;\n}\n\n");
    body.push_str("#ifdef __cplusplus\n}\n#endif\n\n");
    let _ = writeln!(body, "#endif /* RF_PLUGIN_{up}_H_ */");
    body
}

/// For a plugin written in Rust: its own types, the calls with values of
/// its functions, and their registration. The functions themselves are the
/// plugin's `extern "C" fn`s of the same names, in the module that has
/// this one as a child (`super::`).
pub fn rust(p: &PluginSpec) -> String {
    let name = &p.own.name;
    let mut o = String::new();
    let _ = writeln!(o, "// @generated by rf-gen from {name}.rfspec, a renderfi plugin spec. Do not edit.");
    o.push_str("#![allow(non_camel_case_types, non_snake_case, non_upper_case_globals, dead_code, clippy::missing_safety_doc)]\n\n");
    o.push_str("use rf_plugin::abi::*;\n#[allow(unused_imports)]\nuse std::ffi::{c_char, c_void};\n\n");
    crate::emit_rust::items(&mut o, &p.own.items);
    let rust_of = |base: &str| crate::model::prim(base).map_or(base.to_string(), |p| p.rust.to_string());
    let mut regs = Vec::new();
    for f in p.own.funcs() {
        let Some(sig) = signature(&p.merged, f) else {
            let _ = writeln!(o, "// {}: not in the registry (a parameter a script cannot give).\n", f.name);
            continue;
        };
        let _ = writeln!(o, "unsafe extern \"C\" fn {}_call_(context: RfContext, pArgs: *const RfValue, argCount: u32, pResult: *mut RfValue) -> RfResult {{", f.name);
        let _ = writeln!(o, "    if argCount != {} || (argCount > 0 && pArgs.is_null()) || pResult.is_null() {{\n        return RF_ERROR_INVALID_ARGUMENT;\n    }}", sig.params.len());
        o.push_str("    let _ = context;\n");
        if !sig.params.is_empty() {
            let _ = writeln!(o, "    let a = unsafe {{ std::slice::from_raw_parts(pArgs, {}) }};", sig.params.len());
        }
        let mut args = Vec::new();
        for a in &sig.args {
            match a {
                Arg::Context => args.push("context".to_string()),
                Arg::Value(i, V::Float, t) => args.push(format!("a[{i}].number[0] as {}", rust_of(t))),
                Arg::Value(i, V::Bool, _) => args.push(format!("(a[{i}].integer != 0) as RfBool32")),
                Arg::Value(i, _, t) => args.push(format!("a[{i}].integer as {}", rust_of(t))),
                Arg::Str(i) => args.push(format!("a[{i}].string, a[{i}].stringLength")),
                Arg::Partner => {}
                Arg::Out(t) => {
                    let _ = writeln!(o, "    let mut v_: {} = Default::default();", rust_of(t));
                    args.push("&mut v_".into());
                }
            }
        }
        let call = format!("unsafe {{ super::{}({}) }}", f.name, args.join(", "));
        let store = |v: V| match v {
            V::Float => "    unsafe { (*pResult).r#type = RF_VALUE_TYPE_FLOAT; (*pResult).number[0] = v_ as f64 };\n",
            V::Bool => "    unsafe { (*pResult).r#type = RF_VALUE_TYPE_BOOL; (*pResult).integer = (v_ != 0) as i64 };\n",
            V::Int => "    unsafe { (*pResult).r#type = RF_VALUE_TYPE_INT; (*pResult).integer = v_ as i64 };\n",
            V::Node => "    unsafe { (*pResult).r#type = RF_VALUE_TYPE_NODE; (*pResult).integer = v_ as i64 };\n",
            V::Str => unreachable!("string results are not made"),
        };
        match (sig.returns_result, sig.result) {
            (true, Some(v)) => {
                let _ = writeln!(o, "    let r = {call};\n    if r < 0 {{\n        return r;\n    }}");
                o.push_str(store(v));
                o.push_str("    r\n");
            }
            (true, None) => {
                let _ = writeln!(o, "    {call}");
            }
            (false, Some(v)) => {
                let _ = writeln!(o, "    let v_ = {call};");
                o.push_str(store(v));
                o.push_str("    RF_SUCCESS\n");
            }
            (false, None) => {
                let _ = writeln!(o, "    {call};\n    RF_SUCCESS");
            }
        }
        o.push_str("}\n\n");
        regs.push((f, sig));
    }
    o.push_str("/// Put the functions of the plugin in the registry (rfRegisterFunction), for script hosts.\n");
    o.push_str("pub fn register_functions(api: &Api, context: RfContext) -> RfResult {\n");
    for (f, sig) in &regs {
        let params = sig.params.iter().map(|v| v.c()).collect::<Vec<_>>().join(", ");
        let _ = writeln!(o, "    const {}_PARAMS: [RfValueType; {}] = [{params}];", f.name.to_uppercase(), sig.params.len());
        let _ = writeln!(o, "    let info = RfFunctionInfo {{");
        let _ = writeln!(o, "        sType: RF_STRUCTURE_TYPE_FUNCTION_INFO,\n        pNext: std::ptr::null(),");
        let _ = writeln!(o, "        name: c\"{0}\".as_ptr(),\n        nameLength: {1},", f.name, f.name.len());
        let doc = f.doc.replace('\\', "\\\\").replace('"', "\\\"");
        let _ = writeln!(o, "        doc: c\"{doc}\".as_ptr(),\n        docLength: {},", f.doc.len());
        let _ = writeln!(o, "        pParamTypes: {}_PARAMS.as_ptr(),\n        paramCount: {},", f.name.to_uppercase(), sig.params.len());
        let _ = writeln!(o, "        resultType: {},", sig.result.map_or("RF_VALUE_TYPE_NULL", V::c));
        let _ = writeln!(o, "        call: Some({}_call_),", f.name);
        let params: Vec<String> = f.params.iter().map(|p| crate::emit_rust::rust_type(&p.ty)).collect();
        let ret = if f.ret.is_void() { String::new() } else { format!(" -> {}", crate::emit_rust::rust_type(&f.ret)) };
        let _ = writeln!(o, "        function: Some(unsafe {{ std::mem::transmute::<unsafe extern \"C\" fn({}){ret}, unsafe extern \"C\" fn()>(super::{}) }}),", params.join(", "), f.name);
        o.push_str("        owner: 0,\n    };\n");
        o.push_str("    let r = unsafe { (api.rfRegisterFunction)(context, &info) };\n    if r < 0 {\n        return r;\n    }\n");
    }
    o.push_str("    let _ = (api, context);\n    RF_SUCCESS\n}\n");
    o
}

/// The table of the static plugins of an app, from their manifests: a C
/// file with `RfResult rf_install_static_plugins(RfContext context)`.
pub fn static_table(manifests: &[rf_util::plugin::Manifest]) -> String {
    let mut o = String::new();
    o.push_str("/* Generated by rf-gen --static-plugins. Do not edit.\n");
    o.push_str(" * The plugins linked into this app. Call rf_install_static_plugins(context) once\n * after rfCreateContext (and rfEnableWidgets, when the plugins use widgets). */\n");
    o.push_str("#include \"renderfi/renderfi.h\"\n#include <string.h>\n\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n\n");
    for m in manifests {
        let _ = writeln!(o, "RfResult RF_CALL {}(const RfPluginContext* pContext);", m.entry());
        if m.uninstall {
            let _ = writeln!(o, "void RF_CALL {}(const RfPluginContext* pContext);", m.exit());
        }
    }
    o.push_str("\nRfResult rf_install_static_plugins(RfContext context);\n\n");
    o.push_str("RfResult rf_install_static_plugins(RfContext context) {\n");
    o.push_str("    struct Entry { const char* name; const char* version; const char* widgets; const char* providers; RfPluginInstallFn install; RfPluginUninstallFn uninstall; };\n");
    o.push_str("    static const struct Entry plugins[] = {\n");
    for m in manifests {
        let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let exit = if m.uninstall { m.exit() } else { "NULL".into() };
        let _ = writeln!(o, "        {{\"{}\", \"{}\", \"{}\", \"{}\", {}, {exit}}},", m.name, quote(&m.version), quote(&m.widgets.join(", ")), quote(&m.providers.join(", ")), m.entry());
    }
    if manifests.is_empty() {
        o.push_str("        {NULL, NULL, NULL, NULL, NULL, NULL},\n");
    }
    o.push_str("    };\n");
    o.push_str("    size_t i;\n    for (i = 0; i < sizeof plugins / sizeof plugins[0]; i++) {\n");
    o.push_str("        const struct Entry* e = &plugins[i];\n        RfPluginInfo info;\n        RfResult r;\n        if (!e->name) continue;\n");
    o.push_str("        memset(&info, 0, sizeof info);\n        info.sType = RF_STRUCTURE_TYPE_PLUGIN_INFO;\n");
    o.push_str("        info.name = e->name;\n        info.nameLength = strlen(e->name);\n        info.version = e->version;\n        info.versionLength = strlen(e->version);\n");
    o.push_str("        info.widgets = e->widgets;\n        info.widgetsLength = strlen(e->widgets);\n        info.providers = e->providers;\n        info.providersLength = strlen(e->providers);\n");
    o.push_str("        info.install = e->install;\n        info.uninstall = e->uninstall;\n");
    o.push_str("        r = rfInstallPlugin(context, &info);\n        if (r < 0) return r;\n    }\n    return RF_SUCCESS;\n}\n\n");
    o.push_str("#ifdef __cplusplus\n}\n#endif\n");
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core() -> Spec {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        crate::spec::parse(&std::fs::read_to_string(root.join("spec/renderfi.rfspec")).unwrap()).unwrap()
    }

    #[test]
    fn a_plugin_spec_uses_the_core_types_and_the_marks() {
        let core = core();
        let p = load(&core, "api gauge 0.1.0\nfn rfGaugeSetLevel -> RfResult thread=owner \"Set it.\"\n  in RfContext context \"\"\n  in RfNode node \"\"\n  in float level \"\"\nend\nfn rfGaugeName -> RfResult thread=owner \"x\"\n  in RfContext context \"\"\n  in const char* text len=textLength \"\"\n  in size_t textLength \"\"\n  out int32_t* pCount \"\"\nend\n").unwrap();
        let h = header(&p);
        assert!(h.contains("#include \"renderfi/renderfi.h\""));
        assert!(h.contains("RF_GAUGE_API RfResult RF_CALL rfGaugeSetLevel(RfContext context, RfNode node, float level);"), "{h}");
        assert!(h.contains("rfGaugeSetLevel(context, (RfNode)pArgs[0].integer, (float)pArgs[1].number[0])"), "{h}");
        assert!(h.contains("rfGaugeName(context, pArgs[0].string, pArgs[0].stringLength, &v_)"), "{h}");
        assert!(h.contains("static const RfValueType rfGaugeSetLevel_params_[] = {RF_VALUE_TYPE_NODE, RF_VALUE_TYPE_FLOAT};"), "{h}");
        assert!(!h.contains("RF_API_VERSION"), "the versions are the core's");
        let r = rust(&p);
        assert!(r.contains("super::rfGaugeSetLevel(context, a[0].integer as RfNode, a[1].number[0] as f32)"), "{r}");
        // a function a script cannot call is left out of the registry
        let p = load(&core, "api x 0.1.0\nfn rfXTake -> RfResult thread=owner \"\"\n  in RfContext context \"\"\n  in const RfRect* pRect \"\"\nend\n").unwrap();
        assert!(header(&p).contains("rfXTake: not in the registry"));
        // the rules
        assert!(load(&core, "api x 0.1.0\nfn xDo -> RfResult thread=owner \"\"\nend\n").unwrap_err().contains("start with 'rf'"));
        assert!(load(&core, "api x 0.1.0\ntype knob : box \"\"\nend\n").unwrap_err().contains("no `type` blocks"));
        assert!(load(&core, "api x 0.1.0\nfn rfXDo -> RfResult thread=owner \"\"\n  in RfUnknown u \"\"\nend\n").is_err());
    }

    #[test]
    fn the_dispatch_header_maps_every_function() {
        let core = core();
        let h = dispatch_header(&core);
        for f in core.funcs() {
            assert!(h.contains(&format!("#define {0} rf_plugin_api.{0}\n", f.name)), "{}", f.name);
        }
        let m = rf_util::plugin::Manifest::parse("name gauge\nversion 0.1.0\nwidgets plugin-gauge\nuninstall yes\n").unwrap();
        let t = static_table(&[m]);
        assert!(t.contains("{\"gauge\", \"0.1.0\", \"plugin-gauge\", \"\", rf_plugin_gauge_install, rf_plugin_gauge_uninstall},"), "{t}");
    }
}
