//! Rich text editing in place for C (rfTextEdit, rfGetTextFormat, the
//! selection, the beforeinput callback): a thin layer over renderfi's
//! `Ui::text_edit` and friends (crates/renderfi/src/rich/).

use crate::generated::*;
use crate::{fail, guard, null_arg, owner_ui, str_arg};
use renderfi::{Align, BeforeInput, BlockKind, EditInputType, NodeId, TextCommand, TextEditInfo, TextPoint, Ui};
use std::ffi::{c_char, c_void};

fn command_from_c(c: RfTextCommand) -> Option<TextCommand> {
    use TextCommand::*;
    const ALL: [TextCommand; 35] = [
        InsertText, InsertParagraph, InsertLineBreak, DeleteBackward, DeleteForward, Bold, Italic, Underline, Strikethrough, Code, Link, RemoveFormat, Paragraph, Heading, Blockquote, BulletList, NumberedList, Indent, Outdent, AlignStart, AlignCenter, AlignEnd, AlignJustify, Undo, Redo, SelectAll, Copy, Cut, Paste, PastePlain, SetMarkup, TextColor, Highlight, FontSize, FontFamily,
    ];
    usize::try_from(c).ok().and_then(|i| ALL.get(i).copied())
}

fn not_editable(func: &str, node: RfNode) -> RfResult {
    if node == 0 {
        fail(RF_ERROR_INVALID_ARGUMENT, format!("{func}: node is 0 and no editable node (contenteditable) has the focus; pass the editable node"))
    } else {
        fail(RF_ERROR_INVALID_ARGUMENT, format!("{func}: node {node} is not editable and not inside an editable node; give it contenteditable=\"true\""))
    }
}

