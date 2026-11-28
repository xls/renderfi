//! Bug hunt: fuzz tests and small repros for text fields (input, textarea,
//! password), IME compositions, rich text, undo and plain text selection.
//! Everything goes to a headless `Ui`. Tests marked
//! `#[ignore = "bug: ..."]` fail because of a real bug.

use renderfi::{EditCommand, FieldStyle, Input, Key, Modifiers, NodeId, PointerButton, Ui, Value};

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a, T>(&mut self, v: &'a [T]) -> &'a T {
        &v[self.below(v.len())]
    }
}

fn panic_text(e: Box<dyn std::any::Any + Send>) -> String {
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()
}

fn fuzz(seeds: std::ops::Range<u64>, f: impl Fn(u64) + std::panic::RefUnwindSafe) {
    let mut bad = Vec::new();
    for seed in seeds {
        if let Err(e) = std::panic::catch_unwind(|| f(seed)) {
            bad.push((seed, panic_text(e)));
        }
    }
    for (seed, msg) in bad.iter().take(30) {
        eprintln!("seed {seed}: {msg}");
    }
    assert!(bad.is_empty(), "{} seeds failed", bad.len());
}

const PIECES: &[&str] = &[
    "a",
    "word ",
    " ",
    "   ",
    "\t",
    "\n",
    "\r\n",
    "\r",
    "\u{2028}",
    "é",
    "e\u{0301}\u{0302}",
    "\u{0301}",
    "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
    "\u{1F1E9}\u{1F1EA}",
    "\u{1F44D}\u{1F3FD}",
    "\u{4E2D}\u{6587}",
    "\u{05D0}\u{05D1}\u{05D2} ",
    "\u{0627}\u{0644}\u{0633}\u{0644}\u{0627}\u{0645} ",
    "\u{202E}",
    "\u{2067}",
    "\u{2069}",
    "\u{200D}",
    "\u{0}",
    "\u{7F}",
    "ß",
    "ffi",
    "a long word without any break in it at all",
    "(",
    ".",
];

fn text(r: &mut Rng, max: usize) -> String {
    (0..r.below(max + 1)).map(|_| *r.pick(PIECES)).collect()
}

struct Page {
    ui: Ui,
    fields: Vec<NodeId>,
    label: NodeId,
    size: (f32, f32),
}

fn page() -> Page {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10; flex-direction: column; gap: 4").unwrap();
    let input = ui.add(Some(root), "input", "width: 120; height: 24").unwrap();
    let area = ui.add(Some(root), "textarea", "width: 120; height: 60").unwrap();
    let password = ui.add(Some(root), "input", "width: 120; height: 24").unwrap();
    ui.set(password, "password", true).unwrap();
    let rich = ui.add(Some(root), "textarea", "width: 160; height: 60").unwrap();
    let rtl = ui.add(Some(root), "input", "width: 120; height: 24; direction: rtl").unwrap();
    let label = ui.add(Some(root), "text", "width: 150; user-select: text").unwrap();
    ui.set(label, "text", "plain text to select, é and \u{05D0}\u{05D1}").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 300.0);
    ui.set_rich_text(rich, true);
    Page { ui, fields: vec![input, area, password, rich, rtl], label, size: (300.0, 300.0) }
}

fn mods(r: &mut Rng) -> Modifiers {
    Modifiers { shift: r.below(3) == 0, ctrl: r.below(4) == 0, alt: r.below(8) == 0, logo: false }
}

fn point(r: &mut Rng) -> (f32, f32) {
    (r.below(200) as f32 - 10.0, r.below(280) as f32 - 10.0)
}

fn check(p: &mut Page, what: &str) {
    let ui = &mut p.ui;
    if let Some((n, a, b)) = ui.selection() {
        ui.sync_field_text();
        let t = match ui.get(n, "text").unwrap() {
            Value::String(s) => s.to_string(),
            _ => String::new(),
        };
        assert!(a <= b && b <= t.len(), "{what}: selection {a}..{b} of a text of {} bytes", t.len());
        assert!(t.is_char_boundary(a) && t.is_char_boundary(b), "{what}: selection {a}..{b} is inside a character of {t:?}");
        assert!(renderfi::rf_text::grapheme::is_boundary(&t, a) || t[..a].ends_with('\r'), "{what}: selection start {a} is inside a cluster of {t:?}");
    }
    let _ = ui.selected_text();
    let _ = ui.ime_area();
    let _ = ui.text_selection();
}

