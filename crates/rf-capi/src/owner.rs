//! The mechanisms for plugins: owners (registration scopes), diagnostics,
//! time budgets for callbacks, and timers.
//!
//! An owner is a list of what was registered while it was current. Nothing
//! in the engine knows about owners: the C functions that register add an
//! entry here (`track`), which costs one branch while no owner is current.
//! Removing an owner calls the same removal functions an app would call.
//!
//! Hot reload is mark and sweep: `rfBeginOwnerReload` marks the named
//! entries old, registering a name again clears the mark, and
//! `rfEndOwnerReload` removes what is still old. Nodes are never marked.

use crate::generated::*;
use crate::native::TypeCell;
use crate::{CContext, ctx_ref, fail, guard, owner_ui, str_arg};
use renderfi::{Action, NodeId, TypeId, Ui};
use rf_util::FastMap;
use std::collections::VecDeque;
use std::ffi::c_char;
use std::sync::Arc;

/// The most diagnostics kept; older ones are dropped.
const MAX_DIAGNOSTICS: usize = 256;

/// One thing an owner registered.
#[derive(Clone, PartialEq)]
pub(crate) enum Reg {
    Node(NodeId),
    /// A native widget type, a component or a plain registered type.
    Type(TypeId),
    Sheet(String),
    Schema(String),
    Image(String),
    Drawing(String),
    Target(String),
    Mesh(String),
    Timer(String),
    /// A text provider face (its FontId).
    Font(u32),
    /// An image provider (its id).
    Codec(String),
    /// A function in the registry (plugin.rs).
    Function(String),
    /// A watch on signals (signals.rs).
    Watch(u64),
}

struct OwnerData {
    name: String,
    /// What it registered, and whether the entry is marked old (reload).
    regs: Vec<(Reg, bool)>,
    /// Nodes in `regs` when they were last pruned (see `track`).
    pruned_at: usize,
    budget_us: u32,
}

struct Slot {
    generation: u32,
    data: Option<OwnerData>,
}

struct Diagnostic {
    severity: RfSeverity,
    owner: RfOwner,
    node: RfNode,
    ty: RfTypeId,
    message: String,
}

struct Timer {
    name: Arc<str>,
    due: f64,
    interval: f64,
    repeat: bool,
}

/// What a context keeps for plugins. Owner thread only, and never borrowed
/// across a call into app code, so engine callbacks may use it.
#[derive(Default)]
pub(crate) struct Plugins {
    slots: Vec<Slot>,
    current: RfOwner,
    diagnostics: VecDeque<Diagnostic>,
    /// The diagnostic last handed out (it keeps the message alive).
    last: Option<Diagnostic>,
    timers: Vec<Timer>,
    /// The callback tables of the C native widget types, by type id.
    pub(crate) natives: FastMap<u32, Arc<TypeCell>>,
    /// The plugins and the functions they added (plugin.rs).
    pub(crate) extensions: crate::plugin::Extensions,
}

/// The plugin data of a context (owner thread only).
#[allow(clippy::mut_from_ref)]
pub(crate) fn plugins(c: &CContext) -> &mut Plugins {
    unsafe { &mut *c.plugins.get() }
}

fn split(owner: RfOwner) -> (usize, u32) {
    ((owner & 0xFFFF_FFFF) as usize, (owner >> 32) as u32)
}

impl Plugins {
    fn owner_mut(&mut self, owner: RfOwner) -> Option<&mut OwnerData> {
        let (index, generation) = split(owner);
        let slot = self.slots.get_mut(index.checked_sub(1)?)?;
        if slot.generation != generation {
            return None;
        }
        slot.data.as_mut()
    }

    fn name(&self, owner: RfOwner) -> &str {
        let (index, generation) = split(owner);
        match index.checked_sub(1).and_then(|i| self.slots.get(i)) {
            Some(Slot { generation: g, data: Some(d) }) if *g == generation => &d.name,
            _ => "app",
        }
    }

    /// The budget of an owner in microseconds (0: none).
    pub(crate) fn budget(&self, owner: RfOwner) -> u32 {
        let (index, generation) = split(owner);
        match index.checked_sub(1).and_then(|i| self.slots.get(i)) {
            Some(Slot { generation: g, data: Some(d) }) if *g == generation => d.budget_us,
            _ => 0,
        }
    }

