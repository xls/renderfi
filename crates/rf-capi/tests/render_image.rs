//! rfRenderToImage: files and memory, the formats, one node, a background,
//! and the errors for formats nobody writes.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

unsafe fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    let markup = r##"<box style="padding: 10; background-color: #204060"><box id="card" style="width: 30; height: 20; background-color: #ff0000"/></box>"##;
    let mut root: RfNode = 0;
    assert_eq!(unsafe { rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    ctx
}

fn info(width: u32, height: u32) -> RfRenderToImageInfo {
    RfRenderToImageInfo { sType: RF_STRUCTURE_TYPE_RENDER_TO_IMAGE_INFO, width, height, ..unsafe { std::mem::zeroed() } }
}

/// Memory output: the bytes, or the error code.
unsafe fn render(ctx: RfContext, i: &RfRenderToImageInfo) -> Result<Vec<u8>, RfResult> {
    let (mut data, mut size): (*const u8, usize) = (std::ptr::null(), 0);
    match unsafe { rfRenderToImage(ctx, i, &mut data, &mut size) } {
        RF_SUCCESS => Ok(unsafe { std::slice::from_raw_parts(data, size) }.to_vec()),
        code => Err(code),
    }
}

fn last_error(ctx: RfContext) -> String {
    let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
    unsafe { rfGetLastError(ctx, &mut p, &mut n) };
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }).into_owned()
}

#[test]
fn memory_output_in_each_format() {
    unsafe {
        let ctx = context();
        // AUTO without a path is PNG
        let png = render(ctx, &info(60, 40)).unwrap();
        assert!(png.starts_with(&[137, b'P', b'N', b'G']));
        let raw = render(ctx, &RfRenderToImageInfo { format: RF_IMAGE_FORMAT_RAW_RGBA8, ..info(60, 40) }).unwrap();
        assert_eq!(raw.len(), 60 * 40 * 4);
        // the top left pixel is the root's background, opaque
        assert_eq!(&raw[0..4], &[0x20, 0x40, 0x60, 0xFF]);
        // scale 2: twice the pixels on each side
        let raw2 = render(ctx, &RfRenderToImageInfo { format: RF_IMAGE_FORMAT_RAW_RGBA8, scale: 2.0, ..info(60, 40) }).unwrap();
        assert_eq!(raw2.len(), 120 * 80 * 4);
        let jpeg = render(ctx, &RfRenderToImageInfo { format: RF_IMAGE_FORMAT_JPEG, quality: 50, ..info(60, 40) }).unwrap();
        assert!(jpeg.starts_with(&[0xFF, 0xD8]));
        let bmp = render(ctx, &RfRenderToImageInfo { format: RF_IMAGE_FORMAT_BMP, ..info(60, 40) }).unwrap();
        assert!(bmp.starts_with(b"BM"));
        rfDestroyContext(ctx);
    }
}

#[test]
fn one_node_alone_has_its_own_size() {
    unsafe {
        let ctx = context();
        let id = "card";
        let mut card: RfNode = 0;
        assert_eq!(rfGetNodeById(ctx, id.as_ptr() as *const c_char, id.len(), &mut card), RF_SUCCESS);
        let raw = render(ctx, &RfRenderToImageInfo { format: RF_IMAGE_FORMAT_RAW_RGBA8, node: card, ..info(200, 100) }).unwrap();
        assert_eq!(raw.len(), 30 * 20 * 4, "the picture has the size of the node");
        assert_eq!(&raw[0..4], &[0xFF, 0, 0, 0xFF]);
        rfDestroyContext(ctx);
    }
}

#[test]
fn a_background_shows_where_the_ui_draws_nothing() {
    unsafe {
        let ctx = context();
        let markup = r#"<box style="width: 10; height: 10"/>"#;
        let mut root: RfNode = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        let raw = render(ctx, &RfRenderToImageInfo { format: RF_IMAGE_FORMAT_RAW_RGBA8, useBackground: 1, background: 0xFF00FF00, ..info(10, 10) }).unwrap();
        assert_eq!(&raw[0..4], &[0, 0xFF, 0, 0xFF]);
        rfDestroyContext(ctx);
    }
}