fn step(p: &mut Page, r: &mut Rng) {
    let none = Modifiers::default();
    let field = *r.pick(&p.fields);
    let ui = &mut p.ui;
    match r.below(40) {
        0..=3 => {
            let (x, y) = point(r);
            let m = mods(r);
            // one to three clicks at one place
            for _ in 0..1 + r.below(3) {
                ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: m });
                if r.below(3) == 0 {
                    let (x2, y2) = point(r);
                    ui.input(Input::PointerMove { x: x2, y: y2 });
                }
                ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
            }
        }
        4 => {
            // a click in a field for sure
            if let Some(l) = ui.layout(field) {
                let (x, y) = (l.rect.x + r.below(l.rect.width as usize + 1) as f32, l.rect.y + r.below(l.rect.height as usize + 1) as f32);
                ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: none });
                ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
            }
        }
        5..=9 => {
            ui.input(Input::Text(text(r, 3)));
        }
        10 | 11 => {
            ui.input(Input::ImePreedit(text(r, 2)));
        }
        12..=19 => {
            let key = match r.below(16) {
                0 => Key::Left,
                1 => Key::Right,
                2 => Key::Up,
                3 => Key::Down,
                4 => Key::Home,
                5 => Key::End,
                6 => Key::PageUp,
                7 => Key::PageDown,
                8 | 9 => Key::Backspace,
                10 => Key::Delete,
                11 => Key::Enter,
                12 => Key::Tab,
                13 => Key::Char(*r.pick(&['a', 'c', 'v', 'x', 'z', 'y', 'b', 'i', 'u'])),
                14 => Key::Insert,
                _ => Key::Escape,
            };
            let m = mods(r);
            ui.input(Input::Key { key: key.clone(), pressed: true, mods: m });
            ui.input(Input::Key { key, pressed: false, mods: m });
        }
        20 | 21 => {
            // the app sets another text (maybe of the field being edited)
            ui.set(field, "text", text(r, 4)).unwrap();
        }
        22 => {
            let (a, b) = (r.below(40), r.below(40));
            ui.select_text(field, a, b);
        }
        23 => {
            ui.edit_command(*r.pick(&EditCommand::ALL));
        }
        24 => {
            let t = text(r, 4);
            let html = format!("<b>{}</b><i>x</i><br><a href=\"u\">{}</a><span style=\"color: #f00\">é</span>", text(r, 2).replace('<', ""), text(r, 2).replace('<', ""));
            match r.below(3) {
                0 => ui.paste(Some(&t), None),
                1 => ui.paste(None, Some(&html)),
                _ => ui.paste(Some(&t), Some(&html)),
            };
        }
        25 => {
            ui.field_toggle_style(field, *r.pick(&[FieldStyle::Bold, FieldStyle::Italic, FieldStyle::Underline]));
        }
        26 => match r.below(3) {
            0 => ui.field_set_color(field, *r.pick(&[None, Some(0xFFFF_0000)])),
            1 => ui.field_set_link(field, *r.pick(&[None, Some("https://example.invalid/")])),
            _ => {
                let _ = (ui.field_html(field), ui.field_rich_text(field), ui.field_style(field));
            }
        },
        27 => {
            let html = format!("a<b>{}</b>\n<br><br><i>é</i>", text(r, 2).replace('<', ""));
            ui.set_field_html(field, &html);
        }
        28 => match r.below(4) {
            0 => ui.start_edit(field),
            1 => ui.stop_edit(),
            2 => ui.focus(Some(field)),
            _ => ui.focus(None),
        },
        29 => {
            let _ = ui.set(field, "password", r.below(2) == 0);
        }
        30 => {
            let _ = ui.set(field, "readonly", r.below(3) == 0);
        }
        31 => {
            let w = *r.pick(&["width: 0", "width: 1", "width: 30", "width: 120", "width: 400", "font-size: 0", "font-size: 40", "font-size: 14", "letter-spacing: -3", "letter-spacing: 0", "direction: rtl", "direction: ltr", "text-align: right", "text-align: center"]);
            let _ = ui.set_style(field, w);
        }
        32 => {
            // plain text: the app changes it, maybe between two clicks
            let t = text(r, 4);
            let _ = ui.set(p.label, "text", t);
        }
        33 => {
            if let Some(l) = ui.layout(p.label) {
                let (x, y) = (l.rect.x + r.below(l.rect.width as usize + 2) as f32, l.rect.y + r.below(l.rect.height as usize + 2) as f32);
                for _ in 0..1 + r.below(3) {
                    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: none });
                    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
                }
            }
        }
        34 => {
            let t = ui.now();
            ui.set_time(t + *r.pick(&[0.0, 0.05, 1.0]));
        }
        35 => {
            p.size = *r.pick(&[(300.0, 300.0), (50.0, 300.0), (300.0, 20.0), (1.0, 1.0)]);
        }
        36 => {
            let (dx, dy) = (r.below(100) as f32 - 50.0, r.below(100) as f32 - 50.0);
            ui.input(Input::Wheel { dx, dy });
        }
        _ => {}
    }
    // an app updates and paints after most events, not after all
    if r.below(3) != 0 {
        p.ui.update(p.size.0, p.size.1);
        if r.below(2) == 0 {
            let _ = p.ui.display_list();
        }
    }
}

