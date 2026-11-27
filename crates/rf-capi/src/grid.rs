//! The C API of the data grid (`rf_widgets::datagrid`): template columns.

use crate::generated::*;
use crate::{fail, guard, owner_ui, str_arg};
use renderfi::NodeId;
use rf_widgets::datagrid::{self, CellTemplate};
use std::ffi::c_char;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDataGridSetColumnTemplate(context: RfContext, grid: RfNode, column: u32, r#type: *const c_char, typeLength: usize, props: *const c_char, propsLength: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(ty), Some(list)) = (unsafe { str_arg(r#type, typeLength) }, unsafe { str_arg(props, propsLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        let template = match (r#type.is_null(), CellTemplate::parse(ty, list)) {
            (true, _) => None,
            (false, Ok(t)) => Some(t),
            (false, Err(e)) => return fail(RF_ERROR_PARSE, format!("rfDataGridSetColumnTemplate: {e}")),
        };
        if datagrid::set_column_template(ui, NodeId(grid), column as usize, template) { RF_SUCCESS } else { fail(RF_ERROR_INVALID_HANDLE, "not a data-grid node (rfEnableWidgets first)") }
    })
}
