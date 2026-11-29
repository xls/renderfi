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
//! - **Compile stages.** A host with a `compile` callback is a
//!   `ScriptCompiler` (`CCompiler`): its artifacts are `void*` of the host,
//!   kept with their bytes for the engine's cache (`CArtifact`).
//! - **Editor help.** The `complete`, `hover` and `signature` callbacks
//!   answer with `rfAnswerScriptQuery` into the question of this thread.

use crate::generated::*;
use crate::{CContext, ctx_ref, fail, guard, owner, owner_ui, str_arg};
use renderfi::{
    Action, ScriptArtifact, ScriptCall, ScriptCompiler, ScriptCompletions, ScriptDiagnostic, ScriptHost, ScriptHover, ScriptId, ScriptItem, ScriptItemKind, ScriptJob, ScriptQuery, ScriptSection,
    ScriptSeverity, ScriptSignature, ScriptTiming, Ui,
};
use rf_util::FastMap;
use std::cell::RefCell;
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

fn timing_to_c(t: ScriptTiming) -> RfScriptTiming {
    match t {
        ScriptTiming::Now => RF_SCRIPT_TIMING_NOW,
        ScriptTiming::Defer => RF_SCRIPT_TIMING_DEFER,
        ScriptTiming::Async => RF_SCRIPT_TIMING_ASYNC,
    }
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
        timing: timing_to_c(s.timing),
        artifact: std::ptr::null_mut(),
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
    extensions: Vec<String>,
    complete: RfScriptAssistFn,
    hover: RfScriptAssistFn,
    signature: RfScriptAssistFn,
    compiler: Option<Arc<dyn ScriptCompiler>>,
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

    /// Build and start a section; `artifact`: what compile made, or NULL.
    fn load_with(&self, ui: &mut Ui, s: &Arc<ScriptSection>, artifact: *mut c_void) -> Result<(), Vec<ScriptDiagnostic>> {
        let c = unsafe { &*self.ctx };
        // (sections that never built and are gone by now: forget them)
        scripts(c).sections.retain(|id, x| x.owner != 0 || ui.script(ScriptId(*id)).is_some());
        let owner = owner::create(c, &s.name());
        scripts(c).sections.insert(s.id.0, CScript { owner, section: s.clone(), diags: Vec::new() });
        let mut info = info_of(c, s, false);
        info.artifact = artifact;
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

    /// Reload a running section with its new text; `artifact` as for `load_with`.
    fn reload_with(&self, ui: &mut Ui, s: &Arc<ScriptSection>, old: &str, artifact: *mut c_void) -> Result<(), Vec<ScriptDiagnostic>> {
        let c = unsafe { &*self.ctx };
        let Some(x) = scripts(c).sections.get_mut(&s.id.0) else { return self.load_with(ui, s, artifact) };
        x.section = s.clone();
        x.diags.clear();
        let owner = x.owner;
        let mut info = info_of(c, s, true);
        info.artifact = artifact;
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

    /// Ask one of the editor callbacks; the answers of rfAnswerScriptQuery
    /// are collected in `QUESTION` meanwhile.
    fn ask(&self, ui: &mut Ui, f: RfScriptAssistFn, want: Want, q: &ScriptQuery) -> Option<Answers> {
        let f = f?;
        let c = unsafe { &*self.ctx };
        let owner = q.section.and_then(|s| scripts(c).sections.get(&s.id.0)).map_or_else(|| owner::plugins(c).current(), |x| x.owner);
        let file = q.file.unwrap_or("");
        let query = RfScriptQuery {
            sType: RF_STRUCTURE_TYPE_SCRIPT_QUERY,
            pNext: std::ptr::null(),
            script: q.section.map_or(0, |s| s.id.0),
            r#type: q.mime.as_ptr() as *const c_char,
            typeLength: q.mime.len(),
            file: file.as_ptr() as *const c_char,
            fileLength: file.len(),
            text: q.text.as_ptr() as *const c_char,
            textLength: q.text.len(),
            offset: q.offset,
            trigger: q.trigger.map_or(0, |c| c as u32),
        };
        let outer = QUESTION.with(|x| x.borrow_mut().replace(Answers { want, context: self.ctx as usize, ..Default::default() }));
        let r = self.enter(ui, owner, |_| unsafe { f(self.user(), &query) });
        let answers = QUESTION.with(|x| std::mem::replace(&mut *x.borrow_mut(), outer));
        (r == RF_SUCCESS).then_some(answers).flatten()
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
        self.load_with(ui, s, std::ptr::null_mut())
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
        self.reload_with(ui, s, old, std::ptr::null_mut())
    }

    fn call(&self, ui: &mut Ui, s: &Arc<ScriptSection>, call: &ScriptCall) -> bool {
        let Some(f) = self.call else { return false };
        let c = unsafe { &*self.ctx };
        let Some(owner) = scripts(c).sections.get(&s.id.0).map(|x| x.owner) else { return false };
        let info = info_of(c, s, true);
        let action = crate::action_to_c(call.action);
        self.enter(ui, owner, |_| unsafe { f(self.user(), &info, call.instance.0, &action) }) == RF_SUCCESS
    }

    fn compiler(&self) -> Option<Arc<dyn ScriptCompiler>> {
        self.compiler.clone()
    }

    fn start(&self, ui: &mut Ui, s: &Arc<ScriptSection>, artifact: ScriptArtifact, old: Option<&str>) -> Result<(), Vec<ScriptDiagnostic>> {
        // the host owns the artifact from here on: it is not freed here
        let ptr = artifact.downcast::<CArtifact>().map_or(std::ptr::null_mut(), |mut a| std::mem::replace(&mut a.ptr, std::ptr::null_mut()));
        match old {
            Some(old) => self.reload_with(ui, s, old, ptr),
            None => self.load_with(ui, s, ptr),
        }
    }

    fn compile_failed(&self, ui: &mut Ui, s: &Arc<ScriptSection>, problems: &[ScriptDiagnostic]) {
        let c = unsafe { &*self.ctx };
        let _ = ui;
        // (a section that never built has no entry yet)
        let x = scripts(c).sections.entry(s.id.0).or_insert_with(|| CScript { owner: 0, section: s.clone(), diags: Vec::new() });
        x.section = s.clone();
        x.diags.clear();
        for d in problems {
            let severity = match d.severity {
                ScriptSeverity::Info => RF_SEVERITY_INFO,
                ScriptSeverity::Warning => RF_SEVERITY_WARNING,
                ScriptSeverity::Error => RF_SEVERITY_ERROR,
            };
            report(c, s.id.0, severity, d.line, d.col, 0, d.message.clone());
        }
    }

    fn extensions(&self) -> Vec<String> {
        self.extensions.clone()
    }

    fn complete(&self, ui: &mut Ui, q: &ScriptQuery) -> Option<ScriptCompletions> {
        let a = self.ask(ui, self.complete, Want::Complete, q)?;
        (!a.items.is_empty()).then_some(ScriptCompletions { start: a.start.unwrap_or(q.offset), items: a.items })
    }

    fn hover(&self, ui: &mut Ui, q: &ScriptQuery) -> Option<ScriptHover> {
        self.ask(ui, self.hover, Want::Hover, q)?.hover
    }

    fn signature(&self, ui: &mut Ui, q: &ScriptQuery) -> Option<ScriptSignature> {
        self.ask(ui, self.signature, Want::Signature, q)?.signature
    }
}

// ---- editor help: rfAnswerScriptQuery ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Want {
    #[default]
    Complete,
    Hover,
    Signature,
}

/// The answers to the question that runs on this thread.
#[derive(Default)]
struct Answers {
    want: Want,
    /// The context of the host that asks (rfAnswerScriptQuery must name it).
    context: usize,
    start: Option<usize>,
    items: Vec<ScriptItem>,
    hover: Option<ScriptHover>,
    signature: Option<ScriptSignature>,
}

thread_local! {
    /// The question of a host's complete, hover or signature callback
    /// that runs on this thread (None outside one).
    static QUESTION: RefCell<Option<Answers>> = const { RefCell::new(None) };
}

fn item_kind(k: RfScriptItemKind) -> ScriptItemKind {
    match k {
        RF_SCRIPT_ITEM_KEYWORD => ScriptItemKind::Keyword,
        RF_SCRIPT_ITEM_FUNCTION => ScriptItemKind::Function,
        RF_SCRIPT_ITEM_METHOD => ScriptItemKind::Method,
        RF_SCRIPT_ITEM_FIELD => ScriptItemKind::Field,
        RF_SCRIPT_ITEM_PROPERTY => ScriptItemKind::Property,
        RF_SCRIPT_ITEM_VARIABLE => ScriptItemKind::Variable,
        RF_SCRIPT_ITEM_TYPE => ScriptItemKind::Type,
        RF_SCRIPT_ITEM_INTERFACE => ScriptItemKind::Interface,
        RF_SCRIPT_ITEM_ENUM => ScriptItemKind::Enum,
        RF_SCRIPT_ITEM_ENUM_MEMBER => ScriptItemKind::EnumMember,
        RF_SCRIPT_ITEM_CONSTANT => ScriptItemKind::Constant,
        RF_SCRIPT_ITEM_NAMESPACE => ScriptItemKind::Namespace,
        RF_SCRIPT_ITEM_SNIPPET => ScriptItemKind::Snippet,
        _ => ScriptItemKind::Text,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAnswerScriptQuery(context: RfContext, pAnswer: *const RfScriptAnswer) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if !c.is_owner() {
            return crate::wrong_thread();
        }
        let Some(a) = (unsafe { pAnswer.as_ref() }) else { return crate::null_arg("pAnswer") };
        if a.sType != RF_STRUCTURE_TYPE_SCRIPT_ANSWER {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfAnswerScriptQuery: sType must be RF_STRUCTURE_TYPE_SCRIPT_ANSWER");
        }
        let text = |p: *const c_char, n: usize, what: &str| unsafe { str_arg(p, n) }.map(str::to_string).ok_or_else(|| fail(RF_ERROR_INVALID_ARGUMENT, format!("rfAnswerScriptQuery: {what} is not UTF-8")));
        let (label, detail, insert, doc) = match (text(a.label, a.labelLength, "label"), text(a.detail, a.detailLength, "detail"), text(a.insert, a.insertLength, "insert"), text(a.doc, a.docLength, "doc")) {
            (Ok(l), Ok(d), Ok(i), Ok(o)) => (l, d, i, o),
            (Err(r), ..) | (_, Err(r), ..) | (_, _, Err(r), _) | (.., Err(r)) => return r,
        };
        let ranges: &[u32] = if a.paramRangeCount == 0 || a.pParamRanges.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(a.pParamRanges, a.paramRangeCount as usize) } };
        QUESTION.with(|q| {
            let mut q = q.borrow_mut();
            let Some(q) = q.as_mut().filter(|q| q.context == c as *const CContext as usize) else {
                return fail(RF_ERROR_INVALID_ARGUMENT, "rfAnswerScriptQuery: call it inside a complete, hover or signature callback of a script host of this context");
            };
            match (a.kind, q.want) {
                (RF_SCRIPT_ANSWER_ITEM, Want::Complete) => {
                    q.start.get_or_insert(a.start);
                    q.items.push(ScriptItem { label, kind: item_kind(a.itemKind), detail, insert, doc, caret_back: a.caretBack as usize });
                }
                (RF_SCRIPT_ANSWER_HOVER, Want::Hover) => q.hover = Some(ScriptHover { start: a.start, end: a.end.max(a.start), text: doc }),
                (RF_SCRIPT_ANSWER_SIGNATURE, Want::Signature) => {
                    let params = ranges.as_chunks::<2>().0.iter().map(|[a, b]| (*a as usize, *b as usize)).collect();
                    q.signature = Some(ScriptSignature { label, params, active: a.activeParam as usize, doc });
                }
                (k, w) => return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfAnswerScriptQuery: an answer of kind {k} does not fit the question ({w:?}): give ITEM in complete, HOVER in hover, SIGNATURE in signature")),
            }
            RF_SUCCESS
        })
    })
}

