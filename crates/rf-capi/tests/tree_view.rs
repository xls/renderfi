//! The tree-view from C: a model built with rfTreeAddItem and rfTreeSetItem,
//! the selection, the event of the last action, moves and sorting.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

unsafe fn set(ctx: RfContext, tree: RfNode, item: u32, name: &str, v: RfValue) -> RfResult {
    unsafe { rfTreeSetItem(ctx, tree, item, name.as_ptr() as *const c_char, name.len(), &v) }
}

fn int(i: i64, ty: RfValueType) -> RfValue {
    RfValue { r#type: ty, unit: RF_LENGTH_UNIT_PX, integer: i, number: [0.0; 4], string: std::ptr::null(), stringLength: 0 }
}

#[test]
fn a_tree_model_from_c() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        assert_eq!(rfEnableWidgets(ctx), RF_SUCCESS);
        let markup = r#"<box><tree-view id="t" style="width: 300; height: 200"/><text id="x">x</text></box>"#;
        let mut root: RfNode = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        let node = |id: &str| {
            let mut n: RfNode = 0;
            assert_eq!(rfGetNodeById(ctx, id.as_ptr() as *const c_char, id.len(), &mut n), RF_SUCCESS);
            n
        };
        let (tree, text) = (node("t"), node("x"));
        assert_eq!(rfTreeClear(ctx, tree, 1), RF_SUCCESS);
        assert_eq!(rfTreeClear(ctx, text, 0), RF_ERROR_INVALID_HANDLE, "not a tree-view");
        let add = |parent: u32, label: &str| {
            let mut id = 0;
            assert_eq!(rfTreeAddItem(ctx, tree, parent, label.as_ptr() as *const c_char, label.len(), &mut id), RF_SUCCESS);
            id
        };
        let scene = add(u32::MAX, "Scene");
        let cube = add(scene, "Cube");
        let light = add(scene, "Light");
        assert_eq!(rfTreeAddItem(ctx, tree, 999, "x".as_ptr() as *const c_char, 1, &mut 0), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(set(ctx, tree, scene, "expanded", int(1, RF_VALUE_TYPE_BOOL)), RF_SUCCESS);
        assert_eq!(set(ctx, tree, light, "selected", int(1, RF_VALUE_TYPE_BOOL)), RF_SUCCESS);
        assert_eq!(set(ctx, tree, cube, "selected", int(1, RF_VALUE_TYPE_BOOL)), RF_SUCCESS);
        assert_eq!(set(ctx, tree, cube, "toggle0", int(1, RF_VALUE_TYPE_BOOL)), RF_SUCCESS);
        let size = "12 kB";
        let v = RfValue { r#type: RF_VALUE_TYPE_STRING, string: size.as_ptr() as *const c_char, stringLength: size.len(), ..int(0, RF_VALUE_TYPE_STRING) };
        assert_eq!(set(ctx, tree, cube, "size", v), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        // the selection in tree order, by the two-call idiom
        let mut count = 0u32;
        assert_eq!(rfTreeGetSelection(ctx, tree, &mut count, std::ptr::null_mut()), RF_SUCCESS);
        let mut items = vec![0u32; count as usize];
        assert_eq!(rfTreeGetSelection(ctx, tree, &mut count, items.as_mut_ptr()), RF_SUCCESS);
        assert_eq!(items, [cube, light]);
        // no action yet: no event, and no move to apply
        let mut e = RfTreeEvent { r#type: RF_TREE_EVENT_SELECT, item: 0, target: 0, position: RF_TREE_DROP_INTO, index: 0, on: 0 };
        assert_eq!(rfTreeGetEvent(ctx, tree, &mut e), RF_SUCCESS);
        assert_eq!((e.r#type, e.item), (RF_TREE_EVENT_NONE, u32::MAX));
        assert_eq!(rfTreeApplyMove(ctx, tree), RF_ERROR_INVALID_ARGUMENT);
        // sort by a number field, both ways: the selection follows the order
        assert_eq!(set(ctx, tree, cube, "bytes", int(5000, RF_VALUE_TYPE_INT)), RF_SUCCESS);
        assert_eq!(set(ctx, tree, light, "bytes", int(200, RF_VALUE_TYPE_INT)), RF_SUCCESS);
        let selection = || {
            let mut items = [0u32; 2];
            let mut count = 2u32;
            assert_eq!(rfTreeGetSelection(ctx, tree, &mut count, items.as_mut_ptr()), RF_SUCCESS);
            items
        };
        let key = "bytes";
        assert_eq!(rfTreeSetSort(ctx, tree, key.as_ptr() as *const c_char, key.len(), 0, 1), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        assert_eq!(selection(), [light, cube]);
        assert_eq!(rfTreeSetSort(ctx, tree, key.as_ptr() as *const c_char, key.len(), 1, 1), RF_SUCCESS);
        assert_eq!(selection(), [cube, light]);
        assert_eq!(rfTreeSetSort(ctx, tree, std::ptr::null(), 0, 0, 0), RF_SUCCESS, "no key: no order");
        assert_eq!(rfTreeSetSort(ctx, text, key.as_ptr() as *const c_char, key.len(), 0, 0), RF_ERROR_INVALID_HANDLE);
        assert_eq!(rfTreeRemoveItem(ctx, tree, light), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        assert_eq!(rfTreeGetSelection(ctx, tree, &mut count, std::ptr::null_mut()), RF_SUCCESS);
        assert_eq!(count, 1);
        rfDestroyContext(ctx);
    }
}