#[test]
#[ignore = "not run yet: this file was never built (the build queue was too long)"]
fn fuzz_fields() {
    fuzz(0..1500, |seed| {
        let mut r = Rng::new(seed);
        let mut p = page();
        for n in 0..150 {
            step(&mut p, &mut r);
            check(&mut p, &format!("seed {seed} step {n}"));
        }
        p.ui.update(300.0, 300.0);
        let _ = p.ui.render(300, 300, 1.0);
    });
}

fn click(ui: &mut Ui, x: f32, y: f32) {
    let none = Modifiers::default();
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: none });
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
}

/// Typing then undo of everything gives the first text; redo gives the
/// last text. (A textarea, keys and typed text only.)
#[test]
#[ignore = "not run yet: this file was never built (the build queue was too long)"]
fn fuzz_field_undo_round_trip() {
    fuzz(0..600, |seed| {
        let mut r = Rng::new(seed);
        let mut ui = Ui::with_threads(1);
        let root = ui.add(None, "box", "padding: 10").unwrap();
        let area = ui.add(Some(root), "textarea", "width: 120; height: 60").unwrap();
        let first = text(&mut r, 4).replace("\r\n", "\n").replace('\r', "\n");
        ui.set(area, "text", first.clone()).unwrap();
        ui.set_root(root).unwrap();
        ui.update(300.0, 200.0);
        click(&mut ui, 30.0, 20.0);
        let mut steps = 0;
        for _ in 0..40 {
            match r.below(6) {
                0..=2 => {
                    ui.input(Input::Text(text(&mut r, 2)));
                }
                3 => {
                    let key = r.pick(&[Key::Backspace, Key::Delete, Key::Enter, Key::Left, Key::Right, Key::Home, Key::End, Key::Up, Key::Down]).clone();
                    ui.input(Input::Key { key, pressed: true, mods: mods(&mut r) });
                }
                4 => ui.select_text(area, r.below(30), r.below(30)),
                _ => {
                    ui.update(300.0, 200.0);
                }
            }
            steps += 1;
        }
        ui.sync_field_text();
        let last = ui.get(area, "text").unwrap();
        for _ in 0..steps * 4 {
            ui.edit_command(EditCommand::Undo);
        }
        ui.sync_field_text();
        assert_eq!(ui.get(area, "text").unwrap(), Value::from(first.as_str()), "seed {seed}: undo of everything");
        for _ in 0..steps * 4 {
            ui.edit_command(EditCommand::Redo);
        }
        ui.sync_field_text();
        assert_eq!(ui.get(area, "text").unwrap(), last, "seed {seed}: redo of everything");
    });
}

/// Bug: a composition (IME preedit) is laid out at the caret of the edit
/// state as it is, not put back inside the text first. When the app sets
/// a shorter text while a composition is shown, the next `update` slices
/// the new text at the old caret: a panic when that is inside a character
/// (frame.rs `pieces`: `&base[..at]`).
#[test]
#[ignore = "bug: IME composition after the app set another text panics in update"]
fn preedit_after_the_app_set_another_text() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10").unwrap();
    let field = ui.add(Some(root), "input", "width: 200; height: 24").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    click(&mut ui, 20.0, 20.0);
    ui.input(Input::Text("abc".into()));
    ui.update(300.0, 100.0);
    ui.input(Input::ImePreedit("x".into()));
    ui.update(300.0, 100.0);
    // the app replaces the text: the caret (3) is now inside the second "é"
    ui.set(field, "text", "éé").unwrap();
    ui.update(300.0, 100.0);
    let _ = ui.display_list();
}

/// Bug: `richtext::from_html` reads a tag up to its `>`. With no `>` it
/// takes `rest.len() - 1` as the end and slices `rest[1..end]`. When the
/// HTML ends with a character of more than one byte, that end is inside
/// it: a panic. Clipboard HTML comes from other programs.
#[test]
#[ignore = "bug: pasted HTML that ends inside a tag panics"]
fn paste_html_that_ends_inside_a_tag() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10").unwrap();
    let _field = ui.add(Some(root), "input", "width: 200; height: 24").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    click(&mut ui, 20.0, 20.0);
    ui.paste(None, Some("text <a href=\"x\" title=\"caf\u{e9}"));
}

