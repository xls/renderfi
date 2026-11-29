//! Script hosts of C apps: `rfRegisterScriptHost` and the functions around
//! script sections. The registry itself is the engine's (`renderfi::script`);
//! this file is the host that calls C callbacks, plus what the C API adds:
//!
//! - **An owner per section.** It is current during the host's callbacks,
//!   so what a script registers belongs to its section. Unload destroys
//!   it; reload is `rfBeginOwnerReload` ... `rfEndOwnerReload`.
//! - **The UI during a callback.** The engine calls a host from inside
//!   its own work (a markup load, an update that reloads a changed file).
//!   The callback may call owner functions; they then use the `Ui` the
//!   engine handed to the host (`CContext::ui_now`), not a second borrow.
//! - **Diagnostics.** Kept here per section, not in the `Ui`, so that a
//!   script widget's callback (the UI is in use) can report too.

use crate::generated::*;
use crate::{CContext, ctx_ref, fail, guard, owner, owner_ui, str_arg};
use renderfi::{Action, ScriptCall, ScriptDiagnostic, ScriptHost, ScriptId, ScriptSection, Ui};
use rf_util::FastMap;
use std::ffi::{c_char, c_void};
use std::sync::Arc;

/// The most diagnostics kept per section.
const MAX_DIAGNOSTICS: usize = 64;

struct Diag {
    severity: RfSeverity,
    line: u32,
    column: u32,
    node: RfNode,
    message: String,
}

/// What the C API keeps for one section.
struct CScript {
    owner: RfOwner,
    section: Arc<ScriptSection>,
    diags: Vec<Diag>,
}

/// What a context keeps for script sections. Owner thread only, and never
/// touched through `ui`, so callbacks may use it.
#[derive(Default)]
pub(crate) struct Scripts {
    sections: FastMap<u64, CScript>,
    /// Keeps the strings of the last rfGetScriptInfo alive.
    info: Option<Arc<ScriptSection>>,
}

#[allow(clippy::mut_from_ref)]
fn scripts(c: &CContext) -> &mut Scripts {
    unsafe { &mut *c.scripts.get() }
}

/// The C view of a section. The strings live as long as `s`.
fn info_of(c: &CContext, s: &ScriptSection, running: bool) -> RfScriptInfo {
    let file = s.file.as_deref().unwrap_or("");
    RfScriptInfo {
        sType: RF_STRUCTURE_TYPE_SCRIPT_INFO,
        pNext: std::ptr::null(),
        script: s.id.0,
        r#type: s.mime.as_ptr() as *const c_char,
        typeLength: s.mime.len(),
        source: s.source.as_ptr() as *const c_char,
        sourceLength: s.source.len(),
        file: file.as_ptr() as *const c_char,
        fileLength: file.len(),
        line: s.pos.line,
        column: s.pos.col,
        component: s.component.map_or(0, |t| t.0),
        root: s.root.0,
        document: s.document.map_or(0, |d| d.0),
        owner: scripts(c).sections.get(&s.id.0).map_or(0, |x| x.owner),
        external: s.external as RfBool32,
        running: running as RfBool32,
    }
}

/// A host whose code is C callbacks.
struct CHost {
    ctx: *const CContext,
    user: usize,
    load: unsafe extern "C" fn(*mut c_void, *const RfScriptInfo) -> RfResult,
    unload: unsafe extern "C" fn(*mut c_void, *const RfScriptInfo),
    reload: unsafe extern "C" fn(*mut c_void, *const RfScriptInfo, *const c_char, usize) -> RfResult,
    call: RfScriptCallFn,
}

// Only the owner thread of the context calls a host.
unsafe impl Send for CHost {}
unsafe impl Sync for CHost {}

impl CHost {
    /// Run `f` (a call of a C callback) with `ui` as the UI of owner
    /// functions and `owner` current.
    fn enter<R>(&self, ui: &mut Ui, owner: RfOwner, f: impl FnOnce(&CContext) -> R) -> R {
        let c = unsafe { &*self.ctx };
        let outer_ui = c.ui_now.replace(ui as *mut Ui);
        let outer_owner = owner::set_current(c, owner);
        let r = f(c);
        // (the callback may have destroyed the outer owner; then the app is current)
        owner::set_current(c, outer_owner);
        c.ui_now.set(outer_ui);
        r
    }

    fn user(&self) -> *mut c_void {
        self.user as *mut c_void
    }
}

