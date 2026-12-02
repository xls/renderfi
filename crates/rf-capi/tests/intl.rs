//! Locale formatting through the C API: rfFormat (each kind, options as
//! text, the context's locale, errors) and rfSetLocale.
#![cfg(feature = "intl")]
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

fn text(s: &str) -> (*const c_char, usize) {
    (s.as_ptr() as *const c_char, s.len())
}

fn info(kind: RfFormatKind, value: f64, options: &str) -> RfFormatInfo {
    let (o, ol) = text(options);
    RfFormatInfo {
        sType: RF_STRUCTURE_TYPE_FORMAT_INFO,
        pNext: std::ptr::null(),
        kind,
        locale: std::ptr::null(),
        localeLength: 0,
        value,
        value2: 0.0,
        unit: std::ptr::null(),
        unitLength: 0,
        pItems: std::ptr::null(),
        itemCount: 0,
        options: if options.is_empty() { std::ptr::null() } else { o },
        optionsLength: ol,
    }
}

fn format(ctx: RfContext, i: &RfFormatInfo) -> Result<String, String> {
    let (mut p, mut n) = (std::ptr::null(), 0usize);
    let r = unsafe { rfFormat(ctx, i, &mut p, &mut n) };
    if r != RF_SUCCESS {
        return Err(last_error());
    }
    Ok(String::from_utf8(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }.to_vec()).unwrap())
}

fn last_error() -> String {
    let (mut p, mut n) = (std::ptr::null(), 0usize);
    unsafe { rfGetLastError(std::ptr::null_mut(), &mut p, &mut n) };
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }).into_owned()
}

#[test]
fn every_kind_in_a_locale() {
    let ctx = context();
    let mut i = info(RF_FORMAT_NUMBER, 1234.5, "{style: 'currency', currency: 'EUR'}");
    assert_eq!(format(ctx, &i).unwrap(), "€1,234.50");
    let (l, ll) = text("de-DE");
    i.locale = l;
    i.localeLength = ll;
    assert_eq!(format(ctx, &i).unwrap(), "1.234,50\u{a0}€");

    let d = info(RF_FORMAT_DATE, 1772719629123.0, r#"{"dateStyle": "full", "timeZone": "UTC"}"#);
    assert_eq!(format(ctx, &d).unwrap(), "Thursday, March 5, 2026");
    let mut r = info(RF_FORMAT_DATE_RANGE, 1772704800000.0, "{dateStyle: 'medium', timeZone: 'UTC'}");
    r.value2 = 1773050400000.0;
    assert_eq!(format(ctx, &r).unwrap(), "Mar 5\u{2009}–\u{2009}9, 2026");

    let mut rel = info(RF_FORMAT_RELATIVE_TIME, -1.0, "{numeric: 'auto'}");
    let (u, ul) = text("day");
    rel.unit = u;
    rel.unitLength = ul;
    assert_eq!(format(ctx, &rel).unwrap(), "yesterday");

    assert_eq!(format(ctx, &info(RF_FORMAT_PLURAL, 3.0, "{type: 'ordinal'}")).unwrap(), "few");

    let names = ["Anna", "Ben", "Carla"];
    let items: Vec<RfFormatItem> = names.iter().map(|s| RfFormatItem { text: s.as_ptr() as *const c_char, textLength: s.len() }).collect();
    let mut list = info(RF_FORMAT_LIST, 0.0, "{type: 'disjunction'}");
    list.pItems = items.as_ptr();
    list.itemCount = items.len() as u32;
    assert_eq!(format(ctx, &list).unwrap(), "Anna, Ben, or Carla");
    unsafe { rfDestroyContext(ctx) };
}

#[test]
fn errors_say_what_is_wrong() {
    let ctx = context();
    let e = format(ctx, &info(RF_FORMAT_NUMBER, 1.0, "{style: 'currency'}")).unwrap_err();
    assert!(e.contains("currency"), "{e}");
    let e = format(ctx, &info(RF_FORMAT_NUMBER, 1.0, "{style: }")).unwrap_err();
    assert!(e.contains("options"), "{e}");
    let mut bad = info(RF_FORMAT_NUMBER, 1.0, "");
    bad.kind = 99;
    assert!(format(ctx, &bad).unwrap_err().contains("RfFormatKind"));
    let mut rel = info(RF_FORMAT_RELATIVE_TIME, 1.0, "");
    let (u, ul) = text("fortnight");
    rel.unit = u;
    rel.unitLength = ul;
    assert!(format(ctx, &rel).unwrap_err().contains("fortnight"));
    unsafe { rfDestroyContext(ctx) };
}

#[test]
fn the_context_locale_follows_rf_set_locale() {
    let ctx = context();
    let (l, ll) = text("fr-FR");
    let li = RfLocaleInfo { sType: RF_STRUCTURE_TYPE_LOCALE_INFO, pNext: std::ptr::null(), language: std::ptr::null(), languageLength: 0, format: l, formatLength: ll };
    assert_eq!(unsafe { rfSetLocale(ctx, &li) }, RF_SUCCESS);
    assert_eq!(format(ctx, &info(RF_FORMAT_NUMBER, 1234.5, "")).unwrap(), "1\u{202f}234,5");
    // a language that no table matches
    let (g, gl) = text("ko");
    let li = RfLocaleInfo { sType: RF_STRUCTURE_TYPE_LOCALE_INFO, pNext: std::ptr::null(), language: g, languageLength: gl, format: std::ptr::null(), formatLength: 0 };
    assert_eq!(unsafe { rfSetLocale(ctx, &li) }, RF_ERROR_INVALID_ARGUMENT);
    assert!(last_error().contains("ko"));
    // env.locale in markup
    let markup = r#"<text id="t">{formatNumber(0.5, {style: "percent"})} {env.locale}</text>"#;
    let mut root = 0;
    assert_eq!(unsafe { rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfUpdate(ctx, 300.0, 100.0) }, RF_SUCCESS);
    let (mut p, mut n) = (std::ptr::null(), 0usize);
    assert_eq!(unsafe { rfDumpTree(ctx, &mut p, &mut n) }, RF_SUCCESS);
    let tree = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }).into_owned();
    assert!(tree.contains(r"50\u{a0}% fr-FR"), "{tree}");
    unsafe { rfDestroyContext(ctx) };
}