    pub(crate) fn current(&self) -> RfOwner {
        self.current
    }

    /// Add a diagnostic, dropping the oldest when the list is full.
    pub(crate) fn report(&mut self, severity: RfSeverity, owner: RfOwner, node: RfNode, ty: RfTypeId, message: String) {
        if self.diagnostics.len() == MAX_DIAGNOSTICS {
            self.diagnostics.pop_front();
        }
        let message = if owner != 0 { format!("[{}] {message}", self.name(owner)) } else { message };
        self.diagnostics.push_back(Diagnostic { severity, owner, node, ty, message });
    }

    /// The time the next timer is due (`Ui::now` seconds), if one runs.
    pub(crate) fn next_timer(&self) -> Option<f64> {
        self.timers.iter().map(|t| t.due).min_by(f64::total_cmp)
    }

    /// Take the actions of the timers due at `now`.
    pub(crate) fn fire_timers(&mut self, now: f64, out: &mut VecDeque<Action>) {
        if self.timers.is_empty() {
            return;
        }
        self.timers.retain_mut(|t| {
            if t.due > now {
                return true;
            }
            out.push_back(Action { name: t.name.clone(), event: "timer", ..Default::default() });
            // a timer late by several intervals fires once
            t.due = now + t.interval;
            t.repeat
        });
    }
}

/// Note that the current owner registered `reg` (made by `f`, only called
/// when an owner is current). Owner thread only; other threads are not counted.
pub(crate) fn track(c: &CContext, f: impl FnOnce() -> Reg) {
    if !c.is_owner() {
        return;
    }
    let p = plugins(c);
    if p.current == 0 {
        return;
    }
    let remote = &c.remote;
    let Some(o) = p.owner_mut(p.current) else { return };
    let reg = f();
    if let Reg::Node(_) = reg {
        // nodes destroyed meanwhile are dropped from time to time, so the
        // list stays as long as the live nodes
        if o.regs.len() >= 2 * o.pruned_at.max(64) {
            o.regs.retain(|(r, _)| !matches!(r, Reg::Node(n) if !remote.is_live(*n)));
            o.pruned_at = o.regs.len();
        }
        o.regs.push((reg, false));
        return;
    }
    match o.regs.iter_mut().find(|(r, _)| *r == reg) {
        Some(entry) => entry.1 = false,
        None => o.regs.push((reg, false)),
    }
}

/// `track` for an RfContext handle (functions that have no `CContext` at hand).
pub(crate) fn track_in(context: RfContext, f: impl FnOnce() -> Reg) {
    if let Some(c) = unsafe { ctx_ref(context) } {
        track(c, f);
    }
}

/// Remove the registrations of `owner`, as the app would.
fn remove(c: &CContext, ui: &mut Ui, owner: RfOwner, regs: Vec<Reg>) {
    let p = plugins(c);
    let mut types = Vec::new();
    for reg in regs {
        match reg {
            Reg::Node(n) => {
                #[cfg(feature = "widgets")]
                crate::dock::forget_panel(c, ui, n); // a panel leaves its dock first
                let _ = ui.destroy(n); // already gone with its parent: fine
            }
            Reg::Type(t) => {
                if let Some(cell) = p.natives.get(&t.0) {
                    cell.retire();
                }
                types.push(t);
            }
            Reg::Sheet(name) => ui.remove_stylesheet(&name),
            Reg::Schema(name) => ui.remove_schema(&name),
            Reg::Image(name) => ui.remove_image(&name),
            Reg::Drawing(name) => ui.remove_drawing(&name),
            Reg::Target(name) => {
                let cpu_drawn = crate::scene::remove_target(c, &name);
                if ui.target_size(&name).is_some() {
                    ui.destroy_target(&name);
                } else if cpu_drawn {
                    ui.remove_image(&name);
                }
            }
            Reg::Mesh(name) => crate::scene::remove_mesh(c, &name),
            Reg::Timer(name) => p.timers.retain(|t| *t.name != *name),
            Reg::Font(id) => crate::providers::remove_font(ui, id),
            Reg::Codec(id) => crate::providers::remove_codec(ui, &id),
            Reg::Function(name) => crate::plugin::remove_function(c, owner, &name),
            Reg::Watch(id) => {
                ui.unwatch(renderfi::WatchId(id));
            }
        }
    }
    if !types.is_empty() {
        // tools (completion) no longer offer them; registering again brings them back
        types.iter().for_each(|&t| ui.context_mut().retire_type(t));
        let doomed: Vec<NodeId> = ui.context().tree().iter().filter(|n| types.contains(&n.ty)).map(|n| n.id).collect();
        for n in doomed {
            let _ = ui.destroy(n);
        }
        if ui.has_scripts() {
            // the script sections of a component go with it
            types.iter().for_each(|&t| ui.unload_component_scripts(t));
        }
    }
}

