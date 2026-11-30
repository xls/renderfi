//! The terminal for C (rfEnableTerminal and the rfTerminal functions): a
//! thin layer over rf-terminal's `terminal` node (crates/rf-terminal).
//! What a terminal sends (term.input, term.resize ...) comes from
//! rfNextAction like the actions of every native widget.

use crate::generated::*;
use crate::{CContext, fail, guard, null_arg, owner_ui, str_arg};
use renderfi::{NodeId, Ui};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_char;

thread_local! {
    /// The text of the last rfTerminalGetText per context and node (life=next).
    static TEXTS: RefCell<HashMap<(usize, RfNode), String>> = RefCell::new(HashMap::new());
}

fn not_a_terminal(func: &str, node: RfNode) -> RfResult {
    fail(RF_ERROR_INVALID_HANDLE, format!("{func}: node {node} is not a terminal (call rfEnableTerminal before the markup; the node must be alive)"))
}

unsafe fn bytes<'a>(p: *const u8, n: usize) -> &'a [u8] {
    if p.is_null() || n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p, n) } }
}

/// The actions a call made go into the queue of rfNextAction at once.
fn queue_actions(c: &CContext, ui: &mut Ui) {
    unsafe { (*c.actions.get()).0.extend(ui.take_actions()) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfEnableTerminal(context: RfContext) -> RfResult {
    guard(|| match unsafe { owner_ui(context) } {
        Ok((_, ui)) => match rf_terminal::install(ui) {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(RF_ERROR_INVALID_ARGUMENT, e.to_string()),
        },
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTerminalWrite(context: RfContext, node: RfNode, pData: *const u8, dataLength: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pData.is_null() && dataLength > 0 {
            return null_arg("pData");
        }
        if rf_terminal::write(ui, NodeId(node), unsafe { bytes(pData, dataLength) }) { RF_SUCCESS } else { not_a_terminal("rfTerminalWrite", node) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTerminalSendInput(context: RfContext, node: RfNode, pData: *const u8, dataLength: usize) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pData.is_null() && dataLength > 0 {
            return null_arg("pData");
        }
        if !rf_terminal::send_input(ui, NodeId(node), unsafe { bytes(pData, dataLength) }) {
            return not_a_terminal("rfTerminalSendInput", node);
        }
        queue_actions(c, ui);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTerminalAnswerClipboard(context: RfContext, node: RfNode, pText: *const c_char, textLength: usize, allow: RfBool32) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let text = if allow != 0 {
            if pText.is_null() && textLength > 0 {
                return null_arg("pText");
            }
            match unsafe { str_arg(pText, textLength) } {
                Some(t) => Some(t),
                None => return crate::bad_text("pText"),
            }
        } else {
            None
        };
        if !rf_terminal::clipboard_reply(ui, NodeId(node), text) {
            return not_a_terminal("rfTerminalAnswerClipboard", node);
        }
        queue_actions(c, ui);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTerminalGetInfo(context: RfContext, node: RfNode, pInfo: *mut RfTerminalInfo) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pInfo.is_null() {
            return null_arg("pInfo");
        }
        let Some(i) = rf_terminal::info(ui, NodeId(node)) else { return not_a_terminal("rfTerminalGetInfo", node) };
        let mode = match i.mode {
            rf_terminal::Mode::App => RF_TERMINAL_MODE_APP,
            rf_terminal::Mode::Process => RF_TERMINAL_MODE_PROCESS,
        };
        unsafe {
            *pInfo = RfTerminalInfo {
                sType: RF_STRUCTURE_TYPE_TERMINAL_INFO,
                pNext: std::ptr::null(),
                mode,
                columns: i.cols as u32,
                rows: i.rows as u32,
                widthPx: i.width_px as u32,
                heightPx: i.height_px as u32,
                running: i.running as RfBool32,
                exited: i.exit_code.is_some() as RfBool32,
                exitCode: i.exit_code.unwrap_or(0),
                processId: i.pid.unwrap_or(0),
            }
        };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTerminalGetText(context: RfContext, node: RfNode, pText: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pText.is_null() || pLength.is_null() {
            return null_arg("pText or pLength");
        }
        if rf_terminal::info(ui, NodeId(node)).is_none() {
            return not_a_terminal("rfTerminalGetText", node);
        }
        let Some(text) = rf_terminal::text(ui, NodeId(node)) else { return RF_EMPTY };
        TEXTS.with(|t| {
            let mut t = t.borrow_mut();
            let kept = t.entry((context as usize, node)).or_default();
            *kept = text;
            unsafe {
                *pText = kept.as_ptr() as *const c_char;
                *pLength = kept.len();
            }
        });
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTerminalFind(context: RfContext, node: RfNode, pInfo: *const RfTerminalFindInfo) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_TERMINAL_FIND_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfTerminalFind: pInfo->sType must be RF_STRUCTURE_TYPE_TERMINAL_FIND_INFO");
        }
        let Some(text) = (unsafe { str_arg(info.pText, info.pTextLength) }) else { return crate::bad_text("pInfo->pText") };
        if rf_terminal::info(ui, NodeId(node)).is_none() {
            return not_a_terminal("rfTerminalFind", node);
        }
        let how = rf_terminal::Find { backward: info.flags & RF_TERMINAL_FIND_BACKWARD_BIT != 0, case_sensitive: info.flags & RF_TERMINAL_FIND_CASE_SENSITIVE_BIT != 0 };
        match rf_terminal::find(ui, NodeId(node), text, how) {
            Some(true) => RF_SUCCESS,
            _ => RF_EMPTY,
        }
    })
}

/// The kept texts of a context that goes.
pub(crate) fn forget(context: RfContext) {
    TEXTS.with(|t| t.borrow_mut().retain(|(c, _), _| *c != context as usize));
}
