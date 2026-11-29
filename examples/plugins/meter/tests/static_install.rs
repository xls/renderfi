//! The meter plugin linked into the app (the static way): the same code
//! the cdylib runs, installed with rfInstallPlugin. Its widget type, its
//! function (typed and through the registry) and its PGM decoder work,
//! and unloading takes them away.

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

fn s(t: &str) -> (*const c_char, usize) {
    (t.as_ptr() as *const c_char, t.len())
}

unsafe fn width(ctx: RfContext, id: &str) -> f32 {
    let (p, l) = s(id);
    let mut n = 0;
    assert_eq!(unsafe { rfGetNodeById(ctx, p, l, &mut n) }, RF_SUCCESS);
    let mut r = RfRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
    assert_eq!(unsafe { rfGetLayout(ctx, n, &mut r) }, RF_SUCCESS);
    r.width
}

// region: install-static
/// A Rust app links the plugin in: one call at start.
unsafe fn install_meter(ctx: RfContext) -> RfResult {
    unsafe { rfInstallPlugin(ctx, &rf_plugin_meter::PLUGIN.info()) }
}
// endregion

#[test]
fn the_meter_plugin_linked_into_the_app() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        assert_eq!(install_meter(ctx), RF_SUCCESS);

        let markup = r#"<box style="width: 200px; height: 40px; flex-direction: column"><plugin-meter id="m"/></box>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 200.0, 40.0), RF_SUCCESS);
        assert_eq!(width(ctx, "m"), 100.0, "the default width is 50%");

        // the function, through the registry (as a script host calls it)
        let (p, l) = s("rfMeterSetPeak");
        let mut fi: RfFunctionInfo = std::mem::zeroed();
        assert_eq!(rfFindFunction(ctx, p, l, &mut fi), RF_SUCCESS);
        assert_eq!(std::slice::from_raw_parts(fi.pParamTypes, fi.paramCount as usize), [RF_VALUE_TYPE_NODE, RF_VALUE_TYPE_FLOAT]);
        let (id, idl) = s("m");
        let mut node = 0;
        assert_eq!(rfGetNodeById(ctx, id, idl, &mut node), RF_SUCCESS);
        let mut args: [RfValue; 2] = std::mem::zeroed();
        (args[0].r#type, args[0].integer) = (RF_VALUE_TYPE_NODE, node as i64);
        (args[1].r#type, args[1].number[0]) = (RF_VALUE_TYPE_FLOAT, 0.25);
        let mut out: RfValue = std::mem::zeroed();
        assert_eq!(fi.call.unwrap()(ctx, args.as_ptr(), 2, &mut out), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 200.0, 40.0), RF_SUCCESS);
        assert_eq!(width(ctx, "m"), 50.0);
        // and typed: the app links it, so it calls it by its name
        assert_eq!(rf_plugin_meter::rfMeterSetPeak(ctx, node, 1.0), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 200.0, 40.0), RF_SUCCESS);
        assert_eq!(width(ctx, "m"), 200.0);

        // the PGM decoder
        let pgm = b"P5\n2 1\n255\n\x00\xff";
        let (n, nl) = s("gray");
        assert_eq!(rfLoadImage(ctx, n, nl, pgm.as_ptr(), pgm.len()), RF_SUCCESS);

        // unloading takes the decoder and the function away
        let (name, len) = s("meter");
        assert_eq!(rfUnloadPlugin(ctx, name, len), RF_SUCCESS);
        assert_eq!(rfLoadImage(ctx, n, nl, pgm.as_ptr(), pgm.len()), RF_ERROR_PARSE);
        assert_eq!(rfFindFunction(ctx, p, l, &mut fi), RF_EMPTY);
        rfDestroyContext(ctx);
    }
}
