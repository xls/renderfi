//! The C API of the code editor (`rf_widgets::code`): register the
//! `code-editor` type, set its text, language, diagnostics, markers and
//! folds, and read its events.

use crate::generated::*;
use crate::{fail, guard, owner_ui, str_arg};
use renderfi::{NodeId, Ui};
use rf_widgets::code::{self, CodeEvent, Diagnostic, Marker, MarkerKind, Pos, Severity, TextEdit};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_char;

/// Per editor node (owner thread only): events not taken yet, the one
/// returned last (its strings stay alive) and the text of the last
/// `rfCodeEditorGetText`.
#[derive(Default)]
struct Queue {
    events: VecDeque<CodeEvent>,
    last: Option<CodeEvent>,
    text: String,
    /// The script code the editor shows (rfCodeEditorAttachScript): its
    /// host answers the editor's requests.
    script: Option<renderfi::ScriptTarget>,
}

thread_local! {
    static QUEUES: RefCell<HashMap<(usize, u64), Queue>> = RefCell::new(HashMap::new());
}

/// Run `f` with the Ui of the context, for a code editor node.
pub(crate) fn with_editor(context: RfContext, node: RfNode, f: impl FnOnce(&mut Ui, NodeId) -> RfResult) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let n = NodeId(node);
        if code::with_doc(ui, n, |_| ()).is_none() {
            // (the node may be a destroyed editor: nothing is kept for it)
            QUEUES.with(|q| q.borrow_mut().remove(&(context as usize, node)));
            return fail(RF_ERROR_INVALID_HANDLE, "not a code-editor node");
        }
        f(ui, n)
    })
}

/// rfDestroyContext: what was kept for the context's editors goes. A later
/// context at the same address must not get the events of this one.
pub(crate) fn forget(context: RfContext) {
    let _ = QUEUES.try_with(|q| q.borrow_mut().retain(|(c, _), _| *c != context as usize));
}

unsafe fn slice<'a, T>(p: *const T, n: u32) -> &'a [T] {
    if p.is_null() || n == 0 { &[] } else { unsafe { std::slice::from_raw_parts(p, n as usize) } }
}

fn pos(p: &RfCodePosition) -> Pos {
    Pos::new(p.line as usize, p.column as usize)
}

