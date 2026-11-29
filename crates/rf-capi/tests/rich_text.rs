//! Rich text editing from C: rfTextEdit, rfGetTextFormat, rfGetTextSelection,
//! rfSetTextSelection, rfSetBeforeInputCallback, and the input actions.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::{c_char, c_void};

fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

fn node(ctx: RfContext, id: &str) -> RfNode {
    let mut n = 0;
    assert_eq!(unsafe { rfGetNodeById(ctx, id.as_ptr() as *const c_char, id.len(), &mut n) }, RF_SUCCESS);
    n
}

fn edit(ctx: RfContext, node: RfNode, command: RfTextCommand, text: &str, level: u32) -> RfResult {
    let info = RfTextEditInfo { sType: RF_STRUCTURE_TYPE_TEXT_EDIT_INFO, pNext: std::ptr::null(), node, command, pText: text.as_ptr() as *const c_char, pTextLength: text.len(), level };
    unsafe { rfTextEdit(ctx, &info) }
}

fn markup(ctx: RfContext, n: RfNode) -> String {
    let mut v: RfValue = unsafe { std::mem::zeroed() };
    let prop = "markup";
    let atom = unsafe { rfIntern(ctx, prop.as_ptr() as *const c_char, prop.len()) };
    assert_eq!(unsafe { rfGetProperty(ctx, n, atom, &mut v) }, RF_SUCCESS);
    unsafe { std::str::from_utf8(std::slice::from_raw_parts(v.string as *const u8, v.stringLength)).unwrap().to_string() }
}

fn events(ctx: RfContext) -> Vec<RfActionEvent> {
    let mut out = Vec::new();
    loop {
        let mut a: RfAction = unsafe { std::mem::zeroed() };
        if unsafe { rfNextAction(ctx, &mut a) } != RF_SUCCESS {
            return out;
        }
        out.push(a.event);
    }
}

/// Cancels every insertParagraph and counts the calls.
unsafe extern "C" fn no_paragraphs(user: *mut c_void, input: *const RfBeforeInput) -> RfBool32 {
    let count = unsafe { &mut *(user as *mut u32) };
    *count += 1;
    (unsafe { (*input).inputType } != RF_EDIT_INPUT_INSERT_PARAGRAPH) as RfBool32
}

