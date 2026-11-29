//! rfCheckNativeWidgets: the checklist of native widgets (rf-contract) for
//! widget types of any language. Each check runs in a new context of the C
//! API, where the caller's setup callback registers the types, as an app
//! does: a C widget, or a script class of a script host.

use crate::generated::*;
use crate::{fail, guard, owner_ui, str_arg};
use renderfi::Ui;
use std::cell::RefCell;
use std::ffi::c_char;
use std::ops::{Deref, DerefMut};

/// A new context for one check; destroyed with it.
struct Fresh(RfContext);

impl Deref for Fresh {
    type Target = Ui;
    fn deref(&self) -> &Ui {
        unsafe { crate::context_ui(self.0) }.expect("the check's own context")
    }
}

impl DerefMut for Fresh {
    fn deref_mut(&mut self) -> &mut Ui {
        unsafe { crate::context_ui(self.0) }.expect("the check's own context")
    }
}

impl Drop for Fresh {
    fn drop(&mut self) {
        unsafe { crate::rfDestroyContext(self.0) };
    }
}

/// The problems of the last run, kept for the second call.
struct Kept {
    problems: Vec<(String, RfWidgetRule, String)>,
    /// From a first call (pProblems NULL), not copied yet.
    waiting: bool,
}

thread_local! {
    static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

fn rule_to_c(rule: Option<rf_contract::Rule>) -> RfWidgetRule {
    use rf_contract::Rule;
    match rule {
        Some(Rule::ScreenReader) => RF_WIDGET_RULE_SCREEN_READER,
        Some(Rule::Tab) => RF_WIDGET_RULE_TAB,
        Some(Rule::TabOut) => RF_WIDGET_RULE_TAB_OUT,
        Some(Rule::FocusRing) => RF_WIDGET_RULE_FOCUS_RING,
        Some(Rule::Disabled) => RF_WIDGET_RULE_DISABLED,
        Some(Rule::UserSelect) => RF_WIDGET_RULE_USER_SELECT,
        Some(Rule::Copy) => RF_WIDGET_RULE_COPY,
        Some(Rule::Cursor) => RF_WIDGET_RULE_CURSOR,
        None => RF_WIDGET_RULE_NONE,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCheckNativeWidgets(context: RfContext, pInfo: *const RfWidgetCheckInfo, pCount: *mut u32, pProblems: *mut RfWidgetProblem) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_WIDGET_CHECK_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCheckNativeWidgets: sType must be RF_STRUCTURE_TYPE_WIDGET_CHECK_INFO");
        }
        if pCount.is_null() {
            return crate::null_arg("pCount");
        }
        let Some(setup) = info.setup else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfCheckNativeWidgets: setup must register the types in a new context; it is NULL") };
        let Some(types) = (unsafe { str_arg(info.types, info.typesLength) }) else { return crate::bad_text("types") };
        // the second call of the two-call idiom copies what the first one found
        let kept = KEPT.with(|k| k.borrow_mut().take()).filter(|k| k.waiting && !pProblems.is_null());
        let kept = match kept {
            Some(k) => k,
            None => {
                let user = info.userData as usize;
                let failed = std::cell::Cell::new(None);
                let make = || {
                    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
                    let mut ctx: RfContext = std::ptr::null_mut();
                    let r = unsafe { crate::rfCreateContext(&ci, &mut ctx) };
                    assert!(r >= 0 && !ctx.is_null(), "rfCheckNativeWidgets: a context for a check");
                    let fresh = Fresh(ctx);
                    let r = unsafe { setup(user as *mut std::ffi::c_void, ctx) };
                    if r < 0 {
                        failed.set(Some(r));
                    }
                    fresh
                };
                let only: Vec<&str> = types.split_whitespace().collect();
                let found = rf_contract::check_types(&make, &[], &only);
                if let Some(r) = failed.get() {
                    return fail(r, format!("rfCheckNativeWidgets: setup failed (result {r}); nothing was checked"));
                }
                Kept { problems: found.into_iter().map(|p| (p.ty, rule_to_c(p.rule), p.message)).collect(), waiting: false }
            }
        };
        let count = kept.problems.len() as u32;
        let result = if pProblems.is_null() {
            unsafe { *pCount = count };
            RF_SUCCESS
        } else {
            let room = unsafe { *pCount }.min(count);
            for (i, (ty, rule, message)) in kept.problems.iter().take(room as usize).enumerate() {
                unsafe {
                    *pProblems.add(i) = RfWidgetProblem {
                        sType: RF_STRUCTURE_TYPE_WIDGET_PROBLEM,
                        pNext: std::ptr::null(),
                        r#type: ty.as_ptr() as *const c_char,
                        typeLength: ty.len(),
                        rule: *rule,
                        message: message.as_ptr() as *const c_char,
                        messageLength: message.len(),
                    }
                };
            }
            unsafe { *pCount = room };
            if room < count { RF_INCOMPLETE } else { RF_SUCCESS }
        };
        // the strings stay valid until the next call (life=next)
        let waiting = pProblems.is_null();
        KEPT.with(|k| *k.borrow_mut() = Some(Kept { waiting, ..kept }));
        result
    })
}