fn c_pos(p: Pos) -> RfCodePosition {
    RfCodePosition { line: p.line as u32, column: p.col as u32 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorRegister(context: RfContext) -> RfResult {
    guard(|| match unsafe { owner_ui(context) } {
        // (only the code editor: no other widget type, no look)
        Ok((_, ui)) => match rf_widgets::install(ui, &rf_widgets::WidgetsInfo { style: false, dock: false, code_editor: true, data_grid: false }) {
            Ok(_) => RF_SUCCESS,
            Err(e) => fail(RF_ERROR_INVALID_ARGUMENT, e.to_string()),
        },
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorSetText(context: RfContext, node: RfNode, text: *const c_char, textLength: usize) -> RfResult {
    guard(|| {
        let Some(text) = (unsafe { str_arg(text, textLength) }) else { return crate::bad_text("text") };
        with_editor(context, node, |ui, n| {
            code::set_text(ui, n, text);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorGetText(context: RfContext, node: RfNode, pText: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        if pText.is_null() || pLength.is_null() {
            return crate::null_arg("pText or pLength");
        }
        with_editor(context, node, |ui, n| {
            let text = code::text(ui, n).unwrap_or_default();
            QUEUES.with(|q| {
                let mut q = q.borrow_mut();
                let e = q.entry((context as usize, node)).or_default();
                e.text = text;
                unsafe {
                    *pText = e.text.as_ptr() as *const c_char;
                    *pLength = e.text.len();
                }
            });
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorSetLanguage(context: RfContext, node: RfNode, language: *const c_char, languageLength: usize) -> RfResult {
    guard(|| {
        let Some(lang) = (unsafe { str_arg(language, languageLength) }) else { return crate::bad_text("language") };
        with_editor(context, node, |ui, n| if code::set_language(ui, n, lang) { RF_SUCCESS } else { RF_ERROR_INVALID_ARGUMENT })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorSetDiagnostics(context: RfContext, node: RfNode, pDiagnostics: *const RfCodeDiagnostic, diagnosticCount: u32) -> RfResult {
    guard(|| {
        let items = unsafe { slice(pDiagnostics, diagnosticCount) };
        let mut out = Vec::with_capacity(items.len());
        for d in items {
            if d.sType != RF_STRUCTURE_TYPE_CODE_DIAGNOSTIC {
                return fail(RF_ERROR_INVALID_ARGUMENT, "rfCodeEditorSetDiagnostics: RfCodeDiagnostic.sType must be RF_STRUCTURE_TYPE_CODE_DIAGNOSTIC");
            }
            let severity = match d.severity {
                RF_CODE_SEVERITY_ERROR => Severity::Error,
                RF_CODE_SEVERITY_WARNING => Severity::Warning,
                RF_CODE_SEVERITY_INFO => Severity::Info,
                RF_CODE_SEVERITY_HINT => Severity::Hint,
                _ => return RF_ERROR_INVALID_ARGUMENT,
            };
            let text = |p: *const c_char, n: usize| if p.is_null() { Some("") } else { unsafe { str_arg(p, n) } };
            let (Some(message), Some(source)) = (text(d.message, d.messageLength), text(d.source, d.sourceLength)) else { return RF_ERROR_INVALID_ARGUMENT };
            out.push(Diagnostic { start: pos(&d.start), end: pos(&d.end), severity, message: message.into(), source: source.into() });
        }
        with_editor(context, node, |ui, n| {
            code::set_diagnostics(ui, n, out);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorSetMarkers(context: RfContext, node: RfNode, pMarkers: *const RfCodeMarker, markerCount: u32) -> RfResult {
    guard(|| {
        let mut out = Vec::new();
        for m in unsafe { slice(pMarkers, markerCount) } {
            if m.sType != RF_STRUCTURE_TYPE_CODE_MARKER {
                return fail(RF_ERROR_INVALID_ARGUMENT, "rfCodeEditorSetMarkers: RfCodeMarker.sType must be RF_STRUCTURE_TYPE_CODE_MARKER");
            }
            let kind = match m.kind {
                RF_CODE_MARKER_BREAKPOINT => MarkerKind::Breakpoint,
                RF_CODE_MARKER_BREAKPOINT_DISABLED => MarkerKind::BreakpointDisabled,
                RF_CODE_MARKER_BOOKMARK => MarkerKind::Bookmark,
                RF_CODE_MARKER_ADDED => MarkerKind::Added,
                RF_CODE_MARKER_MODIFIED => MarkerKind::Modified,
                RF_CODE_MARKER_DELETED => MarkerKind::Deleted,
                RF_CODE_MARKER_CURRENT => MarkerKind::Current,
                _ => return RF_ERROR_INVALID_ARGUMENT,
            };
            out.push(Marker { line: m.line as usize, kind });
        }
        with_editor(context, node, |ui, n| {
            code::set_markers(ui, n, out);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorSetFoldRanges(context: RfContext, node: RfNode, pRanges: *const RfCodeFoldRange, rangeCount: u32) -> RfResult {
    guard(|| {
        let ranges = unsafe { slice(pRanges, rangeCount) }.iter().map(|r| (r.firstLine as usize, r.lastLine as usize)).collect();
        with_editor(context, node, |ui, n| {
            code::set_fold_ranges(ui, n, ranges);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorFold(context: RfContext, node: RfNode, line: u32, fold: RfBool32) -> RfResult {
    guard(|| {
        with_editor(context, node, |ui, n| {
            let done = if fold != 0 { code::fold(ui, n, line as usize, None) } else { code::unfold(ui, n, line as usize) };
            if done { RF_SUCCESS } else { RF_EMPTY }
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorPaste(context: RfContext, node: RfNode, text: *const c_char, textLength: usize) -> RfResult {
    guard(|| {
        let Some(text) = (unsafe { str_arg(text, textLength) }) else { return crate::bad_text("text") };
        with_editor(context, node, |ui, n| {
            code::paste(ui, n, text);
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorApplyEdits(context: RfContext, node: RfNode, pEdits: *const RfCodeTextEdit, editCount: u32) -> RfResult {
    guard(|| {
        let mut edits = Vec::new();
        for e in unsafe { slice(pEdits, editCount) } {
            let text = if e.text.is_null() { Some("") } else { unsafe { str_arg(e.text, e.textLength) } };
            let Some(text) = text.filter(|_| e.start <= e.end) else { return RF_ERROR_INVALID_ARGUMENT };
            edits.push(TextEdit::new(e.start as usize, e.end as usize, text));
        }
        with_editor(context, node, |ui, n| if code::apply_edits(ui, n, edits) { RF_SUCCESS } else { RF_EMPTY })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorNextEvent(context: RfContext, node: RfNode, pEvent: *mut RfCodeEvent) -> RfResult {
    guard(|| {
        if pEvent.is_null() {
            return crate::null_arg("pEvent");
        }
        with_editor(context, node, |ui, n| {
            let new = code::take_events(ui, n);
            let script = QUEUES.with(|q| q.borrow().get(&(context as usize, node)).and_then(|e| e.script.clone()));
            for ev in &new {
                crate::lsp::handle(context, ui, n, ev);
                if let Some(target) = &script {
                    rf_complete::script_request(ui, n, target, ev);
                }
            }
            QUEUES.with(|q| {
                let mut q = q.borrow_mut();
                let e = q.entry((context as usize, node)).or_default();
                e.events.extend(new);
                e.last = e.events.pop_front();
                let Some(ev) = &e.last else { return RF_EMPTY };
                let mut out = RfCodeEvent {
                    sType: RF_STRUCTURE_TYPE_CODE_EVENT,
                    pNext: std::ptr::null(),
                    r#type: RF_CODE_EVENT_CHANGE,
                    offset: 0,
                    removed: 0,
                    start: RfCodePosition { line: 0, column: 0 },
                    end: RfCodePosition { line: 0, column: 0 },
                    startUtf16: 0,
                    endUtf16: 0,
                    line: 0,
                    trigger: 0,
                    text: std::ptr::null(),
                    textLength: 0,
                };
                let mut text = |s: &str| (out.text, out.textLength) = (s.as_ptr() as *const c_char, s.len());
                match ev {
                    CodeEvent::Change(c) => {
                        text(&c.text);
                        (out.offset, out.removed) = (c.offset as u64, c.removed as u64);
                        (out.start, out.end) = (c_pos(c.start), c_pos(c.end));
                        (out.startUtf16, out.endUtf16) = (c.start_utf16 as u32, c.end_utf16 as u32);
                    }
                    CodeEvent::Resync => out.r#type = RF_CODE_EVENT_RESYNC,
                    CodeEvent::Cursor => out.r#type = RF_CODE_EVENT_CURSOR,
                    CodeEvent::Save => out.r#type = RF_CODE_EVENT_SAVE,
                    CodeEvent::Copy(s) => {
                        text(s);
                        out.r#type = RF_CODE_EVENT_COPY;
                    }
                    CodeEvent::Cut(s) => {
                        text(s);
                        out.r#type = RF_CODE_EVENT_CUT;
                    }
                    CodeEvent::Paste => out.r#type = RF_CODE_EVENT_PASTE,
                    CodeEvent::Find { replace } => out.r#type = if *replace { RF_CODE_EVENT_REPLACE } else { RF_CODE_EVENT_FIND },
                    CodeEvent::GoToLine => out.r#type = RF_CODE_EVENT_GO_TO_LINE,
                    CodeEvent::Completion { offset, trigger } => {
                        out.r#type = RF_CODE_EVENT_COMPLETION;
                        (out.offset, out.trigger) = (*offset as u64, trigger.map_or(0, |c| c as u32));
                    }
                    CodeEvent::Hover { offset } => {
                        out.r#type = RF_CODE_EVENT_HOVER;
                        out.offset = *offset as u64;
                    }
                    CodeEvent::Signature { offset, trigger } => {
                        out.r#type = RF_CODE_EVENT_SIGNATURE;
                        (out.offset, out.trigger) = (*offset as u64, trigger.map_or(0, |c| c as u32));
                    }
                    CodeEvent::Definition { offset } => {
                        out.r#type = RF_CODE_EVENT_DEFINITION;
                        out.offset = *offset as u64;
                    }
                    CodeEvent::CompletionAccepted { index } => {
                        out.r#type = RF_CODE_EVENT_COMPLETION_ACCEPTED;
                        out.offset = *index as u64;
                    }
                    CodeEvent::GutterClick { line } => {
                        out.r#type = RF_CODE_EVENT_GUTTER_CLICK;
                        out.line = *line as u32;
                    }
                }
                unsafe { *pEvent = out };
                RF_SUCCESS
            })
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCodeEditorAttachScript(context: RfContext, node: RfNode, pInfo: *const RfCodeEditorScriptInfo) -> RfResult {
    guard(|| {
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        with_editor(context, node, |ui, n| {
            if info.sType != RF_STRUCTURE_TYPE_CODE_EDITOR_SCRIPT_INFO {
                return fail(RF_ERROR_INVALID_ARGUMENT, "rfCodeEditorAttachScript: sType must be RF_STRUCTURE_TYPE_CODE_EDITOR_SCRIPT_INFO");
            }
            let Some(file) = (unsafe { str_arg(info.file, info.fileLength) }) else { return crate::bad_text("file") };
            let target = match (info.script, file) {
                (0, "") => None,
                (0, f) => Some(renderfi::ScriptTarget::File(f.to_string())),
                (s, _) => Some(renderfi::ScriptTarget::Section(renderfi::ScriptId(s))),
            };
            let known = match &target {
                None => true,
                Some(renderfi::ScriptTarget::Section(id)) => ui.script(*id).is_some_and(|s| ui.has_script_host(&s.mime)),
                Some(renderfi::ScriptTarget::File(f)) => ui.script_type_of_file(f).is_some(),
            };
            if target.is_some() {
                // `.` and `::` ask for members; `(` and `,` ask for signature help by themselves
                let _ = ui.set(n, "completion-triggers", ".:");
            }
            QUEUES.with(|q| q.borrow_mut().entry((context as usize, node)).or_default().script = target.filter(|_| known));
            if known { RF_SUCCESS } else { RF_EMPTY }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rfCreateContext, rfDestroyContext, rfLoadMarkup, rfSetRoot, rfUpdate};

    #[test]
    fn a_code_editor_from_c() {
        unsafe {
            let info = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
            let mut ctx: RfContext = std::ptr::null_mut();
            assert_eq!(rfCreateContext(&info, &mut ctx), RF_SUCCESS);
            assert_eq!(rfCodeEditorRegister(ctx), RF_SUCCESS);
            let src = r#"<box style="width: 400; height: 300"><code-editor id="ed" language="c" style="flex-grow: 1"/></box>"#;
            let mut root = 0;
            assert_eq!(rfLoadMarkup(ctx, src.as_ptr() as *const c_char, src.len(), &mut root), RF_SUCCESS);
            assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
            assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
            let ed = owner_ui(ctx).unwrap().1.find("ed").unwrap().0;
            let text = "int main() {\n  return 0;\n}";
            assert_eq!(rfCodeEditorSetText(ctx, ed, text.as_ptr() as *const c_char, text.len()), RF_SUCCESS);
            // a new text is a resync, then nothing
            let mut ev: RfCodeEvent = std::mem::zeroed();
            assert_eq!(rfCodeEditorNextEvent(ctx, ed, &mut ev), RF_SUCCESS);
            assert_eq!(ev.r#type, RF_CODE_EVENT_RESYNC);
            while rfCodeEditorNextEvent(ctx, ed, &mut ev) == RF_SUCCESS {}
            let edit = RfCodeTextEdit { start: 0, end: 3, text: "long".as_ptr() as *const c_char, textLength: 4 };
            assert_eq!(rfCodeEditorApplyEdits(ctx, ed, &edit, 1), RF_SUCCESS);
            assert_eq!(rfCodeEditorNextEvent(ctx, ed, &mut ev), RF_SUCCESS);
            assert_eq!((ev.r#type, ev.offset, ev.removed), (RF_CODE_EVENT_CHANGE, 0, 3));
            assert_eq!(std::slice::from_raw_parts(ev.text.cast::<u8>(), ev.textLength), b"long");
            let (mut p, mut n) = (std::ptr::null(), 0);
            assert_eq!(rfCodeEditorGetText(ctx, ed, &mut p, &mut n), RF_SUCCESS);
            assert_eq!(std::slice::from_raw_parts(p.cast::<u8>(), n), b"long main() {\n  return 0;\n}");
            let d = RfCodeDiagnostic { sType: RF_STRUCTURE_TYPE_CODE_DIAGNOSTIC, pNext: std::ptr::null(), start: RfCodePosition { line: 1, column: 2 }, end: RfCodePosition { line: 1, column: 8 }, severity: RF_CODE_SEVERITY_ERROR, message: "x".as_ptr() as *const c_char, messageLength: 1, source: std::ptr::null(), sourceLength: 0 };
            assert_eq!(rfCodeEditorSetDiagnostics(ctx, ed, &d, 1), RF_SUCCESS);
            assert_eq!(rfCodeEditorFold(ctx, ed, 0, 1), RF_SUCCESS);
            assert_eq!(code::folded(owner_ui(ctx).unwrap().1, NodeId(ed)), vec![(0, 1)]);
            assert_eq!(rfCodeEditorSetText(ctx, root, text.as_ptr() as *const c_char, text.len()), RF_ERROR_INVALID_HANDLE);
            rfDestroyContext(ctx);
        }
    }
}
