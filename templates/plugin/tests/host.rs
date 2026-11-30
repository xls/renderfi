//! A host for the plugin, as an app does it: linked in (static), and
//! loaded from a folder (dynamic) with a hot reload. Headless.
//!
//!   cargo test --release

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;
use std::path::PathBuf;

fn s(t: &str) -> (*const c_char, usize) {
    (t.as_ptr() as *const c_char, t.len())
}

fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

/// Load markup with a chip, set its count through the function registry
/// (as a script host or an app without the plugin's header does), and
/// return its width before and after the app's CSS changed its padding.
fn use_the_chip(ctx: RfContext) -> (f32, f32) {
    unsafe {
        let markup = r#"<box style="width: 200px; height: 40px; align-items: flex-start"><tag-chip id="c" text="new"/></box>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        let (id, idl) = s("c");
        let mut chip = 0;
        assert_eq!(rfGetNodeById(ctx, id, idl, &mut chip), RF_SUCCESS);

        let (name, len) = s("rfTagsSetCount");
        let mut f: RfFunctionInfo = std::mem::zeroed();
        assert_eq!(rfFindFunction(ctx, name, len, &mut f), RF_SUCCESS);
        let mut args: [RfValue; 2] = std::mem::zeroed();
        (args[0].r#type, args[0].integer) = (RF_VALUE_TYPE_NODE, chip as i64);
        (args[1].r#type, args[1].integer) = (RF_VALUE_TYPE_INT, 12);
        let mut out: RfValue = std::mem::zeroed();
        assert_eq!(f.call.unwrap()(ctx, args.as_ptr(), 2, &mut out), RF_SUCCESS);
        let (mut text, mut text_len) = (std::ptr::null(), 0);
        assert_eq!(rfGetText(ctx, chip, &mut text, &mut text_len), RF_SUCCESS);
        assert_eq!(std::slice::from_raw_parts(text as *const u8, text_len), b"12");

        let mut r = RfRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
        assert_eq!(rfUpdate(ctx, 200.0, 40.0), RF_SUCCESS);
        assert_eq!(rfGetLayout(ctx, chip, &mut r), RF_SUCCESS);
        let before = r.width;
        // the app's CSS wins over the plugin's defaults
        let (sheet, sheet_len) = s("app");
        let (css, css_len) = s("tag-chip { padding: 2px 20px }");
        assert_eq!(rfSetStylesheet(ctx, sheet, sheet_len, css, css_len), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 200.0, 40.0), RF_SUCCESS);
        assert_eq!(rfGetLayout(ctx, chip, &mut r), RF_SUCCESS);
        (before, r.width)
    }
}

// region: static
/// A Rust app links the plugin in: one call at start.
#[test]
fn linked_into_the_app() {
    let ctx = context();
    assert_eq!(unsafe { rfInstallPlugin(ctx, &rf_plugin_tags::PLUGIN.info()) }, RF_SUCCESS);
    let (before, after) = use_the_chip(ctx);
    assert_eq!(after - before, 24.0, "the padding of the app's CSS");
    unsafe { rfDestroyContext(ctx) };
}
// endregion

/// The cdylib that `cargo test` built: next to the test program (in
/// `deps`), or one folder up after a `cargo build`.
fn library() -> PathBuf {
    let deps = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let file = if cfg!(windows) {
        "rf_plugin_tags.dll"
    } else if cfg!(target_os = "macos") {
        "librf_plugin_tags.dylib"
    } else {
        "librf_plugin_tags.so"
    };
    [deps.join(file), deps.parent().unwrap().join(file)].into_iter().find(|p| p.is_file()).expect("the cdylib is built")
}

// region: dynamic
/// An app loads the plugins of a folder: each `*.rfplugin` with its
/// library. A hot reload runs the new build; an unload takes it all away.
#[test]
fn loaded_from_a_folder() {
    // the folder: the library next to its manifest
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("out/plugins/tags");
    std::fs::create_dir_all(&folder).unwrap();
    let lib = library();
    std::fs::copy(&lib, folder.join(lib.file_name().unwrap())).unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/tags.rfplugin"), folder.join("tags.rfplugin")).unwrap();

    let ctx = context();
    let path = folder.parent().unwrap().to_str().unwrap();
    let mut load: RfPluginLoadInfo = unsafe { std::mem::zeroed() };
    load.sType = RF_STRUCTURE_TYPE_PLUGIN_LOAD_INFO;
    (load.path, load.pathLength) = s(path);
    load.flags = RF_PLUGIN_LOAD_COPY_BIT; // a copy is loaded: the file can be built again
    let mut loaded = 0;
    assert_eq!(unsafe { rfLoadPlugins(ctx, &load, &mut loaded) }, RF_SUCCESS);
    assert_eq!(loaded, 1);
    let (before, after) = use_the_chip(ctx);
    assert_eq!(after - before, 24.0);

    let (name, len) = s("tags");
    assert_eq!(unsafe { rfReloadPlugin(ctx, name, len) }, RF_SUCCESS, "a hot reload");
    let (id, idl) = s("c");
    let mut chip = 0;
    assert_eq!(unsafe { rfGetNodeById(ctx, id, idl, &mut chip) }, RF_SUCCESS, "the chip stays");
    assert_eq!(unsafe { rfUnloadPlugin(ctx, name, len) }, RF_SUCCESS);
    let (f, fl) = s("rfTagsSetCount");
    let mut info: RfFunctionInfo = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfFindFunction(ctx, f, fl, &mut info) }, RF_EMPTY, "the function went with the plugin");
    unsafe { rfDestroyContext(ctx) };
}
// endregion
