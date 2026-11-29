//! Math for C (rfEnableMath, rfMathEdit, rfMathGetEditState): a thin layer
//! over rf-math's `math` node and its equation editor (crates/rf-math).

use crate::generated::*;
use crate::{fail, guard, null_arg, owner_ui, str_arg};
use renderfi::{EditCommand, NodeId, Ui};
use rf_math::edit::{Command, Structure};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfEnableMath(context: RfContext) -> RfResult {
    guard(|| match unsafe { owner_ui(context) } {
        Ok((_, ui)) => match rf_math::register(ui) {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(RF_ERROR_INVALID_ARGUMENT, e.to_string()),
        },
        Err(r) => r,
    })
}

/// The node, or the focused node for 0.
fn target(ui: &Ui, node: RfNode) -> Option<NodeId> {
    if node == 0 { ui.focused() } else { Some(NodeId(node)) }
}

fn not_editable(func: &str, node: RfNode) -> RfResult {
    if node == 0 {
        fail(RF_ERROR_INVALID_ARGUMENT, format!("{func}: node is 0 and no editable formula has the focus; pass the math node"))
    } else {
        fail(RF_ERROR_INVALID_ARGUMENT, format!("{func}: node {node} is not a math node with editable=\"true\" (call rfEnableMath first)"))
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfMathEdit(context: RfContext, node: RfNode, pInfo: *const RfMathEditInfo) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_MATH_EDIT_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfMathEdit: sType is not RF_STRUCTURE_TYPE_MATH_EDIT_INFO");
        }
        let text = if info.pText.is_null() {
            ""
        } else {
            match unsafe { str_arg(info.pText, info.pTextLength) } {
                Some(t) => t,
                None => return fail(RF_ERROR_INVALID_ARGUMENT, "rfMathEdit: pText is not UTF-8"),
            }
        };
        let command = match info.command {
            RF_MATH_COMMAND_INSERT_TEXT => Command::InsertText(text.into()),
            RF_MATH_COMMAND_INSERT_SYMBOL => Command::InsertSymbol(text.into()),
            RF_MATH_COMMAND_INSERT_TEX => Command::InsertTex(text.into()),
            RF_MATH_COMMAND_SET_MATHML => Command::SetMathml(text.into()),
            RF_MATH_COMMAND_FRACTION => Command::Fraction,
            RF_MATH_COMMAND_SQUARE_ROOT => Command::SquareRoot,
            RF_MATH_COMMAND_ROOT => Command::Root,
            RF_MATH_COMMAND_SUPERSCRIPT => Command::Superscript,
            RF_MATH_COMMAND_SUBSCRIPT => Command::Subscript,
            RF_MATH_COMMAND_PARENTHESES => Command::Parentheses,
            RF_MATH_COMMAND_MATRIX => {
                if !(1..=50).contains(&info.rows) || !(1..=50).contains(&info.columns) {
                    return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfMathEdit: RF_MATH_COMMAND_MATRIX needs rows and columns from 1 to 50, not {} x {}", info.rows, info.columns));
                }
                Command::Matrix { rows: info.rows as usize, cols: info.columns as usize }
            }
            RF_MATH_COMMAND_ADD_ROW => Command::AddRow,
            RF_MATH_COMMAND_ADD_COLUMN => Command::AddColumn,
            RF_MATH_COMMAND_REMOVE_ROW => Command::RemoveRow,
            RF_MATH_COMMAND_REMOVE_COLUMN => Command::RemoveColumn,
            RF_MATH_COMMAND_DELETE_BACKWARD => Command::DeleteBackward,
            RF_MATH_COMMAND_DELETE_FORWARD => Command::DeleteForward,
            RF_MATH_COMMAND_SELECT_ALL => Command::SelectAll,
            RF_MATH_COMMAND_UNDO => Command::Undo,
            RF_MATH_COMMAND_REDO => Command::Redo,
            RF_MATH_COMMAND_COPY | RF_MATH_COMMAND_CUT | RF_MATH_COMMAND_PASTE => {
                let cmd = match info.command {
                    RF_MATH_COMMAND_COPY => EditCommand::Copy,
                    RF_MATH_COMMAND_CUT => EditCommand::Cut,
                    _ => EditCommand::Paste,
                };
                let Some(n) = target(ui, node) else { return not_editable("rfMathEdit", node) };
                let Some(done) = rf_math::clipboard(ui, n, cmd) else { return not_editable("rfMathEdit", node) };
                unsafe { (*c.actions.get()).0.extend(ui.take_actions()) };
                return if done { RF_SUCCESS } else { RF_EMPTY };
            }
            other => return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfMathEdit: command {other} is not an RfMathCommand (0 to 22)")),
        };
        let Some(n) = target(ui, node) else { return not_editable("rfMathEdit", node) };
        let Some(changed) = rf_math::edit(ui, n, &command) else { return not_editable("rfMathEdit", node) };
        unsafe { (*c.actions.get()).0.extend(ui.take_actions()) };
        if changed { RF_SUCCESS } else { RF_EMPTY }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfMathGetEditState(context: RfContext, node: RfNode, pState: *mut RfMathEditState) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pState.as_mut() }) else { return null_arg("pState") };
        let Some(n) = target(ui, node) else { return not_editable("rfMathGetEditState", node) };
        let Some(st) = rf_math::edit_state(ui, n) else { return not_editable("rfMathGetEditState", node) };
        let structure = match st.structure {
            Structure::Formula => RF_MATH_STRUCTURE_FORMULA,
            Structure::Fraction => RF_MATH_STRUCTURE_FRACTION,
            Structure::Root => RF_MATH_STRUCTURE_ROOT,
            Structure::Script => RF_MATH_STRUCTURE_SCRIPT,
            Structure::Limits => RF_MATH_STRUCTURE_LIMITS,
            Structure::Matrix => RF_MATH_STRUCTURE_MATRIX,
            Structure::Fence => RF_MATH_STRUCTURE_FENCE,
            Structure::Group => RF_MATH_STRUCTURE_GROUP,
        };
        *out = RfMathEditState {
            sType: RF_STRUCTURE_TYPE_MATH_EDIT_STATE,
            pNext: std::ptr::null(),
            canUndo: st.can_undo as RfBool32,
            canRedo: st.can_redo as RfBool32,
            hasSelection: st.has_selection as RfBool32,
            empty: st.empty as RfBool32,
            structure,
            depth: st.depth as u32,
            rows: st.rows as u32,
            columns: st.cols as u32,
            row: st.row as u32,
            column: st.col as u32,
        };
        RF_SUCCESS
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;
    use std::ffi::c_char;

    fn edit(ctx: RfContext, node: RfNode, command: RfMathCommand, text: &str) -> RfResult {
        let info = RfMathEditInfo { sType: RF_STRUCTURE_TYPE_MATH_EDIT_INFO, pNext: std::ptr::null(), command, pText: text.as_ptr() as *const c_char, pTextLength: text.len(), rows: 2, columns: 3 };
        unsafe { rfMathEdit(ctx, node, &info) }
    }

    #[test]
    fn an_editable_formula_from_c() {
        unsafe {
            let info = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
            let mut ctx: RfContext = std::ptr::null_mut();
            assert_eq!(rfCreateContext(&info, &mut ctx), RF_SUCCESS);
            assert_eq!(rfEnableMath(ctx), RF_SUCCESS);
            assert_eq!(rfEnableMath(ctx), RF_SUCCESS, "a second call does nothing");
            let src = r#"<box><math id="m" editable="true" on-input="typed"/><math id="plain" tex="x"/></box>"#;
            let mut root = 0;
            assert_eq!(rfLoadMarkup(ctx, src.as_ptr() as *const c_char, src.len(), &mut root), RF_SUCCESS);
            assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
            assert_eq!(rfUpdate(ctx, 400.0, 200.0), RF_SUCCESS);
            let (m, plain) = {
                let ui = owner_ui(ctx).unwrap().1;
                (ui.find("m").unwrap().0, ui.find("plain").unwrap().0)
            };
            assert_eq!(edit(ctx, m, RF_MATH_COMMAND_INSERT_TEXT, "x^2"), RF_SUCCESS);
            assert_eq!(edit(ctx, m, RF_MATH_COMMAND_MATRIX, ""), RF_SUCCESS);
            let mut st: RfMathEditState = std::mem::zeroed();
            assert_eq!(rfMathGetEditState(ctx, m, &mut st), RF_SUCCESS);
            assert_eq!((st.structure, st.rows, st.columns, st.canUndo), (RF_MATH_STRUCTURE_MATRIX, 2, 3, 1));
            // the matrix, the 2, the ^ (a template is a step of its own), the x
            for _ in 0..4 {
                assert_eq!(edit(ctx, m, RF_MATH_COMMAND_UNDO, ""), RF_SUCCESS);
            }
            assert_eq!(edit(ctx, m, RF_MATH_COMMAND_UNDO, ""), RF_EMPTY, "nothing more to undo");
            // the content is written back as MathML, and on-input sent
            assert_eq!(edit(ctx, m, RF_MATH_COMMAND_INSERT_SYMBOL, "alpha"), RF_SUCCESS);
            assert_eq!(rfUpdate(ctx, 400.0, 200.0), RF_SUCCESS);
            {
                let ui = owner_ui(ctx).unwrap().1;
                let text = ui.get(NodeId(m), "text").unwrap();
                assert!(text.as_str().is_some_and(|t| t.contains("<mi>α</mi>")), "{text:?}");
            }
            let mut action: RfAction = std::mem::zeroed();
            let mut names = Vec::new();
            while rfNextAction(ctx, &mut action) == RF_SUCCESS {
                names.push(std::str::from_utf8(std::slice::from_raw_parts(action.name as *const u8, action.nameLength)).unwrap().to_string());
            }
            assert!(names.iter().any(|n| n == "typed"), "{names:?}");
            // not editable, a wrong command
            assert_eq!(edit(ctx, plain, RF_MATH_COMMAND_UNDO, ""), RF_ERROR_INVALID_ARGUMENT);
            assert_eq!(edit(ctx, m, 99, ""), RF_ERROR_INVALID_ARGUMENT);
            assert_eq!(rfMathGetEditState(ctx, plain, &mut st), RF_ERROR_INVALID_ARGUMENT);
            rfDestroyContext(ctx);
        }
    }
}
