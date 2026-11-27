//! The data grid from C: columns and rows by key, cells, events with the
//! row the app gave, sorting, the selection and paste.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

fn s(text: &str) -> (*const c_char, usize) {
    (text.as_ptr() as *const c_char, text.len())
}

fn null() -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_NULL, unit: RF_LENGTH_UNIT_PX, integer: 0, number: [0.0; 4], string: std::ptr::null(), stringLength: 0 }
}

fn text(t: &str) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_STRING, string: t.as_ptr() as *const c_char, stringLength: t.len(), ..null() }
}

fn number(n: f64) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_FLOAT, number: [n, 0.0, 0.0, 0.0], ..null() }
}

fn column(key: &'static str, title: &'static str, kind: RfGridColumnKind) -> RfGridColumn {
    let mut c: RfGridColumn = unsafe { std::mem::zeroed() };
    c.sType = RF_STRUCTURE_TYPE_GRID_COLUMN;
    (c.key, c.keyLength) = s(key);
    (c.title, c.titleLength) = s(title);
    c.kind = kind;
    c
}

unsafe fn cell(ctx: RfContext, grid: RfNode, row: u32, col: u32) -> RfValue {
    let mut v = null();
    assert_eq!(unsafe { rfDataGridGetCell(ctx, grid, row, col, &mut v) }, RF_SUCCESS);
    v
}

unsafe fn as_text(v: &RfValue) -> String {
    assert_eq!(v.r#type, RF_VALUE_TYPE_STRING);
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(v.string as *const u8, v.stringLength) }).into_owned()
}