#[test]
fn files_take_the_format_of_their_extension() {
    unsafe {
        let ctx = context();
        let dir = std::env::temp_dir().join(format!("renderfi-capi-render-image-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (name, start) in [("a.png", &[137u8, b'P'][..]), ("a.jpg", &[0xFF, 0xD8][..]), ("a.bmp", &b"BM"[..])] {
            let path = dir.join(name);
            let p = path.to_str().unwrap();
            let i = RfRenderToImageInfo { path: p.as_ptr() as *const c_char, pathLength: p.len(), ..info(30, 20) };
            assert_eq!(rfRenderToImage(ctx, &i, std::ptr::null_mut(), std::ptr::null_mut()), RF_SUCCESS, "{name}");
            assert!(std::fs::read(&path).unwrap().starts_with(start), "{name}");
        }
        // an extension no encoder writes: a clear error, and no file
        let path = dir.join("a.webp");
        let p = path.to_str().unwrap();
        let i = RfRenderToImageInfo { path: p.as_ptr() as *const c_char, pathLength: p.len(), ..info(30, 20) };
        assert_eq!(rfRenderToImage(ctx, &i, std::ptr::null_mut(), std::ptr::null_mut()), RF_ERROR_FEATURE_NOT_PRESENT);
        assert!(last_error(ctx).contains("a.webp"), "{}", last_error(ctx));
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
        rfDestroyContext(ctx);
    }
}

#[test]
fn bad_arguments_are_refused() {
    unsafe {
        let ctx = context();
        assert_eq!(render(ctx, &info(0, 10)), Err(RF_ERROR_INVALID_ARGUMENT));
        assert_eq!(render(ctx, &RfRenderToImageInfo { format: 77, ..info(10, 10) }), Err(RF_ERROR_FEATURE_NOT_PRESENT));
        assert_eq!(render(ctx, &RfRenderToImageInfo { sType: RF_STRUCTURE_TYPE_ACTION, ..info(10, 10) }), Err(RF_ERROR_INVALID_ARGUMENT));
        assert_eq!(render(ctx, &RfRenderToImageInfo { node: 12345, ..info(10, 10) }), Err(RF_ERROR_INVALID_ARGUMENT));
        // memory output needs both pointers
        assert_eq!(rfRenderToImage(ctx, &info(10, 10), std::ptr::null_mut(), std::ptr::null_mut()), RF_ERROR_INVALID_ARGUMENT);
        rfDestroyContext(ctx);
    }
}

/// A script that sets the `src` of one picture five times in one frame
/// through the C API: the frame shows the last picture, and
/// rfGetImageState says which pictures are there.
#[test]
fn the_last_src_of_a_frame_is_the_one_drawn() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        let markup = r##"<box style="background-color: #0000ff; width: 60; height: 40"><image src="p0" style="width: 30; height: 20"/></box>"##;
        let mut root: RfNode = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        let names = ["p0", "p1", "p2", "p3", "p4"];
        for (i, n) in names.iter().enumerate() {
            let v = 40 + 40 * i as u32;
            let pixels = [0xFF00_0000 | v << 16 | v << 8 | v; 9];
            assert_eq!(rfSetImage(ctx, n.as_ptr() as *const c_char, n.len(), 3, 3, pixels.as_ptr(), pixels.len()), RF_SUCCESS);
        }
        let mut image: RfNode = 0;
        assert_eq!(rfGetFirstChild(ctx, root, &mut image), RF_SUCCESS);
        let src = rfIntern(ctx, "src".as_ptr() as *const c_char, 3);
        assert_eq!(rfUpdate(ctx, 60.0, 40.0), RF_SUCCESS);
        for n in &names[1..] {
            let v = RfValue { r#type: RF_VALUE_TYPE_STRING, unit: 0, integer: 0, number: [0.0; 4], string: n.as_ptr() as *const c_char, stringLength: n.len() };
            assert_eq!(rfSetProperty(ctx, image, src, &v), RF_SUCCESS);
        }
        assert_eq!(rfUpdate(ctx, 60.0, 40.0), RF_SUCCESS);
        let raw = render(ctx, &RfRenderToImageInfo { format: RF_IMAGE_FORMAT_RAW_RGBA8, ..info(60, 40) }).unwrap();
        let at = (10 * 60 + 10) * 4;
        assert_eq!(&raw[at..at + 4], &[200, 200, 200, 0xFF], "the last picture");
        let state = |s: &str| {
            let mut st: RfImageState = -1;
            assert_eq!(rfGetImageState(ctx, s.as_ptr() as *const c_char, s.len(), &mut st), RF_SUCCESS);
            st
        };
        assert_eq!(state("p4"), RF_IMAGE_STATE_DECODED);
        assert_eq!(state("nothing.png"), RF_IMAGE_STATE_MISSING);
        let mut st: RfImageState = 0;
        assert_eq!(rfGetImageState(ctx, "".as_ptr() as *const c_char, 0, &mut st), RF_ERROR_INVALID_ARGUMENT);
        rfDestroyContext(ctx);
    }
}
