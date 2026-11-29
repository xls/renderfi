//! Virtual lists through the C API: the rows in view (rfGetVirtualRange),
//! going to a row that has no nodes yet with the focus (rfScrollToIndex)
//! and the end-reached and range actions.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

fn int(i: i64) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_INT, unit: 0, integer: i, number: [0.0; 4], string: std::ptr::null(), stringLength: 0 }
}

#[test]
fn a_virtual_list_from_c() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        let markup = r#"<box><box style="flex-direction: column; width: 200; height: 300; overflow: scroll">
            <repeat id="list" each={rows} virtual estimate-size="30" on-end-reached="more" on-range="seen">
              <box class="row" focusable height={item.h}/>
            </repeat></box></box>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        // 10 000 rows of 20 to 79 px
        let keys: Vec<String> = (0..10_000).map(|i| format!("r{i}")).collect();
        let fields: Vec<[RfField; 1]> = (0..10_000).map(|i| [RfField { name: c"h".as_ptr(), nameLength: 1, value: int(20 + (i * 37 % 60)) }]).collect();
        let rows: Vec<RfRow> = keys.iter().zip(&fields).map(|(k, f)| RfRow { key: k.as_ptr() as *const c_char, keyLength: k.len(), pFields: f.as_ptr(), fieldCount: 1 }).collect();
        let mut w: RfSignalWrite = std::mem::zeroed();
        (w.sType, w.op, w.path, w.pathLength) = (RF_STRUCTURE_TYPE_SIGNAL_WRITE, RF_SIGNAL_OP_SET_LIST, c"rows".as_ptr(), 4);
        (w.pRows, w.rowCount) = (rows.as_ptr(), rows.len() as u32);
        assert_eq!(rfWriteSignals(ctx, &w, 1), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 400.0), RF_SUCCESS);
        let mut list = 0;
        assert_eq!(rfGetNodeById(ctx, c"list".as_ptr(), 4, &mut list), RF_SUCCESS);
        let mut r: RfVirtualRange = std::mem::zeroed();
        assert_eq!(rfGetVirtualRange(ctx, list, &mut r), RF_SUCCESS);
        assert_eq!(r.sType, RF_STRUCTURE_TYPE_VIRTUAL_RANGE);
        assert_eq!((r.count, r.first), (10_000, 0));
        assert!(r.builtLast - r.builtFirst < 40 && r.totalSize > 200_000.0, "{}..{} of {}", r.builtFirst, r.builtLast, r.totalSize);
        assert_eq!(rfGetVirtualRange(ctx, root, &mut r), RF_EMPTY, "not a virtual repeat");
        // go to the last row, with the focus
        let info = RfScrollToIndexInfo { sType: RF_STRUCTURE_TYPE_SCROLL_TO_INDEX_INFO, pNext: std::ptr::null(), align: RF_SCROLL_ALIGN_END, behavior: RF_SCROLL_BEHAVIOR_INSTANT, focus: 1 };
        assert_eq!(rfScrollToIndex(ctx, list, 9_999, &info), RF_SUCCESS);
        assert_eq!(rfScrollToIndex(ctx, list, 10_000, &info), RF_ERROR_INVALID_ARGUMENT, "past the last row");
        assert_eq!(rfScrollToIndex(ctx, root, 0, &info), RF_ERROR_INVALID_ARGUMENT, "not a virtual repeat");
        let bad = RfScrollToIndexInfo { sType: 0, ..info };
        assert_eq!(rfScrollToIndex(ctx, list, 0, &bad), RF_ERROR_INVALID_ARGUMENT);
        for _ in 0..4 {
            rfUpdate(ctx, 400.0, 400.0);
        }
        assert_eq!(rfGetVirtualRange(ctx, list, &mut r), RF_SUCCESS);
        assert_eq!(r.last, 10_000);
        let mut focused = 0;
        assert_eq!(rfQuerySelector(ctx, 0, c".row:focus".as_ptr(), 10, &mut focused), RF_SUCCESS);
        assert_ne!(focused, 0, "the last row has the focus");
        // the actions: the range and the end
        let mut a: RfAction = std::mem::zeroed();
        let mut events = Vec::new();
        while rfNextAction(ctx, &mut a) == RF_SUCCESS {
            events.push((a.event, a.payload.r#type, a.payload.integer));
        }
        assert!(events.contains(&(RF_ACTION_END_REACHED, RF_VALUE_TYPE_INT, 10_000)), "{events:?}");
        assert!(events.iter().any(|e| e.0 == RF_ACTION_RANGE), "{events:?}");
        rfDestroyContext(ctx);
    }
}
