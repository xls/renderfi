//! Plugins: code that adds widget types, providers and functions, linked
//! into the app (static: `rfInstallPlugin`) or loaded from a folder at run
//! time (dynamic: `rfLoadPlugins` reads the `*.rfplugin` manifests).
//!
//! A plugin is an owner (owner.rs) plus its entry. The entry runs with the
//! owner current, so what it registers belongs to it: unloading destroys
//! the owner, and a hot reload is `rfBeginOwnerReload`, the entry again,
//! `rfEndOwnerReload`. A plugin library is never closed: the render thread
//! and the image workers may still hold a provider of its code for a
//! moment. A reload opens a copy of the file (a new path), so the new
//! build runs.
//!
//! The function registry (`rfRegisterFunction`) is here too: functions of
//! plugins that script hosts bind at run time, with their argument types
//! from the plugin's spec.

use crate::generated::*;
use crate::owner::{self, Reg, plugins, track};
use crate::{CContext, ctx_ref, fail, guard, owner_ui, str_arg};
use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};

/// A plugin that is loaded.
struct Loaded {
    name: String,
    version: String,
    widgets: String,
    providers: String,
    /// The manifest file; empty for a plugin linked into the app.
    manifest: String,
    /// The folder of the manifest.
    folder: String,
    install: unsafe extern "C" fn(*const RfPluginContext) -> RfResult,
    uninstall: RfPluginUninstallFn,
    owner: RfOwner,
    /// How many times it was loaded from its file (for the copies).
    loads: u32,
}

/// A function a plugin registered.
#[derive(Clone)]
struct Function {
    name: String,
    doc: String,
    params: Vec<RfValueType>,
    result: RfValueType,
    call: RfFunctionCallFn,
    function: RfVoidFunction,
    owner: RfOwner,
}

/// The strings of one RfPluginState handed out.
struct State {
    strings: [String; 5],
    owner: RfOwner,
    dynamic: bool,
}

/// What a context keeps for plugins. Owner thread only; never borrowed
/// across a call into a plugin.
#[derive(Default)]
pub(crate) struct Extensions {
    loaded: Vec<Loaded>,
    functions: Vec<Function>,
    /// The last rfEnumeratePlugins (it keeps the strings alive).
    states: Vec<State>,
}

#[allow(clippy::mut_from_ref)]
fn ext(c: &CContext) -> &mut Extensions {
    &mut plugins(c).extensions
}

fn last_error() -> String {
    crate::last_error_text()
}

/// The getProcAddress plugins get: the library's own table.
unsafe extern "C" fn get_proc(name: *const c_char, nameLength: usize) -> RfVoidFunction {
    unsafe { crate::rfGetProcAddress(name, nameLength) }
}

/// Run a plugin's entry with its owner current.
fn run_install(c: &CContext, install: unsafe extern "C" fn(*const RfPluginContext) -> RfResult, owner: RfOwner, name: &str, folder: &str, reload: bool) -> RfResult {
    let info = RfPluginContext {
        sType: RF_STRUCTURE_TYPE_PLUGIN_CONTEXT,
        pNext: std::ptr::null(),
        context: c as *const CContext as RfContext,
        owner,
        getProcAddress: Some(get_proc),
        name: name.as_ptr() as *const c_char,
        nameLength: name.len(),
        folder: folder.as_ptr() as *const c_char,
        folderLength: folder.len(),
        reload: reload as RfBool32,
    };
    let previous = owner::set_current(c, owner);
    let r = unsafe { install(&info) };
    owner::set_current(c, previous);
    r
}

/// Make the owner and run the entry. On failure nothing of the plugin stays.
fn install(c: &CContext, mut plugin: Loaded) -> Result<(), RfResult> {
    plugin.owner = owner::create(c, &plugin.name);
    let r = run_install(c, plugin.install, plugin.owner, &plugin.name, &plugin.folder, false);
    if r < 0 {
        let why = last_error();
        owner::destroy(c, unsafe { c.ui() }, plugin.owner);
        return Err(fail(r, format!("the plugin '{}' failed to install: {why}", plugin.name)));
    }
    ext(c).loaded.push(plugin);
    Ok(())
}