fn selection_to_c(ui: &Ui, node: Option<NodeId>) -> Option<RfTextSelection> {
    let s = ui.editable_selection(node)?;
    Some(RfTextSelection {
        sType: RF_STRUCTURE_TYPE_TEXT_SELECTION,
        pNext: std::ptr::null(),
        editable: s.editable.0,
        anchorNode: s.anchor.node.0,
        anchorOffset: s.anchor.offset as u32,
        focusNode: s.focus.node.0,
        focusOffset: s.focus.offset as u32,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTextEdit(context: RfContext, pInfo: *const RfTextEditInfo) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_TEXT_EDIT_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfTextEdit: sType is not RF_STRUCTURE_TYPE_TEXT_EDIT_INFO");
        }
        let Some(command) = command_from_c(info.command) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfTextEdit: command {} is not an RfTextCommand (0 to 34)", info.command));
        };
        let text = if info.pText.is_null() {
            ""
        } else {
            match unsafe { str_arg(info.pText, info.pTextLength) } {
                Some(t) => t,
                None => return fail(RF_ERROR_INVALID_ARGUMENT, "rfTextEdit: pText is not UTF-8"),
            }
        };
        if command == TextCommand::Heading && !(1..=6).contains(&info.level) {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfTextEdit: RF_TEXT_COMMAND_HEADING needs level 1 to 6, not {}", info.level));
        }
        let node = (info.node != 0).then_some(NodeId(info.node));
        match ui.text_edit(&TextEditInfo { node, command, text, level: info.level }) {
            Some(actions) => {
                unsafe { (*c.actions.get()).0.extend(actions) };
                RF_SUCCESS
            }
            None => not_editable("rfTextEdit", info.node),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetTextFormat(context: RfContext, node: RfNode, pFormat: *mut RfTextFormat) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pFormat.as_mut() }) else { return null_arg("pFormat") };
        let Some(f) = ui.text_format((node != 0).then_some(NodeId(node))) else { return not_editable("rfGetTextFormat", node) };
        let m = &f.marks;
        let mut marks = 0;
        for (on, bit) in [
            (m.bold, RF_TEXT_MARK_BOLD_BIT),
            (m.italic, RF_TEXT_MARK_ITALIC_BIT),
            (m.underline, RF_TEXT_MARK_UNDERLINE_BIT),
            (m.strike, RF_TEXT_MARK_STRIKETHROUGH_BIT),
            (m.code, RF_TEXT_MARK_CODE_BIT),
            (m.link.is_some(), RF_TEXT_MARK_LINK_BIT),
            (m.color.is_some(), RF_TEXT_MARK_COLOR_BIT),
            (m.background.is_some(), RF_TEXT_MARK_HIGHLIGHT_BIT),
            (m.font_size.is_some(), RF_TEXT_MARK_FONT_SIZE_BIT),
            (m.font_family.is_some(), RF_TEXT_MARK_FONT_FAMILY_BIT),
        ] {
            if on {
                marks |= bit;
            }
        }
        let mut mixed = 0;
        for (on, bit) in [(f.mixed.color, RF_TEXT_MARK_COLOR_BIT), (f.mixed.background, RF_TEXT_MARK_HIGHLIGHT_BIT), (f.mixed.font_size, RF_TEXT_MARK_FONT_SIZE_BIT), (f.mixed.font_family, RF_TEXT_MARK_FONT_FAMILY_BIT)] {
            if on {
                mixed |= bit;
            }
        }
        let (block, level) = match f.block {
            BlockKind::Paragraph => (RF_TEXT_BLOCK_PARAGRAPH, 0),
            BlockKind::Heading(n) => (RF_TEXT_BLOCK_HEADING, n as u32),
            BlockKind::Quote => (RF_TEXT_BLOCK_QUOTE, 0),
            BlockKind::Bullet => (RF_TEXT_BLOCK_BULLET_ITEM, 0),
            BlockKind::Numbered => (RF_TEXT_BLOCK_NUMBERED_ITEM, 0),
        };
        let align = match f.align {
            Align::Start => RF_TEXT_ALIGN_START,
            Align::Center => RF_TEXT_ALIGN_CENTER,
            Align::End => RF_TEXT_ALIGN_END,
            Align::Justify => RF_TEXT_ALIGN_JUSTIFY,
        };
        *out = RfTextFormat {
            sType: RF_STRUCTURE_TYPE_TEXT_FORMAT,
            pNext: std::ptr::null(),
            marks,
            mixed,
            color: m.color.unwrap_or(0),
            highlight: m.background.unwrap_or(0),
            fontSize: m.font_size.map_or(0.0, |s| s as f32 / 100.0),
            block,
            level,
            indent: f.indent as u32,
            align,
            canUndo: f.can_undo as RfBool32,
            canRedo: f.can_redo as RfBool32,
        };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetTextSelection(context: RfContext, node: RfNode, pSelection: *mut RfTextSelection) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pSelection.as_mut() }) else { return null_arg("pSelection") };
        let node = (node != 0).then_some(NodeId(node));
        match selection_to_c(ui, node) {
            Some(s) => {
                *out = s;
                RF_SUCCESS
            }
            None => RF_EMPTY,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetTextSelection(context: RfContext, pSelection: *const RfTextSelection) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(s) = (unsafe { pSelection.as_ref() }) else { return null_arg("pSelection") };
        if s.sType != RF_STRUCTURE_TYPE_TEXT_SELECTION {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetTextSelection: sType is not RF_STRUCTURE_TYPE_TEXT_SELECTION");
        }
        let anchor = TextPoint { node: NodeId(s.anchorNode), offset: s.anchorOffset as usize };
        let focus = TextPoint { node: NodeId(s.focusNode), offset: s.focusOffset as usize };
        if !ui.select_in_editable(NodeId(s.editable), anchor, focus) {
            return fail(
                RF_ERROR_INVALID_ARGUMENT,
                format!("rfSetTextSelection: node {} is not editable, or nodes {} and {} are not text nodes of its blocks (rfGetTextSelection gives such nodes)", s.editable, s.anchorNode, s.focusNode),
            );
        }
        RF_SUCCESS
    })
}

/// A C callback with its user data, as a Rust closure.
struct CallbackData(RfBeforeInputFn, usize);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetBeforeInputCallback(context: RfContext, node: RfNode, callback: RfBeforeInputFn, userData: *mut c_void) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let f: Option<renderfi::BeforeInputFn> = callback.map(|_| {
            let data = CallbackData(callback, userData as usize);
            Box::new(move |b: &BeforeInput| {
                let Some(f) = data.0 else { return true };
                let point = |p: TextPoint| (p.node.0, p.offset as u32);
                let (a, z) = (point(b.target.0), point(b.target.1));
                let info = RfBeforeInput {
                    sType: RF_STRUCTURE_TYPE_BEFORE_INPUT,
                    pNext: std::ptr::null(),
                    editable: b.editable.0,
                    inputType: input_type_to_c(b.input_type),
                    pData: b.data.map_or(std::ptr::null(), |d| d.as_ptr() as *const c_char),
                    pDataLength: b.data.map_or(0, str::len),
                    target: RfTextSelection { sType: RF_STRUCTURE_TYPE_TEXT_SELECTION, pNext: std::ptr::null(), editable: b.editable.0, anchorNode: a.0, anchorOffset: a.1, focusNode: z.0, focusOffset: z.1 },
                };
                (unsafe { f(data.1 as *mut c_void, &info) }) != 0
            }) as renderfi::BeforeInputFn
        });
        if !ui.set_before_input(NodeId(node), f) {
            return not_editable("rfSetBeforeInputCallback", node);
        }
        RF_SUCCESS
    })
}

fn input_type_to_c(t: EditInputType) -> RfEditInputType {
    t.index() as RfEditInputType
}
