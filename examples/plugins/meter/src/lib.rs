//! The example plugin written in Rust. One crate, built two ways:
//!
//! - **static**: a dependency of a Rust app, usually behind a Cargo
//!   feature. The app installs it with
//!   `rfInstallPlugin(ctx, &rf_plugin_meter::PLUGIN.info())`.
//! - **dynamic**: the crate's cdylib (`librf_plugin_meter.so`) next to
//!   `meter.rfplugin`; `rfLoadPlugins` loads the folder.
//!
//! It adds a widget type (`plugin-meter`, a node type with defaults), an
//! image decoder (PGM files, `providers image:pgm`) and a function of its
//! spec (`rfMeterSetPeak`, meter.rfspec). It calls the library only
//! through `rf_plugin::api()`, so the cdylib has no renderfi code in it.
#![allow(non_snake_case)] // the C ABI names its parameters pData, dataLength

// region: plugin
use rf_plugin::abi::*;
use rf_plugin::{Plugin, check, text};
use std::ffi::c_void;

/// The calls with values and the registration of the functions of
/// meter.rfspec (written by rf-gen).
mod functions;

fn install(p: &Plugin) -> Result<(), RfResult> {
    register_meter(p)?;
    register_pgm(p)?;
    check(functions::register_functions(p.api, p.context))?;
    Ok(())
}

rf_plugin::plugin! { name: meter, version: "0.1.0", widgets: "plugin-meter", providers: "image:pgm", install: install }
// endregion

/// `plugin-meter`: a box with a `peak` property and a look of its own.
fn register_meter(p: &Plugin) -> Result<(), RfResult> {
    let mut peak: RfPropertyDesc = unsafe { std::mem::zeroed() };
    peak.sType = RF_STRUCTURE_TYPE_PROPERTY_DESC;
    (peak.name, peak.nameLength) = text("peak");
    peak.valueType = RF_VALUE_TYPE_FLOAT;
    peak.flags = RF_PROPERTY_PAINT_BIT;
    peak.defaultValue.r#type = RF_VALUE_TYPE_FLOAT;
    peak.defaultValue.number[0] = 0.5;
    (peak.doc, peak.docLength) = text("The loudest level so far, 0 to 1 (rfMeterSetPeak sets it and the width).");
    let field = |name: &'static str, value: &'static str| {
        let mut f: RfField = unsafe { std::mem::zeroed() };
        (f.name, f.nameLength) = text(name);
        f.value.r#type = RF_VALUE_TYPE_STRING;
        (f.value.string, f.value.stringLength) = text(value);
        f
    };
    let defaults = [field("height", "8px"), field("width", "50%"), field("background-color", "#3fb950"), field("border-radius", "4px")];
    let mut info: RfTypeCreateInfo = unsafe { std::mem::zeroed() };
    info.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    (info.name, info.nameLength) = text("plugin-meter");
    (info.base, info.baseLength) = text("box");
    (info.doc, info.docLength) = text("A level bar (the meter plugin, written in Rust).");
    (info.pProperties, info.propertyCount) = (&peak, 1);
    (info.pDefaults, info.defaultCount) = (defaults.as_ptr(), defaults.len() as u32);
    let mut ty = 0;
    check(unsafe { (p.api.rfRegisterType)(p.context, &info, &mut ty) })?;
    Ok(())
}

/// Set the peak and the width of a meter (meter.rfspec). An `extern "C"`
/// function: C apps that link the plugin in call it by its name, and the
/// registry gives it to script hosts.
///
/// # Safety
///
/// `context` is a live context, on its owner thread, and the plugin is
/// installed in it (its entry loaded `rf_plugin::api()`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfMeterSetPeak(context: RfContext, node: RfNode, peak: f32) -> RfResult {
    let api = rf_plugin::api();
    let peak = peak.clamp(0.0, 1.0) as f64;
    let mut v: RfValue = unsafe { std::mem::zeroed() };
    v.r#type = RF_VALUE_TYPE_FLOAT;
    v.number[0] = peak;
    let (name, len) = text("peak");
    let r = unsafe { (api.rfSetProperty)(context, node, (api.rfIntern)(context, name, len), &v) };
    if r < 0 {
        return r;
    }
    v.r#type = RF_VALUE_TYPE_LENGTH;
    v.unit = RF_LENGTH_UNIT_PERCENT;
    v.number[0] = peak * 100.0;
    let (name, len) = text("width");
    unsafe { (api.rfSetProperty)(context, node, (api.rfIntern)(context, name, len), &v) }
}

// ---- a PGM decoder (binary "P5" files): an image provider ----

/// Width, height, the largest value and where the pixels start.
fn pgm_header(data: &[u8]) -> Option<(u32, u32, u32, usize)> {
    let mut fields = [0u32; 3];
    let mut at = 2;
    for f in &mut fields {
        while data.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while data.get(at)?.is_ascii_digit() {
            at += 1;
        }
        *f = std::str::from_utf8(&data[start..at]).ok()?.parse().ok()?;
    }
    // one whitespace byte, then the pixels
    Some((fields[0], fields[1], fields[2], at + 1))
}

unsafe extern "C" fn pgm_sniff(_user: *mut c_void, pHeader: *const u8, headerLength: usize) -> RfBool32 {
    let header = unsafe { std::slice::from_raw_parts(pHeader, headerLength) };
    (header.starts_with(b"P5") && header.get(2).is_some_and(u8::is_ascii_whitespace)) as RfBool32
}

unsafe extern "C" fn pgm_decode(_user: *mut c_void, pData: *const u8, dataLength: usize, pImage: *mut RfImageData) -> RfResult {
    let data = unsafe { std::slice::from_raw_parts(pData, dataLength) };
    let Some((w, h, max, start)) = pgm_header(data).filter(|&(w, h, max, _)| w > 0 && h > 0 && (1..=255).contains(&max)) else { return RF_ERROR_PARSE };
    let n = w as usize * h as usize;
    let Some(gray) = data.get(start..start + n) else { return RF_ERROR_PARSE };
    // the pixel count first, so release can free the buffer
    let mut buf: Vec<u32> = Vec::with_capacity(n + 1);
    buf.push(n as u32);
    buf.extend(gray.iter().map(|&g| {
        let g = (g as u32 * 255 / max).min(255);
        0xFF00_0000 | (g << 16) | (g << 8) | g
    }));
    let buf = Box::leak(buf.into_boxed_slice());
    unsafe { *pImage = RfImageData { width: w, height: h, pPixels: buf[1..].as_ptr(), pixelCount: n } };
    RF_SUCCESS
}

unsafe extern "C" fn pgm_release(_user: *mut c_void, pMemory: *const c_void) {
    let pixels = pMemory as *mut u32;
    unsafe {
        let start = pixels.sub(1);
        let n = *start as usize;
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(start, n + 1)));
    }
}

fn register_pgm(p: &Plugin) -> Result<(), RfResult> {
    let mut info: RfImageProviderInfo = unsafe { std::mem::zeroed() };
    info.sType = RF_STRUCTURE_TYPE_IMAGE_PROVIDER_INFO;
    (info.id, info.idLength) = text("pgm");
    (info.name, info.nameLength) = text("PGM image");
    (info.extensions, info.extensionsLength) = text("pgm");
    info.sniff = Some(pgm_sniff);
    info.decode = Some(pgm_decode);
    info.release = Some(pgm_release);
    check(unsafe { (p.api.rfAddImageProvider)(p.context, &info) })?;
    Ok(())
}