/// The context of an owner-thread call that may run plugin code (no Ui is held).
unsafe fn context<'a>(context: RfContext) -> Result<&'a CContext, RfResult> {
    unsafe { owner_ui(context) }.map(|(c, _)| c)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfInstallPlugin(context_: RfContext, pInfo: *const RfPluginInfo) -> RfResult {
    guard(|| {
        let c = match unsafe { context(context_) } {
            Ok(c) => c,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_PLUGIN_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfInstallPlugin: sType must be RF_STRUCTURE_TYPE_PLUGIN_INFO");
        }
        let text = |p, n, what| unsafe { str_arg(p, n) }.map(str::to_string).ok_or_else(|| crate::bad_text(what));
        let fields = (|| Ok((text(info.name, info.nameLength, "pInfo->name")?, text(info.version, info.versionLength, "pInfo->version")?, text(info.widgets, info.widgetsLength, "pInfo->widgets")?, text(info.providers, info.providersLength, "pInfo->providers")?)))();
        let (name, version, widgets, providers) = match fields {
            Ok(f) => f,
            Err(r) => return r,
        };
        if let Err(r) = check_name(c, &name) {
            return r;
        }
        let Some(entry) = info.install else { return crate::null_arg("pInfo->install") };
        let plugin = Loaded { name, version, widgets, providers, manifest: String::new(), folder: String::new(), install: entry, uninstall: info.uninstall, owner: 0, loads: 0 };
        match install(c, plugin) {
            Ok(()) => RF_SUCCESS,
            Err(r) => r,
        }
    })
}

/// A plugin name is a C identifier and not loaded yet.
fn check_name(c: &CContext, name: &str) -> Result<(), RfResult> {
    if name.is_empty() || !name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
        return Err(fail(RF_ERROR_INVALID_ARGUMENT, format!("the plugin name '{name}' is not a C identifier (letters, digits and '_')")));
    }
    if ext(c).loaded.iter().any(|p| p.name == name) {
        return Err(fail(RF_ERROR_INVALID_ARGUMENT, format!("a plugin named '{name}' is loaded already (rfUnloadPlugin it first, or rfReloadPlugin it)")));
    }
    Ok(())
}

/// A copy of a library file in the temp folder, so that the file can be
/// built again while its code runs, and a reload gets the new build. Every
/// copy of the process has a path of its own: a second context that loads
/// the same plugin must not write over a copy that is still mapped.
fn copy_of(lib: &Path, name: &str, n: u32) -> Result<PathBuf, String> {
    static COPIES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("rf-plugins-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    let ext = lib.extension().and_then(|e| e.to_str()).unwrap_or("lib");
    let unique = COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let copy = dir.join(format!("{name}-{n}-{unique}.{ext}"));
    std::fs::copy(lib, &copy).map_err(|e| format!("cannot copy {} to {}: {e}", lib.display(), copy.display()))?;
    Ok(copy)
}

/// Open a plugin's library (a copy when `copy`) and find its entries.
fn open_library(m: &rf_util::plugin::Manifest, copy: Option<u32>) -> Result<(unsafe extern "C" fn(*const RfPluginContext) -> RfResult, RfPluginUninstallFn), String> {
    let path = m.library_path();
    if !path.is_file() {
        return Err(format!("the library {} is not there (build the plugin first)", path.display()));
    }
    let path = match copy {
        Some(n) => copy_of(&path, &m.name, n)?,
        None => path,
    };
    let lib = rf_syslib::DynLib::open(&path)?;
    let Some(entry) = lib.sym(&m.entry()) else { return Err(format!("{} has no function {}", path.display(), m.entry())) };
    let exit = lib.sym(&m.exit());
    // the library stays open for the life of the process (see the top of this file)
    std::mem::forget(lib);
    // SAFETY: the symbols are the plugin's entry and exit, with the signatures of renderfi.h.
    let entry = unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const RfPluginContext) -> RfResult>(entry) };
    let exit = exit.map(|p| unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*const RfPluginContext)>(p) });
    Ok((entry, exit))
}