// ---- compile stages ----

/// An artifact of a C host and the bytes it gave for the cache. When it is
/// dropped before the host got it (`start`), the host's free callback runs.
struct CArtifact {
    ptr: *mut c_void,
    bytes: Option<Vec<u8>>,
    free: RfScriptFreeFn,
    user: usize,
}

// The pointer belongs to the host, which said that compile and free may run on any thread.
unsafe impl Send for CArtifact {}

impl Drop for CArtifact {
    fn drop(&mut self) {
        if let (false, Some(free)) = (self.ptr.is_null(), self.free) {
            unsafe { free(self.user as *mut c_void, self.ptr) };
        }
    }
}

/// The compile stage of a C host.
struct CCompiler {
    user: usize,
    compile: unsafe extern "C" fn(*mut c_void, *const RfScriptCompileInfo, *mut RfScriptArtifact) -> RfResult,
    free: RfScriptFreeFn,
    version: String,
}

// The host said that compile and free may run on any thread.
unsafe impl Send for CCompiler {}
unsafe impl Sync for CCompiler {}

impl CCompiler {
    /// Call compile; Err: the problems it gave (a cached build that does
    /// not fit gives none).
    fn run(&self, job: &ScriptJob, cached: Option<&[u8]>) -> Result<CArtifact, Vec<ScriptDiagnostic>> {
        let file = job.file.as_deref().unwrap_or("");
        let info = RfScriptCompileInfo {
            sType: RF_STRUCTURE_TYPE_SCRIPT_COMPILE_INFO,
            pNext: std::ptr::null(),
            mode: if cached.is_some() { RF_SCRIPT_COMPILE_CACHED } else { RF_SCRIPT_COMPILE_SOURCE },
            script: job.script.0,
            r#type: job.mime.as_ptr() as *const c_char,
            typeLength: job.mime.len(),
            source: job.source.as_ptr() as *const c_char,
            sourceLength: job.source.len(),
            file: file.as_ptr() as *const c_char,
            fileLength: file.len(),
            line: job.pos.line,
            column: job.pos.col,
            pCached: cached.map_or(std::ptr::null(), <[u8]>::as_ptr),
            cachedSize: cached.map_or(0, <[u8]>::len),
        };
        let mut out = RfScriptArtifact { sType: RF_STRUCTURE_TYPE_SCRIPT_ARTIFACT, pNext: std::ptr::null(), artifact: std::ptr::null_mut(), pData: std::ptr::null(), dataSize: 0, pDiagnostics: std::ptr::null(), diagnosticCount: 0 };
        let r = unsafe { (self.compile)(self.user as *mut c_void, &info, &mut out) };
        // copy what the host gave at once: it may reuse its buffers
        let bytes = (!out.pData.is_null() && out.dataSize > 0).then(|| unsafe { std::slice::from_raw_parts(out.pData, out.dataSize) }.to_vec());
        let artifact = CArtifact { ptr: out.artifact, bytes, free: self.free, user: self.user };
        if r >= 0 && !artifact.ptr.is_null() {
            return Ok(artifact);
        }
        let problems: &[RfScriptDiagnostic] = if out.pDiagnostics.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(out.pDiagnostics, out.diagnosticCount as usize) } };
        Err(problems
            .iter()
            .map(|d| {
                let message = unsafe { str_arg(d.message, d.messageLength) }.unwrap_or("").to_string();
                let severity = match d.severity {
                    RF_SEVERITY_INFO => ScriptSeverity::Info,
                    RF_SEVERITY_WARNING => ScriptSeverity::Warning,
                    _ => ScriptSeverity::Error,
                };
                ScriptDiagnostic { severity, line: d.line, col: d.column, message }
            })
            .collect())
    }
}

