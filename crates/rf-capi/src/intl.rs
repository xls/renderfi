//! The C API of locale formatting: rfFormat (rf-intl, feature intl) and
//! rfSetLocale (the core: which language and which format locale).

use crate::generated::*;
use crate::{fail, guard, owner_ui, str_arg};
use renderfi::{LocaleChoice, LocaleInfo};
use std::ffi::c_char;

/// A text of a struct: NULL is None.
unsafe fn opt_text<'a>(p: *const c_char, len: usize, what: &str) -> Result<Option<&'a str>, RfResult> {
    if p.is_null() {
        return Ok(None);
    }
    unsafe { str_arg(p, len) }.map(Some).ok_or_else(|| fail(RF_ERROR_INVALID_ARGUMENT, format!("{what} is not UTF-8")))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetLocale(context: RfContext, pInfo: *const RfLocaleInfo) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_LOCALE_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "pInfo->sType must be RF_STRUCTURE_TYPE_LOCALE_INFO");
        }
        let choice = |t: Option<&str>| t.map_or(LocaleChoice::Keep, LocaleChoice::parse);
        let language = match unsafe { opt_text(info.language, info.languageLength, "pInfo->language") } {
            Ok(t) => choice(t),
            Err(r) => return r,
        };
        let format = match unsafe { opt_text(info.format, info.formatLength, "pInfo->format") } {
            Ok(t) => choice(t),
            Err(r) => return r,
        };
        match ui.set_locale(&LocaleInfo { language, format }) {
            Ok(()) => RF_SUCCESS,
            Err(why) => fail(RF_ERROR_INVALID_ARGUMENT, why),
        }
    })
}

#[cfg(feature = "intl")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFormat(context: RfContext, pInfo: *const RfFormatInfo, pText: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if pText.is_null() || pLength.is_null() {
            return crate::null_arg("pText or pLength");
        }
        if info.sType != RF_STRUCTURE_TYPE_FORMAT_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "pInfo->sType must be RF_STRUCTURE_TYPE_FORMAT_INFO");
        }
        let kind = match info.kind {
            RF_FORMAT_NUMBER => rf_intl::FormatKind::Number,
            RF_FORMAT_DATE => rf_intl::FormatKind::Date,
            RF_FORMAT_DATE_RANGE => rf_intl::FormatKind::DateRange,
            RF_FORMAT_RELATIVE_TIME => rf_intl::FormatKind::RelativeTime,
            RF_FORMAT_PLURAL => rf_intl::FormatKind::Plural,
            RF_FORMAT_LIST => rf_intl::FormatKind::List,
            k => return fail(RF_ERROR_INVALID_ARGUMENT, format!("pInfo->kind is {k}; it must be an RfFormatKind (RF_FORMAT_NUMBER ... RF_FORMAT_LIST)")),
        };
        let text = |p, len, what| unsafe { opt_text(p, len, what) };
        let locale = match text(info.locale, info.localeLength, "pInfo->locale") {
            Ok(Some(l)) => l.to_string(),
            Ok(None) => ui.format_locale(),
            Err(r) => return r,
        };
        let unit = match text(info.unit, info.unitLength, "pInfo->unit") {
            Ok(u) => u.unwrap_or(""),
            Err(r) => return r,
        };
        let options = match text(info.options, info.optionsLength, "pInfo->options") {
            Ok(o) => match rf_intl::Options::parse(o.unwrap_or("")) {
                Ok(o) => o,
                Err(why) => return fail(RF_ERROR_INVALID_ARGUMENT, format!("pInfo->options: {why}")),
            },
            Err(r) => return r,
        };
        let mut items: Vec<&str> = Vec::new();
        if info.itemCount > 0 {
            if info.pItems.is_null() {
                return crate::null_arg("pInfo->pItems");
            }
            // SAFETY: the caller gives itemCount items
            for (i, it) in unsafe { std::slice::from_raw_parts(info.pItems, info.itemCount as usize) }.iter().enumerate() {
                match unsafe { str_arg(it.text, it.textLength) } {
                    Some(t) => items.push(t),
                    None => return fail(RF_ERROR_INVALID_ARGUMENT, format!("pInfo->pItems[{i}].text is NULL with a length, or not UTF-8")),
                }
            }
        }
        let request = rf_intl::FormatRequest { kind, locale: &locale, value: info.value, value2: info.value2, unit, items: &items, options: &options };
        match rf_intl::format(&request) {
            Ok(s) => {
                let out = unsafe { &mut *c.format.get() };
                *out = s;
                unsafe {
                    *pText = out.as_ptr() as *const c_char;
                    *pLength = out.len();
                }
                RF_SUCCESS
            }
            Err(why) => fail(RF_ERROR_INVALID_ARGUMENT, why),
        }
    })
}
