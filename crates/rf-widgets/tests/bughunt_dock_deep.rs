//! Bug hunt: a dock layout text with very deep nesting. This test is
//! alone in its file: the bug is a stack overflow, which ends the whole
//! test process (it cannot be caught).

use renderfi::Ui;
use rf_widgets::dock::{self, Dock};

/// Was a bug: `Dock::restore` parsed the layout text with a recursive function
/// (`parse_item` calls itself for every `row(` and `col(`) and built the
/// nodes with another one, with no depth limit. A layout file with a few
/// thousand nested `row(` (a damaged or hostile settings file) overflowed
/// the stack: the process aborted, where the docs promise an error
/// ("On a syntax error nothing changes"). Now splits deeper than
/// `MAX_SPLIT_DEPTH` are an error, and a layout at the limit is restored.
#[test]
fn restore_deep_nesting() {
    // the main thread of an app has 8 MiB of stack: use the same here
    let depth = 100_000;
    let r = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || {
            let mut ui = Ui::with_threads(1);
            rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
            let root = ui.load_markup(r#"<dock id="dock"><dock-area><dock-panel id="a" title="A"/></dock-area></dock>"#).unwrap();
            ui.set_root(root).unwrap();
            let mut dock = Dock::attach(&mut ui, root).unwrap();
            ui.update(800.0, 600.0);
            // not closed: a syntax error at the very end
            let open = "row(".repeat(depth);
            let r1 = dock.restore(&mut ui, &open).is_err();
            // well formed, but too deep: an error that says so, and nothing changes
            let closed = format!("{}[a]{}", "row(".repeat(depth), ")".repeat(depth));
            let before = dock.save(&ui);
            let r2 = dock.restore(&mut ui, &closed).is_err_and(|e| e.contains("nested")) && dock.save(&ui) == before;
            // at the limit: restored
            let n = dock::MAX_SPLIT_DEPTH;
            let fits = format!("{}[a]{}", "row(".repeat(n), ")".repeat(n));
            let r3 = dock.restore(&mut ui, &fits).is_ok();
            ui.update(800.0, 600.0);
            (r1, r2 && r3)
        })
        .unwrap()
        .join();
    assert_eq!(r.ok(), Some((true, true)));
}
