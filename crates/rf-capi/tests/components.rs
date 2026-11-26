//! Markup components through the C API: define them from a string, use
//! them in markup, set and read their props as properties, list them.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

const CARD: &str = r#"<component name="card" props="title count:int=0" actions="visit">
  <text class="title">{title} ({count})</text>
  <slot/>
</component>"#;

unsafe fn text_of(ctx: RfContext, node: RfNode) -> String {
    let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
    assert_eq!(unsafe { rfGetText(ctx, node, &mut p, &mut n) }, RF_SUCCESS);
    String::from_utf8(unsafe { std::slice::from_raw_parts(p as *const u8, n) }.to_vec()).unwrap()
}

fn string(s: &str) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_STRING, unit: 0, integer: 0, number: [0.0; 4], string: s.as_ptr() as *const c_char, stringLength: s.len() }
}

#[test]
fn components_from_c() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        assert_eq!(rfLoadComponents(ctx, CARD.as_ptr() as *const c_char, CARD.len()), RF_SUCCESS);
        let bad = "<component name='x' props='a:vector'/>";
        assert_eq!(rfLoadComponents(ctx, bad.as_ptr() as *const c_char, bad.len()), RF_ERROR_PARSE);

        // listed, and reflected like any type
        let mut n = 0u32;
        assert_eq!(rfEnumerateComponents(ctx, &mut n, std::ptr::null_mut()), RF_SUCCESS);
        assert_eq!(n, 1);
        let mut ty: RfTypeId = 0;
        assert_eq!(rfEnumerateComponents(ctx, &mut n, &mut ty), RF_SUCCESS);
        let mut info: RfTypeInfo = std::mem::zeroed();
        info.sType = RF_STRUCTURE_TYPE_TYPE_INFO;
        assert_eq!(rfGetTypeInfo(ctx, ty, &mut info), RF_SUCCESS);
        assert_eq!(info.name, rfIntern(ctx, "card".as_ptr() as *const c_char, 4));
        assert!(info.eventCount >= 1);

        let markup = r#"<box><card id="c" title="Mars" count="3"><text id="mine">kept</text></card></box>"#;
        let mut root: RfNode = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        let sel = "card .title";
        let mut title: RfNode = 0;
        assert_eq!(rfQuerySelector(ctx, root, sel.as_ptr() as *const c_char, sel.len(), &mut title), RF_SUCCESS);
        assert_eq!(text_of(ctx, title), "Mars (3)");

        // a prop is a property: set it, the bound text follows
        let id = "c";
        let mut card: RfNode = 0;
        assert_eq!(rfGetNodeById(ctx, id.as_ptr() as *const c_char, id.len(), &mut card), RF_SUCCESS);
        let prop = rfIntern(ctx, "title".as_ptr() as *const c_char, 5);
        assert_eq!(rfSetProperty(ctx, card, prop, &string("Venus")), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 300.0, 200.0), RF_SUCCESS);
        assert_eq!(text_of(ctx, title), "Venus (3)");
        let mut v: RfValue = std::mem::zeroed();
        assert_eq!(rfGetProperty(ctx, card, prop, &mut v), RF_SUCCESS);
        assert_eq!(std::slice::from_raw_parts(v.string as *const u8, v.stringLength), b"Venus");
        rfDestroyContext(ctx);
    }
}