#[test]
fn a_data_grid_from_c() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        assert_eq!(rfEnableWidgets(ctx), RF_SUCCESS);
        let markup = r#"<box><data-grid id="g" style="width: 400; height: 200"/><text id="x">x</text></box>"#;
        let mut root: RfNode = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        let node = |id: &str| {
            let mut n: RfNode = 0;
            let (p, l) = s(id);
            assert_eq!(rfGetNodeById(ctx, p, l, &mut n), RF_SUCCESS);
            n
        };
        let (grid, other) = (node("g"), node("x"));

        let mut size = column("size", "Size", RF_GRID_COLUMN_NUMBER);
        size.precision = 1;
        (size.suffix, size.suffixLength) = s(" kB");
        let columns = [column("name", "Name", RF_GRID_COLUMN_TEXT), size, column("done", "Done", RF_GRID_COLUMN_BOOL)];
        let f = |name: &'static str, value: RfValue| RfField { name: name.as_ptr() as *const c_char, nameLength: name.len(), value };
        let r0 = [f("name", text("zeta")), f("size", number(3.0))];
        let r1 = [f("name", text("alpha")), f("size", number(1.5)), f("done", RfValue { r#type: RF_VALUE_TYPE_BOOL, integer: 1, ..null() }), f("unknown", number(9.0))];
        let rows = [RfRow { key: "a".as_ptr() as *const c_char, keyLength: 1, pFields: r0.as_ptr(), fieldCount: 2 }, RfRow { key: "b".as_ptr() as *const c_char, keyLength: 1, pFields: r1.as_ptr(), fieldCount: 4 }];
        assert_eq!(rfDataGridSetData(ctx, other, columns.as_ptr(), 3, rows.as_ptr(), 2), RF_ERROR_INVALID_HANDLE, "not a grid");
        let mut bad = columns;
        bad[0].sType = RF_STRUCTURE_TYPE_ACTION;
        assert_eq!(rfDataGridSetData(ctx, grid, bad.as_ptr(), 3, rows.as_ptr(), 2), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfDataGridSetData(ctx, grid, columns.as_ptr(), 3, rows.as_ptr(), 2), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 200.0), RF_SUCCESS);

        assert_eq!(as_text(&cell(ctx, grid, 0, 0)), "zeta");
        assert_eq!(cell(ctx, grid, 1, 1).number[0], 1.5);
        assert_eq!(cell(ctx, grid, 0, 2).r#type, RF_VALUE_TYPE_NULL, "a missing field is empty");
        assert_eq!(cell(ctx, grid, 1, 2).integer, 1);
        let mut v = null();
        assert_eq!(rfDataGridGetCell(ctx, grid, 5, 0, &mut v), RF_ERROR_INVALID_ARGUMENT);

        // a cell set from code: a change event with the old and the new value
        let mut e: RfGridEvent = std::mem::zeroed();
        assert_eq!(rfDataGridNextEvent(ctx, grid, &mut e), RF_EMPTY);
        assert_eq!(rfDataGridSetCell(ctx, grid, 1, 0, &text("beta")), RF_SUCCESS);
        assert_eq!(rfDataGridSetCell(ctx, grid, 9, 0, &text("x")), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfDataGridNextEvent(ctx, grid, &mut e), RF_SUCCESS);
        assert_eq!((e.r#type, e.row, e.column, e.dataRow), (RF_GRID_EVENT_CHANGE, 1, 0, 1));
        assert_eq!((as_text(&e.value), as_text(&e.oldValue)), ("beta".to_string(), "alpha".to_string()));
        assert_eq!(rfDataGridNextEvent(ctx, grid, &mut e), RF_EMPTY);

        // sort by name with a click on its header: grid rows move, data rows stay
        assert_eq!(rfUpdate(ctx, 400.0, 200.0), RF_SUCCESS);
        let mut r: RfRect = std::mem::zeroed();
        assert_eq!(rfGetLayout(ctx, grid, &mut r), RF_SUCCESS);
        // the header row is 28 px high; the row headers about 36 px wide
        let click = |x: f32, y: f32| {
            let mut input: RfInputEvent = std::mem::zeroed();
            input.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
            (input.x, input.y) = (r.x + x, r.y + y);
            for t in [RF_INPUT_POINTER_MOVE, RF_INPUT_POINTER_DOWN, RF_INPUT_POINTER_UP] {
                input.r#type = t;
                assert_eq!(rfInput(ctx, &input), RF_SUCCESS);
            }
            assert_eq!(rfUpdate(ctx, 400.0, 200.0), RF_SUCCESS);
        };
        click(70.0, 10.0);
        let mut sorted = false;
        while rfDataGridNextEvent(ctx, grid, &mut e) == RF_SUCCESS {
            if e.r#type == RF_GRID_EVENT_SORT {
                assert_eq!((e.column, e.sortOrder), (0, RF_GRID_SORT_ASCENDING));
                sorted = true;
            }
        }
        assert!(sorted, "a click on the header sorts");
        assert_eq!(as_text(&cell(ctx, grid, 0, 0)), "beta");
        let mut data_row = 0;
        assert_eq!(rfDataGridGetDataRow(ctx, grid, 0, &mut data_row), RF_SUCCESS);
        assert_eq!(data_row, 1);
        assert_eq!(rfDataGridGetDataRow(ctx, grid, 7, &mut data_row), RF_ERROR_INVALID_ARGUMENT);

        // a click on the second row's first cell selects it; paste goes there
        click(70.0, 28.0 + 24.0 + 12.0);
        let (mut row, mut col, mut count) = (0, 0, 0u32);
        assert_eq!(rfDataGridGetSelection(ctx, grid, &mut row, &mut col, &mut count, std::ptr::null_mut()), RF_SUCCESS);
        assert_eq!((row, col, count), (1, 0, 1));
        let mut ranges = vec![RfGridRange { row0: 9, row1: 9, column0: 9, column1: 9 }; 1];
        assert_eq!(rfDataGridGetSelection(ctx, grid, std::ptr::null_mut(), std::ptr::null_mut(), &mut count, ranges.as_mut_ptr()), RF_SUCCESS);
        assert_eq!((ranges[0].row0, ranges[0].row1, ranges[0].column0, ranges[0].column1), (1, 1, 0, 0));
        while rfDataGridNextEvent(ctx, grid, &mut e) == RF_SUCCESS {}
        let (p, l) = s("gamma");
        assert_eq!(rfDataGridPaste(ctx, grid, p, l), RF_SUCCESS);
        assert_eq!(rfDataGridNextEvent(ctx, grid, &mut e), RF_SUCCESS);
        assert_eq!((e.r#type, e.row, e.dataRow), (RF_GRID_EVENT_CHANGE, 1, 0), "grid row 1 is the first row given (zeta)");
        assert_eq!(as_text(&e.value), "gamma");
        rfDestroyContext(ctx);
    }
}
