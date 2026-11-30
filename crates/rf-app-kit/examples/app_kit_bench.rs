//! Timings of the app kit's hot paths.
//!
//!   cargo run --release -p rf-app-kit --example app_kit_bench

use renderfi::locale::{Locale, fill};
use renderfi::{Ui, atoms};
use rf_app_kit::history::SetValue;
use rf_app_kit::{Forms, Owned, Pattern, UndoStack};
use std::collections::HashMap;
use renderfi::time::Instant;

fn time(what: &str, n: usize, mut f: impl FnMut(usize)) {
    let t = Instant::now();
    for i in 0..n {
        f(i);
    }
    println!("{what}: {:.3} us", t.elapsed().as_secs_f64() * 1e6 / n as f64);
}

fn main() {
    let table: HashMap<String, String> = [("locale.decimal", ","), ("locale.group", "."), ("locale.date", "dd.MM.yyyy")].into_iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    time("Locale::from_table", 100_000, |_| {
        std::hint::black_box(Locale::from_table(&table));
    });
    let de = Locale::from_table(&table);
    time("fill '{n:number:2} on {d:date}'", 100_000, |i| {
        std::hint::black_box(fill("{n:number:2} on {d:date}", &format!("n={i}.5; d=2026-11-26"), &de));
    });

    let email = Pattern::new(r"[\w.+-]+@[\w-]+(\.[\w-]+)+").unwrap();
    time("pattern: an email address", 100_000, |_| {
        std::hint::black_box(email.matches("ada.lovelace+notes@example.co.uk"));
    });
    let slow = Pattern::new("(a+)+$").unwrap();
    let text = "a".repeat(10_000) + "b";
    time("pattern: (a+)+$ on 10,001 letters", 10, |_| {
        std::hint::black_box(slow.matches(&text));
    });

    // the undo stack: a drag of 100,000 merged steps, then 1000 separate ones
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box><text id="t"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let t = ui.find("t").unwrap();
    let mut stack: UndoStack<Owned<Ui>> = UndoStack::new();
    time("UndoStack::push, merged (a drag)", 100_000, |i| {
        let c = SetValue::property(&ui, t, atoms::TEXT, format!("{i}"), "Edit");
        stack.push(&mut ui, c);
    });
    time("UndoStack::push, separate steps", 1000, |i| {
        stack.seal();
        let c = SetValue::property(&ui, t, atoms::TEXT, format!("x{i}"), "Edit");
        stack.push(&mut ui, c);
    });
    time("UndoStack::undo", 1000, |_| {
        stack.undo(&mut ui);
    });

    // forms: 50 fields, one changes per frame
    let mut ui = Ui::with_threads(1);
    rf_app_kit::register(&mut ui).unwrap();
    let fields: String = (0..50).map(|i| format!(r#"<input id="f{i}" required min-length="3" pattern="[a-z]+"/><field-error for="f{i}"/>"#)).collect();
    let root = ui.load_markup(&format!("<box><form>{fields}</form></box>")).unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 600.0);
    let mut forms = Forms::new();
    forms.frame(&mut ui);
    let f0 = ui.find("f0").unwrap();
    time("Forms::frame, nothing changed", 10_000, |_| {
        forms.frame(&mut ui);
    });
    time("Forms::frame, one of 50 fields changed", 10_000, |i| {
        ui.set(f0, atoms::TEXT, if i % 2 == 0 { "abcd" } else { "ab" }).unwrap();
        forms.frame(&mut ui);
    });
}