/// What a failed load or reload gives the engine: the host's own reports
/// are kept here, so the list is empty unless the host said nothing.
fn failed(c: &CContext, s: &ScriptSection, code: RfResult) -> Vec<ScriptDiagnostic> {
    if scripts(c).sections.get(&s.id.0).is_some_and(|x| x.diags.is_empty()) {
        report(c, s.id.0, RF_SEVERITY_ERROR, 0, 0, 0, format!("the script host could not load the script (result {code})"));
    }
    Vec::new()
}

impl ScriptHost for CHost {
    fn load(&self, ui: &mut Ui, s: &Arc<ScriptSection>) -> Result<(), Vec<ScriptDiagnostic>> {
        let c = unsafe { &*self.ctx };
        // (sections that never built and are gone by now: forget them)
        scripts(c).sections.retain(|id, x| x.owner != 0 || ui.script(ScriptId(*id)).is_some());
        let owner = owner::create(c, &s.name());
        scripts(c).sections.insert(s.id.0, CScript { owner, section: s.clone(), diags: Vec::new() });
        let info = info_of(c, s, false);
        let r = self.enter(ui, owner, |_| unsafe { (self.load)(self.user(), &info) });
        if r >= 0 {
            return Ok(());
        }
        // what the script registered before it failed goes; the section
        // stays known (its diagnostics, a later reload)
        owner::destroy(c, ui, owner);
        if let Some(x) = scripts(c).sections.get_mut(&s.id.0) {
            x.owner = 0;
        }
        Err(failed(c, s, r))
    }

    fn unload(&self, ui: &mut Ui, s: &Arc<ScriptSection>) {
        let c = unsafe { &*self.ctx };
        let Some(owner) = scripts(c).sections.get(&s.id.0).map(|x| x.owner) else { return };
        let info = info_of(c, s, true);
        self.enter(ui, owner, |_| unsafe { (self.unload)(self.user(), &info) });
        owner::destroy(c, ui, owner);
        scripts(c).sections.remove(&s.id.0);
    }

    fn reload(&self, ui: &mut Ui, s: &Arc<ScriptSection>, old: &str) -> Result<(), Vec<ScriptDiagnostic>> {
        let c = unsafe { &*self.ctx };
        let Some(x) = scripts(c).sections.get_mut(&s.id.0) else { return self.load(ui, s) };
        x.section = s.clone();
        x.diags.clear();
        let owner = x.owner;
        let info = info_of(c, s, true);
        owner::begin_reload(c, owner);
        let r = self.enter(ui, owner, |_| unsafe { (self.reload)(self.user(), &info, old.as_ptr() as *const c_char, old.len()) });
        if r >= 0 {
            owner::end_reload(c, ui, owner);
            Ok(())
        } else {
            owner::abort_reload(c, owner); // the old code keeps what it registered
            Err(failed(c, s, r))
        }
    }

    fn call(&self, ui: &mut Ui, s: &Arc<ScriptSection>, call: &ScriptCall) -> bool {
        let Some(f) = self.call else { return false };
        let c = unsafe { &*self.ctx };
        let Some(owner) = scripts(c).sections.get(&s.id.0).map(|x| x.owner) else { return false };
        let info = info_of(c, s, true);
        let action = crate::action_to_c(call.action);
        self.enter(ui, owner, |_| unsafe { f(self.user(), &info, call.instance.0, &action) }) == RF_SUCCESS
    }
}

/// Keep a problem of a section, and add it to the context's diagnostics
/// with the file and the line in the file.
fn report(c: &CContext, script: RfScript, severity: RfSeverity, line: u32, column: u32, node: RfNode, message: String) -> bool {
    let Some(x) = scripts(c).sections.get_mut(&script) else { return false };
    let place = match (line, &x.section.file) {
        (0, Some(f)) => format!("{f}: "),
        (0, None) => String::new(),
        (_, f) => format!("{}:{}: ", f.as_deref().unwrap_or("script"), x.section.locate(line, column)),
    };
    let owner = x.owner;
    if x.diags.len() == MAX_DIAGNOSTICS {
        x.diags.remove(0);
    }
    let text = format!("{place}{message}");
    x.diags.push(Diag { severity, line, column, node, message });
    owner::plugins(c).report(severity, owner, node, 0, text);
    true
}