#[test]
fn rich_text_from_c() {
    let ctx = context();
    let src = r#"<box style="flex-direction: column"><box id="ed" contenteditable="true" on-input="ed.input" on-beforeinput="ed.before" style="flex-direction: column; width: 300"><text>hello</text></box></box>"#;
    let mut root = 0;
    assert_eq!(unsafe { rfLoadMarkup(ctx, src.as_ptr() as *const c_char, src.len(), &mut root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfUpdate(ctx, 400.0, 300.0) }, RF_SUCCESS);
    let ed = node(ctx, "ed");
    assert_eq!(markup(ctx, ed), "<p>hello</p>");

    // the selection: get, set
    let mut sel: RfTextSelection = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetTextSelection(ctx, ed, &mut sel) }, RF_SUCCESS);
    assert_eq!((sel.editable, sel.anchorOffset, sel.focusOffset), (ed, 0, 0));
    let block = sel.focusNode;
    let set = RfTextSelection { sType: RF_STRUCTURE_TYPE_TEXT_SELECTION, pNext: std::ptr::null(), editable: ed, anchorNode: block, anchorOffset: 0, focusNode: block, focusOffset: 5 };
    assert_eq!(unsafe { rfSetTextSelection(ctx, &set) }, RF_SUCCESS);

    // commands, and the state of a toolbar
    assert_eq!(edit(ctx, 0, RF_TEXT_COMMAND_BOLD, "", 0), RF_SUCCESS, "node 0: the focused editable node");
    assert_eq!(markup(ctx, ed), "<p><strong>hello</strong></p>");
    let mut f: RfTextFormat = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetTextFormat(ctx, ed, &mut f) }, RF_SUCCESS);
    assert_eq!(f.marks & RF_TEXT_MARK_BOLD_BIT, RF_TEXT_MARK_BOLD_BIT);
    assert_eq!((f.block, f.canUndo), (RF_TEXT_BLOCK_PARAGRAPH, 1));
    assert_eq!(edit(ctx, ed, RF_TEXT_COMMAND_HEADING, "", 2), RF_SUCCESS);
    assert_eq!(unsafe { rfGetTextFormat(ctx, ed, &mut f) }, RF_SUCCESS);
    assert_eq!((f.block, f.level), (RF_TEXT_BLOCK_HEADING, 2));
    assert_eq!(edit(ctx, ed, RF_TEXT_COMMAND_UNDO, "", 0), RF_SUCCESS);
    assert_eq!(markup(ctx, ed), "<p><strong>hello</strong></p>");
    let got = events(ctx);
    assert!(got.contains(&RF_ACTION_BEFORE_INPUT) && got.contains(&RF_ACTION_INPUT), "{got:?}");

    // colors and sizes: the value in pText; the format gives them, or mixed
    // (the heading and its undo made the block node again)
    assert_eq!(unsafe { rfGetTextSelection(ctx, ed, &mut sel) }, RF_SUCCESS);
    let set = RfTextSelection { anchorNode: sel.focusNode, focusNode: sel.focusNode, focusOffset: 2, ..set };
    assert_eq!(unsafe { rfSetTextSelection(ctx, &set) }, RF_SUCCESS);
    assert_eq!(edit(ctx, ed, RF_TEXT_COMMAND_TEXT_COLOR, "#ff0000", 0), RF_SUCCESS);
    assert_eq!(edit(ctx, ed, RF_TEXT_COMMAND_HIGHLIGHT, "yellow", 0), RF_SUCCESS);
    assert_eq!(edit(ctx, ed, RF_TEXT_COMMAND_FONT_SIZE, "20px", 0), RF_SUCCESS);
    assert_eq!(markup(ctx, ed), "<p><span style=\"color: #ff0000; background-color: #ffff00; font-size: 20px\"><strong>he</strong></span><strong>llo</strong></p>");
    assert_eq!(unsafe { rfGetTextFormat(ctx, ed, &mut f) }, RF_SUCCESS);
    let bits = RF_TEXT_MARK_COLOR_BIT | RF_TEXT_MARK_HIGHLIGHT_BIT | RF_TEXT_MARK_FONT_SIZE_BIT;
    assert_eq!((f.marks & bits, f.mixed, f.color, f.highlight, f.fontSize), (bits, 0, 0xFFFF_0000, 0xFFFF_FF00, 20.0));
    let set = RfTextSelection { focusOffset: 5, ..set };
    assert_eq!(unsafe { rfSetTextSelection(ctx, &set) }, RF_SUCCESS);
    assert_eq!(unsafe { rfGetTextFormat(ctx, ed, &mut f) }, RF_SUCCESS);
    assert_eq!((f.marks & bits, f.mixed, f.color), (0, bits, 0));
    assert_eq!(edit(ctx, ed, RF_TEXT_COMMAND_REMOVE_FORMAT, "", 0), RF_SUCCESS);
    assert_eq!(edit(ctx, ed, RF_TEXT_COMMAND_BOLD, "", 0), RF_SUCCESS);
    assert_eq!(markup(ctx, ed), "<p><strong>hello</strong></p>");

    // beforeinput cancels
    let mut calls = 0u32;
    assert_eq!(unsafe { rfSetBeforeInputCallback(ctx, ed, Some(no_paragraphs), &mut calls as *mut u32 as *mut c_void) }, RF_SUCCESS);
    assert_eq!(edit(ctx, ed, RF_TEXT_COMMAND_INSERT_PARAGRAPH, "", 0), RF_SUCCESS);
    assert_eq!(edit(ctx, ed, RF_TEXT_COMMAND_INSERT_TEXT, "!", 0), RF_SUCCESS);
    assert_eq!(markup(ctx, ed), "<p><strong>!</strong></p>", "the paragraph was canceled; the text replaced the selection");
    assert_eq!(calls, 2);
    assert_eq!(unsafe { rfSetBeforeInputCallback(ctx, ed, None, std::ptr::null_mut()) }, RF_SUCCESS);

    // errors say what to do
    assert_eq!(edit(ctx, root, RF_TEXT_COMMAND_BOLD, "", 0), RF_ERROR_INVALID_ARGUMENT);
    assert_eq!(edit(ctx, ed, 999, "", 0), RF_ERROR_INVALID_ARGUMENT);
    assert_eq!(edit(ctx, ed, RF_TEXT_COMMAND_HEADING, "", 9), RF_ERROR_INVALID_ARGUMENT);
    unsafe { rfDestroyContext(ctx) };
}
