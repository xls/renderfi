//! Random Unicode text through the text editing paths of the UI: typing,
//! compositions, pastes (plain and HTML), keys, clicks, selections by the
//! app, and the app setting another text at any time. Nothing may panic.
//! The text has combining marks, joined emoji, flags and right to left
//! text (`rf_util::Rng::unicode`). Markup and style text go the same way.

use renderfi::{Input, Key, Modifiers, PointerButton, Ui};
use rf_util::Rng;

fn key(ui: &mut Ui, key: Key, mods: Modifiers) {
    ui.input(Input::Key { key: key.clone(), pressed: true, mods });
    ui.input(Input::Key { key, pressed: false, mods });
}

fn run(seed: u64) {
    let mut r = Rng::new(seed);
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10; flex-direction: column; gap: 4").unwrap();
    let input = ui.add(Some(root), "input", "width: 120; height: 24").unwrap();
    let area = ui.add(Some(root), "textarea", "width: 120; height: 60").unwrap();
    let rtl = ui.add(Some(root), "input", "width: 120; height: 24; direction: rtl").unwrap();
    let label = ui.add(Some(root), "text", "width: 150; user-select: text").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    let fields = [input, area, rtl];
    for _ in 0..80 {
        let field = *r.pick(&fields);
        match r.below(16) {
            0 => ui.focus(Some(field)),
            1..=3 => {
                let _ = ui.input(Input::Text(r.unicode(3)));
            }
            4 | 5 => {
                let _ = ui.input(Input::ImePreedit(r.unicode(2)));
            }
            6 | 7 => {
                let k = r.pick(&[Key::Left, Key::Right, Key::Up, Key::Down, Key::Home, Key::End, Key::Backspace, Key::Delete, Key::Enter, Key::Char('a'), Key::Char('z')]).clone();
                let mods = Modifiers { shift: r.one_in(3), ctrl: r.one_in(3), alt: false, logo: false };
                key(&mut ui, k, mods);
            }
            // the app sets another text, also in the middle of a composition
            8 => ui.set(field, "text", r.unicode(4)).unwrap(),
            9 => ui.select_text(field, r.below(40), r.below(40)),
            10 => {
                let html = format!("<b>{}</b><a href=\"{}", r.unicode(2), r.unicode(2));
                let _ = ui.paste(Some(&r.unicode(3)), r.one_in(2).then_some(html.as_str()));
            }
            11 => {
                let _ = ui.set(label, "text", r.unicode(5));
            }
            12 => {
                // one to three clicks, maybe on a text that just changed
                let (x, y) = (r.below(200) as f32, r.below(200) as f32);
                for _ in 0..1 + r.below(3) {
                    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
                    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
                }
            }
            13 => {
                // text as a style, an attribute and a document
                let s = r.unicode(4);
                let _ = ui.set_style(field, &format!("content: {s}; width: {s}; font-family: {s}; transform: {s}"));
                let _ = ui.set(field, "lang", s.as_str());
                let _ = ui.load_markup(&format!("<box lang=\"{s}\" style=\"{s}\">{s}</box>"));
                let _ = ui.set_stylesheet("fuzz", &format!("box:lang({s}) {{ color: {s} }} box::before {{ content: {s} }} :nth-child(2 o{s}) {{}}"));
            }
            _ => {}
        }
        if !r.one_in(3) {
            ui.update(300.0, 300.0);
            let _ = ui.display_list();
        }
        let _ = (ui.selection(), ui.selected_text());
    }
    ui.update(300.0, 300.0);
    let _ = ui.render(300, 300, 1.0);
}

#[test]
fn random_unicode_never_panics_the_text_fields() {
    let failed: Vec<u64> = (1..=400u64).filter(|&seed| std::panic::catch_unwind(|| run(seed)).is_err()).collect();
    assert!(failed.is_empty(), "{} seeds panic, the first: {:?}", failed.len(), &failed[..failed.len().min(5)]);
}
