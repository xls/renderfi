//! Parsed stylesheets, shared by every `Ui` of the process.
//!
//! An app with several `Ui`s (one per window, or one per panel) gives each
//! of them the same CSS: the widgets' sheet, its theme. The text is parsed
//! once. The next `Ui` that sets the same text gets the same sheet, behind
//! an `Arc`. A sheet is never changed after it is parsed.
//!
//! The table holds weak links: a sheet lives as long as some `Ui` uses it.

use rf_markup::{Diagnostic, ParseOptions, Stylesheet};
use rf_util::FastMap;
use std::hash::{BuildHasher, BuildHasherDefault};
use std::sync::{Arc, Mutex, Weak};

/// One parsed text. The text itself is kept and compared, so two texts
/// with the same hash never share a sheet.
struct Entry {
    css: Box<str>,
    /// The parse options that change the result (`ParseOptions::spans`, `html`).
    spans: bool,
    html: bool,
    sheet: Weak<Stylesheet>,
}

/// By the hash of the text.
static TABLE: Mutex<Option<FastMap<u64, Vec<Entry>>>> = Mutex::new(None);

/// Parse `css` (`rf_markup::parse_stylesheet_with`), or take the sheet
/// another `Ui` got from the same text with the same options. Parse errors
/// are returned and nothing is kept. The value check of `options` is
/// always the engine's (`Ui::parse_options`), so it is not part of the key.
#[cfg(test)]
pub(crate) fn parse(css: &str, options: ParseOptions) -> Result<Arc<Stylesheet>, Vec<Diagnostic>> {
    parse_keeping(css, options, false).map(|(sheet, _)| sheet)
}

/// [`parse`]; with `keep`, a text with errors gives the sheet of its good
/// rules and the errors (that sheet is not shared).
pub(crate) fn parse_keeping(css: &str, options: ParseOptions, keep: bool) -> Result<(Arc<Stylesheet>, Vec<Diagnostic>), Vec<Diagnostic>> {
    let hash = BuildHasherDefault::<rf_util::FastHasher>::default().hash_one(css);
    let same = |e: &Entry| e.spans == options.spans && e.html == options.html && *e.css == *css;
    if let Some(sheet) = lock().as_ref().and_then(|t| t.get(&hash)).and_then(|list| list.iter().find(|e| same(e))).and_then(|e| e.sheet.upgrade()) {
        return Ok((sheet, Vec::new()));
    }
    // (parsed without the lock: other threads may parse their own sheets)
    let (sheet, diags) = rf_markup::parse_stylesheet_with(css, options);
    if !diags.is_empty() {
        return if keep { Ok((Arc::new(sheet), diags)) } else { Err(diags) };
    }
    let sheet = Arc::new(sheet);
    let mut table = lock();
    let table = table.get_or_insert_with(FastMap::default);
    // the sheets no `Ui` uses any more go
    table.retain(|_, list| {
        list.retain(|e| e.sheet.strong_count() > 0);
        !list.is_empty()
    });
    table.entry(hash).or_default().push(Entry { css: css.into(), spans: options.spans, html: options.html, sheet: Arc::downgrade(&sheet) });
    Ok((sheet, Vec::new()))
}

fn lock() -> std::sync::MutexGuard<'static, Option<FastMap<u64, Vec<Entry>>>> {
    TABLE.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_text_is_parsed_once_and_dropped_with_its_last_user() {
        let css = ".sheet-cache-test { color: #123456 }";
        let options = ParseOptions::default();
        let a = parse(css, options).unwrap();
        let b = parse(css, options).unwrap();
        assert!(Arc::ptr_eq(&a, &b), "one sheet for one text");
        // other options: another sheet
        let c = parse(css, ParseOptions { spans: true, ..options }).unwrap();
        assert!(!Arc::ptr_eq(&a, &c) && c.spans.is_some());
        // another text
        let d = parse(".sheet-cache-test { color: #654321 }", options).unwrap();
        assert!(!Arc::ptr_eq(&a, &d) && *a != *d);
        // an error is not kept
        assert!(parse(".sheet-cache-test { color: ", options).is_err());
        let weak = Arc::downgrade(&a);
        drop((a, b));
        assert!(weak.upgrade().is_none(), "the table does not keep a sheet alive");
        let again = parse(css, options).unwrap();
        assert_eq!(again.rules.len(), 1);
    }
}
