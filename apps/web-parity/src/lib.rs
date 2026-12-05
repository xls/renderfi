//! The web parity page: a plain HTML page and its CSS file
//! (`page/index.html`, `page/style.css`), loaded with the HTML preset.
//! A browser opens the same two files, so each section can be compared
//! with Chrome side by side. The window loop (src/main.rs) and the tests
//! (tests/page.rs) share this code.

use renderfi::{Action, BundleAssets, ScrollIntoView, Ui};

// The files of page/, embedded by build.rs (rf-bundle): `ASSETS`.
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

/// The page, from the asset root.
pub const PAGE: &str = "index.html";

/// Make the UI: the form widgets, the HTML preset and the page.
/// `RF_ASSETS_DIR=apps/web-parity/page` reads the files from disk instead
/// (an edit needs no new build).
pub fn ui() -> Ui {
    let mut ui = Ui::new();
    ui.set_assets_or_env(BundleAssets::new(ASSETS));
    build(&mut ui);
    ui
}

/// Put the widgets, the preset and the page into `ui`, whose assets are set.
pub fn build(ui: &mut Ui) {
    // the inputs of the page (date, time, range, checkbox) are widgets of rf-widgets
    let widgets = rf_widgets::Widgets::install(ui, &rf_widgets::WidgetsInfo::default()).expect("widgets");
    // the page has no `<link rel="preset">`: it stays plain HTML for the browser
    ui.use_html_preset();
    let root = ui.load_markup_file(PAGE).unwrap_or_else(|e| panic!("{PAGE}: {e:?}"));
    ui.set_root(root).expect("root");
    widgets.attach(ui);
}

/// What the app does with an action: a link to `#id` scrolls to that
/// element, as a browser does. Returns true when it took the action.
pub fn action(ui: &mut Ui, a: &Action) -> bool {
    if &*a.name != "link" {
        return false;
    }
    let href = a.payload.as_str().unwrap_or_default().to_string();
    let Some(id) = href.strip_prefix('#') else { return false };
    let Some(target) = ui.find(id) else { return false };
    ui.scroll_into_view(target, ScrollIntoView::default());
    true
}