/// The context and the UI of an owner function, and the owner's data checked.
unsafe fn owner_call<'a>(context: RfContext, owner: RfOwner) -> Result<(&'a CContext, &'a mut Ui), RfResult> {
    let (c, ui) = unsafe { owner_ui(context) }?;
    if plugins(c).owner_mut(owner).is_none() {
        return Err(fail(RF_ERROR_INVALID_HANDLE, "not a live owner"));
    }
    Ok((c, ui))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateOwner(context: RfContext, name: *const c_char, nameLength: usize, pOwner: *mut RfOwner) -> RfResult {
    guard(|| {
        let (c, _) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(name), Some(out)) = (unsafe { str_arg(name, nameLength) }, unsafe { pOwner.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        *out = create(c, name);
        RF_SUCCESS
    })
}

/// Make an owner (rfCreateOwner; script.rs makes one per script section).
pub(crate) fn create(c: &CContext, name: &str) -> RfOwner {
    let p = plugins(c);
    let data = OwnerData { name: name.to_string(), regs: Vec::new(), pruned_at: 0, budget_us: 0 };
    let index = match p.slots.iter().position(|s| s.data.is_none()) {
        Some(i) => {
            let s = &mut p.slots[i];
            s.generation += 1;
            s.data = Some(data);
            i
        }
        None => {
            p.slots.push(Slot { generation: 1, data: Some(data) });
            p.slots.len() - 1
        }
    };
    ((p.slots[index].generation as u64) << 32) | (index as u64 + 1)
}

/// Remove an owner and everything it registered (rfDestroyOwner). Nothing
/// happens for a handle that is not live.
pub(crate) fn destroy(c: &CContext, ui: &mut Ui, owner: RfOwner) {
    let p = plugins(c);
    if p.owner_mut(owner).is_none() {
        return;
    }
    let (index, _) = split(owner);
    let data = p.slots[index - 1].data.take().expect("checked");
    if p.current == owner {
        p.current = 0;
    }
    remove(c, ui, owner, data.regs.into_iter().map(|(r, _)| r).collect());
}

/// Make `owner` current (0, or one that is not live: the app). Returns the
/// one that was current.
pub(crate) fn set_current(c: &CContext, owner: RfOwner) -> RfOwner {
    let p = plugins(c);
    let live = owner != 0 && p.owner_mut(owner).is_some();
    std::mem::replace(&mut p.current, if live { owner } else { 0 })
}

/// rfBeginOwnerReload without making the owner current.
pub(crate) fn begin_reload(c: &CContext, owner: RfOwner) {
    if let Some(o) = plugins(c).owner_mut(owner) {
        for (reg, old) in &mut o.regs {
            *old = !matches!(reg, Reg::Node(_));
        }
    }
}

/// rfEndOwnerReload: remove what is still marked old.
pub(crate) fn end_reload(c: &CContext, ui: &mut Ui, owner: RfOwner) {
    let Some(o) = plugins(c).owner_mut(owner) else { return };
    let (old, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut o.regs).into_iter().partition(|(_, old)| *old);
    o.regs = kept;
    remove(c, ui, owner, old.into_iter().map(|(r, _)| r).collect());
}

/// A reload that failed: nothing is old, the owner keeps everything.
pub(crate) fn abort_reload(c: &CContext, owner: RfOwner) {
    if let Some(o) = plugins(c).owner_mut(owner) {
        o.regs.iter_mut().for_each(|(_, old)| *old = false);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyOwner(context: RfContext, owner: RfOwner) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_call(context, owner) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        destroy(c, ui, owner);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetCurrentOwner(context: RfContext, owner: RfOwner, pPrevious: *mut RfOwner) -> RfResult {
    guard(|| {
        // allowed inside callbacks: no Ui is touched
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if !c.is_owner() {
            return crate::wrong_thread();
        }
        let p = plugins(c);
        if owner != 0 && p.owner_mut(owner).is_none() {
            return fail(RF_ERROR_INVALID_HANDLE, "rfSetCurrentOwner: not a live owner");
        }
        if let Some(out) = unsafe { pPrevious.as_mut() } {
            *out = p.current;
        }
        p.current = owner;
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfBeginOwnerReload(context: RfContext, owner: RfOwner) -> RfResult {
    guard(|| {
        let (c, _) = match unsafe { owner_call(context, owner) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        begin_reload(c, owner);
        plugins(c).current = owner;
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfEndOwnerReload(context: RfContext, owner: RfOwner) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_call(context, owner) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let p = plugins(c);
        if p.current == owner {
            p.current = 0;
        }
        end_reload(c, ui, owner);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetOwnerBudget(context: RfContext, owner: RfOwner, microseconds: u32) -> RfResult {
    guard(|| {
        let (c, _) = match unsafe { owner_call(context, owner) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let p = plugins(c);
        p.owner_mut(owner).expect("checked").budget_us = microseconds;
        for cell in p.natives.values() {
            if cell.owner() == owner {
                cell.set_budget(microseconds);
            }
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfReportDiagnostic(context: RfContext, pDiagnostic: *const RfDiagnostic) -> RfResult {
    guard(|| {
        // allowed inside callbacks: no Ui is touched
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if !c.is_owner() {
            return crate::wrong_thread();
        }
        let Some(d) = (unsafe { pDiagnostic.as_ref() }) else { return crate::null_arg("pDiagnostic") };
        if d.sType != RF_STRUCTURE_TYPE_DIAGNOSTIC {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfReportDiagnostic: sType must be RF_STRUCTURE_TYPE_DIAGNOSTIC");
        }
        let Some(message) = (unsafe { str_arg(d.message, d.messageLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        if !(RF_SEVERITY_INFO..=RF_SEVERITY_ERROR).contains(&d.severity) {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfReportDiagnostic: unknown severity");
        }
        plugins(c).report(d.severity, d.owner, d.node, d.r#type, message.to_string());
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfNextDiagnostic(context: RfContext, pDiagnostic: *mut RfDiagnostic) -> RfResult {
    guard(|| {
        let (c, _) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pDiagnostic.as_mut() }) else { return crate::null_arg("pDiagnostic") };
        let p = plugins(c);
        let Some(d) = p.diagnostics.pop_front() else { return RF_EMPTY };
        *out = RfDiagnostic {
            sType: RF_STRUCTURE_TYPE_DIAGNOSTIC,
            pNext: std::ptr::null(),
            severity: d.severity,
            owner: d.owner,
            node: d.node,
            r#type: d.ty,
            message: d.message.as_ptr() as *const c_char,
            messageLength: d.message.len(),
        };
        p.last = Some(d); // the message lives until the next call
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetTimer(context: RfContext, name: *const c_char, nameLength: usize, intervalMs: u32, repeat: RfBool32) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(name) = (unsafe { str_arg(name, nameLength) }).filter(|n| !n.is_empty()) else { return crate::bad_text("name") };
        let interval = intervalMs as f64 / 1000.0;
        let timer = Timer { name: name.into(), due: ui.now() + interval, interval, repeat: repeat != 0 };
        let timers = &mut plugins(c).timers;
        match timers.iter_mut().find(|t| *t.name == *name) {
            Some(t) => *t = timer,
            None => timers.push(timer),
        }
        track(c, || Reg::Timer(name.to_string()));
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCancelTimer(context: RfContext, name: *const c_char, nameLength: usize) -> RfResult {
    guard(|| {
        let (c, _) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        let timers = &mut plugins(c).timers;
        let before = timers.len();
        timers.retain(|t| *t.name != *name);
        if timers.len() < before { RF_SUCCESS } else { RF_EMPTY }
    })
}