/// Load one manifest. The error says what went wrong.
fn load_one(c: &CContext, path: &Path, flags: RfPluginLoadFlags) -> Result<bool, String> {
    let m = rf_util::plugin::Manifest::load(path)?;
    if ext(c).loaded.iter().any(|p| p.name == m.name) {
        return Ok(false);
    }
    let copy = (flags & RF_PLUGIN_LOAD_COPY_BIT != 0).then_some(1);
    let (entry, exit) = open_library(&m, copy)?;
    let plugin = Loaded {
        name: m.name.clone(),
        version: m.version.clone(),
        widgets: m.widgets.join(", "),
        providers: m.providers.join(", "),
        manifest: path.display().to_string(),
        folder: m.folder.display().to_string(),
        install: entry,
        uninstall: exit,
        owner: 0,
        loads: 1,
    };
    install(c, plugin).map_err(|_| format!("{}: {}", path.display(), last_error()))?;
    Ok(true)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfLoadPlugins(context_: RfContext, pInfo: *const RfPluginLoadInfo, pLoaded: *mut u32) -> RfResult {
    guard(|| {
        let c = match unsafe { context(context_) } {
            Ok(c) => c,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_PLUGIN_LOAD_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfLoadPlugins: sType must be RF_STRUCTURE_TYPE_PLUGIN_LOAD_INFO");
        }
        let Some(path) = (unsafe { str_arg(info.path, info.pathLength) }) else { return crate::bad_text("pInfo->path") };
        if cfg!(target_family = "wasm") {
            return fail(RF_ERROR_FEATURE_NOT_PRESENT, "rfLoadPlugins: this system cannot load libraries; link the plugins into the app (rfInstallPlugin)");
        }
        let manifests = match rf_util::plugin::find(Path::new(path)) {
            Ok(m) => m,
            Err(e) => return fail(RF_ERROR_IO, format!("rfLoadPlugins: cannot read '{path}': {e}")),
        };
        let mut loaded = 0;
        for m in manifests {
            match load_one(c, &m, info.flags) {
                Ok(true) => loaded += 1,
                Ok(false) => {}
                Err(why) => plugins(c).report(RF_SEVERITY_ERROR, 0, 0, 0, format!("plugin not loaded: {why}")),
            }
        }
        if let Some(out) = unsafe { pLoaded.as_mut() } {
            *out = loaded;
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUnloadPlugin(context_: RfContext, name: *const c_char, nameLength: usize) -> RfResult {
    guard(|| {
        let c = match unsafe { context(context_) } {
            Ok(c) => c,
            Err(r) => return r,
        };
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        let Some(i) = ext(c).loaded.iter().position(|p| p.name == name) else { return RF_EMPTY };
        let p = ext(c).loaded.remove(i);
        if let Some(exit) = p.uninstall {
            let info = RfPluginContext {
                sType: RF_STRUCTURE_TYPE_PLUGIN_CONTEXT,
                pNext: std::ptr::null(),
                context: context_,
                owner: p.owner,
                getProcAddress: Some(get_proc),
                name: p.name.as_ptr() as *const c_char,
                nameLength: p.name.len(),
                folder: p.folder.as_ptr() as *const c_char,
                folderLength: p.folder.len(),
                reload: 0,
            };
            let previous = owner::set_current(c, p.owner);
            unsafe { exit(&info) };
            owner::set_current(c, previous);
        }
        owner::destroy(c, unsafe { c.ui() }, p.owner);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfReloadPlugin(context_: RfContext, name: *const c_char, nameLength: usize) -> RfResult {
    guard(|| {
        let c = match unsafe { context(context_) } {
            Ok(c) => c,
            Err(r) => return r,
        };
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        let Some(p) = ext(c).loaded.iter_mut().find(|p| p.name == name) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfReloadPlugin: no plugin named '{name}' is loaded (rfEnumeratePlugins lists them)"));
        };
        let (mut entry, mut exit) = (p.install, p.uninstall);
        if !p.manifest.is_empty() {
            let m = match rf_util::plugin::Manifest::load(Path::new(&p.manifest)) {
                Ok(m) => m,
                Err(e) => return fail(RF_ERROR_IO, format!("rfReloadPlugin: {e}")),
            };
            // a copy: the same path would give the library that is loaded
            match open_library(&m, Some(p.loads + 1)) {
                Ok(e) => (entry, exit) = e,
                Err(e) => return fail(RF_ERROR_IO, format!("rfReloadPlugin: {e}")),
            }
            p.loads += 1;
        }
        let (owner, plugin_name, folder) = (p.owner, p.name.clone(), p.folder.clone());
        owner::begin_reload(c, owner);
        let r = run_install(c, entry, owner, &plugin_name, &folder, true);
        if r < 0 {
            // the old code stays: keep what it registered
            let why = last_error();
            owner::abort_reload(c, owner);
            return fail(r, format!("rfReloadPlugin: the new code of '{plugin_name}' failed to install, the old code stays: {why}"));
        }
        owner::end_reload(c, unsafe { c.ui() }, owner);
        if let Some(p) = ext(c).loaded.iter_mut().find(|p| p.name == plugin_name) {
            (p.install, p.uninstall) = (entry, exit);
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfEnumeratePlugins(context_: RfContext, pCount: *mut u32, pPlugins: *mut RfPluginState) -> RfResult {
    guard(|| {
        let c = match unsafe { context(context_) } {
            Ok(c) => c,
            Err(r) => return r,
        };
        let e = ext(c);
        e.states = e.loaded.iter().map(|p| State { strings: [p.name.clone(), p.version.clone(), p.manifest.clone(), p.widgets.clone(), p.providers.clone()], owner: p.owner, dynamic: !p.manifest.is_empty() }).collect();
        let out = e.states.iter().map(|s| {
            let [name, version, path, widgets, providers] = &s.strings;
            RfPluginState {
                sType: RF_STRUCTURE_TYPE_PLUGIN_STATE,
                pNext: std::ptr::null(),
                name: name.as_ptr() as *const c_char,
                nameLength: name.len(),
                version: version.as_ptr() as *const c_char,
                versionLength: version.len(),
                path: path.as_ptr() as *const c_char,
                pathLength: path.len(),
                widgets: widgets.as_ptr() as *const c_char,
                widgetsLength: widgets.len(),
                providers: providers.as_ptr() as *const c_char,
                providersLength: providers.len(),
                owner: s.owner,
                dynamic: s.dynamic as RfBool32,
            }
        });
        unsafe { crate::native::write_array(out, pCount, pPlugins) }
    })
}

// ---- the function registry ----

/// The value types a script can give and get.
const SCRIPT_TYPES: [RfValueType; 6] = [RF_VALUE_TYPE_BOOL, RF_VALUE_TYPE_INT, RF_VALUE_TYPE_FLOAT, RF_VALUE_TYPE_STRING, RF_VALUE_TYPE_COLOR, RF_VALUE_TYPE_NODE];

fn info_of(f: &Function) -> RfFunctionInfo {
    RfFunctionInfo {
        sType: RF_STRUCTURE_TYPE_FUNCTION_INFO,
        pNext: std::ptr::null(),
        name: f.name.as_ptr() as *const c_char,
        nameLength: f.name.len(),
        doc: f.doc.as_ptr() as *const c_char,
        docLength: f.doc.len(),
        pParamTypes: f.params.as_ptr(),
        paramCount: f.params.len() as u32,
        resultType: f.result,
        call: f.call,
        function: f.function,
        owner: f.owner,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRegisterFunction(context_: RfContext, pInfo: *const RfFunctionInfo) -> RfResult {
    guard(|| {
        let c = match unsafe { context(context_) } {
            Ok(c) => c,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_FUNCTION_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterFunction: sType must be RF_STRUCTURE_TYPE_FUNCTION_INFO");
        }
        let Some(name) = (unsafe { str_arg(info.name, info.nameLength) }).filter(|n| !n.is_empty()) else { return crate::bad_text("pInfo->name") };
        let Some(doc) = (unsafe { str_arg(info.doc, info.docLength) }) else { return crate::bad_text("pInfo->doc") };
        if info.call.is_none() {
            return crate::null_arg("pInfo->call");
        }
        if info.paramCount > 0 && info.pParamTypes.is_null() {
            return crate::null_arg("pInfo->pParamTypes");
        }
        let params = if info.paramCount == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(info.pParamTypes, info.paramCount as usize) }.to_vec() };
        if let Some(t) = params.iter().find(|t| !SCRIPT_TYPES.contains(t)) {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfRegisterFunction: {name}: the parameter type {t} is not one a script can give (BOOL, INT, FLOAT, STRING, COLOR, NODE)"));
        }
        if info.resultType != RF_VALUE_TYPE_NULL && !SCRIPT_TYPES.contains(&info.resultType) {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfRegisterFunction: {name}: the result type {} is not one a script can take", info.resultType));
        }
        let owner = plugins(c).current();
        let f = Function { name: name.to_string(), doc: doc.to_string(), params, result: info.resultType, call: info.call, function: info.function, owner };
        let functions = &mut ext(c).functions;
        match functions.iter_mut().find(|g| g.name == name) {
            Some(slot) => *slot = f,
            None => functions.push(f),
        }
        track(c, || Reg::Function(name.to_string()));
        RF_SUCCESS
    })
}

/// Take out the function `name` that `owner` registered (an owner that
/// goes away).
pub(crate) fn remove_function(c: &CContext, owner: RfOwner, name: &str) {
    ext(c).functions.retain(|f| !(f.name == name && f.owner == owner));
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfEnumerateFunctions(context_: RfContext, pCount: *mut u32, pFunctions: *mut RfFunctionInfo) -> RfResult {
    guard(|| {
        let c = match unsafe { context(context_) } {
            Ok(c) => c,
            Err(r) => return r,
        };
        unsafe { crate::native::write_array(ext(c).functions.iter().map(info_of), pCount, pFunctions) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFindFunction(context_: RfContext, name: *const c_char, nameLength: usize, pInfo: *mut RfFunctionInfo) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context_) }) else { return crate::bad_context() };
        if !c.is_owner() {
            return crate::wrong_thread();
        }
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        let Some(out) = (unsafe { pInfo.as_mut() }) else { return crate::null_arg("pInfo") };
        match ext(c).functions.iter().find(|f| f.name == name) {
            Some(f) => {
                *out = info_of(f);
                RF_SUCCESS
            }
            None => RF_EMPTY,
        }
    })
}