impl ScriptCompiler for CCompiler {
    fn version(&self) -> String {
        self.version.clone()
    }

    fn compile(&self, job: &ScriptJob) -> Result<ScriptArtifact, Vec<ScriptDiagnostic>> {
        match self.run(job, None) {
            Ok(a) => Ok(Box::new(a)),
            Err(mut problems) => {
                if problems.is_empty() {
                    problems.push(ScriptDiagnostic::error(0, 0, "the script host could not compile the script"));
                }
                Err(problems)
            }
        }
    }

    fn save(&self, artifact: &ScriptArtifact) -> Option<Vec<u8>> {
        artifact.downcast_ref::<CArtifact>()?.bytes.clone()
    }

    fn restore(&self, job: &ScriptJob, bytes: &[u8]) -> Option<ScriptArtifact> {
        self.run(job, Some(bytes)).ok().map(|a| Box::new(a) as ScriptArtifact)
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
        let (Some(extensions), Some(version)) = (unsafe { str_arg(info.extensions, info.extensionsLength) }, unsafe { str_arg(info.version, info.versionLength) }) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterScriptHost: extensions and version must be UTF-8");
        };
        let compiler = info.compile.map(|compile| Arc::new(CCompiler { user: info.userData as usize, compile, free: info.free, version: version.to_string() }) as Arc<dyn ScriptCompiler>);
        let types: Vec<&str> = types.split_whitespace().collect();
        let host = CHost {
            ctx: c,
            user: info.userData as usize,
            load,
            unload,
            reload,
            call: info.call,
            extensions: extensions.split_whitespace().map(str::to_string).collect(),
            complete: info.complete,
            hover: info.hover,
            signature: info.signature,
            compiler,
        };
        match ui.register_script_host(&types, Arc::new(host)) {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(RF_ERROR_INVALID_ARGUMENT, e.replace("register_script_host", "rfRegisterScriptHost")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetScriptCacheDirectory(context: RfContext, path: *const c_char, pathLength: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(path) = (unsafe { str_arg(path, pathLength) }) else { return crate::bad_text("path") };
        ui.set_script_cache_dir((!path.is_empty()).then(|| std::path::PathBuf::from(path)));
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCompileScripts(context: RfContext, pInfo: *const RfCompileScriptsInfo, pCount: *mut u32) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_COMPILE_SCRIPTS_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCompileScripts: sType must be RF_STRUCTURE_TYPE_COMPILE_SCRIPTS_INFO");
        }
        let Some(out) = (unsafe { str_arg(info.outputDirectory, info.outputDirectoryLength) }).filter(|o| !o.is_empty()) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCompileScripts: outputDirectory must name a folder");
        };
        let out = std::path::Path::new(out);
        let (files, problems) = ui.compile_scripts_ahead();
        let mut written = 0u32;
        for (path, bytes) in &files {
            let name = path.rsplit('/').next().unwrap_or(path);
            if let Err(e) = std::fs::create_dir_all(out).and_then(|_| std::fs::write(out.join(name), bytes)) {
                return fail(RF_ERROR_IO, format!("rfCompileScripts: {}: {e}", out.join(name).display()));
            }
            written += 1;
        }
        if let Some(n) = unsafe { pCount.as_mut() } {
            *n = written;
        }
        for p in &problems {
            owner::plugins(c).report(RF_SEVERITY_ERROR, 0, 0, 0, p.clone());
        }
        match problems.first() {
            None => RF_SUCCESS,
            Some(first) => fail(RF_ERROR_PARSE, format!("rfCompileScripts: {} problems; the first: {first} (rfNextDiagnostic has all)", problems.len())),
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