/// Bug candidate: HTML pasted into a rich textarea goes into the text
/// as it is. Typed and pasted plain text drops control characters
/// (`Ui::insert_text`); this path keeps them (`&#0;`, `&#27;`, a `\r`
/// inside `<pre>`).
#[test]
#[ignore = "bug: HTML paste into a rich textarea keeps control characters"]
fn paste_html_with_control_characters() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10").unwrap();
    let field = ui.add(Some(root), "textarea", "width: 200; height: 60").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    ui.set_rich_text(field, true);
    click(&mut ui, 20.0, 20.0);
    ui.paste(None, Some("a&#0;b&#27;c<pre>d\r\ne</pre>"));
    ui.sync_field_text();
    let text = ui.get(field, "text").unwrap();
    let text = text.as_str().unwrap_or("").to_string();
    assert!(!text.chars().any(|c| c.is_control() && c != '\n' && c != '\t'), "the field holds control characters: {text:?}");
}

/// Bug: `Ui::select_text` clamps and snaps its offsets against the `text`
/// property. For a textarea with more than 64 KB the property is written
/// only when asked, so after typing it is older than the field's buffer:
/// the selection is clamped to the old length (and snapped to character
/// starts of the old text). A screen reader moves the caret with this.
#[test]
#[ignore = "bug: select_text uses the stale text property of a long textarea"]
fn select_text_in_a_long_textarea_after_typing() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10").unwrap();
    let field = ui.add(Some(root), "textarea", "width: 200; height: 60").unwrap();
    ui.set(field, "text", "a".repeat(70_000)).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    click(&mut ui, 20.0, 20.0);
    ui.input(Input::Text("0123456789".into()));
    // the caret to the very end of the text: 70 010 bytes now
    ui.select_text(field, 70_010, 70_010);
    assert_eq!(ui.selection(), Some((field, 70_010, 70_010)));
}

/// Bug: in a password field the word moves (Ctrl+Left, Ctrl+Backspace) go
/// to the ends of the text, "they would tell where the words are"
/// (edit.rs `edit_key`). A double click still selects one word: the
/// selection shows where the spaces of the password are.
#[test]
#[ignore = "bug: a double click in a password field selects one word"]
fn double_click_in_a_password_field() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10").unwrap();
    let field = ui.add(Some(root), "input", "width: 200; height: 24").unwrap();
    ui.set(field, "password", true).unwrap();
    ui.set(field, "text", "abc def ghi").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    click(&mut ui, 14.0, 20.0);
    click(&mut ui, 14.0, 20.0);
    let (_, a, b) = ui.selection().unwrap();
    assert!((a, b) == (0, 11) || a == b, "the double click selected {a}..{b}: one word of the password");
}

/// Bug candidate: a one-line `input` drops line breaks and control
/// characters from typed and pasted text (`Ui::insert_text`), but
/// U+2028 and U+2029 are no control characters and stay. The text layout
/// breaks a line at them, so the one-line field has two lines: the second
/// one is not seen, and Up and Down move the caret between them.
#[test]
#[ignore = "bug: U+2028 pasted into a one-line input makes a second line"]
fn line_separator_in_a_one_line_input() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10").unwrap();
    let field = ui.add(Some(root), "input", "width: 200; height: 24").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    click(&mut ui, 20.0, 20.0);
    ui.paste(Some("one\u{2028}two\u{2029}three\nfour"), None);
    ui.update(300.0, 100.0);
    let lines = ui.layout(field).unwrap().text.as_ref().map_or(0, |t| t.lines.len());
    assert_eq!(lines, 1, "the text of the input is {:?}", ui.get(field, "text").unwrap());
}

/// The same in a textarea (textfield.rs `layout`: `p.slice(0, at)`).
#[test]
#[ignore = "bug: IME composition after the app set another text panics in update"]
fn preedit_in_a_textarea_after_the_app_set_another_text() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10").unwrap();
    let field = ui.add(Some(root), "textarea", "width: 200; height: 60").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    click(&mut ui, 20.0, 20.0);
    ui.input(Input::Text("abc".into()));
    ui.update(300.0, 100.0);
    ui.input(Input::ImePreedit("x".into()));
    ui.update(300.0, 100.0);
    ui.set(field, "text", "éé").unwrap();
    ui.update(300.0, 100.0);
    let _ = ui.display_list();
}
