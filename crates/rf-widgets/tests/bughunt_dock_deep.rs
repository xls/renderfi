//! Bug hunt: a dock layout text with very deep nesting. This test is
//! alone in its file: the bug is a stack overflow, which ends the whole
//! test process (it cannot be caught).

use renderfi::Ui;
use rf_widgets::dock::{self, Dock};

/// BUG: `Dock::restore` parses the layout text with a recursive function
/// (`parse_item` calls itself for every `row(` and `col(`) and builds the
/// nodes with another one, with no depth limit. A layout file with a few
/// thousand nested `row(` (a damaged or hostile settings file) overflows
/// the stack: the process aborts, where the docs promise an error
/// ("On a syntax error nothing changes").
#[test]
#[ignore = "bug: Dock::restore overflows the stack on deeply nested layout text (abort, not an error)"]
fn restore_deep_nesting() {
    // the main thread of an app has 8 MiB of stack: use the same here
    let depth = 100_000;
    let r = std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(move || {
            let mut ui = Ui::with_threads(1);
            dock::register(&mut ui).unwrap();
            let root = ui.load_markup(r#"<dock id="dock"><dock-area><dock-panel id="a" title="A"/></dock-area></dock>"#).unwrap();
            ui.set_root(root).unwrap();
            let mut dock = Dock::attach(&mut ui, root).unwrap();
            ui.update(800.0, 600.0);
            // not closed: a syntax error at the very end
            let open = "row(".repeat(depth);
            let r1 = dock.restore(&mut ui, &open).is_err();
            // well formed
            let closed = format!("{}[a]{}", "row(".repeat(depth), ")".repeat(depth));
            let r2 = dock.restore(&mut ui, &closed).is_ok();
            (r1, r2)
        })
        .unwrap()
        .join();
    assert_eq!(r.ok(), Some((true, true)));
}