/// The actions waiting for rfNextAction go to the scripts first.
pub(crate) fn route_actions(c: &CContext, ui: &mut Ui) {
    if !ui.has_scripts() {
        return;
    }
    let mut actions: Vec<Action> = unsafe { &mut (*c.actions.get()).0 }.drain(..).collect();
    ui.run_script_actions(&mut actions);
    // (what the scripts queued meanwhile comes after)
    let queue = unsafe { &mut (*c.actions.get()).0 };
    for a in actions.into_iter().rev() {
        queue.push_front(a);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRegisterScriptHost(context: RfContext, pInfo: *const RfScriptHostInfo) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_SCRIPT_HOST_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterScriptHost: sType must be RF_STRUCTURE_TYPE_SCRIPT_HOST_INFO");
        }
        let Some(types) = (unsafe { str_arg(info.types, info.typesLength) }) else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterScriptHost: types is not UTF-8") };
        let (Some(load), Some(unload), Some(reload)) = (info.load, info.unload, info.reload) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterScriptHost: load, unload and reload must not be NULL");
        };
        let types: Vec<&str> = types.split_whitespace().collect();
        let host = CHost { ctx: c, user: info.userData as usize, load, unload, reload, call: info.call };
        match ui.register_script_host(&types, Arc::new(host)) {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(RF_ERROR_INVALID_ARGUMENT, e.replace("register_script_host", "rfRegisterScriptHost")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUnregisterScriptHost(context: RfContext, r#type: *const c_char, typeLength: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(mime) = (unsafe { str_arg(r#type, typeLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        if ui.unregister_script_host(mime) { RF_SUCCESS } else { RF_EMPTY }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfEnumerateScripts(context: RfContext, pCount: *mut u32, pScripts: *mut RfScript) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let ids: Vec<RfScript> = ui.scripts().iter().map(|s| s.id.0).collect();
        unsafe { crate::native::write_array(ids.into_iter(), pCount, pScripts) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetScriptInfo(context: RfContext, script: RfScript, pInfo: *mut RfScriptInfo) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pInfo.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        let id = ScriptId(script);
        let Some(s) = ui.script(id).cloned() else { return fail(RF_ERROR_INVALID_HANDLE, "rfGetScriptInfo: not a script section") };
        *out = info_of(c, &s, ui.script_running(id));
        scripts(c).info = Some(s); // the strings live until the next call
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfReloadScript(context: RfContext, script: RfScript, source: *const c_char, sourceLength: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(source) = (unsafe { str_arg(source, sourceLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        let id = ScriptId(script);
        if ui.script(id).is_none() {
            return fail(RF_ERROR_INVALID_HANDLE, "rfReloadScript: not a script section");
        }
        match ui.reload_script(id, source) {
            Ok(()) => RF_SUCCESS,
            Err(_) => fail(RF_ERROR_PARSE, "rfReloadScript: the host refused the new text; the old code keeps running (rfGetScriptDiagnostics says why)"),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfReportScriptDiagnostic(context: RfContext, script: RfScript, pDiagnostic: *const RfScriptDiagnostic) -> RfResult {
    guard(|| {
        // allowed inside callbacks: no Ui is touched
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if !c.is_owner() {
            return RF_ERROR_WRONG_THREAD;
        }
        let Some(d) = (unsafe { pDiagnostic.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
        if d.sType != RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfReportScriptDiagnostic: sType must be RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC");
        }
        let Some(message) = (unsafe { str_arg(d.message, d.messageLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        if !(RF_SEVERITY_INFO..=RF_SEVERITY_ERROR).contains(&d.severity) {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfReportScriptDiagnostic: unknown severity");
        }
        if report(c, script, d.severity, d.line, d.column, d.node, message.to_string()) { RF_SUCCESS } else { fail(RF_ERROR_INVALID_HANDLE, "rfReportScriptDiagnostic: not a loaded script section") }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetScriptDiagnostics(context: RfContext, script: RfScript, pCount: *mut u32, pDiagnostics: *mut RfScriptDiagnostic) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if ui.script(ScriptId(script)).is_none() {
            return fail(RF_ERROR_INVALID_HANDLE, "rfGetScriptDiagnostics: not a script section");
        }
        // (the host's reports are kept here, not in the Ui: see `report`)
        let own = scripts(c).sections.get(&script).map_or(&[][..], |x| &x.diags[..]);
        let out: Vec<RfScriptDiagnostic> = own
            .iter()
            .map(|d| RfScriptDiagnostic {
                sType: RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC,
                pNext: std::ptr::null(),
                severity: d.severity,
                line: d.line,
                column: d.column,
                node: d.node,
                message: d.message.as_ptr() as *const c_char,
                messageLength: d.message.len(),
            })
            .collect();
        unsafe { crate::native::write_array(out.into_iter(), pCount, pDiagnostics) }
    })
}
