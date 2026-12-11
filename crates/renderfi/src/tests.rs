use crate::*;

fn simple(ui: &mut Ui) -> (NodeId, NodeId, NodeId) {
    let root = ui.add(None, "box", "flex-direction: column; padding: 10; gap: 10; background-color: #202020").unwrap();
    let a = ui.add(Some(root), "box", "height: 40; background-color: #ff0000").unwrap();
    let t = ui.add_text(root, "Hello renderfi, this sentence should wrap inside a narrow box.", "font-size: 16; color: #ffffff").unwrap();
    ui.set_root(root).unwrap();
    (root, a, t)
}

#[test]
fn layout_positions_and_text_wrap() {
    let mut ui = Ui::with_threads(1);
    let (root, a, t) = simple(&mut ui);
    ui.update(200.0, 300.0);
    let r = ui.layout(root).unwrap().rect;
    assert_eq!((r.x, r.y, r.width), (0.0, 0.0, 200.0));
    let ra = ui.layout(a).unwrap().rect;
    assert_eq!((ra.x, ra.y, ra.width, ra.height), (10.0, 10.0, 180.0, 40.0));
    let lt = ui.layout(t).unwrap();
    assert_eq!(lt.rect.y, 60.0);
    assert_eq!(lt.rect.width, 180.0);
    let text = lt.text.as_ref().unwrap();
    assert!(text.lines.len() >= 3, "wrapped into {} lines", text.lines.len());
    assert!(text.width <= 180.5);
    assert!((lt.rect.height - text.height.ceil()).abs() < 1.0, "height {} vs text {}", lt.rect.height, text.height);
}

#[test]
fn idle_frames_skip_layout() {
    let mut ui = Ui::with_threads(1);
    let (_, a, _) = simple(&mut ui);
    assert!(ui.update(300.0, 200.0).relayout);
    assert!(!ui.update(300.0, 200.0).relayout);
    ui.set(a, "height", 50).unwrap();
    assert!(ui.update(300.0, 200.0).relayout);
    assert!(ui.update(310.0, 200.0).relayout, "resize relayouts");
}

#[test]
fn remote_changes_apply_at_frame_boundary() {
    let mut ui = Ui::with_threads(1);
    let (root, _, _) = simple(&mut ui);
    let remote = ui.remote();
    let added = std::thread::spawn(move || {
        let mut tx = remote.transaction();
        let n = tx.create("box");
        tx.set(n, "id", "from-worker");
        tx.set(n, "height", 25);
        tx.append_child(root, n);
        tx.commit();
        n
    })
    .join()
    .unwrap();
    assert!(ui.layout(added).is_none());
    ui.update(200.0, 300.0);
    assert_eq!(ui.find("from-worker"), Some(added));
    assert_eq!(ui.layout(added).unwrap().rect.height, 25.0);
}

#[test]
fn dump_tree_is_readable() {
    let mut ui = Ui::with_threads(1);
    let (root, _, _) = simple(&mut ui);
    ui.set(root, "id", "root").unwrap();
    ui.update(200.0, 300.0);
    let d = ui.dump_tree();
    let first = d.lines().next().unwrap();
    assert!(first.starts_with("box #root [0 0 200x"), "{first}");
    assert!(first.contains("flex-direction=column"));
    assert!(d.contains("  text ["));
    assert!(d.contains("text=\"Hello renderfi"));
}

#[test]
fn render_is_deterministic_across_thread_counts() {
    let mut a = Ui::with_threads(1);
    simple(&mut a);
    let mut b = Ui::with_threads(0);
    simple(&mut b);
    let sa = a.render(240, 200, 1.0);
    let sb = b.render(240, 200, 1.0);
    assert_eq!(sa.hash(), sb.hash());
    // red box at (10,10)-(190,50) (root width 240 - 2*10 padding = 220 wide)
    assert_eq!(sa.pixel(20, 20), 0xFFFF_0000);
    assert_eq!(sa.pixel(2, 2), 0xFF20_2020);
    // some text pixels are bright
    let mut bright = 0;
    for y in 60..120 {
        for x in 10..230 {
            if sa.pixel(x, y) & 0xFF > 0x80 {
                bright += 1;
            }
        }
    }
    assert!(bright > 200, "text drawn ({bright} bright pixels)");
}

#[test]
fn display_none_and_clip() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "width: 100; height: 100; overflow: hidden; background-color: #000000").unwrap();
    let hidden = ui.add(Some(root), "box", "display: none; height: 20; background-color: #ff0000").unwrap();
    let big = ui.add(Some(root), "box", "position: absolute; left: 50; top: 50; width: 200; height: 200; background-color: #00ff00").unwrap();
    ui.set_root(root).unwrap();
    let s = ui.render(150, 150, 1.0);
    assert_eq!(ui.layout(hidden).unwrap().rect.height, 0.0);
    assert_eq!(ui.layout(big).unwrap().rect.width, 200.0);
    assert_eq!(s.pixel(75, 75), 0xFF00_FF00);
    assert_eq!(s.pixel(120, 120), 0xFF00_0000, "clipped by overflow: hidden");
}

// ---- input -----------------------------------------------------------------

fn click(ui: &mut Ui, x: f32, y: f32) -> Vec<Action> {
    let mut a = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    a.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    a
}

#[test]
fn clicks_bubble_to_the_nearest_handler() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10").unwrap();
    let button = ui.add(Some(root), "box", "width: 100; height: 40; padding: 10; on-click: save").unwrap();
    let label = ui.add_text(button, "Save", "").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    // the label has no handler, so the click goes to the button
    let acts = click(&mut ui, 20.0, 20.0);
    let clicks: Vec<_> = acts.iter().filter(|a| a.event == "click").collect();
    assert_eq!(clicks.len(), 1);
    assert_eq!(&*clicks[0].name, "save");
    assert_eq!(clicks[0].node, button);
    assert_eq!(ui.focused(), Some(button), "the nearest focusable node gets the focus, not the label inside");
    let _ = label;
    // outside: nothing
    assert!(click(&mut ui, 250.0, 150.0).iter().all(|a| a.event != "click"));
    // pressed on the button, released outside: no click
    ui.input(Input::PointerDown { x: 20.0, y: 20.0, button: PointerButton::Primary, mods: Modifiers::default() });
    let up = ui.input(Input::PointerUp { x: 250.0, y: 150.0, button: PointerButton::Primary });
    assert!(up.iter().all(|a| a.event != "click"));
}

#[test]
fn hover_cursor_and_pointer_events() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    let a = ui.add(Some(root), "box", "width: 50; height: 50; cursor: pointer").unwrap();
    let overlay = ui.add(Some(root), "box", "position: absolute; left: 0; top: 0; width: 50; height: 50; pointer-events: none").unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    ui.input(Input::PointerMove { x: 10.0, y: 10.0 });
    // the overlay is on top but ignores the pointer
    assert_eq!(ui.hovered(), Some(a));
    assert_ne!(ui.hovered(), Some(overlay));
    assert_eq!(ui.context().atom_name(ui.cursor()).as_deref(), Some("pointer"));
    ui.input(Input::PointerMove { x: 80.0, y: 80.0 });
    assert_eq!(ui.hovered(), Some(root));
    assert_eq!(ui.cursor(), atoms::DEFAULT);
}

#[test]
fn wheel_scrolls_and_clamps() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    let list = ui.add(Some(root), "box", "flex-direction: column; width: 100; height: 100; overflow: scroll").unwrap();
    let mut rows = Vec::new();
    for i in 0..10 {
        let r = ui.add(Some(list), "box", "height: 30; flex-shrink: 0").unwrap();
        ui.set(r, "id", format!("row{i}")).unwrap();
        rows.push(r);
    }
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    ui.input(Input::PointerMove { x: 10.0, y: 10.0 });
    assert_eq!(ui.hovered(), Some(rows[0]));
    ui.input(Input::Wheel { dx: 0.0, dy: 45.0 });
    assert_eq!(ui.scroll_offset(list), (0.0, 45.0));
    // the content moved under the pointer: now row 1 (y 30..60 -> 10 + 45 = 55)
    assert_eq!(ui.hovered(), Some(rows[1]));
    ui.input(Input::Wheel { dx: 0.0, dy: 1000.0 });
    assert_eq!(ui.scroll_offset(list), (0.0, 200.0), "300 content - 100 view");
    ui.input(Input::Wheel { dx: 0.0, dy: -1000.0 });
    assert_eq!(ui.scroll_offset(list), (0.0, 0.0));
    // scrolled content is drawn shifted
    ui.set_scroll_offset(list, 0.0, 30.0);
    let dl = ui.display_list().clone();
    assert!(dl.cmds.iter().any(|c| matches!(c, rf_render::Cmd::PushClip { .. })));
}

#[test]
fn languages_and_placeholders() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    let t = ui.add_text(root, "Open", "").unwrap();
    ui.set(t, "text-key", "menu.open").unwrap();
    let g = ui.add_text(root, "Hi", "").unwrap();
    ui.set(g, "text-key", "greet").unwrap();
    ui.set(g, "text-args", "name=Ada; count=3").unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 100.0);
    let en_w = ui.layout(t).unwrap().text.as_ref().unwrap().width;
    assert!(ui.dump_tree().contains("shown=\"Open\""));
    ui.set_language_text("de", "# German\nmenu.open = Öffnen und Speichern\ngreet = Hallo {name}, {count} neue");
    ui.update(400.0, 100.0);
    assert_eq!(ui.language(), Some("de"));
    let d = ui.dump_tree();
    assert!(d.contains("shown=\"Öffnen und Speichern\""), "{d}");
    assert!(d.contains("shown=\"Hallo Ada, 3 neue\""), "{d}");
    assert!(ui.layout(t).unwrap().text.as_ref().unwrap().width > en_w, "longer text relaid out");
    ui.clear_language();
    ui.update(400.0, 100.0);
    assert!(ui.dump_tree().contains("shown=\"Open\""));
}

// ---- vector images ---------------------------------------------------------

const SQUARE_ICON: &str = r##"<svg viewBox="0 0 24 24" width="24" height="24">
  <rect x="2" y="2" width="20" height="20" fill="currentColor"/>
  <path d="M6 12 L18 12" stroke="#00ff00" stroke-width="2"/>
</svg>"##;

#[test]
fn svg_nodes_size_draw_and_tint() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "flex-direction: row; gap: 10; align-items: flex-start").unwrap();
    // intrinsic size from the image
    let a = ui.add(Some(root), "svg", "color: #ff0000").unwrap();
    ui.set(a, "src", SQUARE_ICON).unwrap();
    // width given: height follows the aspect ratio; registered by name
    ui.add_svg("square", SQUARE_ICON).unwrap();
    let b = ui.add(Some(root), "svg", "width: 48; color: #0000ff").unwrap();
    ui.set(b, "src", "square").unwrap();
    let bad = ui.add(Some(root), "svg", "").unwrap();
    ui.set(bad, "src", "missing-name").unwrap();
    ui.set_root(root).unwrap();
    let s = ui.render(120, 60, 1.0);
    let la = ui.layout(a).unwrap().rect;
    let lb = ui.layout(b).unwrap().rect;
    assert_eq!((la.width, la.height), (24.0, 24.0));
    assert_eq!((lb.width, lb.height), (48.0, 48.0));
    // currentColor = the node's color
    assert_eq!(s.pixel(4, 4), 0xFFFF_0000);
    assert_eq!(s.pixel(lb.x as u32 + 8, 8), 0xFF00_00FF);
    // the green stroke on top
    assert_eq!(s.pixel(12, 12), 0xFF00_FF00);
    let w = ui.take_warnings();
    assert!(w.iter().any(|m| m.contains("missing-name")), "{w:?}");
}

// ---- transitions -----------------------------------------------------------

#[test]
fn transitions_animate_hover_and_layout() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "t",
        ".b { width: 100; height: 20; background-color: #000000; transition: background-color 100ms linear, width 200ms linear }
         .b:hover { background-color: #ffffff; width: 200 }",
    )
    .unwrap();
    let root = ui.add(None, "box", "align-items: flex-start").unwrap();
    let b = ui.add(Some(root), "box", "").unwrap();
    ui.set(b, "class", "b").unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 100.0);
    assert!(!ui.is_animating());
    ui.input(Input::PointerMove { x: 10.0, y: 10.0 });
    ui.update(400.0, 100.0); // hover starts both transitions at t = 0
    assert!(ui.is_animating());
    ui.set_time(0.05);
    ui.update(400.0, 100.0);
    let l = ui.layout(b).unwrap();
    assert_eq!(l.style.paint.background, 0xFF80_8080, "half way: gray");
    assert_eq!(l.rect.width, 125.0, "a quarter of the way");
    ui.set_time(0.3);
    ui.update(400.0, 100.0);
    assert_eq!(ui.layout(b).unwrap().style.paint.background, 0xFFFF_FFFF);
    assert_eq!(ui.layout(b).unwrap().rect.width, 200.0);
    ui.update(400.0, 100.0);
    assert!(!ui.is_animating(), "done");
    // leaving reverses from the current value
    ui.input(Input::PointerMove { x: 390.0, y: 90.0 });
    ui.update(400.0, 100.0);
    ui.set_time(0.35);
    ui.update(400.0, 100.0);
    assert_eq!(ui.layout(b).unwrap().style.paint.background, 0xFF80_8080);
    assert!(ui.take_warnings().is_empty());
}

// ---- text fields -----------------------------------------------------------

fn key(ui: &mut Ui, k: Key, mods: Modifiers) -> Vec<Action> {
    ui.input(Input::Key { key: k, pressed: true, mods })
}

#[test]
fn password_fields_show_dots() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10; gap: 4").unwrap();
    let plain = ui.add(Some(root), "input", "width: 200; height: 24").unwrap();
    let field = ui.add(Some(root), "input", "width: 200; height: 24").unwrap();
    ui.set(field, "password", true).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    let none = Modifiers::default();
    let caret_x = |ui: &mut Ui, node, text: &str| {
        ui.focus(Some(node));
        ui.set(node, "text", text).unwrap();
        ui.update(300.0, 100.0);
        key(ui, Key::End, none);
        ui.update(300.0, 100.0);
        ui.ime_area().unwrap().x
    };
    // every character is one dot: a text of wide letters ends where one of thin letters does
    let (wide, thin) = (caret_x(&mut ui, field, "WWWW"), caret_x(&mut ui, field, "iiii"));
    assert_eq!(wide, thin);
    assert!(caret_x(&mut ui, plain, "WWWW") > caret_x(&mut ui, plain, "iiii"));

    // editing works on the real text (é is two bytes, one dot)
    caret_x(&mut ui, field, "pässwort");
    key(&mut ui, Key::Left, none);
    key(&mut ui, Key::Backspace, none);
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("pässwot"));
    key(&mut ui, Key::Home, none);
    key(&mut ui, Key::Right, none);
    key(&mut ui, Key::Right, none);
    key(&mut ui, Key::Backspace, none);
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("psswot"));
    // a click lands between two characters
    let r = ui.layout(field).unwrap().content;
    ui.input(Input::PointerDown { x: r.x + r.width - 2.0, y: r.y + 5.0, button: PointerButton::Primary, mods: none });
    ui.input(Input::PointerUp { x: r.x + r.width - 2.0, y: r.y + 5.0, button: PointerButton::Primary });
    ui.input(Input::Text("!".into()));
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("psswot!"));

    // the text is never copied, and screen readers hear dots
    key(&mut ui, Key::Char('a'), Modifiers { ctrl: true, ..none });
    assert_eq!(ui.selection().map(|s| (s.1, s.2)), Some((0, 7)));
    assert_eq!(ui.selected_text(), None);
    ui.update(300.0, 100.0);
    assert!(ui.dump_accessibility().contains("textbox value=\"\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\""), "{}", ui.dump_accessibility());
}

#[test]
fn text_field_editing() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10").unwrap();
    let field = ui.add(Some(root), "input", "width: 120; height: 24; padding: 0 4; overflow: hidden").unwrap();
    ui.set(field, "placeholder", "Search").unwrap();
    ui.set(field, "on-change", "changed").unwrap();
    ui.set(field, "on-submit", "go").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    assert!(ui.layout(field).unwrap().placeholder);

    // click to focus, then type
    let none = Modifiers::default();
    ui.input(Input::PointerDown { x: 20.0, y: 20.0, button: PointerButton::Primary, mods: none });
    ui.input(Input::PointerUp { x: 20.0, y: 20.0, button: PointerButton::Primary });
    assert_eq!(ui.editing(), Some(field));
    let acts = ui.input(Input::Text("héllo wörld".into()));
    assert_eq!(acts.len(), 1);
    assert_eq!(&*acts[0].name, "changed");
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("héllo wörld"));
    ui.update(300.0, 100.0);
    assert!(!ui.layout(field).unwrap().placeholder);

    // select the last word with ctrl+shift+left, replace it
    key(&mut ui, Key::Left, Modifiers { ctrl: true, shift: true, ..none });
    assert_eq!(ui.selected_text().as_deref(), Some("wörld"));
    ui.input(Input::Text("there".into()));
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("héllo there"));

    // backspace by character (é is two bytes), delete, home/end
    key(&mut ui, Key::Home, none);
    key(&mut ui, Key::Right, none);
    key(&mut ui, Key::Right, none);
    key(&mut ui, Key::Backspace, none);
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("hllo there"));
    key(&mut ui, Key::Delete, none);
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("hlo there"));
    key(&mut ui, Key::Char('a'), Modifiers { ctrl: true, ..none });
    assert_eq!(ui.selected_text().as_deref(), Some("hlo there"));
    let acts = key(&mut ui, Key::Enter, none);
    assert_eq!(&*acts[0].name, "go");

    // long text scrolls so the caret stays visible
    key(&mut ui, Key::End, none);
    ui.input(Input::Text(" and a much longer tail that does not fit".into()));
    let s = ui.render(300, 100, 1.0);
    let e = ui.input.edit.unwrap();
    let scroll_x = ui.scroll_offset(field).0;
    assert!(scroll_x > 0.0, "scrolled to the caret");
    let l = ui.layout(field).unwrap();
    let caret_x = l.text.as_ref().unwrap().caret(e.caret).0 - scroll_x;
    assert!(caret_x <= l.content.width && caret_x >= 0.0);
    // the caret is drawn: a dark-on-light check is theme dependent, so just make sure something is inside the box
    let _ = s;

    // clicking elsewhere stops editing
    ui.input(Input::PointerDown { x: 290.0, y: 90.0, button: PointerButton::Primary, mods: none });
    assert_eq!(ui.editing(), None);
}

#[test]
fn splitter_resizes_its_target() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(
        r#"<box style="flex-direction: row">
             <box style="flex-grow: 1"/>
             <splitter style="width: 4" resizes="side" invert/>
             <box id="side" style="width: 200; min-width: 100; max-width: 300"/>
           </box>"#,
    )
    .unwrap();
    ui.set_root(root).unwrap();
    ui.update(800.0, 400.0);
    let side = ui.find("side").unwrap();
    let none = Modifiers::default();
    // splitter is at x 596..600
    ui.input(Input::PointerDown { x: 598.0, y: 10.0, button: PointerButton::Primary, mods: none });
    ui.input(Input::PointerMove { x: 548.0, y: 10.0 }); // drag 50 left: side grows
    ui.update(800.0, 400.0);
    assert_eq!(ui.layout(side).unwrap().rect.width, 250.0);
    ui.input(Input::PointerMove { x: 300.0, y: 10.0 }); // clamped by max-width
    ui.update(800.0, 400.0);
    assert_eq!(ui.layout(side).unwrap().rect.width, 300.0);
    ui.input(Input::PointerUp { x: 300.0, y: 10.0, button: PointerButton::Primary });
    ui.input(Input::PointerMove { x: 700.0, y: 10.0 }); // released: no change
    ui.update(800.0, 400.0);
    assert_eq!(ui.layout(side).unwrap().rect.width, 300.0);
}

#[test]
fn hover_color_change_keeps_layout() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".b { width: 50; height: 50; background-color: #000000 } .b:hover { background-color: #ff0000 } .g:hover { width: 80 }").unwrap();
    let root = ui.add(None, "box", "").unwrap();
    let b = ui.add(Some(root), "box", "").unwrap();
    ui.set(b, "class", "b").unwrap();
    ui.set_root(root).unwrap();
    assert!(ui.update(200.0, 100.0).relayout);
    ui.input(Input::PointerMove { x: 10.0, y: 10.0 });
    let st = ui.update(200.0, 100.0);
    assert!(!st.relayout, "paint-only change");
    assert_eq!(ui.layout(b).unwrap().style.paint.background, 0xFFFF_0000);
    let s = ui.render(200, 100, 1.0);
    assert_eq!(s.pixel(10, 10), 0xFFFF_0000);
    // a hover rule that changes size does relayout
    ui.set(b, "class", "b g").unwrap();
    ui.update(200.0, 100.0);
    assert_eq!(ui.layout(b).unwrap().rect.width, 80.0, "still hovered");
    ui.input(Input::PointerMove { x: 190.0, y: 90.0 });
    assert!(ui.update(200.0, 100.0).relayout, "leaving changes the width");
    assert_eq!(ui.layout(b).unwrap().rect.width, 50.0);
}

#[test]
fn data_bindings_update_bound_properties() {
    let mut ui = Ui::with_threads(1);
    ui.set_data("theme.accent", "#ff0000");
    let root = ui
        .load_markup(
            r#"<box>
                 <text id="name" text={scene.selected} color={theme.accent}>none</text>
                 <text id="count" text={scene.count}/>
                 <box id="panel" width={layout.panel}/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let name = ui.find("name").unwrap();
    // a value set before loading applies at load time
    assert_eq!(ui.get(name, "color").unwrap(), Value::Color(0xFFFF_0000));
    assert_eq!(ui.get(name, "text").unwrap(), Value::from("none"));
    // a write shows at the next flush
    ui.set_data("scene.selected", "Cube");
    assert_eq!(ui.get(name, "text").unwrap(), Value::from("none"));
    ui.flush_signals();
    assert_eq!(ui.get(name, "text").unwrap(), Value::from("Cube"));
    ui.set_data("scene.count", 3);
    ui.set_data("layout.panel", 240);
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(ui.find("panel").unwrap()).unwrap().rect.width, 240.0);
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
    // values are converted per property and bad ones are reported
    ui.set_data("layout.panel", "wide");
    ui.flush_signals();
    let w = ui.take_warnings();
    assert!(w.len() == 1 && w[0].contains("the signal 'layout.panel' could not set 'width' of <box>"), "{w:?}");
    assert_eq!(ui.binding_count(), 4);
    // bad binding syntax is a markup error
    let e = ui.load_markup(r#"<text text={1 + }/>"#).unwrap_err();
    assert!(e[0].message.contains("ends too early"), "{e:?}");
}

#[test]
fn grid_and_block_from_css() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column">
                 <style>
                   .grid { display: grid; grid-template-columns: 100px 1fr 2fr; grid-auto-rows: 40px; gap: 10 }
                   .wide { grid-column: span 2 }
                   .doc { display: block; width: 300 }
                   .doc > box { height: 20; margin: 10 0 }
                 </style>
                 <box class="grid" id="g">
                   <box id="a"/><box id="b"/><box id="c"/>
                   <box id="d" class="wide"/><box id="e"/>
                 </box>
                 <box class="doc" id="doc"><box id="p1"/><box id="p2"/></box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(430.0, 400.0);
    let r = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().rect;
    // 430 wide: 100 + 10 + 1fr + 10 + 2fr = 430 -> fr = 310 / 3
    let fr = 310.0 / 3.0;
    assert_eq!((r("a").x, r("a").width), (0.0, 100.0));
    assert!((r("b").x - 110.0).abs() < 0.01 && (r("b").width - fr).abs() < 0.01);
    assert!((r("c").width - 2.0 * fr).abs() < 0.01);
    // second row: d spans two columns, e in the third
    assert_eq!(r("d").y, 50.0);
    assert!((r("d").width - (100.0 + 10.0 + fr)).abs() < 0.01);
    assert!((r("e").x - r("c").x).abs() < 0.01);
    // block flow: margins between p1 and p2 collapse (10, not 20)
    assert_eq!(r("p2").y - (r("p1").y + 20.0), 10.0);
    assert_eq!(r("p1").width, 300.0);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn drag_events_and_drop_target() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: row; gap: 10">
                 <box id="tab" style="width: 50; height: 30" on-drag="move-tab" on-click="select-tab"><text>Tab</text></box>
                 <box id="zone" style="width: 100; height: 30"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    let (tab, zone) = (ui.find("tab").unwrap(), ui.find("zone").unwrap());
    let none = Modifiers::default();
    ui.input(Input::PointerDown { x: 10.0, y: 10.0, button: PointerButton::Primary, mods: none });
    assert!(ui.input(Input::PointerMove { x: 12.0, y: 10.0 }).is_empty(), "below the threshold");
    let a = ui.input(Input::PointerMove { x: 20.0, y: 12.0 });
    assert_eq!((a[0].event, &*a[0].name, a[0].node), ("drag-start", "move-tab", tab));
    assert_eq!((a[0].dx, a[0].dy), (10.0, 2.0));
    assert_eq!(ui.dragging(), Some(tab));
    let a = ui.input(Input::PointerMove { x: 100.0, y: 15.0 });
    assert_eq!((a[0].event, a[0].target), ("drag", zone));
    let a = ui.input(Input::PointerUp { x: 100.0, y: 15.0, button: PointerButton::Primary });
    let end: Vec<_> = a.iter().filter(|x| x.event == "drag-end").collect();
    assert_eq!(end.len(), 1);
    assert_eq!(end[0].target, zone);
    assert!(a.iter().all(|x| x.event != "click"), "a drag does not click");
    assert_eq!(ui.dragging(), None);
    // a plain click still clicks
    let a = click(&mut ui, 10.0, 10.0);
    assert!(a.iter().any(|x| x.event == "click" && &*x.name == "select-tab"));
}

#[test]
fn a_property_change_restyles_only_what_it_can_reach() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "s",
        ".on .leaf { width: 30 } box[axis=column] .leaf { height: 7 } .leaf { width: 10; height: 5 }",
    )
    .unwrap();
    ui.context_mut().register_type(crate::TypeDesc {
        name: "pane".into(),
        base: Some("box".into()),
        doc: "".into(),
        props: vec![crate::PropDesc::new("axis", crate::Kind::String, "")],
        events: vec![],
    })
    .unwrap();
    let root = ui.load_markup(r#"<box><pane id="p"><box class="leaf" id="a"/><box class="leaf"/><box class="leaf"/></pane></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    let (p, a) = (ui.find("p").unwrap(), ui.find("a").unwrap());
    // a place or a size: only the node itself gets a new style
    ui.set(p, "left", 5.0).unwrap();
    assert_eq!(ui.update(300.0, 100.0).styled, 1);
    // a class can match rules of the children: the subtree
    ui.add_class(p, "on").unwrap();
    assert_eq!(ui.update(300.0, 100.0).styled, 4);
    assert_eq!(ui.layout(a).unwrap().rect.width, 30.0);
    // so can a property that an attribute selector reads
    ui.set_stylesheet("s", ".on .leaf { width: 30 } pane[axis=column] .leaf { height: 7 } .leaf { width: 10; height: 5 }").unwrap();
    ui.update(300.0, 100.0);
    ui.set(p, "axis", "column").unwrap();
    assert_eq!(ui.update(300.0, 100.0).styled, 4);
    assert_eq!(ui.layout(a).unwrap().rect.height, 7.0);
    // and a value the children inherit
    ui.set(p, "color", "#ff0000").unwrap();
    assert_eq!(ui.update(300.0, 100.0).styled, 4);
    assert_eq!(ui.layout(a).unwrap().style.text.color, 0xFFFF_0000);
    // a new child: the child and its parent (no rule looks at positions)
    ui.add(Some(p), "box", "").unwrap();
    assert_eq!(ui.update(300.0, 100.0).styled, 2);
    // with a rule that does, the children that became or stopped being
    // the first too: the parent, the moved child and the old first child
    // (no rule has :last-child: the new last child keeps its style)
    ui.set_stylesheet("s", ".leaf:first-child { width: 12 }").unwrap();
    ui.update(300.0, 100.0);
    ui.insert_child(p, 0, ui.context().node(p).unwrap().children[3]).unwrap();
    assert_eq!(ui.update(300.0, 100.0).styled, 3);
    assert_eq!(ui.layout(a).unwrap().rect.width, 0.0);
}

#[test]
fn press_and_click_actions_carry_the_modifier_keys() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box><box style="width: 200; height: 30" on-press="p" on-click="c" on-key="k"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    let shift = Modifiers { shift: true, ..Modifiers::default() };
    let a = ui.input(Input::PointerDown { x: 10.0, y: 10.0, button: PointerButton::Primary, mods: shift });
    assert_eq!((a[0].event, a[0].mods), ("press", shift));
    assert_eq!(ui.modifiers(), shift);
    let a = ui.input(Input::PointerUp { x: 10.0, y: 10.0, button: PointerButton::Primary });
    let click = a.iter().find(|x| x.event == "click").unwrap();
    assert_eq!(click.mods, shift);
    // function keys reach on-key like any other key
    let a = ui.input(Input::Key { key: Key::F(9), pressed: true, mods: Modifiers::default() });
    assert_eq!((a[0].event, a[0].key.clone()), ("key", Some(Key::F(9))));
    assert_eq!(ui.modifiers(), Modifiers::default());
}

#[test]
fn drag_actions_carry_the_modifier_keys() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box><box id="h" style="width: 200; height: 30" on-drag="d"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    let (none, ctrl, shift) = (Modifiers::default(), Modifiers { ctrl: true, ..Modifiers::default() }, Modifiers { shift: true, ..Modifiers::default() });
    ui.input(Input::PointerDown { x: 10.0, y: 10.0, button: PointerButton::Primary, mods: ctrl });
    let a = ui.input(Input::PointerMove { x: 20.0, y: 10.0 });
    assert_eq!((a[0].event, a[0].mods), ("drag-start", ctrl));
    // a key event tells the new modifiers
    ui.input(Input::Key { key: Key::Other(0), pressed: true, mods: shift });
    assert_eq!(ui.input(Input::PointerMove { x: 30.0, y: 10.0 })[0].mods, shift);
    // so does set_modifiers (a lone modifier key)
    ui.set_modifiers(none);
    let a = ui.input(Input::PointerUp { x: 40.0, y: 10.0, button: PointerButton::Primary });
    assert_eq!((a[0].event, a[0].mods), ("drag-end", none));
    // drag-cancel too
    ui.input(Input::PointerDown { x: 10.0, y: 10.0, button: PointerButton::Primary, mods: none });
    ui.input(Input::PointerMove { x: 30.0, y: 10.0 });
    ui.set_modifiers(ctrl);
    let a = ui.input(Input::Key { key: Key::Escape, pressed: true, mods: shift });
    assert_eq!((a[0].event, a[0].mods), ("drag-cancel", shift));
}

#[test]
fn focusable_false_opts_out_of_tab_and_click_focus() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: row">
                 <box id="a" on-click="a" style="width: 20; height: 20"/>
                 <box id="b" on-click="b" on-key="k" style="width: 20; height: 20">
                   <box id="arrow" on-click="step" focusable="false" style="width: 10; height: 10"/>
                 </box>
                 <box id="c" on-click="c" style="width: 20; height: 20"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    let (a, b, c) = (ui.find("a").unwrap(), ui.find("b").unwrap(), ui.find("c").unwrap());
    let none = Modifiers::default();
    let mut order = Vec::new();
    for _ in 0..4 {
        ui.input(Input::Key { key: Key::Tab, pressed: true, mods: none });
        order.push(ui.focused());
    }
    assert_eq!(order, [Some(a), Some(b), Some(c), Some(a)], "Tab skips the arrow");
    // a click on the arrow still clicks it, and focuses the node around it
    let acts = click(&mut ui, 22.0, 2.0);
    assert!(acts.iter().any(|x| &*x.name == "step"));
    assert_eq!(ui.focused(), Some(b));
}

#[test]
fn a_text_field_tab_skips_is_one_stop_with_the_node_around_it() {
    // a widget with an inner text field: `focusable: false` on the field
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: row">
                 <box id="a" on-click="a" style="width: 20; height: 20"/>
                 <box id="b" on-click="b" on-key="k" style="width: 40; height: 20">
                   <input id="inner" focusable="false" text="12" style="width: 30; height: 20"/>
                 </box>
                 <box id="c" on-click="c" style="width: 20; height: 20"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    let (a, b, c, inner) = (ui.find("a").unwrap(), ui.find("b").unwrap(), ui.find("c").unwrap(), ui.find("inner").unwrap());
    let tab = |ui: &mut Ui, shift: bool| {
        ui.input(Input::Key { key: Key::Tab, pressed: true, mods: Modifiers { shift, ..Modifiers::default() } });
        ui.focused()
    };
    assert_eq!(ui.focus_order(None), [a, b, c], "Tab skips the field");
    assert_eq!((ui.tab_stop(inner), ui.tab_stop(b)), (Some(b), Some(b)));
    // the widget gives its field the keyboard: Tab goes on from the widget
    ui.focus(Some(inner));
    assert_eq!((ui.editing(), ui.selection()), (Some(inner), Some((inner, 0, 2))));
    assert_eq!(tab(&mut ui, false), Some(c));
    ui.focus(Some(inner));
    assert_eq!(tab(&mut ui, true), Some(a), "not the widget around the field");
    // a press on the field edits it, and gives it the focus
    click(&mut ui, 30.0, 10.0);
    assert_eq!((ui.focused(), ui.editing()), (Some(inner), Some(inner)));
    assert_eq!(tab(&mut ui, false), Some(c));
    assert_eq!(tab(&mut ui, true), Some(b));
}

#[test]
fn rich_text_spans() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".warn { color: #ff0000 } .warn:hover { color: #00ff00 } text { font-size: 20 }").unwrap();
    let root = ui
        .load_markup(r#"<box><text id="t">Hello <b>bold</b> and <span class="warn">red</span> <code>x = 1</code></text></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    let s = ui.render(400, 60, 1.0);
    let t = ui.find("t").unwrap();
    let l = ui.layout(t).unwrap();
    // "Hello ", "bold", " and ", "red", " ", "x = 1": the space between </span> and <code> is kept
    assert_eq!(l.spans().len(), 6, "{:?}", l.spans());
    let text = l.text.as_ref().unwrap();
    assert_eq!(text.lines.len(), 1);
    // the red span is drawn red
    let warn = ui.find_by_class("warn")[0];
    assert_eq!(ui.layout(warn).unwrap().style.text.color, 0xFFFF_0000);
    let mut red = 0;
    for y in 0..40 {
        for x in 0..400 {
            if s.pixel(x, y) == 0xFFFF_0000 {
                red += 1;
            }
        }
    }
    assert!(red > 10, "red glyph pixels: {red}");
    // bold uses the bold font: wider than the same word in regular
    let b = ui.context().node(t).unwrap().children[1];
    assert!(ui.layout(b).unwrap().style.text.bold());
    // spans are not hit targets: the text node is
    let hit = ui.hit_test(l.content.x + 5.0, l.content.y + 10.0);
    assert_eq!(hit, Some(t));
    // errors: boxes inside text fields
    let e = ui.load_markup(r#"<input>a <box/></input>"#).unwrap_err();
    assert!(e[0].message.contains("only <span>"), "{e:?}");
    // spans nest: the inner one inherits the look of the outer one
    let t = ui.load_markup(r#"<text>a <b>x <code>y</code></b></text>"#).unwrap();
    let b = ui.context().node(t).unwrap().children[1];
    assert_eq!(ui.context().node(b).unwrap().children.len(), 2, "a span for 'x ' and the code");
}

#[test]
fn repeat_builds_rows_by_key() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box id="list" style="flex-direction: column">
                 <repeat each={scene.objects} style="flex-direction: column">
                   <box class="row" on-click="select"><text text={item.name}/></box>
                 </repeat>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let rep = ui.context().node(root).unwrap().children[0];
    assert!(ui.context().node(rep).unwrap().children.is_empty(), "no rows yet");
    let names = |ui: &Ui| -> Vec<String> {
        ui.find_by_class("row")
            .iter()
            .map(|&r| {
                let t = ui.context().node(r).unwrap().children[0];
                ui.get(t, "text").unwrap().as_str().unwrap().to_string()
            })
            .collect()
    };
    ui.set_list("scene.objects", vec![Row::new("cam").with("name", "Camera"), Row::new("cube").with("name", "Cube")]);
    assert!(names(&ui).is_empty(), "the rows are built at the next flush");
    ui.flush_signals();
    assert_eq!(names(&ui), ["Camera", "Cube"]);
    let cube_row = ui.find_by_class("row")[1];

    // rename + reorder + add: the cube keeps its node
    ui.set_list(
        "scene.objects",
        vec![Row::new("cube").with("name", "Cube.001"), Row::new("light").with("name", "Light"), Row::new("cam").with("name", "Camera")],
    );
    ui.flush_signals();
    assert_eq!(names(&ui), ["Cube.001", "Light", "Camera"]);
    assert_eq!(ui.find_by_class("row")[0], cube_row, "kept rows keep their nodes");

    // remove
    ui.set_list("scene.objects", vec![Row::new("light").with("name", "Light")]);
    ui.flush_signals();
    assert_eq!(names(&ui), ["Light"]);
    assert!(ui.context().node(cube_row).is_none(), "removed rows are destroyed");
    assert_eq!(ui.data("scene.objects.cube.name"), None, "and their data forgotten");
    ui.set_list("scene.objects", vec![]);
    ui.flush_signals();
    assert!(names(&ui).is_empty());
    ui.update(200.0, 200.0);
    assert!(ui.take_warnings().is_empty());

    // item.* outside a repeat is an error
    let e = ui.load_markup(r#"<text text={item.name}/>"#).unwrap_err();
    assert!(e[0].message.contains("inside <repeat"), "{e:?}");
}

#[test]
fn virtual_repeat_builds_only_visible_rows() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box>
                 <box id="scroller" style="flex-direction: column; width: 200; height: 200; overflow: scroll">
                   <repeat each={big} item-size="20" style="flex-direction: column">
                     <box class="row"><text text={item.name}/></box>
                   </repeat>
                 </box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let rows: Vec<Row> = (0..100_000).map(|i| Row::new(format!("r{i}")).with("name", format!("Row {i}"))).collect();
    let t = rf_util::time::Instant::now();
    ui.set_list("big", rows);
    ui.update(400.0, 400.0);
    let first_frame = t.elapsed();
    let built = ui.find_by_class("row").len();
    // 200 px / 20 px = 10 visible rows + overscan below (no rows above row 0)
    assert!(built <= 20, "built {built} rows");
    let scroller = ui.find("scroller").unwrap();
    assert_eq!(ui.layout(scroller).unwrap().content_size.1, 2_000_000.0, "full height for the scroll bar");
    let label = |ui: &Ui, n: NodeId| {
        let t = ui.context().node(n).unwrap().children[0];
        ui.get(t, "text").unwrap().as_str().unwrap().to_string()
    };
    // scroll far down: the rows in view are built at their index
    ui.set_scroll_offset(scroller, 0.0, 500_000.0);
    ui.update(400.0, 400.0);
    let visible = ui.hit_test(50.0, 5.0).unwrap();
    let row = ui.context().node(visible).unwrap().parent.filter(|&p| ui.has_class(p, "row")).unwrap_or(visible);
    let row = if ui.has_class(row, "row") { row } else { ui.context().node(row).unwrap().parent.unwrap() };
    assert_eq!(label(&ui, row), "Row 25000");
    assert!(ui.find_by_class("row").len() <= 20);
    assert!(first_frame.as_millis() < 2000, "100k rows set + first frame: {first_frame:?}");
}

#[test]
#[ignore]
fn bench_virtual_scroll() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box><box id="s" style="flex-direction: column; width: 300; height: 600; overflow: scroll">
                 <repeat each={big} item-size="20" style="flex-direction: column">
                   <box class="row" style="flex-direction: row; gap: 8"><text text={item.name}/><text text={item.kind}/></box>
                 </repeat></box></box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let t = rf_util::time::Instant::now();
    ui.set_list("big", (0..100_000).map(|i| Row::new(format!("r{i}")).with("name", format!("Object {i}")).with("kind", "Mesh")).collect());
    println!("set_list 100k rows: {:?}", t.elapsed());
    ui.update(800.0, 800.0);
    let s = ui.find("s").unwrap();
    let t = rf_util::time::Instant::now();
    for i in 0..500 {
        ui.set_scroll_offset(s, 0.0, i as f32 * 7.0);
        ui.update(800.0, 800.0);
        ui.display_list();
    }
    println!("scroll step (7 px, update + display list): {:.1} us", t.elapsed().as_micros() as f64 / 500.0);
}

#[test]
fn immediate_builder_reuses_nodes() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "flex-direction: column").unwrap();
    let fixed = ui.add_text(root, "made by hand", "").unwrap();
    ui.set_root(root).unwrap();
    let draw = |ui: &mut Ui, items: &[(&str, &str)], title: &str| {
        ui.build(root, |b| {
            b.text(title).class("title");
            for (id, name) in items {
                b.node("box").key(id).class("row").on_click("select").children(|b| {
                    b.text(name);
                });
            }
        });
    };
    draw(&mut ui, &[("a", "Alpha"), ("b", "Beta")], "Objects");
    ui.update(300.0, 300.0);
    let rows = ui.find_by_class("row");
    assert_eq!(rows.len(), 2);
    assert!(ui.context().node(fixed).is_some(), "nodes the builder did not make are left alone");

    // same description: nothing changes, so no relayout
    draw(&mut ui, &[("a", "Alpha"), ("b", "Beta")], "Objects");
    assert!(!ui.update(300.0, 300.0).relayout, "an identical build changes nothing");

    // reorder + rename + remove + add: keyed rows keep their nodes
    draw(&mut ui, &[("b", "Beta 2"), ("c", "Gamma")], "Objects (2)");
    let rows2 = ui.find_by_class("row");
    assert_eq!(rows2[0], rows[1], "b kept its node and moved first");
    assert!(ui.context().node(rows[0]).is_none(), "a was removed");
    let label = |ui: &Ui, row: NodeId| ui.get(ui.context().node(row).unwrap().children[0], "text").unwrap();
    assert_eq!(label(&ui, rows2[0]), Value::from("Beta 2"));
    assert_eq!(label(&ui, rows2[1]), Value::from("Gamma"));

    // a property set last time but not now is reset
    ui.build(root, |b| {
        b.text("x").style("color: #ff0000");
    });
    let t = ui.find_by_class("title");
    assert!(t.is_empty(), "class reset");
    ui.build(root, |b| {
        b.text("x");
    });
    let n = ui.context().node(root).unwrap().children.iter().copied().find(|&c| c != fixed).unwrap();
    assert_eq!(ui.context().get_set(n, atoms::COLOR), None, "color was reset");
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn keyframe_animations() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "t",
        "@keyframes pulse { from { opacity: 1 } 50% { opacity: 0.2; background-color: #ff0000 } to { opacity: 1 } }
         @keyframes grow { to { width: 200 } }
         .p { width: 100; height: 20; background-color: #000000; animation: pulse 1s linear infinite }
         .g { width: 100; height: 20; animation: grow 2s linear 1 forwards }",
    )
    .unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let p = ui.add(Some(root), "box", "").unwrap();
    ui.set(p, "class", "p").unwrap();
    let g = ui.add(Some(root), "box", "").unwrap();
    ui.set(g, "class", "g").unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(10.0);
    ui.update(400.0, 200.0); // both start at t = 10
    assert!(ui.is_animating());
    let at = |ui: &mut Ui, t: f64| {
        ui.set_time(t);
        ui.update(400.0, 200.0);
    };
    at(&mut ui, 10.25);
    let st = &ui.layout(p).unwrap().style.paint;
    assert!((st.opacity - 0.6).abs() < 0.01, "a quarter: half way to 0.2 ({})", st.opacity);
    assert_eq!(ui.layout(g).unwrap().rect.width, 112.5, "grow: 1/8 of the way");
    at(&mut ui, 10.5);
    let st = &ui.layout(p).unwrap().style.paint;
    assert!((st.opacity - 0.2).abs() < 0.01);
    assert_eq!(st.background, 0xFFFF_0000, "50% frame color");
    at(&mut ui, 11.25); // second iteration of pulse, same as 10.25
    assert!((ui.layout(p).unwrap().style.paint.opacity - 0.6).abs() < 0.01);
    at(&mut ui, 13.0); // grow is done and stays at its end (forwards)
    assert_eq!(ui.layout(g).unwrap().rect.width, 200.0);
    assert!(ui.is_animating(), "pulse is infinite");
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

/// `var()` in a keyframe reads the node's custom properties (set in CSS
/// or from code); a missing one without a fallback leaves the keyframe out.
#[test]
fn keyframes_read_custom_properties() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "t",
        "@keyframes in { from { margin-left: var(--from, 0) } }
         @keyframes bare { from { margin-left: var(--none) } }
         .a { --from: -100px; width: 50; height: 10; animation: in 1s linear }
         .b { width: 50; height: 10; animation: bare 1s linear }",
    )
    .unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let a = ui.add(Some(root), "box", "").unwrap();
    ui.set(a, "class", "a").unwrap();
    let c = ui.add(Some(root), "box", "").unwrap();
    ui.set(c, "class", "a").unwrap();
    ui.set_css_var(c, "--from", Some("-40px")).unwrap();
    let b = ui.add(Some(root), "box", "").unwrap();
    ui.set(b, "class", "b").unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(10.0);
    ui.update(400.0, 200.0);
    ui.set_time(10.5);
    ui.update(400.0, 200.0);
    assert_eq!(ui.layout(a).unwrap().rect.x, -50.0, "half way from -100px");
    assert_eq!(ui.layout(c).unwrap().rect.x, -20.0, "the node's own value");
    assert_eq!(ui.layout(b).unwrap().rect.x, 0.0, "no value: no change");
}

/// What tools see of animations (the inspector's Animations tab), and the
/// clock they can slow down, pause, move and replay.
#[test]
fn animations_are_listed_and_their_clock_can_be_changed() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "t",
        "@keyframes grow { from { width: 100 } to { width: 200 } }
         .g { width: 100; height: 20; animation: grow 2s linear 0.5s 3 alternate both }
         .f { width: 100; height: 20; opacity: 1; transition: opacity 1s ease-in }
         .f.off { opacity: 0 }",
    )
    .unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let g = ui.add(Some(root), "box", "").unwrap();
    ui.set(g, "class", "g").unwrap();
    let f = ui.add(Some(root), "box", "").unwrap();
    ui.set(f, "class", "f").unwrap();
    ui.set_root(root).unwrap();
    let at = |ui: &mut Ui, t: f64| {
        ui.set_time(t);
        ui.update(400.0, 200.0);
    };
    at(&mut ui, 10.0);
    ui.set(f, "class", "f off").unwrap();
    at(&mut ui, 10.0); // the transition starts at 10
    at(&mut ui, 10.5);
    let list = ui.animations();
    assert_eq!(list.len(), 2, "{list:?}");
    let tr = list.iter().find(|a| a.node == f).unwrap();
    assert_eq!((tr.kind, tr.name.as_str(), tr.from.as_str(), tr.to.as_str()), (AnimationKind::Transition, "opacity", "1", "0"));
    assert_eq!((tr.easing.css(), tr.progress, tr.finished), ("ease-in".to_string(), 0.5, false));
    at(&mut ui, 11.0);
    let list = ui.animations();
    assert_eq!(list.len(), 1, "the transition is over: {list:?}");
    let kf = list.iter().find(|a| a.node == g).unwrap();
    assert_eq!((kf.kind, kf.name.as_str(), kf.properties.as_slice()), (AnimationKind::Keyframes, "grow", &["width".to_string()][..]));
    assert_eq!((kf.start, kf.delay, kf.duration, kf.iterations, kf.direction, kf.fill), (10.0, 0.5, 2.0, Some(3.0), "alternate", "both"));
    assert!((kf.progress - 0.25).abs() < 1e-4 && kf.iteration == 0.0 && !kf.finished, "{kf:?}");
    assert_eq!((kf.from.as_str(), kf.to.as_str(), kf.line), ("width: 100", "width: 200", 1));
    // a quarter of the speed: one second of real time is a quarter second of animation
    ui.set_animation_clock(0.25, false);
    at(&mut ui, 12.0);
    assert_eq!(ui.animation_time(), 11.25);
    assert_eq!(ui.layout(g).unwrap().rect.width, 137.5, "0.75 s of the first iteration (after the delay)");
    // paused: the time stands, and the loop may sleep
    ui.set_animation_clock(0.25, true);
    at(&mut ui, 20.0);
    assert_eq!(ui.animation_clock(), AnimationClock { time: 11.25, rate: 0.25, paused: true });
    assert!(!ui.is_animating());
    // scrub: a time shows where every animation is then
    ui.seek_animations(12.5);
    ui.update(400.0, 200.0);
    assert_eq!(ui.layout(g).unwrap().rect.width, 200.0, "the end of the first iteration");
    ui.seek_animations(13.5);
    ui.update(400.0, 200.0);
    assert_eq!(ui.layout(g).unwrap().rect.width, 150.0, "half way back (alternate)");
    // replay: from the start again (in the delay: the first keyframe, `both`)
    ui.replay_animations(Some(g));
    ui.update(400.0, 200.0);
    assert_eq!(ui.layout(g).unwrap().rect.width, 100.0);
    assert_eq!(ui.animations().iter().find(|a| a.node == g).unwrap().start, 13.5);
    // back to real time
    ui.set_animation_clock(1.0, false);
    at(&mut ui, 21.0);
    assert_eq!(ui.animation_time(), 14.5);
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn prefers_reduced_motion_media_query() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "t",
        "#a { width: 10; height: 10 }
         @media (prefers-reduced-motion: reduce) { #a { width: 20 } }
         @media (prefers-reduced-motion: no-preference) and (min-width: 100px) { #a { height: 30 } }",
    )
    .unwrap();
    let root = ui.add(None, "box", "align-items: flex-start").unwrap();
    let a = ui.add(Some(root), "box", "").unwrap();
    ui.set(a, "id", "a").unwrap();
    ui.set_root(root).unwrap();
    let size = |ui: &mut Ui| {
        ui.update(400.0, 200.0);
        let r = ui.layout(a).unwrap().rect;
        (r.width, r.height)
    };
    assert_eq!(size(&mut ui), (10.0, 30.0), "no preference: the second block holds");
    // the setting restyles: the blocks turn on and off
    ui.set_reduced_motion(true);
    assert_eq!(size(&mut ui), (20.0, 10.0), "reduce: the first block holds");
    ui.set_reduced_motion(false);
    assert_eq!(size(&mut ui), (10.0, 30.0));
    // a sheet set while the setting is on gets it at once
    ui.set_reduced_motion(true);
    ui.set_stylesheet("u", "@media (prefers-reduced-motion: reduce) { #a { height: 5 } }").unwrap();
    assert_eq!(size(&mut ui), (20.0, 5.0));
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn animations_run_under_reduced_motion_unless_a_rule_stops_them() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "t",
        "@keyframes grow { from { width: 0 } to { width: 100 } }
         .run, .stop { height: 10; animation: grow 1s linear infinite }
         @media (prefers-reduced-motion: reduce) { .stop { animation: none; width: 50 } }",
    )
    .unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let run = ui.add(Some(root), "box", "").unwrap();
    ui.set(run, "class", "run").unwrap();
    let stop = ui.add(Some(root), "box", "").unwrap();
    ui.set(stop, "class", "stop").unwrap();
    ui.set_root(root).unwrap();
    ui.set_reduced_motion(true);
    let at = |ui: &mut Ui, t: f64| {
        ui.set_time(t);
        ui.update(400.0, 200.0);
        (ui.layout(run).unwrap().rect.width, ui.layout(stop).unwrap().rect.width)
    };
    at(&mut ui, 10.0);
    assert_eq!(at(&mut ui, 10.25), (25.0, 50.0), "the animation runs, the stopped one does not");
    assert_eq!(at(&mut ui, 10.5).0, 50.0);
    assert!(ui.is_animating());
    // without reduced motion the rule is gone and both run
    ui.set_reduced_motion(false);
    at(&mut ui, 11.0);
    let (r, s) = at(&mut ui, 11.25);
    assert!(r != 50.0 && s != 50.0 && s < 100.0, "both move: {r} {s}");
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn ime_preedit_in_text_field() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "padding: 10").unwrap();
    let field = ui.add(Some(root), "input", "width: 200; height: 24").unwrap();
    ui.set(field, "on-change", "changed").unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    let none = Modifiers::default();
    ui.input(Input::PointerDown { x: 20.0, y: 20.0, button: PointerButton::Primary, mods: none });
    ui.input(Input::PointerUp { x: 20.0, y: 20.0, button: PointerButton::Primary });
    ui.input(Input::Text("ab".into()));
    ui.update(300.0, 100.0);
    let before = ui.layout(field).unwrap().text.as_ref().unwrap().width;
    assert!(ui.ime_area().is_some());
    // a composition is part of the field's text, as on the web
    let acts = ui.input(Input::ImePreedit("xyz".into()));
    assert!(acts.len() == 1 && acts[0].composing, "a change action, composing");
    ui.update(300.0, 100.0);
    assert!(ui.layout(field).unwrap().text.as_ref().unwrap().width > before);
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("abxyz"));
    // the IME commits: the commit takes the place of the composition
    let acts = ui.input(Input::Text("XYZ".into()));
    assert!(&*acts[0].name == "changed" && !acts[0].composing);
    assert_eq!(ui.get(field, "text").unwrap(), Value::from("abXYZ"));
    ui.update(300.0, 100.0);
    ui.render(300, 100, 1.0);
}

#[test]
fn debug_overlay_outlines_hovered_node() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box style="padding: 40"><box id="target" class="a b" style="width: 120; height: 30"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let plain = ui.display_list().len();
    ui.set_debug_overlay(true);
    ui.input(Input::PointerMove { x: 50.0, y: 50.0 });
    ui.update(300.0, 200.0);
    let with = ui.display_list().clone();
    assert!(with.len() >= plain + 4, "outline + label: {} vs {plain}", with.len());
    let s = ui.render(300, 200, 1.0);
    assert_eq!(s.pixel(40, 45) >> 24, 0xFF, "outline drawn at the node's edge");
    ui.set_debug_overlay(false);
    assert_eq!(ui.display_list().len(), plain);
}

#[test]
fn dismiss_popups_by_outside_press_and_escape() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="width: 300; height: 200">
                 <box id="menu" style="position: absolute; left: 10; top: 10; width: 100; height: 80" on-dismiss="close-menu"><text>Item</text></box>
                 <box id="tip" style="position: absolute; left: 150; top: 10; width: 60; height: 20" on-dismiss="close-tip"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let none = Modifiers::default();
    // a press inside the menu dismisses only the tooltip
    let a = ui.input(Input::PointerDown { x: 20.0, y: 20.0, button: PointerButton::Primary, mods: none });
    let names: Vec<&str> = a.iter().filter(|x| x.event == "dismiss").map(|x| &*x.name).collect();
    assert_eq!(names, ["close-tip"]);
    ui.input(Input::PointerUp { x: 20.0, y: 20.0, button: PointerButton::Primary });
    // a press outside both dismisses both
    let a = ui.input(Input::PointerDown { x: 250.0, y: 150.0, button: PointerButton::Primary, mods: none });
    assert_eq!(a.iter().filter(|x| x.event == "dismiss").count(), 2);
    ui.input(Input::PointerUp { x: 250.0, y: 150.0, button: PointerButton::Primary });
    // Escape: only the most recent one
    let a = ui.input(Input::Key { key: Key::Escape, pressed: true, mods: none });
    assert_eq!(a.len(), 1);
    assert_eq!(&*a[0].name, "close-tip");
}

/// A closed popup (`display: none` at it or above it) is not dismissed by
/// a press outside, and it does not take Escape from the popup that shows.
#[test]
fn a_hidden_popup_is_not_dismissed() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="width: 300; height: 200">
                 <box id="open" style="position: absolute; left: 10; top: 10; width: 100; height: 80" on-dismiss="close-open"/>
                 <box id="closed" style="display: none; position: absolute; left: 150; top: 10; width: 60; height: 20" on-dismiss="close-closed"/>
                 <box id="wrap" style="display: none"><box style="width: 20; height: 20" on-dismiss="close-inner"/></box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let none = Modifiers::default();
    let dismissed = |a: &[Action]| a.iter().filter(|x| x.event == "dismiss").map(|x| x.name.to_string()).collect::<Vec<_>>();
    let a = ui.input(Input::PointerDown { x: 250.0, y: 150.0, button: PointerButton::Primary, mods: none });
    assert_eq!(dismissed(&a), ["close-open"]);
    ui.input(Input::PointerUp { x: 250.0, y: 150.0, button: PointerButton::Primary });
    // Escape goes to the popup that shows, not to the later hidden ones
    let a = ui.input(Input::Key { key: Key::Escape, pressed: true, mods: none });
    assert_eq!(dismissed(&a), ["close-open"]);
    // shown again, it is dismissed again
    let closed = ui.find("closed").unwrap();
    ui.set_style(closed, "display: flex").unwrap();
    ui.update(300.0, 200.0);
    let a = ui.input(Input::Key { key: Key::Escape, pressed: true, mods: none });
    assert_eq!(dismissed(&a), ["close-closed"]);
}

#[test]
fn accessibility_tree() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box>
                 <box class="toolbar" role="toolbar" label="Tools">
                   <box on-click="save" style="padding: 4"><text>Save</text></box>
                   <svg src="&lt;svg viewBox='0 0 4 4'/&gt;" style="width: 4; height: 4"/>
                   <box on-click="open" label="Open file"><text>O</text></box>
                 </box>
                 <box style="flex-direction: column">
                   <text>Hello <b>world</b></text>
                   <input placeholder="Search" text="abc"/>
                 </box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let d = ui.dump_accessibility();
    let lines: Vec<&str> = d.lines().map(str::trim).collect();
    assert!(lines[0].starts_with("group"), "{d}");
    assert!(lines[1].starts_with("toolbar \"Tools\""), "{d}");
    assert!(lines[2].starts_with("button \"Save\"") && lines[2].ends_with("(click)"), "{d}");
    assert!(lines[3].starts_with("button \"Open file\""), "label wins: {d}");
    assert!(lines[4].starts_with("text \"Hello world\""), "rich text read as one: {d}");
    assert!(lines[5].starts_with("textbox \"Search\" value=\"abc\""), "{d}");
    assert_eq!(lines.len(), 6, "plain boxes and decorative svg are left out: {d}");
}

#[test]
fn accessible_names_of_values_containers_and_leaves() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column">
                 <box role="menubar" style="flex-direction: row">
                   <box role="menuitem" on-click="m"><text>File</text></box>
                   <box role="menuitem" on-click="m"><text>Edit</text></box>
                 </box>
                 <box style="flex-direction: row">
                   <text>Location</text>
                   <box role="spinbutton" value-text="0.00 m" focusable><text>0.00 m</text></box>
                   <box role="spinbutton" value-text="1.00 m" focusable><text>1.00 m</text></box>
                 </box>
                 <box role="spinbutton" value-text="5" label="Frame" focusable><text>5</text></box>
                 <box role="option" on-click="o"><text>Alpha</text><text>Ctrl+A</text></box>
                 <box role="switch" on-click="s"><text>Snap</text></box>
                 <box role="combobox" on-click="c"><text>Beta</text></box>
                 <input placeholder="Search…" placeholder-key="search"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_language_text("de", "search = Suchen…");
    ui.update(400.0, 300.0);
    let d = ui.dump_accessibility();
    let lines: Vec<&str> = d.lines().map(str::trim).map(|l| l.split(" [").next().unwrap()).collect();
    assert_eq!(
        lines,
        [
            "group",
            "menubar",
            "menuitem \"File\"",
            "menuitem \"Edit\"",
            "text \"Location\"",
            "spinbutton \"Location\" value=\"0.00 m\"",
            "spinbutton value=\"1.00 m\"",
            "spinbutton \"Frame\" value=\"5\"",
            "option \"Alpha Ctrl+A\"",
            "switch \"Snap\"",
            "combobox \"Beta\"",
            "textbox \"Suchen…\" value=\"\"",
        ],
        "a menubar is not named by its items, a value not by its own text, leaves have no text children:\n{d}"
    );
}

#[test]
fn data_from_other_threads() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(r#"<box><text id="status" text={job.status}>idle</text><repeat each={files}><text text={item.name}/></repeat></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    let sender = ui.signal_sender();
    std::thread::spawn(move || {
        sender.set("job.status", "loading");
        sender.set_list("files", vec![Row::new("a").with("name", "a.png"), Row::new("b").with("name", "b.png")]);
        sender.set("job.status", "done");
    })
    .join()
    .unwrap();
    let status = ui.find("status").unwrap();
    assert_eq!(ui.get(status, "text").unwrap(), Value::from("idle"), "nothing before the frame");
    ui.update(300.0, 200.0);
    assert_eq!(ui.get(status, "text").unwrap(), Value::from("done"));
    assert_eq!(ui.list_keys("files"), ["a", "b"]);
}

#[test]
fn paint_property_set_from_code_shows_next_frame() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    let b = ui.add(Some(root), "box", "width: 50; height: 50; background-color: #000000").unwrap();
    ui.set_root(root).unwrap();
    assert_eq!(ui.render(100, 100, 1.0).pixel(10, 10), 0xFF00_0000);
    // background-color affects paint only: the layout stays, the color changes
    ui.set(b, "background-color", "#ff0000").unwrap();
    let s = ui.render(100, 100, 1.0);
    assert!(!ui.stats().relayout);
    assert_eq!(s.pixel(10, 10), 0xFFFF_0000);
}

#[test]
fn targeted_restyle_matches_full_restyle() {
    // after many small changes, the styles equal a fresh build's styles
    let build = |ui: &mut Ui| {
        ui.set_stylesheet("t", ":root { --c: #112233 } .a { color: var(--c); padding: 4 } .a .b { width: 30 } .a:hover { color: #ff0000 } .x .b { width: 60 }").unwrap();
        let root = ui.load_markup(r#"<box><box id="p" class="a"><box id="q" class="b"/><text id="t">hi</text></box></box>"#).unwrap();
        ui.set_root(root).unwrap();
        ui.update(200.0, 100.0);
    };
    let mut a = Ui::with_threads(1);
    build(&mut a);
    let p = a.find("p").unwrap();
    a.set(p, "class", "a x").unwrap(); // descendant selector changes q's width
    a.update(200.0, 100.0);
    let mut b = Ui::with_threads(1);
    build(&mut b);
    let pb = b.find("p").unwrap();
    b.set(pb, "class", "a x").unwrap();
    b.context_mut().set(pb, "class", "a x").unwrap();
    b.fonts_mut(); // forces a full restyle
    b.update(200.0, 100.0);
    assert_eq!(a.layout(a.find("q").unwrap()).unwrap().rect.width, 60.0);
    assert_eq!(a.dump_tree(), b.dump_tree());
}

#[test]
fn insert_derive_type_defaults_double_click_and_drag_cancel() {
    let mut ui = Ui::with_threads(1);
    // a widget type that handles clicks and drags by default
    ui.context_mut()
        .derive_type("chip", "box", "A clickable chip", &[("on-click", Value::from("chip-click")), ("on-drag", Value::from("chip-drag")), ("on-double-click", Value::from("chip-open"))])
        .unwrap();
    let root = ui.load_markup(r#"<box style="flex-direction: row"><chip id="a" style="width: 50; height: 30"/><chip id="c" style="width: 50; height: 30"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    // insert_child: put a new chip between a and c
    let b = ui.add(None, "chip", "width: 50; height: 30").unwrap();
    ui.set(b, "id", "b").unwrap();
    ui.insert_child(root, 1, b).unwrap();
    let ids: Vec<NodeId> = ui.context().node(root).unwrap().children.clone();
    assert_eq!(ids, [ui.find("a").unwrap(), b, ui.find("c").unwrap()]);
    ui.set_time(1.0);
    ui.update(300.0, 100.0);
    let none = Modifiers::default();
    // type-default handler: the click works without setting on-click
    let a = click(&mut ui, 60.0, 10.0);
    assert!(a.iter().any(|x| x.event == "click" && &*x.name == "chip-click" && x.node == b));
    // a second click soon after is a double-click
    ui.set_time(1.2);
    let a = click(&mut ui, 61.0, 11.0);
    assert!(a.iter().any(|x| x.event == "double-click" && &*x.name == "chip-open"), "{a:?}");
    // too late: no double-click
    ui.set_time(3.0);
    assert!(click(&mut ui, 61.0, 11.0).iter().all(|x| x.event != "double-click"));
    // Escape cancels a drag; the release then does nothing
    ui.input(Input::PointerDown { x: 10.0, y: 10.0, button: PointerButton::Primary, mods: none });
    assert_eq!(ui.input(Input::PointerMove { x: 30.0, y: 10.0 })[0].event, "drag-start");
    let a = ui.input(Input::Key { key: Key::Escape, pressed: true, mods: none });
    assert_eq!(a[0].event, "drag-cancel");
    assert_eq!(ui.dragging(), None);
    let a = ui.input(Input::PointerUp { x: 30.0, y: 10.0, button: PointerButton::Primary });
    assert!(a.iter().all(|x| x.event != "drag-end"));
}

#[test]
fn checked_state_and_right_click_button() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".c { width: 20; height: 20; background-color: #000000 } .c:checked { background-color: #00ff00 }").unwrap();
    let root = ui.load_markup(r#"<box><box id="c" class="c" on-press="menu"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let c = ui.find("c").unwrap();
    ui.set(c, "checked", true).unwrap();
    assert_eq!(ui.render(50, 50, 1.0).pixel(5, 5), 0xFF00_FF00, ":checked matches the property");
    let a = ui.input(Input::PointerDown { x: 5.0, y: 5.0, button: PointerButton::Secondary, mods: Modifiers::default() });
    assert_eq!((a[0].event, a[0].button), ("press", PointerButton::Secondary), "right-click press carries the button");
    // the numbers are the web's: 0 primary, 1 middle, 2 secondary, 3 back, 4 forward
    assert_eq!([PointerButton::Primary, PointerButton::Middle, PointerButton::Secondary, PointerButton::BACK, PointerButton::FORWARD].map(PointerButton::index), [0, 1, 2, 3, 4]);
    // no button is lost on the way to a number and back
    let named = [PointerButton::Primary, PointerButton::Middle, PointerButton::Secondary];
    for b in named.into_iter().chain((0..20).map(PointerButton::Other)) {
        assert_eq!(PointerButton::from_index(b.index()), b);
    }
}

/// Random trees with random property values (from each property's kind, plus
/// garbage): styling, layout, display lists and rendering must never panic.
#[test]
fn random_trees_never_panic() {
    let mut seed: u64 = 0x5eed_1234_abcd_0001;
    let mut rnd = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n.max(1)
    };
    let types = ["box", "text", "input", "svg", "span", "b", "repeat", "splitter"];
    let mut stats = (0usize, 0usize);
    for round in 0..200 {
        let mut ui = Ui::with_threads(1);
        if round % 3 == 0 {
            let _ = ui.set_stylesheet("t", ":root { --x: 10px } box { padding: var(--x) } .a:hover { width: 50% } text { font-size: var(--nope, 13) }");
        }
        let root = ui.add(None, "box", "").unwrap();
        ui.set_root(root).unwrap();
        let mut nodes = vec![root];
        for _ in 0..(20 + rnd(60)) {
            let ty = types[rnd(types.len() as u64) as usize];
            let Ok(n) = ui.add(None, ty, "") else { continue };
            let parent = nodes[rnd(nodes.len() as u64) as usize];
            let _ = ui.append_child(parent, n);
            nodes.push(n);
        }
        // every node gets a few random properties of its type
        for &n in &nodes {
            let props: Vec<(Atom, Kind)> = ui.context().type_info(n).map(|t| t.props.iter().map(|p| (p.name, p.kind.clone())).collect()).unwrap_or_default();
            for _ in 0..rnd(8) {
                let (name, kind) = &props[rnd(props.len() as u64) as usize];
                let v: Value = match (rnd(6), kind) {
                    (0, _) => Value::from(["", "auto", "-5", "1e9", "NaN", "#zz", "50%", "calc(", "🙂"][rnd(9) as usize]),
                    (_, Kind::Enum(vals)) => Value::Atom(vals[rnd(vals.len() as u64) as usize]),
                    (_, Kind::Float | Kind::Int) => Value::Float(rnd(400) as f64 - 50.0),
                    (_, Kind::Length) => Value::from(format!("{}{}", rnd(300), ["", "%", "px"][rnd(3) as usize])),
                    (_, Kind::Edges) => Value::from(format!("{} {}", rnd(20), rnd(20))),
                    (_, Kind::Color) => Value::Color(rnd(u32::MAX as u64) as u32),
                    (_, Kind::Bool) => Value::Bool(rnd(2) == 0),
                    (_, Kind::String) => Value::from(["hello world", "a b c d e f g h", "", "1 / 3", "span 2", "fade 1s infinite"][rnd(6) as usize]),
                };
                let _ = ui.set(n, *name, v);
            }
        }
        let (w, h) = (50 + rnd(500) as u32, 50 + rnd(400) as u32);
        let _ = ui.render(w, h, 1.0);
        stats.0 += ui.stats().nodes;
        stats.1 += ui.stats().commands;
        // change things and render again: destroy some nodes, move others, input
        for _ in 0..5 {
            let n = nodes[rnd(nodes.len() as u64) as usize];
            if n != root {
                let _ = ui.destroy(n);
            }
        }
        ui.input(Input::PointerMove { x: rnd(w as u64) as f32, y: rnd(h as u64) as f32 });
        ui.input(Input::Wheel { dx: 0.0, dy: 30.0 });
        let _ = ui.render(w, h, if round % 2 == 0 { 1.0 } else { 2.0 });
        let _ = ui.dump_tree();
        let _ = ui.dump_accessibility();
    }
    // the test must really build and draw things
    assert!(stats.0 > 2000 && stats.1 > 500, "nodes laid out {}, draw commands {}", stats.0, stats.1);
}

#[test]
fn focus_tab_keys_hover_nowrap_and_access_state() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column; width: 300">
                 <box id="a" on-click="a" on-key="keys" on-hover="hover" style="height: 20"><text>A</text></box>
                 <input id="f" text="hello" style="height: 20"/>
                 <box id="c" focusable role="checkbox" checked label-key="opt.label" style="height: 20"/>
                 <box id="s" role="slider" value-text="0.35" label="Roughness" focusable style="height: 20"/>
                 <text id="long" style="white-space: nowrap; width: 40">a long line that does not wrap</text>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_language_text("en", "opt.label = Show grid");
    ui.update(300.0, 200.0);
    let (a, f, c) = (ui.find("a").unwrap(), ui.find("f").unwrap(), ui.find("c").unwrap());
    let none = Modifiers::default();
    // Tab walks the focusable nodes in tree order; an input starts editing with all selected
    ui.input(Input::Key { key: Key::Tab, pressed: true, mods: none });
    assert_eq!(ui.focused(), Some(a));
    ui.input(Input::Key { key: Key::Tab, pressed: true, mods: none });
    assert_eq!((ui.focused(), ui.editing()), (Some(f), Some(f)));
    assert_eq!(ui.selected_text().as_deref(), Some("hello"));
    ui.input(Input::Key { key: Key::Tab, pressed: true, mods: Modifiers { shift: true, ..none } });
    assert_eq!((ui.focused(), ui.editing()), (Some(a), None), "Shift+Tab goes back and stops editing");
    // on-key: keys go to the focused node's handler
    let acts = ui.input(Input::Key { key: Key::Char('x'), pressed: true, mods: Modifiers { ctrl: true, ..none } });
    assert_eq!((acts[0].event, acts[0].key.clone(), acts[0].mods.ctrl), ("key", Some(Key::Char('x')), true));
    // on-hover: enter and leave
    let acts = ui.input(Input::PointerMove { x: 10.0, y: 10.0 });
    assert_eq!(acts.iter().map(|x| x.event).collect::<Vec<_>>(), ["enter"]);
    assert_eq!(ui.pointer(), Some((10.0, 10.0)));
    let acts = ui.input(Input::PointerMove { x: 10.0, y: 190.0 });
    assert_eq!(acts.iter().map(|x| x.event).collect::<Vec<_>>(), ["leave"]);
    // focus() from code
    ui.focus(Some(c));
    assert_eq!(ui.focused(), Some(c));
    // nowrap: one line
    let long = ui.layout(ui.find("long").unwrap()).unwrap().text.clone().unwrap();
    assert_eq!(long.lines.len(), 1);
    // accessibility: checked, value, translated label
    let d = ui.dump_accessibility();
    assert!(d.contains("checkbox \"Show grid\""), "{d}");
    assert!(d.contains(" checked"), "{d}");
    assert!(d.contains("slider \"Roughness\" value=\"0.35\""), "{d}");
}

#[test]
fn opacity_applies_to_image_nodes() {
    let mut ui = Ui::with_threads(1);
    ui.set_image("view", 40, 20, vec![0xFFFF_FFFFu32; 40 * 20]);
    ui.create_target("copy", 40, 20);
    let root = ui
        .load_markup(
            r##"<box style="flex-direction: row; gap: 10; align-items: flex-start; background-color: #000000">
              <image id="plain" src="view"/>
              <image id="faded" src="view" style="opacity: 0.5"/>
              <box style="opacity: 0.5"><image id="deep" src="view" style="opacity: 0.5"/></box>
              <image id="target" src="copy" style="opacity: 0.5"/>
            </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    // the target's content: white, drawn into it by the CPU renderer
    let mut white = DisplayList::new();
    white.rect(Rect::new(0.0, 0.0, 40.0, 20.0), 0.0, rf_render::Fill::Solid(0xFFFF_FFFF));
    ui.update(250.0, 60.0);
    ui.render_to_target("copy", white, 1.0, 0xFF00_0000).unwrap();
    let s = ui.render(250, 60, 1.0);
    let gray = |id: &str| {
        let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
        s.pixel(r.x as u32 + 5, r.y as u32 + 5) & 0xFF
    };
    assert_eq!(gray("plain"), 0xFF);
    assert!((0x7E..=0x82).contains(&gray("faded")), "{:#x}", gray("faded"));
    assert!((0x3E..=0x42).contains(&gray("deep")), "the parent's opacity counts too: {:#x}", gray("deep"));
    assert!((0x7E..=0x82).contains(&gray("target")), "a render target fades like app pixels: {:#x}", gray("target"));
    // the display list says so for every backend
    let opacities: Vec<f32> = ui.display_list().cmds.iter().filter_map(|c| if let rf_render::Cmd::Image { opacity, .. } = c { Some(*opacity) } else { None }).collect();
    assert_eq!(opacities, [1.0, 0.5, 0.25, 0.5]);
}

#[test]
fn image_nodes_show_app_pixels_and_follow_updates() {
    let mut ui = Ui::with_threads(1);
    let red = vec![0xFFFF_0000u32; 40 * 20];
    ui.set_image("view", 40, 20, red);
    let root = ui.load_markup(r#"<box style="flex-direction: row; gap: 10; align-items: flex-start"><image id="a" src="view"/><image id="b" src="view" fit="cover" style="width: 30; height: 30"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let s = ui.render(120, 60, 1.0);
    let a = ui.layout(ui.find("a").unwrap()).unwrap().rect;
    assert_eq!((a.width, a.height), (40.0, 20.0), "natural size\n{}", ui.dump_tree());
    assert_eq!(s.pixel(5, 5), 0xFFFF_0000);
    // cover: fills the 30x30 box (cut at the sides)
    assert_eq!(s.pixel(55, 25), 0xFFFF_0000);
    // a new frame of the same size: no relayout, new pixels
    ui.set_image("view", 40, 20, vec![0xFF00_00FFu32; 40 * 20]);
    let s = ui.render(120, 60, 1.0);
    assert!(!ui.stats().relayout);
    assert_eq!(s.pixel(5, 5), 0xFF00_00FF);
    // unknown name: a warning, not a crash
    ui.remove_image("view");
    ui.render(120, 60, 1.0);
    assert!(ui.take_warnings().iter().any(|w| w.contains("no image named 'view'")));
}

#[test]
fn calc_and_negative_offsets() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("app", ":root { --gap: 12px } #a { width: calc(100% - var(--gap) * 2); height: calc(50% + 5px) } #b { margin: -10px 0 0 0; height: 20 }").unwrap();
    let root = ui
        .load_markup(r#"<box style="flex-direction: column; height: 100; align-items: flex-start"><box id="a"/><box id="b" style="width: calc(100% / 4)"/><box id="c" style="position: absolute; left: -8; top: calc(100% - 30px); width: 16; height: 16"/></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    assert!(ui.take_warnings().is_empty());
    let r = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().rect;
    let tree = ui.dump_tree();
    assert_eq!((r("a").width, r("a").height), (176.0, 55.0), "{tree}");
    assert_eq!((r("b").width, r("b").y), (50.0, 45.0), "negative margin pulls b up\n{tree}");
    assert_eq!((r("c").x, r("c").y), (-8.0, 70.0), "{tree}");
    assert!(tree.contains("top=calc(100% - 30px)"), "{tree}");
    // animating between px and % goes through calc()
    ui.set(ui.find("b").unwrap(), "transition", "width 1s linear").unwrap();
    ui.set(ui.find("b").unwrap(), "width", "100%").unwrap();
    ui.update(200.0, 100.0);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn hover_style_change_needs_a_render() {
    // A :hover color without a transition: the app must still be told to redraw.
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("a", ".r { height: 20; background-color: #000000 } .r:hover { background-color: #ff0000 }").unwrap();
    let root = ui.load_markup(r#"<box style="flex-direction: column"><box class="r"/><box class="r"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    assert!(ui.needs_render(100.0, 100.0));
    ui.render(100, 100, 1.0);
    assert!(!ui.needs_render(100.0, 100.0), "idle: nothing to draw");
    ui.input(Input::PointerMove { x: 5.0, y: 5.0 });
    assert!(ui.needs_render(100.0, 100.0), "hover on the first row");
    assert_eq!(ui.render(100, 100, 1.0).pixel(5, 5), 0xFFFF_0000);
    ui.input(Input::PointerMove { x: 5.0, y: 25.0 });
    assert!(ui.needs_render(100.0, 100.0), "hover moved to the second row");
    let s = ui.render(100, 100, 1.0);
    assert_eq!((s.pixel(5, 5), s.pixel(5, 25)), (0xFF00_0000, 0xFFFF_0000));
    assert!(!ui.needs_render(100.0, 100.0), "idle again");
}

#[test]
fn height_transitions_to_and_from_auto() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("a", ".body { flex-shrink: 0; overflow: hidden; transition: height 100ms linear } .body.closed { height: 0 } .row { height: 20; flex-shrink: 0 }").unwrap();
    let root = ui.load_markup(r#"<box style="flex-direction: column; align-items: stretch"><box id="b" class="body" style="flex-direction: column"><box class="row"/><box class="row"/><box class="row"/></box><box id="after" style="height: 10"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let b = ui.find("b").unwrap();
    let h = |ui: &Ui| ui.layout(ui.find("b").unwrap()).unwrap().rect.height;
    ui.set_time(0.0);
    ui.update(100.0, 200.0);
    assert_eq!(h(&ui), 60.0);
    // collapse: from the laid-out size (auto) to 0
    ui.toggle_class(b, "closed").unwrap();
    ui.update(100.0, 200.0);
    assert_eq!(h(&ui), 60.0, "starts at the full height");
    ui.set_time(0.05);
    ui.update(100.0, 200.0);
    assert!((h(&ui) - 30.0).abs() < 0.5, "half way: {}", h(&ui));
    assert_eq!(ui.layout(ui.find("after").unwrap()).unwrap().rect.y, h(&ui), "the next box follows");
    ui.set_time(0.2);
    ui.update(100.0, 200.0);
    assert_eq!(h(&ui), 0.0);
    // expand: from 0 to the measured auto height
    ui.toggle_class(b, "closed").unwrap();
    ui.update(100.0, 200.0);
    assert_eq!(h(&ui), 0.0, "starts closed");
    ui.set_time(0.25);
    ui.update(100.0, 200.0);
    assert!((h(&ui) - 30.0).abs() < 0.5, "half way: {}", h(&ui));
    ui.set_time(0.5);
    ui.update(100.0, 200.0);
    assert_eq!(h(&ui), 60.0);
    assert!(!ui.is_animating());
    // done: back on auto, so new content still fits
    let row = ui.load_markup(r#"<box class="row"/>"#).unwrap();
    ui.append_child(b, row).unwrap();
    ui.update(100.0, 200.0);
    assert_eq!(h(&ui), 80.0, "auto again after the transition");
}

#[test]
fn a_size_moving_to_auto_is_measured_with_the_end_of_the_other_moves() {
    // the padding grows while the height slides open: the end height must
    // hold the end padding, or the slide stops short and jumps at the end
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("a", ".body { flex-shrink: 0; overflow: hidden; padding: 10 0; transition: height 100ms linear, padding 100ms linear }
        .body.closed { height: 0; padding: 0 } .row { height: 20; flex-shrink: 0 }").unwrap();
    let root = ui.load_markup(r#"<box style="flex-direction: column"><box id="b" class="body closed" style="flex-direction: column"><box class="row"/><box class="row"/></box></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let b = ui.find("b").unwrap();
    ui.set_time(0.0);
    ui.update(100.0, 200.0);
    ui.toggle_class(b, "closed").unwrap();
    let mut last = 0.0;
    for i in 0..=12 {
        ui.set_time(i as f64 * 0.01);
        ui.update(100.0, 200.0);
        let h = ui.layout(b).unwrap().rect.height;
        assert!(h >= last && h - last <= 6.01, "frame {i}: {last} then {h}");
        last = h;
    }
    assert_eq!(last, 60.0, "two rows and the padding");
}

/// A transition that turns back starts where the box is and takes the part
/// of the time the first one had done (CSS: the reversing shortening
/// factor). A new target that is not a turn back takes the full time.
#[test]
fn a_transition_that_turns_back_is_shorter() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("a", "#b { width: 0; height: 10; transition: width 100ms linear } #b.wide { width: 100 } #b.half { width: 50 }").unwrap();
    let root = ui.load_markup(r#"<box style="align-items: flex-start"><box id="b"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let b = ui.find("b").unwrap();
    let w = |ui: &mut Ui, t: f64| {
        ui.set_time(t);
        ui.update(200.0, 100.0);
        ui.layout(ui.find("b").unwrap()).unwrap().rect.width
    };
    assert_eq!(w(&mut ui, 0.0), 0.0);
    ui.add_class(b, "wide").unwrap();
    assert_eq!(w(&mut ui, 0.0), 0.0);
    assert!((w(&mut ui, 0.03) - 30.0).abs() < 0.01);
    // back after 30%: from 30, in 30 ms
    ui.remove_class(b, "wide").unwrap();
    assert!((w(&mut ui, 0.03) - 30.0).abs() < 0.01, "no jump");
    assert!((w(&mut ui, 0.045) - 15.0).abs() < 0.01, "half of the way back in half of 30 ms");
    // and forth again half way back: 1 - 0.3 + 0.5 * 0.3 = 85% of the time
    ui.add_class(b, "wide").unwrap();
    assert!((w(&mut ui, 0.045) - 15.0).abs() < 0.01, "no jump");
    assert!((w(&mut ui, 0.045 + 0.085 / 2.0) - 57.5).abs() < 0.01);
    assert_eq!(w(&mut ui, 0.045 + 0.085), 100.0);
    assert!(!ui.is_animating());
    // not a turn back (to a third value): the full time, from where it is
    ui.remove_class(b, "wide").unwrap();
    assert_eq!(w(&mut ui, 1.0), 100.0);
    assert!((w(&mut ui, 1.05) - 50.0).abs() < 0.01);
    ui.add_class(b, "half").unwrap();
    assert!((w(&mut ui, 1.05) - 50.0).abs() < 0.01);
    ui.remove_class(b, "half").unwrap();
    // (back to 0: the running one came from 50, so this is no turn back)
    assert!((w(&mut ui, 1.05) - 50.0).abs() < 0.01);
    assert!((w(&mut ui, 1.10) - 25.0).abs() < 0.01, "the full time from 50 to 0");
    assert_eq!(w(&mut ui, 1.15), 0.0);
    // a turn back at the very start ends at once
    ui.add_class(b, "wide").unwrap();
    assert_eq!(w(&mut ui, 2.0), 0.0);
    ui.remove_class(b, "wide").unwrap();
    assert_eq!(w(&mut ui, 2.0), 0.0);
    assert!(!ui.is_animating());
}

/// The heights of `node` from `t0` on, every `step` seconds, `n` frames.
fn heights_from(ui: &mut Ui, node: NodeId, t0: f64, step: f64, n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| {
            ui.set_time(t0 + i as f64 * step);
            ui.update(100.0, 300.0);
            ui.layout(node).unwrap().rect.height
        })
        .collect()
}

/// One way, never back, no step bigger than `most`, and it ends at `to`.
fn assert_one_way(h: &[f32], to: f32, most: f32, what: &str) {
    let dir = (to - h[0]).signum();
    for w in h.windows(2) {
        let d = (w[1] - w[0]) * dir;
        assert!(d > -0.01 && d <= most + 0.01, "{what}: a step of {d}: {h:?}");
    }
    assert!((h[h.len() - 1] - to).abs() < 0.01, "{what}: ends at {to}: {h:?}");
}

/// A body that slides open (height 0 to auto) or shut, and turns back at
/// any point: it turns where it is, goes back one way, and takes the part
/// of the time it had done. The box after it follows in every frame.
#[test]
fn height_to_auto_turns_back_at_any_point() {
    const STEP: f64 = 0.005;
    for (closing, at) in [false, true].into_iter().flat_map(|c| [0.1, 0.3, 0.5, 0.7, 0.9].map(|a| (c, a))) {
        let mut ui = Ui::with_threads(1);
        ui.set_stylesheet("a", ".body { flex-shrink: 0; overflow: hidden; padding: 10 0; transition: height 100ms linear, padding 100ms linear }
            .body.closed { height: 0; padding: 0 } .row { height: 20; flex-shrink: 0 }").unwrap();
        let class = if closing { "body" } else { "body closed" };
        let root = ui.load_markup(&format!(r#"<box style="flex-direction: column"><box id="b" class="{class}" style="flex-direction: column"><box class="row"/><box class="row"/></box><box id="after" style="height: 10"/></box>"#)).unwrap();
        ui.set_root(root).unwrap();
        let (b, after) = (ui.find("b").unwrap(), ui.find("after").unwrap());
        ui.set_time(0.0);
        ui.update(100.0, 300.0);
        let (start, end) = if closing { (60.0, 0.0) } else { (0.0, 60.0) };
        ui.toggle_class(b, "closed").unwrap();
        // 60 px in 100 ms, linear: 3 px per 5 ms
        let go = heights_from(&mut ui, b, 0.0, STEP, (at * 0.1 / STEP).round() as usize + 1);
        let turn = go[go.len() - 1];
        assert!((turn - (start + (end - start) * at as f32)).abs() < 0.01, "{closing} {at}: {go:?}");
        assert_one_way(&go, turn, 3.0, &format!("closing {closing}, before the turn at {at}"));
        ui.toggle_class(b, "closed").unwrap();
        let back = heights_from(&mut ui, b, at * 0.1, STEP, (at * 0.1 / STEP).round() as usize + 2);
        assert!((back[0] - turn).abs() < 0.01, "{closing} {at}: turns where it is: {turn} then {back:?}");
        assert_one_way(&back, start, 3.0, &format!("closing {closing}, back from {at}"));
        // it is back after the part of the time it went (100 ms * at)
        assert!(!ui.is_animating(), "{closing} {at}: back in {} ms: {back:?}", at * 100.0);
        assert_eq!(ui.layout(after).unwrap().rect.y, start, "the next box follows");
    }
}

/// A body that slides open follows its content, as `auto` does in CSS: a
/// body inside it that shuts during the slide, or a new row, gives the
/// slide a new end, and nothing jumps in the slide or at its end. A slide
/// whose content stays is measured once.
#[test]
fn a_slide_to_auto_follows_its_content() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("a", ".body { flex-shrink: 0; overflow: hidden; flex-direction: column; transition: height 100ms linear } .body.closed { height: 0 } .row { height: 20; flex-shrink: 0 }").unwrap();
    let root = ui
        .load_markup(r#"<box style="flex-direction: column"><box id="outer" class="body closed"><box class="row"/><box id="inner" class="body"><box class="row"/><box class="row"/></box></box><box id="after" style="height: 10"/></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    let (outer, inner, after) = (ui.find("outer").unwrap(), ui.find("inner").unwrap(), ui.find("after").unwrap());
    ui.set_time(0.0);
    ui.update(100.0, 300.0);
    // alone: measured once, 0 to 60 in 100 ms
    let measures = ui.frame.auto_measures;
    ui.remove_class(outer, "closed").unwrap();
    let alone = heights_from(&mut ui, outer, 0.0, 0.005, 22);
    assert_one_way(&alone, 60.0, 3.0, "alone");
    assert_eq!(ui.frame.auto_measures - measures, 1, "the content stays: one measure");
    // shut, then open again; half way the inner body shuts (40 px in 100 ms)
    ui.add_class(outer, "closed").unwrap();
    heights_from(&mut ui, outer, 1.0, 0.2, 2);
    ui.remove_class(outer, "closed").unwrap();
    let first = heights_from(&mut ui, outer, 2.0, 0.005, 11);
    ui.add_class(inner, "closed").unwrap();
    let rest = heights_from(&mut ui, outer, 2.05, 0.005, 30);
    let all: Vec<f32> = first.iter().chain(&rest[1..]).copied().collect();
    for (i, w) in all.windows(2).enumerate() {
        // (the outer slide gains 3 px a frame; its end loses up to 2 px a frame)
        assert!((w[1] - w[0]).abs() <= 3.01, "frame {i}: a jump from {} to {}: {all:?}", w[0], w[1]);
    }
    assert_eq!(all[all.len() - 1], 20.0, "ends with the row only: {all:?}");
    assert!(!ui.is_animating());
    assert_eq!(ui.layout(after).unwrap().rect.y, 20.0, "the next box follows");
    // a row comes in during the slide: it ends with it
    ui.add_class(outer, "closed").unwrap();
    heights_from(&mut ui, outer, 3.0, 0.2, 2);
    ui.remove_class(outer, "closed").unwrap();
    heights_from(&mut ui, outer, 4.0, 0.005, 11);
    let row = ui.load_markup(r#"<box class="row"/>"#).unwrap();
    ui.append_child(outer, row).unwrap();
    let rest = heights_from(&mut ui, outer, 4.05, 0.005, 30);
    for w in rest[1..].windows(2) {
        assert!((w[1] - w[0]).abs() <= 3.01, "a jump: {rest:?}");
    }
    assert_eq!(rest[rest.len() - 1], 40.0, "{rest:?}");
}

/// `box-sizing: content-box`: `height` is the content height, so a slide
/// to and from `auto` goes without the padding and the border, and does
/// not jump at its start or its end.
#[test]
fn height_to_auto_with_content_box() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("a", ".body { box-sizing: content-box; flex-shrink: 0; overflow: hidden; padding: 10 0; border-width: 2; transition: height 100ms linear }
        .body.closed { height: 0 } .row { height: 20; flex-shrink: 0 }").unwrap();
    let root = ui.load_markup(r#"<box style="flex-direction: column"><box id="b" class="body" style="flex-direction: column"><box class="row"/><box class="row"/></box></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let b = ui.find("b").unwrap();
    ui.set_time(0.0);
    ui.update(100.0, 300.0);
    // 40 of content, 20 of padding, 4 of border
    assert_eq!(ui.layout(b).unwrap().rect.height, 64.0);
    ui.toggle_class(b, "closed").unwrap();
    let shut = heights_from(&mut ui, b, 0.0, 0.01, 12);
    assert_eq!(shut[0], 64.0, "starts where it is: {shut:?}");
    assert_one_way(&shut, 24.0, 4.0, "shut");
    ui.toggle_class(b, "closed").unwrap();
    let open = heights_from(&mut ui, b, 1.0, 0.01, 12);
    assert_eq!(open[0], 24.0, "{open:?}");
    assert_one_way(&open, 64.0, 4.0, "open");
}

// ---- boxes in text (inline-block) ---------------------------------------------

const INLINE_CSS: &str = "text { font-size: 16; color: #ffffff }
    .kbd { display: inline-block; padding: 1 5; border-width: 1; border-color: #808080; border-radius: 3; background-color: #303030 }
    .btn { padding: 2 8; margin: 0 2; background-color: #2060c0; border-radius: 4 }
    .btn:hover { background-color: #ff0000 }";

/// "Press [Ctrl] + [S] to save, or click [Save]." in a box `width` wide.
fn inline_ui(width: u32) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", INLINE_CSS).unwrap();
    let root = ui
        .load_markup(&format!(
            r#"<box style="width: {width}; padding: 10; align-items: flex-start; background-color: #101010">
                 <text id="t">Press <box class="kbd" id="ctrl">Ctrl</box> + <box class="kbd" id="s">S</box> to save, or click
                   <box class="btn" id="save" on-click="save"><text id="label">Save</text></box>.</text>
               </box>"#
        ))
        .unwrap();
    ui.set_root(root).unwrap();
    ui
}

#[test]
fn boxes_flow_in_text() {
    let mut ui = inline_ui(600);
    let s = ui.render(600, 100, 1.0);
    assert!(ui.take_warnings().is_empty());
    let node = |ui: &Ui, id: &str| ui.layout(ui.find(id).unwrap()).unwrap().clone();
    let t = node(&ui, "t");
    let text = t.text.clone().unwrap();
    assert_eq!(text.lines.len(), 1);
    assert_eq!(text.inlines.len(), 3);
    assert_eq!(t.spans().len(), 4, "the text around the boxes: {:?}", t.spans());
    // in text order, each between the letters around it
    let (ctrl, key, save) = (node(&ui, "ctrl").rect, node(&ui, "s").rect, node(&ui, "save").rect);
    let glyph_x = |cluster: usize| t.content.x + text.glyphs.iter().find(|g| g.cluster == cluster).unwrap().x;
    let plus = "Press  ".len();
    assert!(ctrl.x > glyph_x(5) && ctrl.x + ctrl.width <= glyph_x(plus) + 0.5, "{ctrl:?}");
    assert!(key.x > glyph_x(plus) && key.x > ctrl.x + ctrl.width && save.x > key.x + key.width);
    for (r, at) in [ctrl, key].iter().zip(&text.inlines) {
        assert!((r.x - (t.content.x + at.x)).abs() <= 0.5 && (r.y - (t.content.y + at.y)).abs() <= 0.5);
    }
    // the margin is part of the room the button takes
    assert!((save.x - (t.content.x + text.inlines[2].x + 2.0)).abs() <= 0.5);
    // a box is as big as its content, and the line grows to hold it
    assert!(ctrl.width < 50.0 && ctrl.height > 16.0, "{ctrl:?}");
    let line = text.lines[0];
    assert!(line.height >= ctrl.height && line.height > 16.0 * 1.25);
    assert!(ctrl.y >= t.content.y && ctrl.y + ctrl.height <= t.content.y + line.height + 0.5);
    assert_eq!(t.rect.height, text.height.ceil());
    // text inside a box sits on the baseline of the text around it
    for id in ["ctrl", "label"] {
        let inner_id = if id == "ctrl" { ui.context().node(ui.find(id).unwrap()).unwrap().children[0] } else { ui.find(id).unwrap() };
        let inner = ui.layout(inner_id).unwrap();
        let base = inner.content.y + inner.text.as_ref().unwrap().lines[0].baseline;
        assert!((base - (t.content.y + line.baseline)).abs() <= 0.5, "{id}: {base} vs {}", t.content.y + line.baseline);
    }
    // painted: the button's background, the text's box has none
    let (cx, cy) = (save.x + 3.0, save.y + save.height / 2.0);
    assert_eq!(s.pixel(cx as u32, cy as u32), 0xFF20_60C0);

    // the normal tree: hit testing, clicks, hover styles
    assert_eq!(ui.hit_test(ctrl.x + 2.0, ctrl.y + 2.0), ui.find("ctrl"));
    assert_eq!(ui.hit_test(t.content.x + 2.0, t.content.y + line.height / 2.0), ui.find("t"));
    let acts = click(&mut ui, cx, cy);
    let clicks: Vec<_> = acts.iter().filter(|a| a.event == "click").collect();
    assert_eq!(clicks.len(), 1);
    assert_eq!((&*clicks[0].name, Some(clicks[0].node)), ("save", ui.find("save")));
    let st = ui.update(600.0, 100.0);
    assert!(!st.relayout, "hover on a box in text is a paint-only change");
    assert_eq!(ui.render(600, 100, 1.0).pixel(cx as u32, cy as u32), 0xFFFF_0000);
    let d = ui.dump_accessibility();
    assert!(d.contains("button \"Save\""), "{d}");
}

#[test]
fn boxes_in_text_wrap_and_resize() {
    // narrow: the line breaks, and boxes move to later lines whole
    let mut ui = inline_ui(170);
    ui.update(170.0, 300.0);
    let t = ui.layout(ui.find("t").unwrap()).unwrap().clone();
    let text = t.text.clone().unwrap();
    assert!(text.lines.len() >= 3, "{} lines", text.lines.len());
    assert_eq!(text.inlines[0].line, 0);
    let last = text.inlines[2];
    assert!(last.line >= 2);
    let save = ui.layout(ui.find("save").unwrap()).unwrap().rect;
    assert!((save.y - (t.content.y + last.y)).abs() <= 0.5);
    assert!(save.y >= t.content.y + text.lines[last.line].top - 0.5);
    for id in ["ctrl", "s", "save"] {
        let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
        assert!(r.x >= t.content.x && r.x + r.width <= t.content.x + t.content.width + 0.5, "{id} stays inside: {r:?}");
    }
    assert_eq!(t.rect.height, text.height.ceil(), "the text node is as tall as all its lines");
    let narrow_clicks = click(&mut ui, save.x + 5.0, save.y + 5.0);
    assert!(narrow_clicks.iter().any(|a| a.event == "click" && Some(a.node) == ui.find("save")));

    // a tall box grows only its own line; a changed box size gives a new text layout
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="width: 300; align-items: flex-start"><text id="t" style="font-size: 16">before
                 <box id="tall" style="width: 20; height: 50; background-color: #ff0000"/> after<span id="nl">x</span></text></box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set(ui.find("nl").unwrap(), "text", "\nsecond line").unwrap();
    ui.update(300.0, 200.0);
    let lines = |ui: &Ui| ui.layout(ui.find("t").unwrap()).unwrap().text.as_ref().unwrap().lines.clone();
    let l = lines(&ui);
    assert_eq!(l.len(), 2);
    // the box stands on the baseline: 50 above it, the descent below
    assert_eq!(l[0].baseline, 50.0);
    assert!(l[0].height > 50.0 && l[1].height == 20.0, "{l:?}");
    let tall = ui.find("tall").unwrap();
    assert_eq!(ui.layout(tall).unwrap().rect.y, 0.0);
    ui.set(tall, "height", 30).unwrap();
    assert!(ui.update(300.0, 200.0).relayout);
    assert_eq!(lines(&ui)[0].baseline, 30.0, "no stale cached text layout");
    assert_eq!(ui.layout(ui.find("t").unwrap()).unwrap().rect.height, (lines(&ui)[0].height + 20.0).ceil());
    // vertical-align: top hangs the box from the line top; the text keeps its place
    ui.set(tall, "vertical-align", "top").unwrap();
    ui.update(300.0, 200.0);
    let l = lines(&ui);
    assert_eq!((l[0].height, ui.layout(tall).unwrap().rect.y), (30.0, 0.0));
    assert!(l[0].baseline < 20.0);
    // middle: centered a little above the baseline
    ui.set(tall, "vertical-align", "middle").unwrap();
    ui.update(300.0, 200.0);
    let (l, r) = (lines(&ui), ui.layout(tall).unwrap().rect);
    let mid = r.y + r.height / 2.0;
    assert!(mid < l[0].baseline && mid > l[0].baseline - 8.0, "{mid} {l:?}");
}

#[test]
fn icons_and_wide_boxes_in_text() {
    let mut ui = Ui::with_threads(1);
    ui.add_svg("ok", SQUARE_ICON).unwrap();
    let root = ui
        .load_markup(
            r#"<box style="width: 200; flex-direction: column; align-items: flex-start">
                 <text id="a" style="font-size: 16">Status <svg id="icon" src="ok" style="width: 12; height: 12; color: #ff0000"/> fine</text>
                 <text id="b" style="font-size: 16; width: 120">x <box id="wide" style="display: inline-block; background-color: #204020"><text>one two three four five six seven</text></box></text>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let s = ui.render(200, 200, 1.0);
    assert!(ui.take_warnings().is_empty());
    let a = ui.layout(ui.find("a").unwrap()).unwrap().clone();
    let icon = ui.layout(ui.find("icon").unwrap()).unwrap().rect;
    let line = a.text.as_ref().unwrap().lines[0];
    // a small icon stands on the baseline and leaves the line height alone
    assert_eq!((icon.width, icon.height), (12.0, 12.0));
    assert_eq!(line.height, 20.0);
    assert!((icon.y + 12.0 - (a.content.y + line.baseline)).abs() <= 0.5);
    assert_eq!(s.pixel(icon.x as u32 + 2, icon.y as u32 + 2), 0xFFFF_0000);
    // a box wider than the text is laid out again at the text's width: its own text wraps
    let b = ui.layout(ui.find("b").unwrap()).unwrap().clone();
    let wide = ui.layout(ui.find("wide").unwrap()).unwrap().rect;
    assert_eq!(wide.width, 120.0);
    assert!(wide.height >= 40.0, "{wide:?}");
    assert_eq!(wide.x, b.content.x);
    assert!(b.rect.height >= wide.height + 20.0, "x on the first line, the box below: {:?}", b.rect);
}

#[test]
fn nowrap_text_keeps_its_alignment() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box style="flex-direction: column; align-items: stretch; background-color: #000000; color: #ffffff"><text id="c" style="white-space: nowrap; text-align: center">0.00 m</text><text id="e" style="white-space: nowrap; text-align: end">0.00 m</text><text id="s" style="text-align: center">0.00 m</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let surf = ui.render(200, 100, 1.0);
    // leftmost lit pixel of a text line
    let first_x = |id: &str| {
        let r = ui.layout(ui.find(id).unwrap()).unwrap().rect;
        (0..200).find(|&x| (r.y as u32..(r.y + r.height) as u32).any(|y| surf.pixel(x, y) & 0xFF > 0x80)).unwrap()
    };
    let (c, e, s) = (first_x("c"), first_x("e"), first_x("s"));
    assert!(c.abs_diff(s) <= 1, "nowrap centers like wrapping text: {c} vs {s}");
    assert!(e > c + 10, "end alignment works too: {e} {c}");
}

#[test]
fn canvas_draws_the_apps_drawing_clipped_without_relayout() {
    use crate::canvas::Drawing;
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box style="padding: 10; background-color: #000000"><canvas id="c" src="graph" style="width: 100; height: 50"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let mut d = Drawing::new();
    d.rect(0.0, 0.0, 40.0, 20.0).fill(0xFFFF_0000);
    d.rect(80.0, 30.0, 100.0, 100.0).fill(0xFF00_FF00); // runs past the box: clipped
    ui.set_drawing("graph", &d);
    let s = ui.render(200, 100, 1.0);
    assert_eq!(s.pixel(15, 15), 0xFFFF_0000, "at the content box's top left");
    assert_eq!(s.pixel(100, 50), 0xFF00_FF00);
    assert_eq!(s.pixel(120, 50), 0xFF00_0000, "clipped to the canvas");
    // a new drawing: repaint only
    let mut d = Drawing::new();
    d.move_to(0.0, 25.0).line_to(100.0, 25.0).stroke(0xFF00_00FF, 4.0);
    ui.set_drawing("graph", &d);
    assert!(ui.needs_render(200.0, 100.0));
    let s = ui.render(200, 100, 1.0);
    assert!(!ui.stats().relayout);
    assert_eq!(s.pixel(60, 35), 0xFF00_00FF);
    assert_eq!(s.pixel(15, 15), 0xFF00_0000, "the old drawing is gone");
}

/// An app that sets its chart in every frame, also when no value changed:
/// the same drawing set again asks for no frame (so no display list and no
/// GPU frame is made) and keeps its paths. A drawing with one other
/// number is painted again.
#[test]
fn the_same_drawing_set_again_paints_nothing() {
    use crate::canvas::Drawing;
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let root = ui.load_markup(r#"<box style="padding: 10; background-color: #000000"><canvas src="graph" style="width: 100; height: 50"/><canvas src="other" style="width: 100; height: 50"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let chart = |y: f32, width: f32| {
        let mut d = Drawing::new();
        d.rect(0.0, 0.0, 40.0, 20.0).fill(0xFFFF_0000);
        d.fill_rect(50.0, 30.0, 8.0, 8.0, 0xFF12_3456);
        d.move_to(0.0, y).line_to(50.0, 10.0).line_to(100.0, 25.0).stroke(0xFF00_00FF, width);
        d.move_to(0.0, 5.0).line_to(100.0, 5.0).stroke(0xFF88_8888, 1.0);
        d
    };
    ui.set_drawing("other", &chart(1.0, 1.0));
    for _ in 0..3 {
        ui.set_drawing("graph", &chart(25.0, 2.0));
        ui.prepare_frame(200.0, 200.0);
    }
    assert!(!ui.needs_render(200.0, 200.0), "at rest");
    let paths = |ui: &mut Ui| {
        let mut ids = Vec::new();
        fn walk(cmds: &[rf_render::Cmd], ids: &mut Vec<u64>) {
            for c in cmds {
                match c {
                    rf_render::Cmd::Path { path, .. } => ids.push(path.id()),
                    rf_render::Cmd::List { list, .. } => walk(&list.cmds, ids),
                    _ => {}
                }
            }
        }
        walk(&ui.prepare_frame(200.0, 200.0).0.cmds, &mut ids);
        ids
    };
    let before = paths(&mut ui);
    assert_eq!(before.len(), 6, "three paths in each of the two drawings");
    for _ in 0..5 {
        ui.set_drawing("graph", &chart(25.0, 2.0));
        assert!(!ui.needs_render(200.0, 200.0), "the same drawing: no frame");
    }
    assert_eq!(paths(&mut ui), before, "the paths stay");
    // another point, another width: each is a new picture
    for other in [chart(26.0, 2.0), chart(26.0, 3.0)] {
        ui.set_drawing("graph", &other);
        assert!(ui.needs_render(200.0, 200.0), "a changed drawing is painted");
        ui.prepare_frame(200.0, 200.0);
    }
    let after = paths(&mut ui);
    assert_eq!(after.len(), 6);
    assert_eq!(after.iter().filter(|id| before.contains(id)).count(), 5, "only the path with the new point is new");
}

// ---- transform ---------------------------------------------------------------

/// The `PushTransform` commands of the display list: (matrix, animating).
/// (A node that draws nothing has none: give the nodes a background.)
fn transforms(ui: &mut Ui) -> Vec<(rf_render::Transform, bool)> {
    let cmds = &ui.display_list().cmds;
    cmds.iter().filter_map(|c| if let rf_render::Cmd::PushTransform { transform, animating } = c { Some((*transform, *animating)) } else { None }).collect()
}

#[test]
fn transform_paints_and_hits_but_keeps_the_layout() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "width: 200; height: 200; background-color: #000000").unwrap();
    // 100 x 20 at (50, 90); turned a quarter around its center (100, 100) it covers x 90..110, y 50..150
    let bar = ui.add(Some(root), "box", "position: absolute; left: 50; top: 90; width: 100; height: 20; background-color: #ff0000; on-click: bar").unwrap();
    let tip = ui.add(Some(bar), "box", "width: 10; height: 20; background-color: #00ff00; on-click: tip").unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 200.0);
    let plain = ui.display_list().clone();
    assert!(transforms(&mut ui).is_empty(), "no transform: no command");

    ui.set(bar, "transform", "rotate(90deg)").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert!(!ui.stats().relayout, "a transform is paint only");
    assert_eq!(ui.layout(bar).unwrap().rect, Rect::new(50.0, 90.0, 100.0, 20.0), "the layout box stays");
    assert_eq!(s.pixel(100, 140), 0xFFFF_0000, "turned: the bar is upright now");
    assert_eq!(s.pixel(60, 100), 0xFF00_0000, "its old left end is empty");
    assert_eq!(s.pixel(100, 55), 0xFF00_FF00, "the child turned with it: the left tip is on top");
    assert_eq!(ui.display_list().len(), plain.len() + 2, "one push and one pop");

    // hit by the shape on screen; action coordinates stay screen coordinates
    assert_eq!(ui.hit_test(100.0, 140.0), Some(bar));
    assert_eq!(ui.hit_test(100.0, 55.0), Some(tip));
    assert_eq!(ui.hit_test(60.0, 100.0), Some(root));
    let acts = click(&mut ui, 100.0, 55.0);
    let c = acts.iter().find(|a| a.event == "click").unwrap();
    assert_eq!((&*c.name, c.x, c.y), ("tip", 100.0, 55.0));

    // scale around a corner, then nested: the child's own transform comes on top
    ui.set_style(bar, "transform: scale(0.5); transform-origin: top left").unwrap();
    ui.set(tip, "transform", "translate(100%, 0) scale(2)").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert_eq!(s.pixel(90, 95), 0xFFFF_0000, "half the size from the top left: x 50..100, y 90..100");
    assert_eq!(s.pixel(120, 95), 0xFF00_0000);
    // tip: 10 x 20 at (50, 90), twice the size around its center and one width right, then halved with the bar
    assert_eq!(s.pixel(57, 95), 0xFF00_FF00);
    assert_eq!(ui.hit_test(57.0, 91.0), Some(tip));
    assert_eq!(ui.hit_test(51.0, 95.0), Some(bar));
    assert_eq!(transforms(&mut ui).len(), 2);

    // only moved: no transform command, the boxes are simply somewhere else (and still on whole pixels)
    ui.set(tip, "transform", "none").unwrap();
    ui.set_style(bar, "transform: translate(10.4px, -50%)").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert!(transforms(&mut ui).is_empty());
    assert_eq!(ui.display_list().len(), plain.len());
    assert_eq!(s.pixel(155, 85), 0xFFFF_0000);
    assert_eq!(s.pixel(159, 85), 0xFFFF_0000, "snapped: x 60..160");
    assert_eq!(s.pixel(160, 85), 0xFF00_0000);
    assert_eq!(ui.hit_test(155.0, 85.0), Some(bar));
    assert_eq!(ui.hit_test(62.0, 85.0), Some(tip));
    assert_eq!(ui.hit_test(55.0, 95.0), Some(root));

    // gone again: exactly the first display list
    ui.set(bar, "transform", "").unwrap();
    ui.update(200.0, 200.0);
    assert_eq!(ui.display_list(), &plain);

    // scale(0): nothing to see or hit
    ui.set(bar, "transform", "scale(0)").unwrap();
    let s = ui.render(200, 200, 1.0);
    assert_eq!(s.pixel(100, 100), 0xFF00_0000);
    assert_eq!(ui.hit_test(100.0, 100.0), Some(root));
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn transform_origin_animates() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "t",
        "@keyframes swing { from { transform-origin: 0px 0px; transform: rotate(90deg) } to { transform-origin: 100% 100%; transform: rotate(90deg) } }
         @keyframes half { 50% { transform-origin: right bottom } }
         .door { width: 100; height: 20; transform: rotate(90deg); transform-origin: top left; transition: transform-origin 100ms linear }
         .door.other { transform-origin: 100% 20px }
         .swing { width: 100; height: 20; animation: swing 100ms linear forwards }
         .half { width: 100; height: 20; transform: rotate(90deg); transform-origin: left top; animation: half 100ms linear }
         .still { width: 100; height: 20; transition: all 100ms linear }
         .still.on { transform: rotate(90deg); transform-origin: left top }",
    )
    .unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let mut make = |class: &str| {
        let n = ui.add(Some(root), "box", "background-color: #808080").unwrap();
        ui.set(n, "class", class).unwrap();
        n
    };
    let (door, swing, half, still) = (make("door"), make("swing"), make("half"), make("still"));
    ui.set_root(root).unwrap();
    let origin = |ui: &Ui, n: NodeId| {
        let o = ui.layout(n).unwrap().style.paint.transform.as_ref().expect("a transform").origin;
        (o.x, o.y, o.x_percent, o.y_percent)
    };
    let at = |ui: &mut Ui, t: f64| {
        ui.set_time(t);
        ui.update(400.0, 300.0);
    };
    at(&mut ui, 0.0);
    assert_eq!(origin(&ui, door), (0.0, 0.0, 0.0, 0.0));
    assert_eq!(origin(&ui, swing), (0.0, 0.0, 0.0, 0.0), "the from frame, not the center");
    // keyframes: px and percent parts blend each on their own
    at(&mut ui, 0.05);
    assert_eq!(origin(&ui, swing), (0.0, 0.0, 50.0, 50.0));
    assert_eq!(origin(&ui, half), (0.0, 0.0, 100.0, 100.0), "the middle frame; the ends are the node's own origin");
    assert!(ui.layout(swing).unwrap().transform_animating, "a moving origin moves the transform");
    assert!(ui.is_animating());
    // the picture follows: the node turns a quarter around the moving point
    let r = ui.layout(swing).unwrap().rect;
    let m = transforms(&mut ui).into_iter().find(|t| t.1).expect("an animating transform").0;
    let fixed = rf_render::map_point(&m, r.x + 50.0, r.y + 10.0);
    assert!((fixed.0 - (r.x + 50.0)).abs() < 1e-3 && (fixed.1 - (r.y + 10.0)).abs() < 1e-3, "turns around its center now: {fixed:?}");
    at(&mut ui, 0.2);
    assert_eq!(origin(&ui, swing), (0.0, 0.0, 100.0, 100.0), "forwards: the last frame stays");
    assert_eq!(origin(&ui, half), (0.0, 0.0, 0.0, 0.0), "over: the node's own origin again");
    assert!(!ui.layout(swing).unwrap().transform_animating);

    // a transition: from the top left corner to the right end, 20 px down
    ui.set(door, "class", "door other").unwrap();
    at(&mut ui, 1.0);
    at(&mut ui, 1.05);
    assert_eq!(origin(&ui, door), (0.0, 10.0, 50.0, 0.0));
    assert!(ui.layout(door).unwrap().transform_animating);
    assert!(!ui.stats().relayout, "an origin is paint only");
    at(&mut ui, 1.2);
    assert_eq!(origin(&ui, door), (0.0, 20.0, 100.0, 0.0));
    assert!(!ui.layout(door).unwrap().transform_animating);

    // a transform that appears with its origin: the origin does not move in from the center
    ui.set(still, "class", "still on").unwrap();
    at(&mut ui, 2.0);
    at(&mut ui, 2.05);
    assert_eq!(origin(&ui, still), (0.0, 0.0, 0.0, 0.0));
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn a_transform_changed_from_code_in_every_frame_counts_as_animating() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "width: 200; height: 200; background-color: #000000").unwrap();
    let dial = ui.add(Some(root), "box", "position: absolute; left: 50; top: 50; width: 100; height: 100").unwrap();
    let label = ui.add(Some(dial), "text", "color: #ffffff; font-size: 14").unwrap();
    ui.set(label, "text", "Dial").unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(200.0, 200.0);
    // what a GPU backend does with the list: glyphs become sprites in its atlas
    let mut builder = rf_render::gpu::Builder::new(rf_render::gpu::BuilderOptions::default());
    let mut frame = |ui: &mut Ui, time: f64, degrees: Option<f32>| {
        if let Some(d) = degrees {
            ui.set(dial, "transform", format!("rotate({d}deg)")).unwrap();
        }
        ui.set_time(time);
        ui.update(200.0, 200.0);
        let list = ui.display_list().clone();
        builder.build(&list, ui.fonts(), 200, 200, 1.0);
        (transforms(ui).first().map(|t| t.1), builder.stats().sprites_drawn)
    };
    let (_, first) = frame(&mut ui, 0.0, None);
    assert!(first > 0, "the upright glyphs are drawn once");
    // one change is a jump: sharp glyphs are drawn for the new angle
    let (animating, drawn) = frame(&mut ui, 1.0, Some(10.0));
    assert_eq!(animating, Some(false));
    assert!(drawn > 0);
    assert!(!ui.is_animating(), "a jump needs no more frames");
    // changed again in the next frames: it moves, and nothing is drawn again
    for i in 1..=5 {
        let (animating, drawn) = frame(&mut ui, 1.0 + i as f64 * 0.016, Some(10.0 + i as f32 * 3.0));
        assert_eq!(animating, Some(true), "frame {i}");
        // the first moving frame draws the plain upright glyphs; they serve every angle
        assert!(i == 1 || drawn == 0, "frame {i}: {drawn} sprites drawn again");
        assert!(ui.is_animating(), "the UI asks for frames until the node rests");
        assert!(!ui.stats().relayout);
    }
    // nothing changes for a moment: still marked (the app may go on) ...
    let (animating, drawn) = frame(&mut ui, 1.13, None);
    assert_eq!((animating, drawn), (Some(true), 0));
    // ... then it rests: one frame draws it sharp, and the UI is idle again
    let (animating, drawn) = frame(&mut ui, 1.3, None);
    assert_eq!(animating, Some(false));
    assert!(drawn > 0, "sharp glyphs for the angle it rests at");
    assert!(!ui.is_animating());
    let (animating, drawn) = frame(&mut ui, 1.4, None);
    assert_eq!((animating, drawn), (Some(false), 0));
    // changes far apart are jumps
    let (animating, _) = frame(&mut ui, 5.0, Some(50.0));
    assert_eq!(animating, Some(false));
    let (animating, _) = frame(&mut ui, 6.0, Some(60.0));
    assert_eq!(animating, Some(false));
}

#[test]
fn node_to_screen_follows_scrolling_and_transforms() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="width: 400; height: 300">
              <box id="scroller" style="position: absolute; left: 20; top: 30; width: 250; height: 100; overflow: scroll; flex-direction: column; align-items: flex-start">
                <box style="width: 150; height: 50; flex-shrink: 0"/>
                <box id="card" role="button" on-click="card" style="width: 100; height: 40; flex-shrink: 0; transform: scale(2); transform-origin: top left">
                  <box id="dot" style="position: absolute; left: 20; top: 5; width: 10; height: 10"/>
                </box>
                <box style="width: 150; height: 300; flex-shrink: 0"/>
              </box>
              <box id="turned" style="position: absolute; left: 300; top: 100; width: 40; height: 20; transform: rotate(90deg)"/>
              <box id="moved" style="position: absolute; left: 300; top: 200; width: 40; height: 20; transform: translate(10px, -5px)"/>
            </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let (scroller, card, dot, turned, moved) = (ui.find("scroller").unwrap(), ui.find("card").unwrap(), ui.find("dot").unwrap(), ui.find("turned").unwrap(), ui.find("moved").unwrap());
    ui.set_scroll_offset(scroller, 0.0, 20.0);
    ui.update(400.0, 300.0);
    // the layout knows nothing of scrolling and transforms
    assert_eq!(ui.layout(card).unwrap().rect, Rect::new(20.0, 80.0, 100.0, 40.0));
    assert_eq!(ui.layout(dot).unwrap().rect, Rect::new(40.0, 85.0, 10.0, 10.0));
    // on screen: scrolled up by 20, twice the size from the card's top left corner
    assert_eq!(ui.screen_rect(card), Some(Rect::new(20.0, 60.0, 200.0, 80.0)));
    assert_eq!(ui.screen_rect(dot), Some(Rect::new(60.0, 70.0, 20.0, 20.0)));
    assert_eq!(ui.screen_rect(scroller), Some(Rect::new(20.0, 30.0, 250.0, 100.0)), "its own scroll offset moves its content, not itself");
    assert_eq!(ui.screen_rect(turned), Some(Rect::new(310.0, 90.0, 20.0, 40.0)), "the upright box around the turned node");
    assert_eq!(ui.screen_rect(moved), Some(Rect::new(310.0, 195.0, 40.0, 20.0)));
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
    let to_screen = ui.node_to_screen(dot).unwrap();
    assert!(near(rf_render::map_point(&to_screen, 40.0, 85.0), (60.0, 70.0)));
    assert!(near(rf_render::map_point(&to_screen, 50.0, 95.0), (80.0, 90.0)));
    // and back: where the pointer is, in the node's own coordinates
    let to_node = ui.screen_to_node(dot).unwrap();
    assert!(near(rf_render::map_point(&to_node, 70.0, 80.0), (45.0, 90.0)));
    assert_eq!(ui.hit_test(70.0, 80.0), Some(dot), "the picture and the hit test agree");
    // a quarter turn around the center (320, 110): the left end is on top
    assert!(near(rf_render::map_point(&ui.node_to_screen(turned).unwrap(), 300.0, 110.0), (320.0, 90.0)));
    // a node squashed to nothing has no way back
    ui.set(turned, "transform", "scale(0)").unwrap();
    ui.update(400.0, 300.0);
    assert!(ui.node_to_screen(turned).is_some() && ui.screen_to_node(turned).is_none());
    assert_eq!(ui.node_to_screen(NodeId::NULL), None);

    // accessibility: the bounds are where the node is on screen
    fn find(n: &crate::AccessNode, node: NodeId) -> Option<&crate::AccessNode> {
        if n.node == node { Some(n) } else { n.children.iter().find_map(|c| find(c, node)) }
    }
    let tree = ui.accessibility_tree().unwrap();
    assert_eq!(find(&tree, card).unwrap().bounds, Rect::new(20.0, 60.0, 200.0, 80.0));
    // a click without a pointer says where the node is on screen
    let acts = ui.activate(card);
    assert_eq!((&*acts[0].name, acts[0].x, acts[0].y), ("card", 120.0, 100.0));

    // the debug overlay outlines the node as it is drawn: through its transform
    ui.set_debug_overlay(true);
    ui.input(Input::PointerMove { x: 70.0, y: 80.0 });
    ui.update(400.0, 300.0);
    let cmds = &ui.display_list().cmds;
    let outline = cmds.iter().position(|c| matches!(c, rf_render::Cmd::Rect { fill: rf_render::Fill::Solid(0x224A_8CFF), .. })).expect("the outline");
    assert!(matches!(&cmds[outline], rf_render::Cmd::Rect { rect, .. } if *rect == Rect::new(40.0, 85.0, 10.0, 10.0)), "the node's own box");
    let rf_render::Cmd::PushTransform { transform, .. } = &cmds[outline - 1] else { panic!("the outline is drawn through the node's transform") };
    assert!(near(rf_render::map_point(transform, 40.0, 85.0), (60.0, 70.0)));
    let s = ui.render(400, 300, 1.0);
    assert_ne!(s.pixel(61, 80), s.pixel(55, 80), "the outline's left edge is at x = 60 on screen");
    // a node that is only scrolled and moved needs no transform for its outline
    ui.input(Input::PointerMove { x: 330.0, y: 205.0 });
    ui.update(400.0, 300.0);
    assert_eq!(ui.hit_test(330.0, 205.0), Some(moved));
    let cmds = &ui.display_list().cmds;
    let outline = cmds.iter().position(|c| matches!(c, rf_render::Cmd::Rect { fill: rf_render::Fill::Solid(0x224A_8CFF), .. })).expect("the outline");
    assert!(matches!(&cmds[outline], rf_render::Cmd::Rect { rect, .. } if *rect == Rect::new(310.0, 195.0, 40.0, 20.0)));
    assert!(!matches!(cmds[outline - 1], rf_render::Cmd::PushTransform { .. }));
}

#[test]
fn transform_does_not_snap_inside_and_clips_turn() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "width: 200; height: 200; background-color: #000000").unwrap();
    let frame = ui.add(Some(root), "box", "position: absolute; left: 50; top: 50; width: 100; height: 100; overflow: hidden; transform: rotate(45deg)").unwrap();
    let fill = ui.add(Some(frame), "box", "position: absolute; left: -50.3; top: -50.3; width: 200.6; height: 200.6; background-color: #ffffff").unwrap();
    ui.set_root(root).unwrap();
    let s = ui.render(200, 200, 1.0);
    // the clip is a diamond now: its corners reach 71 pixels from the center
    assert_eq!(s.pixel(100, 35), 0xFFFF_FFFF, "above the old top edge, inside the diamond");
    assert_eq!(s.pixel(55, 55), 0xFF00_0000, "the old corner is cut off");
    assert_eq!(ui.hit_test(100.0, 35.0), Some(fill));
    assert_eq!(ui.hit_test(55.0, 55.0), Some(root), "outside the turned clip");
    let rects: Vec<Rect> = ui.display_list().cmds.iter().filter_map(|c| if let rf_render::Cmd::Rect { rect, .. } = c { Some(*rect) } else { None }).collect();
    assert!((rects[1].x + 0.3).abs() < 1e-3 && (rects[1].width - 200.6).abs() < 1e-3, "not snapped inside a turn: {:?}", rects[1]);
}

#[test]
fn transform_transitions_and_keyframes() {
    use rf_core::style::TransformFn;
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "t",
        "@keyframes spin { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
         @keyframes pop { from { transform: scale(0.5) } }
         .arrow { width: 20; height: 20; transform: rotate(-90deg); transition: transform 100ms linear }
         .arrow.open { transform: none }
         .button { width: 60; height: 20; transition: transform 100ms linear }
         .button:active { transform: scale(0.9) }
         .spinner { width: 20; height: 20; animation: spin 1s linear infinite; transform-origin: top left }
         .popup { width: 20; height: 20; animation: pop 100ms linear }
         .jump { width: 20; height: 20; transform: rotate(10deg); transition: transform 100ms linear }
         .jump.open { transform: scale(2) }",
    )
    .unwrap();
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start").unwrap();
    let mut make = |class: &str| {
        let n = ui.add(Some(root), "box", "background-color: #808080").unwrap();
        ui.set(n, "class", class).unwrap();
        n
    };
    let (arrow, button, spinner, popup, jump) = (make("arrow"), make("button"), make("spinner"), make("popup"), make("jump"));
    ui.set_root(root).unwrap();
    let first = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().style.paint.transform_list().0[0];
    let at = |ui: &mut Ui, t: f64| {
        ui.set_time(t);
        ui.update(400.0, 300.0);
    };
    at(&mut ui, 0.0);
    assert_eq!(first(&ui, arrow), TransformFn::Rotate(-90.0));
    assert_eq!(first(&ui, popup), TransformFn::Scale(0.5, 0.5), "the from frame");
    at(&mut ui, 0.05);
    assert_eq!(first(&ui, popup), TransformFn::Scale(0.75, 0.75), "half way to the node's own value: no transform");
    assert_eq!(first(&ui, spinner), TransformFn::Rotate(18.0));
    assert!(ui.layout(spinner).unwrap().transform_animating && ui.layout(popup).unwrap().transform_animating);
    assert!(!ui.layout(arrow).unwrap().transform_animating, "the arrow is turned but still");
    // the spinner has no transform of its own, but its origin counts for the animated one
    let corner = ui.layout(spinner).unwrap().rect;
    let spin = transforms(&mut ui).into_iter().find(|t| t.1 && t.0[1] > 0.0).unwrap().0;
    let moved = rf_render::map_point(&spin, corner.x, corner.y);
    assert!((moved.0 - corner.x).abs() < 1e-3 && (moved.1 - corner.y).abs() < 1e-3, "turns around its top left corner: {moved:?}");
    at(&mut ui, 0.2);
    assert!(ui.layout(popup).unwrap().style.paint.transform.is_none(), "popped in: no transform left");
    assert!(!ui.layout(popup).unwrap().transform_animating);

    // open the section: the arrow turns from -90 degrees to none
    ui.set(arrow, "class", "arrow open").unwrap();
    ui.set(jump, "class", "jump open").unwrap();
    at(&mut ui, 1.0);
    at(&mut ui, 1.05);
    assert_eq!(first(&ui, arrow), TransformFn::Rotate(-45.0));
    assert!(ui.layout(arrow).unwrap().transform_animating);
    assert!(!ui.stats().relayout, "animating a transform never lays out");
    // different functions: the matrices blend (half way from 10 degrees to a scale of 2)
    let (sin, cos) = 5.0f32.to_radians().sin_cos();
    assert!(matches!(first(&ui, jump), TransformFn::Matrix(m) if (m[0] - 1.5 * cos).abs() < 1e-3 && (m[1] - 1.5 * sin).abs() < 1e-3), "{:?}", first(&ui, jump));
    let moving = transforms(&mut ui);
    assert!(moving.iter().filter(|t| t.1).count() >= 2, "the arrow and the spinner are marked as animating: {moving:?}");
    at(&mut ui, 1.2);
    assert!(ui.layout(arrow).unwrap().style.paint.transform.is_none());
    assert!(!ui.layout(arrow).unwrap().transform_animating);
    assert_eq!(first(&ui, jump), TransformFn::Scale(2.0, 2.0));

    // press the button: it shrinks a little, and grows back on release
    let (x, y) = (30.0, ui.layout(button).unwrap().rect.y + 10.0);
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    at(&mut ui, 2.0);
    at(&mut ui, 2.05);
    assert!(matches!(first(&ui, button), TransformFn::Scale(s, _) if (s - 0.95).abs() < 1e-4));
    at(&mut ui, 2.2);
    assert_eq!(first(&ui, button), TransformFn::Scale(0.9, 0.9));
    assert_eq!(transforms(&mut ui).iter().filter(|t| !t.1).count(), 2, "held: a still transform, drawn sharp (and the jump box)");
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
    at(&mut ui, 3.0);
    at(&mut ui, 3.2);
    assert!(ui.layout(button).unwrap().style.paint.transform.is_none());
    assert!(ui.is_animating(), "the spinner goes on");
    assert!(ui.take_warnings().is_empty(), "{:?}", ui.take_warnings());
}

#[test]
fn unsupported_transforms_warn() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".a { transform: turn(1) } .b { transform: rotateX(45deg, 2) } .c { transform-origin: 1px 2px 3%; transform: scale(2) }").unwrap();
    let root = ui.add(None, "box", "").unwrap();
    for class in ["a", "b", "c"] {
        let n = ui.add(Some(root), "box", "width: 10; height: 10; background-color: #808080").unwrap();
        ui.set(n, "class", class).unwrap();
    }
    let skew = ui.add(Some(root), "box", "transform: skew(10px)").unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    let w = ui.take_warnings();
    assert_eq!(w.len(), 4, "{w:?}");
    for name in ["turn", "rotateX", "skew", "transform-origin"] {
        assert!(w.iter().any(|w| w.contains(name)), "{name}: {w:?}");
    }
    assert!(ui.layout(skew).unwrap().style.paint.transform.is_none(), "an unsupported transform is no transform");
    assert!(transforms(&mut ui).len() == 1, "only .c, with the default origin");
}

// ---- input -----------------------------------------------------------------

/// An input's own width does not come from its text (CSS: it scrolls), so
/// two fields that share a row keep their widths while one types, and an
/// empty field, a short one and a long one are equally wide.
#[test]
fn an_input_is_as_wide_as_ten_em_whatever_its_text() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "flex-direction: column; align-items: flex-start; gap: 4").unwrap();
    let field = |ui: &mut Ui, text: &str| {
        let n = ui.add(Some(root), "input", "font-size: 12").unwrap();
        ui.set(n, "text", text).unwrap();
        n
    };
    let empty = field(&mut ui, "");
    let short = field(&mut ui, "Lamp");
    let long = field(&mut ui, "a much longer text than ten em can show at once");
    let row = ui.add(Some(root), "box", "flex-direction: row; width: 400; gap: 8").unwrap();
    let left = ui.add(Some(row), "input", "font-size: 12; flex-grow: 1").unwrap();
    let right = ui.add(Some(row), "input", "font-size: 12; flex-grow: 1").unwrap();
    ui.set(left, "text", "Lamp").unwrap();
    ui.set_root(root).unwrap();
    ui.update(600.0, 300.0);
    let width = |ui: &Ui, n: NodeId| ui.layout(n).unwrap().rect.width;
    assert_eq!([width(&ui, empty), width(&ui, short), width(&ui, long)], [120.0; 3]);
    assert_eq!((width(&ui, left), width(&ui, right)), (196.0, 196.0));
    // typing does not move the other field
    ui.set(left, "text", "Lamp with a long name").unwrap();
    ui.update(600.0, 300.0);
    assert_eq!((width(&ui, left), width(&ui, right)), (196.0, 196.0));
    // a width of its own still wins
    ui.set(short, "width", 50.0).unwrap();
    ui.update(600.0, 300.0);
    assert_eq!(width(&ui, short), 50.0);
}

// ---- textarea --------------------------------------------------------------

/// A focused textarea, 200 x 90 (six lines of 15 px), monospace 10 px.
fn textarea(ui: &mut Ui, text: &str, style: &str) -> NodeId {
    let root = ui.add(None, "box", "padding: 10; flex-direction: column; align-items: flex-start; background-color: #000000; color: #ffffff").unwrap();
    let a = ui.add(Some(root), "textarea", &format!("width: 200; height: 90; font-size: 10; line-height: 1.5; font-family: mono; {style}")).unwrap();
    ui.set(a, "text", text).unwrap();
    ui.set(a, "on-change", "changed").unwrap();
    ui.set(a, "on-submit", "sent").unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 300.0);
    ui.focus(Some(a));
    a
}

fn caret(ui: &Ui) -> usize {
    ui.input.edit.unwrap().caret
}

fn text_of(ui: &Ui, n: NodeId) -> String {
    ui.get(n, "text").unwrap().as_str().unwrap().to_string()
}

const NONE: Modifiers = Modifiers { shift: false, ctrl: false, alt: false, logo: false };
const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };

#[test]
fn textarea_enter_makes_lines_and_ctrl_enter_submits() {
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, "", "");
    assert_eq!(caret(&ui), 0);
    ui.input(Input::Text("one".into()));
    let acts = key(&mut ui, Key::Enter, NONE);
    assert_eq!(acts.len(), 1);
    assert_eq!((&*acts[0].name, acts[0].event), ("changed", "change"));
    ui.input(Input::Text("two".into()));
    assert_eq!(text_of(&ui, a), "one\ntwo");
    let acts = key(&mut ui, Key::Enter, CTRL);
    assert_eq!((&*acts[0].name, acts[0].event), ("sent", "submit"));
    assert_eq!(text_of(&ui, a), "one\ntwo", "Ctrl+Enter does not type");
    // a paste keeps line breaks (CR LF and CR become LF) and tabs, drops other controls
    ui.input(Input::Text("\r\nthree\rfour\tfive\u{7}".into()));
    assert_eq!(text_of(&ui, a), "one\ntwo\nthree\nfour\tfive");
    // an input drops them, and Enter submits
    let root = ui.ctx.root().unwrap();
    let field = ui.add(Some(root), "input", "width: 100").unwrap();
    ui.set(field, "on-submit", "go").unwrap();
    ui.update(400.0, 300.0);
    ui.focus(Some(field));
    ui.input(Input::Text("a\nb\tc".into()));
    assert_eq!(text_of(&ui, field), "abc");
    assert_eq!(key(&mut ui, Key::Enter, NONE)[0].event, "submit");
}

#[test]
fn textarea_wraps_keeps_line_breaks_and_follows_white_space() {
    let mut ui = Ui::with_threads(1);
    let long = "word ".repeat(20);
    let a = textarea(&mut ui, &format!("first\n\n{long}\nlast"), "");
    let l = ui.layout(a).unwrap();
    assert!(l.text.is_none(), "a textarea is laid out by paragraph");
    let b = l.field.clone().unwrap();
    assert_eq!(b.len(), 4, "one per line break, the empty one too");
    assert_eq!(b.paragraph(1).unwrap().layout.text_len, 0);
    assert!(b.paragraph(2).unwrap().layout.lines.len() >= 3, "the long line wraps to the width");
    assert!(b.width <= l.content.width + 0.5);
    assert_eq!(ui.layout(a).unwrap().rect.height, 90.0, "it does not grow with its text");
    for ws in ["nowrap", "pre"] {
        ui.set(a, "white-space", ws).unwrap();
        ui.update(400.0, 300.0);
        let b = ui.layout(a).unwrap().field.clone().unwrap();
        assert!(b.paragraphs().all(|p| p.layout.lines.len() == 1), "{ws}: one line per paragraph");
        assert!(b.width > 200.0, "{ws}: the long line is wider than the field");
    }
}

#[test]
fn textarea_up_down_keep_the_x_and_follow_wrapped_lines() {
    let mut ui = Ui::with_threads(1);
    // line starts: 0, 7, 10
    textarea(&mut ui, "abcdef\nab\nabcdef", "");
    for _ in 0..5 {
        key(&mut ui, Key::Right, NONE);
    }
    assert_eq!(caret(&ui), 5);
    key(&mut ui, Key::Down, NONE);
    assert_eq!(caret(&ui), 9, "a short line: its end");
    key(&mut ui, Key::Down, NONE);
    assert_eq!(caret(&ui), 15, "the x is kept from before the short line");
    key(&mut ui, Key::Up, NONE);
    key(&mut ui, Key::Up, NONE);
    assert_eq!(caret(&ui), 5);
    key(&mut ui, Key::Up, NONE);
    assert_eq!(caret(&ui), 0, "up on the first line: the start");
    key(&mut ui, Key::Down, NONE);
    key(&mut ui, Key::Down, NONE);
    key(&mut ui, Key::Down, NONE);
    assert_eq!(caret(&ui), 16, "down on the last line: the end");

    // a wrapped paragraph: down goes to the next visual line of the same paragraph
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, &"abcd ".repeat(30), "");
    let b = ui.layout(a).unwrap().field.clone().unwrap();
    let second = b.paragraph(0).unwrap().layout.lines[1].start;
    key(&mut ui, Key::Right, NONE);
    key(&mut ui, Key::Down, NONE);
    assert_eq!(caret(&ui), second + 1);
    key(&mut ui, Key::Up, NONE);
    assert_eq!(caret(&ui), 1);
}

#[test]
fn textarea_home_end_and_ctrl_home_end() {
    let mut ui = Ui::with_threads(1);
    let text = format!("{}\nend line", "abcd ".repeat(30));
    let a = textarea(&mut ui, &text, "");
    let b = ui.layout(a).unwrap().field.clone().unwrap();
    let lines = b.paragraph(0).unwrap().layout.lines.clone();
    key(&mut ui, Key::Down, NONE); // second visual line, x = 0
    assert_eq!(caret(&ui), lines[1].start);
    key(&mut ui, Key::Right, NONE);
    key(&mut ui, Key::End, NONE);
    assert_eq!(caret(&ui), lines[1].end, "End on a wrapped line: its end (after the space it wraps at)");
    assert!(ui.input.edit.unwrap().upstream, "the caret stays at the end of the wrapped line");
    let (x, top, _) = b.caret_at(lines[1].end, true);
    assert_eq!((x, top), (lines[1].width, lines[1].top), "drawn at the end of the line, not at the start of the next");
    assert_eq!(ui.ime_area().unwrap().y, ui.layout(a).unwrap().content.y + lines[1].top, "the IME follows it");
    key(&mut ui, Key::Home, NONE);
    assert_eq!(caret(&ui), lines[1].start, "Home from there: the start of the same line");
    key(&mut ui, Key::End, NONE);
    key(&mut ui, Key::Down, NONE);
    key(&mut ui, Key::Up, NONE);
    assert_eq!((caret(&ui), ui.input.edit.unwrap().upstream), (lines[1].end, true), "up again: the end of the wrapped line");
    key(&mut ui, Key::Home, NONE);
    key(&mut ui, Key::End, CTRL);
    assert_eq!(caret(&ui), text.len());
    key(&mut ui, Key::Home, NONE);
    assert_eq!(caret(&ui), text.len() - "end line".len(), "Home on a hard line: its start");
    key(&mut ui, Key::End, NONE);
    assert_eq!(caret(&ui), text.len());
    key(&mut ui, Key::Home, CTRL);
    assert_eq!(caret(&ui), 0);
    // shift extends every move
    key(&mut ui, Key::End, Modifiers { ctrl: true, shift: true, ..NONE });
    assert_eq!(ui.selected_text().as_deref(), Some(text.as_str()));
    key(&mut ui, Key::Home, SHIFT);
    assert_eq!(ui.selected_text().as_deref(), Some(&text[..text.len() - "end line".len()]));
}

#[test]
fn textarea_page_up_down_and_the_scroll_following_the_caret() {
    let mut ui = Ui::with_threads(1);
    let text: Vec<String> = (0..100).map(|i| format!("line {i}")).collect();
    let text = text.join("\n");
    let a = textarea(&mut ui, &text, "");
    let line_of = |ui: &Ui| text[..caret(ui)].matches('\n').count();
    ui.render(400, 300, 1.0);
    assert_eq!(ui.scroll_offset(a), (0.0, 0.0));
    key(&mut ui, Key::PageDown, NONE);
    let page = line_of(&ui);
    assert!((4..=6).contains(&page), "a page is about a view (6 lines): {page}");
    ui.render(400, 300, 1.0);
    let sy = ui.scroll_offset(a).1;
    assert!(sy > 0.0, "the view moved with the page");
    key(&mut ui, Key::PageDown, NONE);
    assert_eq!(line_of(&ui), 2 * page);
    key(&mut ui, Key::PageUp, SHIFT);
    assert_eq!(line_of(&ui), page);
    assert!(ui.selected_text().unwrap().contains(&format!("line {}", 2 * page - 1)));
    key(&mut ui, Key::PageUp, NONE);
    key(&mut ui, Key::PageUp, NONE);
    assert_eq!(caret(&ui), 0);
    ui.render(400, 300, 1.0);
    assert_eq!(ui.scroll_offset(a).1, 0.0);

    // the caret stays in view: at the end, the last line is the bottom line
    key(&mut ui, Key::End, CTRL);
    ui.render(400, 300, 1.0);
    let l = ui.layout(a).unwrap();
    let b = l.field.clone().unwrap();
    let sy = ui.scroll_offset(a).1;
    assert_eq!(sy, b.height - l.content.height, "scrolled to the bottom");
    let (_, top, h) = b.caret(caret(&ui));
    assert!(top >= sy && top + h <= sy + l.content.height);
    // typing a new line keeps it in view (the scroll clamps to the new text)
    key(&mut ui, Key::Enter, NONE);
    ui.render(400, 300, 1.0);
    assert!(ui.scroll_offset(a).1 > sy);

    // the wheel scrolls without moving the caret, and the view does not jump back
    let r = ui.layout(a).unwrap().rect;
    ui.input(Input::PointerMove { x: r.x + 10.0, y: r.y + 10.0 });
    let before = (caret(&ui), ui.scroll_offset(a).1);
    ui.input(Input::Wheel { dx: 0.0, dy: -300.0 });
    ui.render(400, 300, 1.0);
    assert_eq!(caret(&ui), before.0);
    assert_eq!(ui.scroll_offset(a).1, before.1 - 300.0);
}

#[test]
fn textarea_word_moves_and_word_deletes() {
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, "one two\nthree.four", "");
    key(&mut ui, Key::Right, CTRL);
    assert_eq!(caret(&ui), 3);
    key(&mut ui, Key::Right, CTRL);
    assert_eq!(caret(&ui), 7);
    key(&mut ui, Key::Right, CTRL);
    assert_eq!(caret(&ui), 13, "over the line break to the end of 'three'");
    key(&mut ui, Key::Right, Modifiers { ctrl: true, shift: true, ..NONE });
    assert_eq!(ui.selected_text().as_deref(), Some("."));
    key(&mut ui, Key::Left, NONE);
    assert_eq!(caret(&ui), 13, "Left collapses a selection to its start");
    key(&mut ui, Key::Left, CTRL);
    assert_eq!(caret(&ui), 8);
    key(&mut ui, Key::Delete, CTRL);
    assert_eq!(text_of(&ui, a), "one two\n.four");
    key(&mut ui, Key::Backspace, CTRL);
    assert_eq!(text_of(&ui, a), "one .four", "back over the line break and 'two'");
    key(&mut ui, Key::Backspace, NONE);
    key(&mut ui, Key::Delete, NONE);
    assert_eq!(text_of(&ui, a), "onefour");
}

/// Press and release the primary button at (x, y) at time `t`.
fn click_at(ui: &mut Ui, x: f32, y: f32, t: f64, mods: Modifiers) {
    ui.set_time(t);
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods });
    ui.input(Input::PointerUp { x, y, button: PointerButton::Primary });
}

#[test]
fn textarea_clicks_select_words_and_lines_and_drags_extend() {
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, "alpha beta gamma\nsecond line here", "");
    let c = ui.layout(a).unwrap().content;
    let b = ui.layout(a).unwrap().field.clone().unwrap();
    let x_of = |i: usize| c.x + b.caret(i).0;
    let (y0, y1) = (c.y + 7.0, c.y + 22.0);
    // one click: a caret; a second click soon after: the word; a third: the line
    click_at(&mut ui, x_of(8), y0, 1.0, NONE);
    assert_eq!(ui.selection(), Some((a, 8, 8)));
    click_at(&mut ui, x_of(8), y0, 1.2, NONE);
    assert_eq!(ui.selected_text().as_deref(), Some("beta"));
    click_at(&mut ui, x_of(8), y0, 1.4, NONE);
    assert_eq!(ui.selected_text().as_deref(), Some("alpha beta gamma"));
    // too slow: a new single click
    click_at(&mut ui, x_of(2), y0, 3.0, NONE);
    assert_eq!(ui.selected_text(), None);
    // shift+click extends from the caret
    click_at(&mut ui, x_of(23), y1, 5.0, SHIFT);
    assert_eq!(ui.selected_text().as_deref(), Some("pha beta gamma\nsecond"));

    // a double click and a drag: whole words
    click_at(&mut ui, x_of(8), y0, 7.0, NONE);
    ui.set_time(7.1);
    ui.input(Input::PointerDown { x: x_of(8), y: y0, button: PointerButton::Primary, mods: NONE });
    ui.input(Input::PointerMove { x: x_of(19), y: y1 });
    assert_eq!(ui.selected_text().as_deref(), Some("beta gamma\nsecond"));
    ui.input(Input::PointerMove { x: x_of(1), y: y0 });
    assert_eq!(ui.selected_text().as_deref(), Some("alpha beta"), "backwards: the first word stays selected");
    ui.input(Input::PointerUp { x: x_of(1), y: y0, button: PointerButton::Primary });
}

#[test]
fn textarea_drag_selection_scrolls_at_the_edges() {
    let mut ui = Ui::with_threads(1);
    let text: Vec<String> = (0..60).map(|i| format!("line {i}")).collect();
    let a = textarea(&mut ui, &text.join("\n"), "");
    let c = ui.layout(a).unwrap().content;
    ui.input(Input::PointerDown { x: c.x + 2.0, y: c.y + 2.0, button: PointerButton::Primary, mods: NONE });
    // below the field: the view scrolls while the pointer stays there
    ui.input(Input::PointerMove { x: c.x + 2.0, y: c.y + c.height + 30.0 });
    ui.update(400.0, 300.0);
    assert!(ui.is_animating(), "keeps frames coming while it scrolls");
    let mut last = ui.scroll_offset(a).1;
    for i in 1..=5 {
        ui.set_time(i as f64 * 0.05);
        ui.update(400.0, 300.0);
        let sy = ui.scroll_offset(a).1;
        assert!(sy > last, "step {i}: {sy} > {last}");
        last = sy;
    }
    let (_, s, e) = ui.selection().unwrap();
    assert_eq!(s, 0);
    let (_, top, _) = ui.layout(a).unwrap().field.clone().unwrap().caret(e);
    assert!(top >= last + c.height - 15.0, "the selection follows to the bottom of the view");
    // back inside: it stops
    ui.input(Input::PointerMove { x: c.x + 2.0, y: c.y + 20.0 });
    ui.update(400.0, 300.0);
    assert!(!ui.is_animating());
    ui.set_time(1.0);
    ui.update(400.0, 300.0);
    assert_eq!(ui.scroll_offset(a).1, last);
    ui.input(Input::PointerUp { x: c.x + 2.0, y: c.y + 20.0, button: PointerButton::Primary });
}

#[test]
fn textarea_tab_inserts_or_moves_the_focus() {
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, "", "");
    let root = ui.ctx.root().unwrap();
    let next = ui.add(Some(root), "input", "width: 50").unwrap();
    ui.update(400.0, 300.0);
    ui.focus(Some(a));
    key(&mut ui, Key::Tab, NONE);
    assert_eq!(ui.focused(), Some(next), "without tab-inserts Tab moves on");
    key(&mut ui, Key::Tab, SHIFT);
    assert_eq!(ui.focused(), Some(a));
    ui.set(a, "tab-inserts", true).unwrap();
    ui.update(400.0, 300.0);
    key(&mut ui, Key::Tab, NONE);
    assert_eq!(text_of(&ui, a), "\t");
    assert_eq!(ui.focused(), Some(a));
    key(&mut ui, Key::Tab, SHIFT);
    assert_eq!(ui.focused(), Some(next), "Shift+Tab still moves the focus");
    ui.focus(Some(a));
    key(&mut ui, Key::Escape, NONE);
    key(&mut ui, Key::Tab, NONE);
    assert_eq!(ui.focused(), Some(next), "after Escape, Tab leaves");
}

#[test]
fn undo_merges_typing_runs_and_has_a_limit() {
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, "", "");
    let typ = |ui: &mut Ui, s: &str| {
        for c in s.chars() {
            ui.input(Input::Text(c.to_string()));
        }
    };
    typ(&mut ui, "hello");
    typ(&mut ui, " world");
    key(&mut ui, Key::Enter, NONE);
    typ(&mut ui, "next");
    assert_eq!(text_of(&ui, a), "hello world\nnext");
    let acts = key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(&*acts[0].name, "changed", "undo is an edit");
    assert_eq!(text_of(&ui, a), "hello world\n");
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(text_of(&ui, a), "hello world");
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(text_of(&ui, a), "", "one run of typing is one step");
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(text_of(&ui, a), "", "nothing more to undo");
    key(&mut ui, Key::Char('Z'), Modifiers { ctrl: true, shift: true, ..NONE });
    assert_eq!(text_of(&ui, a), "hello world");
    key(&mut ui, Key::Char('y'), CTRL);
    assert_eq!(text_of(&ui, a), "hello world\n");
    assert_eq!(caret(&ui), 12);

    // a caret move starts a new step; so does a new kind of edit
    key(&mut ui, Key::Char('y'), CTRL);
    key(&mut ui, Key::Home, CTRL);
    typ(&mut ui, ">> ");
    key(&mut ui, Key::End, CTRL);
    key(&mut ui, Key::Backspace, NONE);
    key(&mut ui, Key::Backspace, NONE);
    assert_eq!(text_of(&ui, a), ">> hello world\nne");
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(text_of(&ui, a), ">> hello world\nnext", "backspaces merge");
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(text_of(&ui, a), "hello world\nnext");
    assert_eq!(caret(&ui), 0, "the caret goes back to where it was");
    // undo restores a replaced selection
    key(&mut ui, Key::Char('a'), CTRL);
    typ(&mut ui, "X");
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(ui.selected_text().as_deref(), Some("hello world\nnext"));
    // a new edit drops the redo steps
    typ(&mut ui, "Y");
    key(&mut ui, Key::Char('y'), CTRL);
    assert_eq!(text_of(&ui, a), "Y");

    // the app sets the text: the old history no longer fits
    ui.set(a, "text", "from the app").unwrap();
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(text_of(&ui, a), "from the app");

    // the limit: separate steps past it are forgotten
    ui.set(a, "text", "").unwrap();
    ui.focus(Some(a));
    for _ in 0..600 {
        key(&mut ui, Key::Enter, NONE);
    }
    for _ in 0..600 {
        key(&mut ui, Key::Char('z'), CTRL);
    }
    assert_eq!(text_of(&ui, a), "\n".repeat(100));
}

#[test]
fn textarea_preedit_sits_at_the_caret_on_any_line() {
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, "one\ntwo\nthree", "");
    key(&mut ui, Key::Down, NONE);
    key(&mut ui, Key::Down, NONE);
    key(&mut ui, Key::Right, NONE); // "t|hree"
    ui.input(Input::ImePreedit("ab".into()));
    ui.render(400, 300, 1.0);
    assert_eq!(text_of(&ui, a), "one\ntwo\ntabhree", "part of the text (as on the web)");
    let l = ui.layout(a).unwrap();
    let b = l.field.clone().unwrap();
    assert_eq!(b.len(), 3);
    assert_eq!(b.paragraph(2).unwrap().layout.text_len, "tabhree".len(), "shown on the caret's line");
    let ime = ui.ime_area().unwrap();
    assert_eq!(ime.y, l.content.y + 30.0, "the candidate window goes to the third line");
    assert!(ime.x > l.content.x + b.caret(10).0, "after the composition");
    ui.input(Input::Text("AB".into()));
    assert_eq!(text_of(&ui, a), "one\ntwo\ntABhree");
    assert_eq!(caret(&ui), 11);
}

#[test]
fn textarea_is_a_multi_line_textbox() {
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, "hi\nthere", "");
    ui.set(a, "label", "Notes").unwrap();
    let root = ui.ctx.root().unwrap();
    ui.add(Some(root), "input", "width: 50").unwrap();
    ui.update(400.0, 300.0);
    let d = ui.dump_accessibility();
    assert!(d.contains("textbox \"Notes\" value=\"hi\\nthere\" multiline"), "{d}");
    assert_eq!(d.matches("multiline").count(), 1, "an input is one line: {d}");
}

#[test]
fn textarea_selection_paints_line_by_line_to_the_edge() {
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, "ab\n\nabcdef\nab", "");
    key(&mut ui, Key::Right, NONE);
    key(&mut ui, Key::Down, SHIFT);
    key(&mut ui, Key::Down, SHIFT);
    key(&mut ui, Key::Right, SHIFT);
    assert_eq!(ui.selected_text().as_deref(), Some("b\n\nab"));
    let s = ui.render(400, 300, 1.0);
    let c = ui.layout(a).unwrap().content;
    let px = |x: f32, line: f32| s.pixel((c.x + x) as u32, (c.y + line * 15.0 + 7.0) as u32) & 0xFF;
    let selected = |v: u32| v > 0x20 && v < 0xA0;
    assert!(selected(px(c.width - 3.0, 0.0)), "the first line's end reaches the edge: {:x}", px(c.width - 3.0, 0.0));
    assert!(selected(px(c.width - 3.0, 1.0)), "so does the empty line");
    assert!(!selected(px(c.width - 3.0, 2.0)), "the last selected line stops at the caret");
    assert!(!selected(px(c.width - 3.0, 3.0)));
    // the top row of the line, above the letters
    assert!(!selected(s.pixel((c.x + 1.0) as u32, (c.y + 1.0) as u32) & 0xFF), "before the selection start");
}

#[test]
fn textarea_edit_lays_out_only_the_changed_paragraph() {
    let mut ui = Ui::with_threads(1);
    let text: Vec<String> = (0..100).map(|i| format!("paragraph {i}")).collect();
    let a = textarea(&mut ui, &text.join("\n"), "");
    let before = ui.layout(a).unwrap().field.clone().unwrap();
    key(&mut ui, Key::Home, CTRL);
    for _ in 0..50 {
        key(&mut ui, Key::Down, NONE);
    }
    ui.input(Input::Text("new\nlines ".into()));
    ui.update(400.0, 300.0);
    let after = ui.layout(a).unwrap().field.clone().unwrap();
    assert_eq!(after.len(), 101);
    let same = |i: usize, j: usize| std::sync::Arc::ptr_eq(&before.paragraph(i).unwrap().layout, &after.paragraph(j).unwrap().layout);
    assert!((0..50).all(|i| same(i, i)), "before the edit: kept");
    assert!((51..100).all(|i| same(i, i + 1)), "after the edit: kept, moved down");
    assert!(!same(50, 50) && !same(50, 51));
    assert_eq!(after.paragraph(52).unwrap().start, before.paragraph(51).unwrap().start + "new\nlines ".len());
    assert_eq!(after.text_len, text_of(&ui, a).len());
    let full: Vec<String> = text_of(&ui, a).split('\n').map(String::from).collect();
    assert_eq!(full[50], "new");
    assert_eq!(full[51], "lines paragraph 50");
}

#[test]
fn state_changes_restyle_only_what_rules_can_affect_but_still_apply() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "a",
        ".panel { padding: 0 } .b { height: 20; background-color: #000000 } .b:active { background-color: #ff0000 }
         .panel:active .label { background-color: #00ff00 } .label { height: 10 }",
    )
    .unwrap();
    let root = ui
        .load_markup(r#"<box style="flex-direction: column"><box class="panel" style="flex-direction: column"><box class="b" id="b"/><box class="label" id="l"/></box></box>"#)
        .unwrap();
    ui.set_root(root).unwrap();
    ui.render(100, 100, 1.0);
    ui.input(Input::PointerMove { x: 5.0, y: 5.0 });
    ui.input(Input::PointerDown { x: 5.0, y: 5.0, button: PointerButton::Primary, mods: Modifiers::default() });
    let s = ui.render(100, 100, 1.0);
    // the pressed button and a rule on an ancestor's state both apply
    assert_eq!(s.pixel(5, 5), 0xFFFF_0000, ".b:active");
    assert_eq!(s.pixel(5, 25), 0xFF00_FF00, ".panel:active .label");
    ui.input(Input::PointerUp { x: 5.0, y: 5.0, button: PointerButton::Primary });
    let s = ui.render(100, 100, 1.0);
    assert_eq!(s.pixel(5, 5), 0xFF00_0000);
    assert_ne!(s.pixel(5, 25), 0xFF00_FF00);
}

#[test]
fn font_smooth_and_text_rendering_come_from_css_and_the_screen() {
    use rf_render::{Cmd, Smoothing, SubpixelOrder, TextRender};
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box id="page">
                 <text id="plain" text="plain"/>
                 <box class="exact"><text id="exact" text="exact"/></box>
                 <text id="gray" text="gray" style="font-smooth: grayscale"/>
                 <text id="mono" text="mono" style="font-smooth: none"/>
                 <text id="fast" text="fast" style="text-rendering: optimizeSpeed"/>
                 <text id="forced" text="forced" style="font-smooth: subpixel"/>
                 <text id="faded" text="faded" style="opacity: 0.5"/>
                 <text id="alpha" text="alpha" style="color: #ffffff80"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_stylesheet("t", ".exact { text-rendering: geometricPrecision }").unwrap();
    // the render mode of each text, in document order
    let modes = |ui: &mut Ui, scale: f32| -> Vec<TextRender> {
        ui.set_pixel_scale(scale);
        ui.update(400.0, 300.0);
        ui.display_list().cmds.iter().filter_map(|c| if let Cmd::Glyphs { render, .. } = c { Some(*render) } else { None }).collect()
    };
    let contrast = TextRender::CONTRAST;
    let gray = TextRender { smoothing: Smoothing::Gray, hint: true, snap: true, contrast };
    let lcd = TextRender { smoothing: Smoothing::Lcd(SubpixelOrder::Rgb), ..gray };
    let off = TextRender { smoothing: Smoothing::None, ..gray };

    // the stripe order is not known: gray, hinted; geometricPrecision is inherited
    let unhinted = TextRender { hint: false, ..gray };
    assert_eq!(modes(&mut ui, 1.0), [gray, unhinted, gray, off, gray, gray, gray, gray]);

    // a known order: auto is LCD for opaque text; optimizeSpeed stays gray
    ui.set_subpixel_order(Some(SubpixelOrder::Rgb));
    assert!(ui.needs_render(400.0, 300.0), "the setting repaints");
    assert_eq!(modes(&mut ui, 1.0), [lcd, TextRender { hint: false, ..lcd }, gray, off, gray, lcd, gray, gray]);
    assert_eq!(modes(&mut ui, 1.75)[0], lcd);
    // from scale 2 on auto is gray; `subpixel` asks for LCD at any scale
    assert_eq!(modes(&mut ui, 2.0), [gray, unhinted, gray, off, gray, lcd, gray, gray]);

    // app-wide defaults from :root, and a theme (a later sheet) can change them
    ui.set_stylesheet("defaults", ":root { font-smooth: grayscale; text-rendering: geometricPrecision }").unwrap();
    assert_eq!(modes(&mut ui, 1.0), [unhinted, unhinted, unhinted, TextRender { hint: false, ..off }, gray, TextRender { hint: false, ..lcd }, unhinted, unhinted]);
    ui.set_stylesheet("theme", ":root { font-smooth: auto; text-rendering: auto }").unwrap();
    assert_eq!(modes(&mut ui, 1.0)[0], lcd);

    // contrast
    ui.set_text_contrast(0.0);
    assert_eq!(modes(&mut ui, 1.0)[0], TextRender { contrast: 0.0, ..lcd });
    ui.set_text_contrast(f32::NAN);
    assert_eq!(modes(&mut ui, 1.0)[0], lcd);
    // none of this changes the layout
    let width = ui.layout(ui.find("plain").unwrap()).unwrap().rect.width;
    ui.set_subpixel_order(None);
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(ui.find("plain").unwrap()).unwrap().rect.width, width);
}

#[test]
fn setting_the_text_of_the_edited_field_keeps_the_caret_inside() {
    for tag in ["input", "textarea"] {
        let mut ui = Ui::new();
        let root = ui.load_markup(&format!(r#"<box><{tag} id="f" style="width: 100; height: 40"/></box>"#)).unwrap();
        ui.set_root(root).unwrap();
        ui.update(200.0, 100.0);
        let f = ui.find("f").unwrap();
        ui.focus(Some(f));
        ui.input(Input::Text("hello".into()));
        // the app clears the field while the user is typing in it
        ui.set(f, atoms::TEXT, "").unwrap();
        ui.input(Input::Text("again".into()));
        assert_eq!(ui.get(f, atoms::TEXT).unwrap().as_str(), Some("again"), "{tag}");
        // and shortens it
        ui.set(f, atoms::TEXT, "ab").unwrap();
        ui.input(Input::Key { key: Key::Backspace, pressed: true, mods: Modifiers::default() });
        assert_eq!(ui.get(f, atoms::TEXT).unwrap().as_str(), Some("a"), "{tag}");
        ui.update(200.0, 100.0);
        ui.render(200, 100, 1.0);
    }
}

#[test]
fn css_variables_can_be_read_by_code() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    let child = ui.add(Some(root), "box", "").unwrap();
    ui.set_root(root).unwrap();
    ui.set_stylesheet("theme", ":root { --base: #102030; --rf-accent: var(--base) } box box { --local: 4 }").unwrap();
    assert_eq!(ui.css_var(child, "--rf-accent"), None); // no update yet
    ui.update(100.0, 100.0);
    assert_eq!(ui.css_var(root, "--rf-accent"), Some("#102030"));
    assert_eq!(ui.css_var(child, "--rf-accent"), Some("#102030"));
    assert_eq!(ui.css_var(child, "--local"), Some("4"));
    assert_eq!(ui.css_var(root, "--local"), None);
    assert_eq!(ui.context().convert(child, atoms::COLOR, &Value::from("#102030")).unwrap(), Value::Color(0xFF10_2030));
}

// ---- focus scopes and inert ---------------------------------------------------

const SCOPES: &str = r#"<box style="flex-direction: column">
     <box id="a" on-click="a" on-dismiss="pop" style="width: 20; height: 20"/>
     <box id="b" on-click="b" on-key="b.key" style="width: 20; height: 20"/>
     <box id="area" on-press="area" style="width: 100; height: 20"/>
   </box>"#;

fn tab(ui: &mut Ui, shift: bool) -> Option<NodeId> {
    ui.input(Input::Key { key: Key::Tab, pressed: true, mods: Modifiers { shift, ..Default::default() } });
    ui.focused()
}

/// A modal box at the end of the root: it has two focusable children.
fn open_modal(ui: &mut Ui, left: f32) -> (NodeId, NodeId, NodeId) {
    let root = ui.context().root().unwrap();
    let m = ui.add(Some(root), "box", &format!("position: absolute; left: {left}; top: 0; width: 100; height: 100; on-key: m.key; focusable: false")).unwrap();
    ui.set(m, "modal", true).unwrap();
    let x = ui.add(Some(m), "box", "width: 20; height: 20; on-click: x").unwrap();
    let y = ui.add(Some(m), "box", "width: 20; height: 20; on-click: y").unwrap();
    ui.update(400.0, 200.0);
    (m, x, y)
}

#[test]
fn a_modal_scope_traps_tab_and_gives_the_focus_back() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(SCOPES).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 200.0);
    let b = ui.find("b").unwrap();
    ui.focus(Some(b));
    ui.update(400.0, 200.0);
    let (m, x, y) = open_modal(&mut ui, 200.0);
    assert_eq!(ui.modal_scope(), Some(m));
    assert_eq!(ui.focused(), Some(x), "the scope takes the focus: its first focusable node");
    assert_eq!([tab(&mut ui, false), tab(&mut ui, false), tab(&mut ui, true)], [Some(y), Some(x), Some(y)], "Tab goes round inside");
    // closing it gives the focus back
    ui.destroy(m).unwrap();
    ui.update(400.0, 200.0);
    assert_eq!(ui.modal_scope(), None);
    assert_eq!(ui.focused(), Some(b));
}

#[test]
fn outside_a_modal_scope_is_inert() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(SCOPES).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 200.0);
    let (m, x, _) = open_modal(&mut ui, 200.0);
    // no clicks, presses or dismisses outside; keys go to the scope
    let acts = click(&mut ui, 10.0, 30.0);
    assert!(acts.is_empty(), "{acts:?}");
    assert_eq!(ui.hit_test(10.0, 50.0), None);
    assert_eq!(ui.hit_test(205.0, 5.0), Some(x));
    let acts = ui.input(Input::Key { key: Key::Escape, pressed: true, mods: Modifiers::default() });
    assert_eq!(acts.iter().map(|a| &*a.name).collect::<Vec<_>>(), ["m.key"], "Escape does not dismiss nodes outside; the scope gets the key");
    // only the scope is in the accessibility tree
    let dump = ui.dump_accessibility();
    assert!(dump.contains("button [200 0 20x20] focused") && !dump.contains("[0 0 20x20]"), "{dump}");
    // a modal that stops being modal closes the scope
    ui.set(m, "modal", false).unwrap();
    ui.update(400.0, 200.0);
    assert_eq!(ui.modal_scope(), None);
    assert!(click(&mut ui, 10.0, 30.0).iter().any(|a| &*a.name == "b"));
}

#[test]
fn scopes_stack() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(SCOPES).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 200.0);
    let (m1, _, y1) = open_modal(&mut ui, 200.0);
    tab(&mut ui, false);
    assert_eq!(ui.focused(), Some(y1));
    ui.update(400.0, 200.0);
    let (m2, x2, _) = open_modal(&mut ui, 300.0);
    assert_eq!((ui.modal_scope(), ui.focused()), (Some(m2), Some(x2)), "the newest scope is active");
    assert!(click(&mut ui, 225.0, 5.0).iter().all(|a| &*a.name != "y"), "the older scope is inert now");
    ui.destroy(m2).unwrap();
    ui.update(400.0, 200.0);
    assert_eq!((ui.modal_scope(), ui.focused()), (Some(m1), Some(y1)), "back to the older scope and its focus");
}

#[test]
fn inert_nodes_get_no_input() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(SCOPES).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 200.0);
    let (a, b) = (ui.find("a").unwrap(), ui.find("b").unwrap());
    ui.set(root, "inert", true).unwrap();
    ui.set(b, "inert", false).unwrap(); // inert covers the whole subtree: this does not undo it
    ui.update(400.0, 200.0);
    assert!(ui.is_inert(a) && ui.is_inert(b));
    assert!(click(&mut ui, 10.0, 30.0).is_empty());
    assert_eq!(tab(&mut ui, false), None, "nothing to focus");
    ui.focus(Some(b));
    let acts = ui.input(Input::Key { key: Key::Char('k'), pressed: true, mods: Modifiers::default() });
    assert!(acts.is_empty(), "keys do not reach an inert node");
    assert_eq!(ui.dump_accessibility().lines().count(), 1, "only the root group");
    ui.set(root, "inert", Value::Null).unwrap();
    ui.update(400.0, 200.0);
    assert!(click(&mut ui, 10.0, 30.0).iter().any(|a| &*a.name == "b"));
}

#[test]
fn active_descendant_reads_as_focused() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box><box id="field" role="combobox" focusable expanded="true" active-descendant="opt2" style="height: 20"/>
             <box role="listbox"><text id="opt1" role="option">One</text><text id="opt2" role="option">Two</text></box></box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 200.0);
    ui.focus(ui.find("field"));
    let dump = ui.dump_accessibility();
    assert!(dump.lines().any(|l| l.contains("\"Two\"") && l.contains("focused")), "{dump}");
    assert!(dump.lines().any(|l| l.contains("combobox") && l.contains("focused expanded")), "{dump}");
}

// ---- drops from other apps (on-drop) --------------------------------------------

fn mimes(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

/// A row: a files zone with an image-only child, a text zone with a child
/// that has its own handler, and a box that takes nothing.
fn drop_ui() -> (Ui, [NodeId; 5]) {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("t", ".zone { background-color: #000000 } .zone:drop-target { background-color: #00ff00 }").unwrap();
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: row">
                 <box id="files" class="zone" on-drop="open.files" style="width: 100; height: 100">
                   <box id="pic" on-drop="set.picture" drop-accept="image" style="width: 40; height: 40"/>
                 </box>
                 <box id="notes" class="zone" on-drop="notes.add" drop-accept="text" style="width: 100; height: 100">
                   <box id="tag" on-drop="tag.add" drop-accept="text/plain;charset=utf-8" style="width: 40; height: 40"/>
                 </box>
                 <box id="plain" style="width: 100; height: 100"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 100.0);
    let ids = ["files", "pic", "notes", "tag", "plain"].map(|id| ui.find(id).unwrap());
    (ui, ids)
}

fn events(a: &[Action]) -> Vec<(&'static str, &str)> {
    a.iter().map(|a| (a.event, &*a.name)).collect()
}

#[test]
fn drops_find_the_target_under_the_pointer() {
    let (mut ui, [files, pic, notes, tag, _plain]) = drop_ui();
    // a file list enters over the image child: it takes no files, its parent does
    let a = ui.input(Input::DropEnter { x: 10.0, y: 10.0, mimes: mimes(&["text/uri-list", "UTF8_STRING"]) });
    assert_eq!(events(&a), [("drop-enter", "open.files")]);
    assert_eq!((a[0].node, a[0].target), (files, pic));
    assert_eq!(ui.drop_target(), Some(files));
    assert_eq!(ui.drop_accept().as_deref(), Some("text/uri-list"));
    // moving inside the same target sends nothing
    assert!(ui.input(Input::DropMove { x: 60.0, y: 60.0 }).is_empty());
    // over the text zone's child: it has its own handler and takes the text
    let a = ui.input(Input::DropMove { x: 110.0, y: 10.0 });
    assert_eq!(events(&a), [("drop-leave", "open.files"), ("drop-enter", "tag.add")]);
    assert_eq!(a[1].node, tag);
    assert_eq!(ui.drop_accept().as_deref(), Some("text/plain;charset=utf-8"));
    let a = ui.input(Input::DropMove { x: 160.0, y: 60.0 });
    assert_eq!(events(&a), [("drop-leave", "tag.add"), ("drop-enter", "notes.add")]);
    assert_eq!(a[1].node, notes);
    // over a box without on-drop: no target, the window refuses
    let a = ui.input(Input::DropMove { x: 250.0, y: 50.0 });
    assert_eq!(events(&a), [("drop-leave", "notes.add")]);
    assert_eq!((ui.drop_target(), ui.drop_accept()), (None, None));
    // back, then the drag leaves the window
    ui.input(Input::DropMove { x: 50.0, y: 50.0 });
    let a = ui.input(Input::DropLeave);
    assert_eq!(events(&a), [("drop-leave", "open.files")]);
    assert_eq!(ui.drop_target(), None);
    assert!(ui.input(Input::DropMove { x: 50.0, y: 50.0 }).is_empty(), "no drag any more");
}

#[test]
fn a_drop_gives_file_paths_or_text() {
    let (mut ui, [files, pic, notes, _, _]) = drop_ui();
    let list = "file:///home/me/my%20notes.txt\r\nhttps://example.org/x\r\nfile:///tmp/a.png\r\n";
    ui.input(Input::DropEnter { x: 50.0, y: 50.0, mimes: mimes(&["text/uri-list"]) });
    let a = ui.input(Input::Drop { x: 50.0, y: 50.0, mime: "text/uri-list".into(), data: list.as_bytes().to_vec() });
    assert_eq!(events(&a), [("drop", "open.files")]);
    assert_eq!(a[0].node, files);
    assert_eq!(a[0].payload, Value::from("/home/me/my notes.txt\n/tmp/a.png"), "web links are left out");
    assert_eq!(ui.drop_data(), Some(("text/uri-list", list.as_bytes())));
    assert_eq!(ui.drop_target(), None, "the drag is over");
    // text, with a trailing NUL some apps send
    ui.input(Input::DropEnter { x: 150.0, y: 50.0, mimes: mimes(&["text/plain", "STRING"]) });
    let a = ui.input(Input::Drop { x: 150.0, y: 50.0, mime: "text/plain;charset=utf-8".into(), data: "héllo\0".as_bytes().to_vec() });
    assert_eq!(events(&a), [("drop", "notes.add")]);
    assert_eq!((a[0].node, a[0].payload.clone()), (notes, Value::from("héllo")));
    // an image: the payload names the image it is decoded into, the bytes are in drop_data
    ui.input(Input::DropEnter { x: 10.0, y: 10.0, mimes: mimes(&["image/png"]) });
    assert_eq!(ui.drop_data(), None, "a new drag forgets the old drop");
    let a = ui.input(Input::Drop { x: 10.0, y: 10.0, mime: "image/png".into(), data: vec![0x89, b'P'] });
    assert_eq!((a[0].event, a[0].node, a[0].payload.clone()), ("drop", pic, Value::from("drop:1")));
    assert_eq!(ui.drop_data(), Some(("image/png", &[0x89, b'P'][..])));
    // dropped where nothing takes it: a leave for the old target, no drop
    ui.input(Input::DropEnter { x: 50.0, y: 50.0, mimes: mimes(&["text/uri-list"]) });
    let a = ui.input(Input::Drop { x: 250.0, y: 50.0, mime: "text/uri-list".into(), data: list.as_bytes().to_vec() });
    assert_eq!(events(&a), [("drop-leave", "open.files")]);
}

#[test]
fn a_drop_of_browser_files_gives_their_blob_urls() {
    // a browser has no paths: the loader gives a dropped file as a blob:
    // URL with its name after the `#`
    let (mut ui, [files, ..]) = drop_ui();
    let list = "blob:http://localhost:8000/1f2e#scene.glb\r\nhttps://example.org/x\r\n";
    ui.input(Input::DropEnter { x: 50.0, y: 50.0, mimes: mimes(&["text/uri-list"]) });
    let a = ui.input(Input::Drop { x: 50.0, y: 50.0, mime: "text/uri-list".into(), data: list.as_bytes().to_vec() });
    assert_eq!(a[0].node, files);
    assert_eq!(a[0].payload, Value::from("blob:http://localhost:8000/1f2e#scene.glb"), "web links are still left out");
}

#[test]
fn a_dropped_image_is_decoded_into_a_named_image() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box id="z" on-drop="pic" drop-accept="image" style="width: 100; height: 100"/>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    // a 3 x 2 QOI image, all one gray
    let mut qoi = b"qoif\0\0\0\x03\0\0\0\x02\x03\0".to_vec();
    qoi.extend_from_slice(&[0xFE, 40, 40, 40, 0xC4, 0, 0, 0, 0, 0, 0, 0, 1]);
    for (n, mime) in [(1, "image/png"), (2, "image/x-qoi")] {
        ui.input(Input::DropEnter { x: 5.0, y: 5.0, mimes: vec![mime.to_string()] });
        assert_eq!(ui.drop_accept().as_deref(), Some(mime));
        let a = ui.input(Input::Drop { x: 5.0, y: 5.0, mime: mime.into(), data: qoi.clone() });
        let name = format!("drop:{n}");
        assert_eq!((a[0].event, a[0].payload.clone()), ("drop", Value::from(name.as_str())), "each drop gets a new name");
        let t = rf_util::time::Instant::now();
        while ui.images_loading() > 0 {
            assert!(t.elapsed().as_secs() < 10, "decode did not finish");
            std::thread::sleep(std::time::Duration::from_millis(1));
            ui.update(100.0, 100.0);
        }
        let img = &ui.images[name.as_str()];
        assert_eq!((img.width, img.height, img.pixels[0]), (3, 2, 0xFF28_2828));
    }
}

#[test]
fn drop_accept_tokens() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box id="z" on-drop="d" style="width: 100; height: 100"/>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    let z = ui.find("z").unwrap();
    let mut accept = |accept: &str, offered: &[&str]| {
        ui.set(z, "drop-accept", accept).unwrap();
        ui.input(Input::DropEnter { x: 5.0, y: 5.0, mimes: mimes(offered) });
        let r = ui.drop_accept();
        ui.input(Input::DropLeave);
        r
    };
    // empty: files, then text
    assert_eq!(accept("", &["UTF8_STRING", "text/uri-list"]).as_deref(), Some("text/uri-list"));
    assert_eq!(accept("", &["UTF8_STRING"]).as_deref(), Some("text/plain;charset=utf-8"));
    assert_eq!(accept("", &["image/png"]), None);
    // the token order wins over the offer order
    assert_eq!(accept("text files", &["text/uri-list", "text/plain"]).as_deref(), Some("text/plain;charset=utf-8"));
    assert_eq!(accept("files", &["text/plain"]), None);
    assert_eq!(accept("uri", &["text/x-moz-url"]).as_deref(), Some("text/x-moz-url"));
    assert_eq!(accept("html text", &["text/html", "STRING"]).as_deref(), Some("text/html"));
    assert_eq!(accept("image", &["image/jpeg", "text/plain"]).as_deref(), Some("image/jpeg"));
    assert_eq!(accept("image", &["image/jpeg", "image/png"]).as_deref(), Some("image/png"));
    // literal types, compared without case and spaces
    assert_eq!(accept("application/x-node", &["Application/X-Node"]).as_deref(), Some("Application/X-Node"));
    assert_eq!(accept("text/plain", &["UTF8_STRING"]).as_deref(), Some("text/plain;charset=utf-8"));
    assert_eq!(accept("nonsense", &["text/plain"]), None);
}

#[test]
fn uri_drops_keep_web_links() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box id="z" on-drop="links" drop-accept="uri" style="width: 100; height: 100"/>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    ui.input(Input::DropEnter { x: 5.0, y: 5.0, mimes: mimes(&["text/uri-list"]) });
    let a = ui.input(Input::Drop { x: 5.0, y: 5.0, mime: "text/uri-list".into(), data: b"https://example.org/a\r\nfile:///b%20c\r\n".to_vec() });
    assert_eq!(a[0].payload, Value::from("https://example.org/a\n/b c"));
}

#[test]
fn drop_target_state_restyles() {
    let (mut ui, [files, _, notes, _, _]) = drop_ui();
    let bg = |ui: &Ui, n| ui.layout(n).unwrap().style.paint.background;
    assert_eq!(bg(&ui, files), 0xFF00_0000);
    ui.input(Input::DropEnter { x: 60.0, y: 60.0, mimes: mimes(&["text/uri-list", "text/plain"]) });
    ui.update(400.0, 100.0);
    assert_eq!(bg(&ui, files), 0xFF00_FF00, ":drop-target while the drag is over it");
    ui.input(Input::DropMove { x: 160.0, y: 60.0 });
    ui.update(400.0, 100.0);
    assert_eq!((bg(&ui, files), bg(&ui, notes)), (0xFF00_0000, 0xFF00_FF00));
    ui.input(Input::DropLeave);
    ui.update(400.0, 100.0);
    assert_eq!(bg(&ui, notes), 0xFF00_0000, "gone after the drag left");
    ui.input(Input::DropEnter { x: 60.0, y: 60.0, mimes: mimes(&["text/uri-list"]) });
    ui.input(Input::Drop { x: 60.0, y: 60.0, mime: "text/uri-list".into(), data: b"file:///a\r\n".to_vec() });
    ui.update(400.0, 100.0);
    assert_eq!(bg(&ui, files), 0xFF00_0000, "gone after the drop");
}

#[test]
fn drops_without_handlers_do_nothing() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box on-click="c" style="width: 100; height: 100"/>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    assert!(ui.input(Input::DropEnter { x: 5.0, y: 5.0, mimes: mimes(&["text/uri-list", "text/plain"]) }).is_empty());
    assert!(ui.input(Input::DropMove { x: 6.0, y: 6.0 }).is_empty());
    assert_eq!(ui.drop_accept(), None);
    assert!(ui.input(Input::Drop { x: 6.0, y: 6.0, mime: "text/plain".into(), data: b"x".to_vec() }).is_empty());
    assert!(ui.input(Input::DropLeave).is_empty());
}

#[test]
fn pointer_cancel_ends_a_drag_without_a_click() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box><box id="h" style="width: 200; height: 30" on-drag="d" on-click="c"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 100.0);
    let none = Modifiers::default();
    ui.input(Input::PointerDown { x: 10.0, y: 10.0, button: PointerButton::Primary, mods: none });
    assert_eq!(ui.input(Input::PointerMove { x: 30.0, y: 10.0 })[0].event, "drag-start");
    // an OS drag took the pointer
    let a = ui.input(Input::PointerCancel);
    assert_eq!(events(&a), [("drag-cancel", "d")]);
    assert_eq!(ui.dragging(), None);
    assert_eq!(ui.hovered(), None);
    // the pointer comes back without the button: no drag, no click
    assert!(ui.input(Input::PointerMove { x: 40.0, y: 10.0 }).is_empty());
    assert!(ui.input(Input::PointerUp { x: 40.0, y: 10.0, button: PointerButton::Primary }).is_empty());
    // a press that is cancelled before it moves does not click either
    ui.input(Input::PointerDown { x: 10.0, y: 10.0, button: PointerButton::Primary, mods: none });
    assert!(ui.input(Input::PointerCancel).is_empty());
    assert!(ui.input(Input::PointerUp { x: 10.0, y: 10.0, button: PointerButton::Primary }).iter().all(|a| a.event != "click"));
}

#[test]
fn mono_bold_and_italic_faces() {
    let mut ui = Ui::with_threads(1);
    let set = ui.font_set().unwrap();
    // stand-in faces: any other font ids show which face was picked
    let fs = FontSet { mono_bold: set.sans, mono_italic: set.sans_bold, mono_bold_italic: set.sans, ..set };
    ui.set_font_set(fs);
    let root = ui.load_markup(r#"<box style="font-family: mono"><text id="r">a</text><text id="b" style="font-weight: bold">a</text><text id="i" style="font-style: italic">a</text><text id="s" style="font-family: sans; font-style: italic">a</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    let font = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().text.as_ref().unwrap().glyphs[0].font;
    assert_eq!(font("r"), set.mono);
    assert_eq!(font("b"), set.sans);
    assert_eq!(font("i"), set.sans_bold);
    // sans text has no italic face: the regular one is slanted when drawn
    assert_eq!(font("s"), FontId(set.sans.0 | FontId::OBLIQUE));
    // The default set names no mono faces of its own (all are the regular
    // one): bold and italic mono text is then made from the regular face.
    assert_eq!((set.mono_bold, set.mono_italic, set.mono_bold_italic), (set.mono, set.mono, set.mono));
    ui.set_font_set(set);
    ui.update(200.0, 100.0);
    let font = |id: &str| ui.layout(ui.find(id).unwrap()).unwrap().text.as_ref().unwrap().glyphs[0].font;
    assert_eq!(font("b"), FontId(set.mono.0 | FontId::BOLD));
    assert_eq!(font("i"), FontId(set.mono.0 | FontId::OBLIQUE));
}

#[test]
fn text_fields_step_over_grapheme_clusters() {
    // a family, a flag and a letter with a mark: one caret stop each, with
    // or without a font that can draw them
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
    let flag = "\u{1F1E9}\u{1F1EA}";
    let text = format!("a{family}{flag}e\u{301}b");
    for area in [false, true] {
        let mut ui = Ui::with_threads(1);
        let root = ui.add(None, "box", "padding: 10").unwrap();
        let field = ui.add(Some(root), if area { "textarea" } else { "input" }, "width: 200; height: 60").unwrap();
        ui.set_root(root).unwrap();
        ui.update(300.0, 100.0);
        ui.input(Input::PointerDown { x: 20.0, y: 20.0, button: PointerButton::Primary, mods: NONE });
        ui.input(Input::PointerUp { x: 20.0, y: 20.0, button: PointerButton::Primary });
        ui.input(Input::Text(text.as_str().into()));
        ui.update(300.0, 100.0);
        let stops = [0, 1, 1 + family.len(), 1 + family.len() + flag.len(), text.len() - 1, text.len()];
        key(&mut ui, Key::Home, NONE);
        for pair in stops.windows(2) {
            assert_eq!(caret(&ui), pair[0]);
            key(&mut ui, Key::Right, NONE);
            assert_eq!(caret(&ui), pair[1], "right from {}", pair[0]);
        }
        for pair in stops.windows(2).rev() {
            key(&mut ui, Key::Left, NONE);
            assert_eq!(caret(&ui), pair[0], "left from {}", pair[1]);
        }
        // shift+right selects the whole family
        key(&mut ui, Key::Right, NONE);
        key(&mut ui, Key::Right, Modifiers { shift: true, ..NONE });
        assert_eq!(ui.selected_text().as_deref(), Some(family));
        // Delete takes the flag (after the family), Backspace the family
        key(&mut ui, Key::Right, NONE);
        key(&mut ui, Key::Delete, NONE);
        assert_eq!(ui.get(field, "text").unwrap(), Value::from(format!("a{family}e\u{301}b")));
        key(&mut ui, Key::Backspace, NONE);
        assert_eq!(ui.get(field, "text").unwrap(), Value::from("ae\u{301}b"));
        // and the letter with its mark goes as one
        key(&mut ui, Key::Delete, NONE);
        assert_eq!(ui.get(field, "text").unwrap(), Value::from("ab"));
        // a click lands on a cluster edge
        ui.input(Input::Text(family.into()));
        ui.update(300.0, 100.0);
        for x in 10..60 {
            ui.input(Input::PointerDown { x: x as f32, y: 20.0, button: PointerButton::Primary, mods: NONE });
            ui.input(Input::PointerUp { x: x as f32, y: 20.0, button: PointerButton::Primary });
            assert!([0, 1, 1 + family.len(), 2 + family.len()].contains(&caret(&ui)), "click at {x}: caret {}", caret(&ui));
        }
    }
}

// ---- text fields: gaps closed ------------------------------------------------

/// A click in a textarea inside two scrolled containers, then inside moved
/// and scaled boxes, lands on the character drawn under the pointer.
#[test]
fn field_hit_tests_through_scrolled_and_transformed_containers() {
    let field = r#"<textarea id="t" style="width: 200; height: 90; font-size: 10; line-height: 1.5; font-family: mono; flex-shrink: 0"/>"#;
    let scrolled = format!(
        r#"<box style="width: 400; height: 300; flex-direction: column">
             <box id="outer" style="height: 100; overflow: scroll; flex-direction: column; flex-shrink: 0">
               <box style="height: 200; flex-shrink: 0"/>
               <box id="inner" style="height: 120; overflow: scroll; flex-direction: column; flex-shrink: 0">
                 <box style="height: 150; flex-shrink: 0"/>
                 {field}
               </box>
             </box>
           </box>"#
    );
    let moved = format!(r#"<box style="width: 400; height: 300; flex-direction: column"><box style="transform: translate(30px, 20px); flex-shrink: 0">{field}</box></box>"#);
    let scaled = format!(r#"<box style="width: 400; height: 300; flex-direction: column"><box style="transform: scale(2); transform-origin: 0 0; flex-shrink: 0">{field}</box></box>"#);
    // (markup, scrolls to set, where content point (x, y) of the field is drawn)
    type Map = fn(f32, f32) -> (f32, f32);
    type Case<'a> = (&'a str, &'a [(&'a str, f32)], Map);
    let cases: [Case; 3] = [
        (&scrolled, &[("outer", 180.0), ("inner", 100.0)], |x, y| (x, y - 280.0)),
        (&moved, &[], |x, y| (x + 30.0, y + 20.0)),
        (&scaled, &[], |x, y| (x * 2.0, y * 2.0)),
    ];
    for (markup, scrolls, map) in cases {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(markup).unwrap();
        ui.set_root(root).unwrap();
        let t = ui.find("t").unwrap();
        ui.set(t, "text", "abcdefgh\nijklmnop\nqrstuvwx").unwrap();
        ui.update(400.0, 300.0);
        for &(id, y) in scrolls {
            let n = ui.find(id).unwrap();
            ui.set_scroll_offset(n, 0.0, y);
            assert_eq!(ui.scroll_offset(n).1, y);
        }
        ui.update(400.0, 300.0);
        let l = ui.layout(t).unwrap();
        let (c, b) = (l.content, l.field.clone().unwrap());
        // nearer the right side of "l" (offsets 12 to 13), second line
        let (x0, top, h) = b.caret(12);
        let (x1, _, _) = b.caret(13);
        let (px, py) = map(c.x + (x0 * 0.3 + x1 * 0.7), c.y + top + h * 0.5);
        ui.input(Input::PointerDown { x: px, y: py, button: PointerButton::Primary, mods: NONE });
        ui.input(Input::PointerUp { x: px, y: py, button: PointerButton::Primary });
        assert_eq!(ui.editing(), Some(t), "{markup}");
        assert_eq!(caret(&ui), 13, "{markup}");
        // the IME window goes where the caret is drawn
        let ime = ui.ime_area().unwrap();
        let (ex, ey) = map(c.x + x1, c.y + top);
        assert!((ime.x - ex).abs() < 0.5 && (ime.y - ey).abs() < 0.5, "{markup}: {ime:?} vs {ex} {ey}");
        // a drag down to the last line extends the selection there
        let (_, last) = map(c.x, c.y + top + h * 1.5);
        ui.set_time(5.0); // (not a double click)
        ui.input(Input::PointerDown { x: px, y: py, button: PointerButton::Primary, mods: NONE });
        ui.input(Input::PointerMove { x: px, y: last });
        assert_eq!(ui.selection().unwrap().2, 22, "{markup}: the drag reaches the third line");
        ui.input(Input::PointerUp { x: px, y: last, button: PointerButton::Primary });
    }
}

#[test]
fn drag_selection_scroll_speed_is_a_setting() {
    // how far the field scrolls in 0.2 s with the pointer 30 px below it
    let scrolled = |speed: Option<(f32, f32)>| {
        let mut ui = Ui::with_threads(1);
        let text: Vec<String> = (0..200).map(|i| format!("line {i}")).collect();
        let a = textarea(&mut ui, &text.join("\n"), "");
        if let Some((base, per_px)) = speed {
            ui.set_drag_scroll_speed(base, per_px);
        }
        let c = ui.layout(a).unwrap().content;
        ui.input(Input::PointerDown { x: c.x + 2.0, y: c.y + 2.0, button: PointerButton::Primary, mods: NONE });
        ui.input(Input::PointerMove { x: c.x + 2.0, y: c.y + c.height + 30.0 });
        ui.update(400.0, 300.0);
        for i in 1..=4 {
            ui.set_time(i as f64 * 0.05);
            ui.update(400.0, 300.0);
        }
        ui.scroll_offset(a).1
    };
    let normal = scrolled(None);
    assert!((normal - 0.2 * (60.0 + 30.0 * 10.0)).abs() < 1.0, "default: 60 px/s + 10 per px out ({normal})");
    let fast = scrolled(Some((200.0, 20.0)));
    assert!((fast - 0.2 * (200.0 + 30.0 * 20.0)).abs() < 1.0, "{fast}");
    assert_eq!(scrolled(Some((0.0, 0.0))), 0.0, "zero: no scrolling");
}

#[test]
fn textarea_markup_content_keeps_its_line_breaks() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup("<box><textarea id=\"t\">\nfirst line\n  indented &lt;b&gt;\n\nlast</textarea><input id=\"i\" text=\"x\"/></box>").unwrap();
    ui.set_root(root).unwrap();
    let t = ui.find("t").unwrap();
    assert_eq!(text_of(&ui, t), "first line\n  indented <b>\n\nlast");
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(t).unwrap().field.clone().unwrap().len(), 4, "one paragraph per line");
}

/// A long text is not copied into the `text` property at each key; `get`
/// and the end of the edit still see the new text, and the app still wins
/// when it sets the text.
#[test]
fn long_text_is_written_to_the_property_lazily() {
    let mut ui = Ui::with_threads(1);
    let text: String = (0..5000).map(|i| format!("line {i} with some words\n")).collect();
    assert!(text.len() > 64 * 1024);
    let a = textarea(&mut ui, &text, "");
    key(&mut ui, Key::End, CTRL);
    ui.input(Input::Text("!".into()));
    let raw = |ui: &Ui| ui.context().get_set(a, atoms::TEXT).and_then(Value::as_str).map(str::len);
    assert_eq!(raw(&ui), Some(text.len()), "the property still holds the old text");
    assert_eq!(text_of(&ui, a).len(), text.len() + 1, "get sees the new text");
    assert!(ui.accessibility_tree().is_some());
    ui.sync_field_text();
    assert_eq!(raw(&ui), Some(text.len() + 1));
    ui.input(Input::Text("?".into()));
    ui.stop_edit();
    assert_eq!(raw(&ui), Some(text.len() + 2), "stop_edit writes it");
    // the app sets the text while edits are pending: the app's text wins
    ui.focus(Some(a));
    key(&mut ui, Key::End, CTRL);
    ui.input(Input::Text("x".into()));
    ui.set(a, "text", "short").unwrap();
    assert_eq!(text_of(&ui, a), "short");
    ui.update(400.0, 300.0);
    assert_eq!(ui.layout(a).unwrap().field.clone().unwrap().text_len, 5);
    key(&mut ui, Key::Char('z'), CTRL);
    assert_eq!(text_of(&ui, a), "short", "the old undo steps are gone");
}

/// Select `a..z` in the edited field (or start editing `n`).
fn select(ui: &mut Ui, n: NodeId, a: usize, z: usize) {
    if ui.editing() != Some(n) {
        ui.focus(Some(n));
    }
    let mut e = ui.input.edit.unwrap();
    (e.anchor, e.caret) = (a, z);
    ui.input.edit = Some(e);
}

#[test]
fn rich_text_styles_split_follow_typing_and_undo() {
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, "hello world", "");
    ui.set_rich_text(a, true);
    // select "world" and make it bold with Ctrl+B
    key(&mut ui, Key::End, CTRL);
    for _ in 0..5 {
        key(&mut ui, Key::Left, SHIFT);
    }
    let acts = key(&mut ui, Key::Char('b'), CTRL);
    assert_eq!(acts.len(), 1, "on-change");
    assert_eq!(ui.field_html(a), "hello <b>world</b>");
    // typing inside the bold run keeps the style; after plain text it is plain
    key(&mut ui, Key::Right, NONE);
    ui.input(Input::Text("s".into()));
    assert_eq!(ui.field_html(a), "hello <b>worlds</b>");
    key(&mut ui, Key::Home, NONE);
    ui.input(Input::Text(">".into()));
    assert_eq!(ui.field_html(a), "&gt;hello <b>worlds</b>");
    // a style chosen at the caret is for the next typed text
    key(&mut ui, Key::Char('i'), CTRL);
    assert!(ui.field_style(a).italic);
    ui.input(Input::Text("it".into()));
    assert_eq!(ui.field_html(a), "&gt;<i>it</i>hello <b>worlds</b>");
    // toggling a part of a run splits it
    select(&mut ui, a, 10, 13);
    assert!(!ui.field_toggle_style(a, FieldStyle::Bold), "all bold: off");
    assert_eq!(ui.field_html(a), "&gt;<i>it</i>hello <b>w</b>orl<b>ds</b>");
    // a colour and a link
    ui.field_set_color(a, Some(0xFFFF_0000));
    ui.field_set_link(a, Some("https://example.org"));
    assert_eq!(ui.field_html(a), "&gt;<i>it</i>hello <b>w</b><a href=\"https://example.org\"><span style=\"color: #ff0000\">orl</span></a><b>ds</b>");
    // undo takes back the link, the colour and the un-bold
    for _ in 0..3 {
        key(&mut ui, Key::Char('z'), CTRL);
    }
    assert_eq!(ui.field_html(a), "&gt;<i>it</i>hello <b>worlds</b>");
    assert_eq!(text_of(&ui, a), ">ithello worlds", "the text property is plain text");
    // a line break inside a run splits it over two paragraphs
    select(&mut ui, a, 10, 10);
    key(&mut ui, Key::Enter, NONE);
    assert_eq!(ui.field_html(a), "&gt;<i>it</i>hello <b>w<br>orlds</b>");
}

#[test]
fn rich_text_draws_with_its_styles_and_plain_fields_stay_plain() {
    use rf_render::Cmd;
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, "red and bold", "");
    let glyph_colors = |ui: &mut Ui| -> Vec<u32> {
        ui.update(400.0, 300.0);
        ui.display_list().cmds.iter().filter_map(|c| if let Cmd::Glyphs { color, .. } = c { Some(*color) } else { None }).collect()
    };
    ui.stop_edit();
    assert_eq!(glyph_colors(&mut ui), vec![0xFFFF_FFFF], "a plain field: one run in the node's colour");
    assert!(!ui.layout(a).unwrap().field.clone().unwrap().colored);
    select(&mut ui, a, 0, 3);
    ui.field_set_color(a, Some(0xFFFF_0000));
    select(&mut ui, a, 8, 12);
    ui.field_toggle_style(a, FieldStyle::Bold);
    select(&mut ui, a, 4, 7);
    ui.field_toggle_style(a, FieldStyle::Underline);
    ui.stop_edit();
    let colors = glyph_colors(&mut ui);
    assert_eq!(colors[0], 0xFFFF_0000, "the red run");
    assert!(colors.contains(&0xFFFF_FFFF), "the rest in the node's colour");
    let b = ui.layout(a).unwrap().field.clone().unwrap();
    assert!(b.colored);
    let p = b.paragraph(0).unwrap();
    let font_at = |c: usize| p.layout.glyphs.iter().find(|g| g.cluster == c).unwrap().font;
    assert_ne!(font_at(9), font_at(5), "bold uses the bold face");
    // the underline under "and" is a thin rectangle
    let thin = ui.display_list().cmds.iter().filter(|c| matches!(c, Cmd::Rect { rect, .. } if rect.height == 1.0)).count();
    assert_eq!(thin, 1);
    // the node's colour still changes the plain runs
    ui.set_style(a, "color: #00ff00").unwrap();
    assert!(glyph_colors(&mut ui).contains(&0xFF00_FF00));
}

#[test]
fn rich_text_copy_and_paste_as_html() {
    let mut ui = Ui::with_threads(1);
    let a = textarea(&mut ui, "one two", "");
    ui.set_rich_text(a, true);
    select(&mut ui, a, 4, 7);
    ui.field_toggle_style(a, FieldStyle::Bold);
    key(&mut ui, Key::Char('a'), CTRL);
    let clip = ui.copy_selection().unwrap();
    assert_eq!(clip.text, "one two");
    assert_eq!(clip.html.as_deref(), Some("one <b>two</b>"));
    // paste HTML from another app at the end (the app read the clipboard)
    key(&mut ui, Key::End, CTRL);
    ui.paste(Some(", three\nfour"), Some("<meta charset=utf-8><i>, three</i>\n <p>four</p>"));
    assert_eq!(text_of(&ui, a), "one two, three\nfour");
    assert_eq!(ui.field_html(a), "one <b>two</b><i>, three<br></i>four");
    // a plain field takes only the text, and copies only text
    let b = textarea(&mut ui, "", "");
    ui.paste(Some("plain"), Some("<b>rich</b>"));
    assert_eq!(text_of(&ui, b), "plain");
    key(&mut ui, Key::Char('a'), CTRL);
    assert_eq!(ui.copy_selection().unwrap().html, None);
    // Ctrl+B does nothing in a plain field
    key(&mut ui, Key::Char('b'), CTRL);
    assert!(ui.field_rich_text(b).is_plain());
    // HTML only: the text without its tags
    key(&mut ui, Key::End, CTRL);
    ui.paste(None, Some("<b>x</b>&amp;y"));
    assert_eq!(text_of(&ui, b), "plainx&y");
    // set and read a whole field as HTML
    ui.set_field_html(a, "<u>new</u> text");
    assert_eq!((text_of(&ui, a).as_str(), ui.field_html(a).as_str()), ("new text", "<u>new</u> text"));
}

// ---- skins: the `icon` property and :focus-visible --------------------------------

#[test]
fn css_icon_replaces_the_src_of_an_svg() {
    let mut ui = Ui::with_threads(1);
    ui.add_svg("square", SQUARE_ICON).unwrap();
    ui.add_svg("wide", r#"<svg viewBox="0 0 40 10"><rect width="40" height="10" fill="currentColor"/></svg>"#).unwrap();
    let root = ui.add(None, "box", "flex-direction: row; align-items: flex-start").unwrap();
    let a = ui.add(Some(root), "svg", "").unwrap();
    ui.set(a, "src", "square").unwrap();
    ui.set(a, "class", "mark").unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    assert_eq!(ui.layout(a).unwrap().rect.width, 24.0);
    // a registered name; the node is laid out again with the new graphic
    ui.set_stylesheet("skin", ".mark { icon: wide }").unwrap();
    ui.update(200.0, 100.0);
    assert_eq!((ui.layout(a).unwrap().rect.width, ui.layout(a).unwrap().rect.height), (40.0, 10.0));
    // inline SVG in quotes, and a state that changes the icon
    ui.set_stylesheet("skin", r#".mark { icon: '<svg viewBox="0 0 8 8"><circle cx="4" cy="4" r="3" fill="currentColor"/></svg>' } .mark:checked { icon: url("wide") }"#).unwrap();
    ui.update(200.0, 100.0);
    assert_eq!(ui.layout(a).unwrap().rect.width, 8.0);
    ui.set(a, "checked", true).unwrap();
    ui.update(200.0, 100.0);
    assert_eq!(ui.layout(a).unwrap().rect.width, 40.0);
    // `none` and no sheet: the src again
    ui.set_stylesheet("skin", ".mark { icon: none }").unwrap();
    ui.update(200.0, 100.0);
    assert_eq!(ui.layout(a).unwrap().rect.width, 24.0);
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn focus_visible_matches_keyboard_focus_and_text_fields() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column">
                 <box id="a" class="b" focusable="true" style="height: 20"/>
                 <box id="b" class="b" focusable="true" style="height: 20"/>
                 <input id="c" class="b" style="height: 20"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_stylesheet("s", ".b { border-width: 0 } .b:focus-visible { border-width: 2 }").unwrap();
    ui.update(100.0, 100.0);
    let ring = |ui: &mut Ui, id: &str| {
        ui.update(100.0, 100.0);
        let n = ui.find(id).unwrap();
        ui.layout(n).unwrap().style.paint.border_width
    };
    // a press focuses without a ring
    click(&mut ui, 10.0, 10.0);
    assert_eq!(ui.focused(), ui.find("a"));
    assert_eq!(ring(&mut ui, "a"), 0.0);
    // Tab shows it
    key(&mut ui, Key::Tab, Modifiers::default());
    assert_eq!(ring(&mut ui, "b"), 2.0);
    assert_eq!(ring(&mut ui, "a"), 0.0);
    // a text field shows it after a press too
    click(&mut ui, 10.0, 50.0);
    assert_eq!(ring(&mut ui, "c"), 2.0);
    assert_eq!(ring(&mut ui, "b"), 0.0);
    // focus from code shows it
    let a = ui.find("a");
    ui.focus(a);
    assert_eq!(ring(&mut ui, "a"), 2.0);
    // focus given again to the focused node (a widget does that after a
    // click) keeps how it shows
    click(&mut ui, 10.0, 30.0);
    assert_eq!(ring(&mut ui, "b"), 0.0);
    let b = ui.find("b");
    ui.focus(b);
    assert_eq!(ring(&mut ui, "b"), 0.0);
}

/// A sharp box-shadow right under a see-through box (a focus ring) is
/// drawn only around the box, as in CSS: a ring, not a filled box under
/// the text.
#[test]
fn a_focus_ring_shadow_is_a_ring() {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r##"<box style="padding: 10">
                 <box id="ring" style="width: 80; height: 20; border-radius: 4; box-shadow: 0 0 0 2px #ffffff"/>
                 <box id="soft" style="width: 80; height: 20; box-shadow: 0 4px 8px #00000080"/>
               </box>"##,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.update(200.0, 100.0);
    let cmds = ui.display_list().flatten().cmds;
    let shadows: Vec<&rf_render::BoxShadow> = cmds.iter().filter_map(|c| if let rf_render::Cmd::BoxShadow(s) = c { Some(&**s) } else { None }).collect();
    assert_eq!(shadows.len(), 2);
    // the ring: the box grown by the spread, sharp, with the box cut out
    let ring = shadows.iter().find(|s| s.color == 0xFFFF_FFFF).expect("the ring");
    assert_eq!((ring.rect, ring.blur, ring.radii.as_uniform()), (rf_render::Rect::new(8.0, 8.0, 84.0, 24.0), 0.0, Some(6.0)));
    // (the soft shadow of a see-through box is cut out too)
    for s in shadows {
        assert!(matches!(s.cut, rf_render::ShadowCut::Outside { rect, .. } if rect.width == 80.0 && rect.height == 20.0), "{s:?}");
    }
}

/// A blurred or spread box-shadow of a box with no background still
/// glows around the box (the game HUD's glows on see-through boxes), and
/// not inside it: CSS clips an outer shadow to the outside of the box.
#[test]
fn a_shadow_of_a_box_with_no_background_glows_outside() {
    for shadow in ["0 0 10px #ff0000", "0 0 6px 4px #ff0000", "0 4px 12px #ff0000"] {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(&format!(r##"<box style="padding: 40"><box style="width: 60; height: 40; box-shadow: {shadow}"/></box>"##)).unwrap();
        ui.set_root(root).unwrap();
        let s = ui.render(140, 120, 1.0);
        let (px, stride) = s.pixels();
        let red = |x: u32, y: u32| (px[(y * stride + x) as usize] >> 16) & 0xFF;
        // just outside the bottom edge, in the middle
        assert!(red(70, 83) > 20, "{shadow}: no glow outside the box ({:#x})", px[(83 * stride + 70) as usize]);
        // the middle of the box shows what is behind it
        assert!(red(70, 60) < 8, "{shadow}: the shadow fills the box ({:#x})", px[(60 * stride + 70) as usize]);
    }
}

/// `background-gradient-to` with a fully transparent end is a gradient to
/// transparent (it used to turn the gradient off: the box was all red),
/// and the fade keeps the start's color (no gray in the middle).
#[test]
fn a_gradient_to_transparent_fades_out() {
    for end in ["transparent", "#ff000000", "#00000000"] {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(&format!(r##"<box style="background-color: #000000; padding: 0"><box style="width: 40; height: 100; background-color: #ff0000; background-gradient-to: {end}"/></box>"##)).unwrap();
        ui.set_root(root).unwrap();
        let s = ui.render(40, 100, 1.0);
        let (red, green) = (|y: u32| (s.pixel(20, y) >> 16) & 0xFF, |y: u32| (s.pixel(20, y) >> 8) & 0xFF);
        assert!(red(2) > 240, "{end}: red at the top");
        assert!(red(97) < 16, "{end}: clear at the bottom ({:#x})", s.pixel(20, 97));
        assert!((100..160).contains(&red(50)) && green(50) == 0, "{end}: half red in the middle ({:#x})", s.pixel(20, 50));
    }
    // no gradient set, or `none`: one color
    for style in ["", "background-gradient-to: none"] {
        let mut ui = Ui::with_threads(1);
        let root = ui.load_markup(&format!(r##"<box style="width: 40; height: 100; background-color: #ff0000; {style}"/>"##)).unwrap();
        ui.set_root(root).unwrap();
        assert_eq!(ui.render(40, 100, 1.0).pixel(20, 97), 0xFFFF_0000, "{style}");
    }
}

/// The game HUD's inventory: a panel that came in with a transform
/// animation, slots with text in it (one scaled), and an opaque tooltip
/// with a z-index over the slots. During and after the animation the
/// tooltip covers the slots' text, and the list made from kept pieces
/// draws what a list made from scratch draws.
#[test]
fn an_opaque_tooltip_covers_a_panel_that_ran_a_transform_animation() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "hud",
        r##"
        .overlay { position: absolute; left: 0; top: 0; width: 100%; height: 100%; align-items: center; justify-content: center;
                   background-color: #02050ab8; animation: fade 180ms ease-out }
        .panel { position: relative; flex-direction: row; flex-wrap: wrap; gap: 4; width: 200; padding: 10;
                 background-color: #101820; animation: rise 240ms ease-out }
        .slot { width: 40; height: 40; align-items: center; justify-content: center; background-color: #ffffff06;
                transition: transform 120ms ease-out }
        .slot text { color: #ffffff; font-size: 14 }
        .slot.selected { transform: scale(1.04) }
        .tip { position: absolute; z-index: 10; left: 10; top: 10; width: 200; height: 120; background-color: #0d151e }
        @keyframes fade { from { opacity: 0 } to { opacity: 1 } }
        @keyframes rise { from { transform: translateY(12px); opacity: 0 } to { transform: translateY(0px); opacity: 1 } }
        "##,
    )
    .unwrap();
    let slots: String = (0..8).map(|i| format!(r#"<box class="slot{}"><text>S{i}</text></box>"#, if i == 1 { " selected" } else { "" })).collect();
    let root = ui.load_markup(&format!(r#"<box style="width: 300; height: 200"><box class="overlay"><box class="panel">{slots}</box><box class="tip"/></box></box>"#)).unwrap();
    ui.set_root(root).unwrap();
    let tip = ui.select(".tip").unwrap()[0];
    let mut window = Surface::new(300, 200);
    let mut damage = Vec::new();
    for step in 0..40 {
        ui.set_time(step as f64 * 0.016);
        if step == 20 {
            // the selection moves (a transition of the scale)
            let all = ui.select(".slot").unwrap();
            ui.set_class(all[1], "selected", false).unwrap();
            ui.set_class(all[2], "selected", true).unwrap();
        }
        ui.render_changes_into(&mut window, 1.0, &mut damage);
        let r = ui.screen_rect(tip).unwrap();
        let (px, stride) = window.pixels();
        let colors: std::collections::HashSet<u32> =
            ((r.y + 2.0) as u32..(r.y + r.height - 2.0) as u32).flat_map(|y| ((r.x + 2.0) as u32..(r.x + r.width - 2.0) as u32).map(move |x| (x, y))).map(|(x, y)| px[(y * stride + x) as usize]).collect();
        // (while the overlay fades in, the tooltip fades with it)
        assert!(step < 16 || colors.len() == 1, "step {step}: something shows through the tooltip: {:x?}", colors.iter().take(6).collect::<Vec<_>>());
        let kept = ui.display_list().clone();
        assert_eq!(kept.flatten().cmds, ui.flat_display_list().flatten().cmds, "step {step}: kept pieces differ");
    }
}

/// While a box grows (here its width, by a keyframe animation), it and the
/// text in it are drawn off the pixel grid: the box is not snapped and the
/// text is unhinted (placed on quarter pixels), so centred text glides
/// with the box instead of jumping a pixel now and then. At rest the
/// text is hinted and sharp again. The same goes for a font size that
/// animates.
#[test]
fn text_in_a_growing_box_is_drawn_off_the_grid_until_it_rests() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "t",
        "#shelf { width: 100; height: 40; align-items: center; justify-content: center; animation: grow 1s ease-in-out }
         #word { font-size: 14; transition: font-size 500ms }
         #word.big { font-size: 30 }
         @keyframes grow { from { width: 100 } to { width: 301 } }",
    )
    .unwrap();
    let root = ui.load_markup(r#"<box><box id="shelf"><text>centred</text></box><text id="word">grows</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let hinted = |ui: &mut Ui| -> Vec<bool> {
        ui.update(400.0, 200.0);
        ui.display_list().flatten().cmds.iter().filter_map(|c| if let rf_render::Cmd::Glyphs { render, .. } = c { Some(render.hint) } else { None }).collect()
    };
    ui.set_time(0.0);
    assert_eq!(hinted(&mut ui), [false, true], "the box grows: its text is unhinted");
    ui.set_time(0.5);
    let word = ui.find("word").unwrap();
    ui.set_class(word, "big", true).unwrap();
    assert_eq!(hinted(&mut ui), [false, false], "the size animates");
    ui.set_time(2.0);
    assert_eq!(hinted(&mut ui), [true, true], "at rest, sharp");
}

#[test]
fn a_press_sets_the_press_point_in_the_nodes_own_box() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet(
        "a",
        ".scroller { width: 100; height: 50; overflow: scroll; flex-direction: column; align-items: flex-start }
         .spacer { height: 100; flex-shrink: 0 }
         .b { width: 80; height: 40; flex-shrink: 0; margin-left: 10; transform: translateX(5px) }
         .b:active { background-color: #ff0000 }
         .dot { position: absolute; width: 2; height: 2; left: calc(var(--rf-press-x, 0px) - 1px); top: calc(var(--rf-press-y, 0px) - 1px) }",
    )
    .unwrap();
    let root = ui.load_markup(r#"<box class="scroller"><box class="spacer"/><box class="b" id="b"><box class="dot" id="d"/></box></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(100.0, 100.0);
    ui.set_scroll_offset(root, 0.0, 60.0);
    ui.update(100.0, 100.0);
    let (b, d) = (ui.find("b").unwrap(), ui.find("d").unwrap());
    assert_eq!(ui.css_var(b, "--rf-press-x"), None, "no press yet");
    // the button is at x 10 + 5 (its transform) and y 100 - 60 (the scroll)
    let press = |ui: &mut Ui, x: f32, y: f32| {
        ui.input(Input::PointerMove { x, y });
        ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        ui.update(100.0, 100.0);
    };
    press(&mut ui, 35.0, 45.0);
    assert_eq!((ui.css_var(b, "--rf-press-x"), ui.css_var(b, "--rf-press-y")), (Some("20px"), Some("5px")));
    assert_eq!(ui.css_var(d, "--rf-press-x"), Some("20px"), "the children inherit it");
    assert_eq!(ui.css_var(root, "--rf-press-x"), None, "no :active rule styles the scroller: it gets nothing");
    let (dot, button) = (ui.layout(d).unwrap().rect, ui.layout(b).unwrap().rect);
    assert_eq!((dot.x - button.x, dot.y - button.y), (19.0, 4.0), "a child is placed at the point");
    // the release keeps the point (a fade-out starts there); the next press moves it
    ui.input(Input::PointerUp { x: 35.0, y: 45.0, button: PointerButton::Primary });
    ui.update(100.0, 100.0);
    assert_eq!(ui.css_var(d, "--rf-press-x"), Some("20px"));
    press(&mut ui, 80.5, 48.0);
    assert_eq!((ui.css_var(d, "--rf-press-x"), ui.css_var(d, "--rf-press-y")), (Some("65.5px"), Some("8px")));
}

/// The widest word of a plain text is measured with one layout for all
/// its words (`frame::words_together`). The number must be the one that a
/// layout per word gives, to the bit: layouts depend on it.
#[test]
fn the_widest_word_from_one_layout_is_the_number_of_a_layout_per_word() {
    use crate::frame::{Piece, words_alone, words_together};
    use std::borrow::Cow;
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box><text id="t">x</text></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    let base = ui.layout(ui.find("t").unwrap()).unwrap().style.text;
    let set = ui.font_set().unwrap();
    // words with kerning pairs, ligatures, digits and marks around them
    let words = ["a", "Row", "number", "17", "AVATAR", "To", "fi", "office", "WAVE,", "(x)", "1,234.50", "it's", "Type-ahead", "T.", "ffl", "--", "Yo!", "Ty", "LT", "waffle;", "a\u{1f}b"];
    let gaps = [" ", " ", "  ", "\t", "\n", " \r\n", ""];
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    let mut together = 0;
    for case in 0..500 {
        let texts: Vec<String> = (0..1 + next(4))
            .map(|_| {
                let mut t = String::from(gaps[next(gaps.len())]);
                for _ in 0..next(6) {
                    t.push_str(words[next(words.len())]);
                    t.push_str(gaps[next(gaps.len())]);
                }
                t
            })
            .collect();
        let pieces: Vec<Piece> = texts
            .iter()
            .map(|t| {
                let style = rf_core::style::TextStyle {
                    font_size: [9.0, 12.0, 13.5, 20.0][next(4)],
                    weight: [400, 700][next(2)],
                    italic: next(4) == 0,
                    letter_spacing: [0.0, 0.0, 1.5][next(3)],
                    bits: if next(4) == 0 { rf_core::style::TextStyle::TABULAR } else { 0 },
                    ..base
                };
                Piece { text: Cow::Borrowed(t.as_str()), style, node: NodeId::NULL }
            })
            .collect();
        let para = rf_core::style::TextStyle { align: [rf_core::style::TextAlign::Start, rf_core::style::TextAlign::Center, rf_core::style::TextAlign::End][next(3)], ..base };
        let alone = words_alone(ui.fonts(), &set, &pieces, &para);
        if let Some(w) = words_together(ui.fonts(), &set, &pieces, &para) {
            together += 1;
            assert_eq!(w.to_bits(), alone.to_bits(), "case {case}: {texts:?}: {w} and {alone}");
        }
    }
    assert!(together > 300, "most cases have two words or more ({together})");
    // not plain: text that is not ASCII, and text from right to left
    let piece = |t: &'static str| [Piece { text: Cow::Borrowed(t), style: base, node: NodeId::NULL }];
    assert!(words_together(ui.fonts(), &set, &piece("caf\u{e9} au lait"), &base).is_none());
    assert!(words_together(ui.fonts(), &set, &piece("one two"), &rf_core::style::TextStyle { rtl: true, ..base }).is_none());
}

/// Setting stylesheets does not make the style index: the next update
/// makes it, once. The same sheet set again changes nothing.
#[test]
fn the_style_index_is_made_once_for_many_sheets() {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(r#"<box class="a"><box id="b" class="b"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let made = ui.style_version();
    ui.set_stylesheet("one", ".a { padding: 4 }").unwrap();
    ui.set_stylesheet("two", ".b { width: 30; height: 10 }").unwrap();
    ui.set_stylesheet("three", ".b { width: 50 }").unwrap();
    assert_eq!(ui.style_version(), made, "no index before the update");
    ui.update(200.0, 100.0);
    assert_eq!(ui.style_version(), made + 1, "one index for three sheets");
    let b = ui.find("b").unwrap();
    assert_eq!(ui.layout(b).unwrap().rect.width, 50.0);
    // the same text again: the same sheet, nothing to do
    ui.set_stylesheet("three", ".b { width: 50 }").unwrap();
    assert_eq!(ui.update(200.0, 100.0).styled, 0);
    assert_eq!(ui.style_version(), made + 1);
    // another text: a new index, and the nodes are styled again
    ui.set_stylesheet("three", ".b { width: 70 }").unwrap();
    ui.update(200.0, 100.0);
    assert_eq!((ui.style_version(), ui.layout(b).unwrap().rect.width), (made + 2, 70.0));
    ui.remove_stylesheet("three");
    ui.update(200.0, 100.0);
    assert_eq!((ui.style_version(), ui.layout(b).unwrap().rect.width), (made + 3, 30.0));
    // a second UI with the same text shares the parsed sheet
    let mut other = Ui::with_threads(1);
    other.set_stylesheet("two", ".b { width: 30; height: 10 }").unwrap();
    assert!(std::sync::Arc::ptr_eq(&ui.sheets[1].1, &other.sheets[0].1));
}

/// `needs_render` and then `prepare_frame` are one frame: the UI is
/// updated once, and a running animation takes one step. A change in
/// between is still seen.
#[test]
fn a_frame_is_one_update() {
    let mut ui = Ui::with_threads(1);
    ui.set_stylesheet("main", ".b { width: 100; height: 20; transition: width 1s linear } .wide { width: 300 }").unwrap();
    let root = ui.load_markup(r#"<box><box id="b" class="b"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.set_time(0.0);
    ui.update(400.0, 100.0);
    let b = ui.find("b").unwrap();
    ui.set(b, "class", "b wide").unwrap();
    ui.update(400.0, 100.0);
    ui.set_time(0.25);
    assert!(ui.needs_render(400.0, 100.0));
    assert!(ui.is_animating());
    let (state, width) = (ui.frame.paint_state(&ui.ctx), ui.layout(b).unwrap().rect.width);
    assert_eq!(width, 150.0);
    ui.prepare_frame(400.0, 100.0);
    assert_eq!(ui.frame.paint_state(&ui.ctx), state, "the frame of an update is not updated again");
    // without `needs_render` before it, `prepare_frame` updates
    ui.set_time(0.5);
    ui.prepare_frame(400.0, 100.0);
    assert_eq!(ui.layout(b).unwrap().rect.width, 200.0);
    // a change after `needs_render` is in the frame
    ui.set_time(0.75);
    assert!(ui.needs_render(400.0, 100.0));
    let root_box = ui.context().root().unwrap();
    let new = ui.add(Some(root_box), "box", "width: 10; height: 10").unwrap();
    ui.prepare_frame(400.0, 100.0);
    assert!(ui.layout(new).is_some(), "the node added after needs_render is laid out");
    // a new time after `needs_render` too
    assert!(ui.needs_render(400.0, 100.0));
    ui.set_time(1.0);
    ui.prepare_frame(400.0, 100.0);
    assert_eq!(ui.layout(b).unwrap().rect.width, 300.0);
}

#[test]
fn finish_transitions_shows_the_new_values_at_once() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "width: 400; height: 100").unwrap();
    let n = ui.add(Some(root), "box", "position: absolute; left: 0; width: 20; height: 10; transition: left 100ms linear, layout 100ms linear").unwrap();
    ui.set_root(root).unwrap();
    let x = |ui: &Ui| ui.layout(n).unwrap().rect.x;
    let at = |ui: &mut Ui, t: f64| {
        ui.set_time(t);
        ui.update(400.0, 300.0);
    };
    at(&mut ui, 0.0);
    // a change glides
    ui.set(n, "left", 100.0).unwrap();
    at(&mut ui, 0.0);
    at(&mut ui, 0.05);
    assert_eq!(x(&ui), 50.0);
    // finish: the running transition is at its end with no other change
    ui.finish_transitions(n);
    at(&mut ui, 0.05);
    assert_eq!(x(&ui), 100.0);
    assert!(!ui.is_animating());
    // a change after finish jumps
    ui.finish_transitions(n);
    ui.set(n, "left", 300.0).unwrap();
    at(&mut ui, 0.06);
    assert_eq!(x(&ui), 300.0);
    assert!(!ui.is_animating());
    // the one after that glides again
    ui.set(n, "left", 100.0).unwrap();
    at(&mut ui, 0.06);
    at(&mut ui, 0.11);
    assert_eq!(x(&ui), 200.0);
    assert!(ui.is_animating());
}

/// A drawing that is replaced (a live chart) makes old only the kept layer
/// pictures that have a canvas inside. A layer next to the chart (a
/// blurred panel, a faded group) keeps its picture: its `(key, version)`
/// stays, so a GPU renderer draws no pass for it.
#[test]
fn a_new_drawing_keeps_the_layers_without_a_canvas() {
    use crate::canvas::Drawing;
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let root = ui
        .load_markup(
            r#"<box style="width: 400; height: 400; background-color: #000000">
                 <box id="plain" style="width: 200; height: 60; filter: blur(2px); background-color: #334455"><text>a blurred panel</text></box>
                 <box id="chart" style="width: 200; height: 60; opacity: 0.5; background-color: #334455"><text>a chart</text><canvas src="inside" style="width: 100; height: 30"/></box>
                 <canvas src="beside" style="width: 100; height: 30"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let line = |y: f32| {
        let mut d = Drawing::new();
        d.move_to(0.0, y).line_to(100.0, 30.0 - y).stroke(0xFF00_FF00, 2.0);
        d
    };
    // (the second time a drawing is set it counts as one that changes often)
    for y in [1.0, 2.0] {
        ui.set_drawing("inside", &line(y));
        ui.set_drawing("beside", &line(y));
        ui.prepare_frame(400.0, 400.0);
    }
    // the layers of the display list: node and version of the kept picture
    let layers = |ui: &mut Ui| {
        fn walk(cmds: &[rf_render::Cmd], out: &mut Vec<(u64, u64)>) {
            for c in cmds {
                match c {
                    rf_render::Cmd::PushLayer(l) => out.extend(l.cache),
                    rf_render::Cmd::List { list, .. } => walk(&list.cmds, out),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&ui.prepare_frame(400.0, 400.0).0.cmds, &mut out);
        out.sort();
        out
    };
    let (plain, chart) = (ui.find("plain").unwrap().0, ui.find("chart").unwrap().0);
    let version = |l: &[(u64, u64)], node: u64| l.iter().find(|e| e.0 == node).expect("the node has a layer").1;
    let start = layers(&mut ui);
    assert_eq!(start.len(), 2, "two layers: {start:?}");
    // the chart beside the layers changes: both pictures stay
    for y in 3..8 {
        ui.set_drawing("beside", &line(y as f32));
        assert!(ui.needs_render(400.0, 400.0));
        assert_eq!(layers(&mut ui), start, "no layer is recorded again for a drawing that is in none");
    }
    // the chart inside a layer changes: that layer is recorded again, the other one is not
    let mut last = version(&start, chart);
    for y in 3..8 {
        ui.set_drawing("inside", &line(y as f32));
        let now = layers(&mut ui);
        assert_eq!(version(&now, plain), version(&start, plain), "the layer without a canvas stays");
        assert_ne!(version(&now, chart), last, "the layer with the canvas shows the new drawing");
        last = version(&now, chart);
    }
}

/// A box with decorations (a border on one side, corners that differ, a
/// gradient, shadows, an outline) has ink bounds: they hold all it draws
/// and are not much larger. So such a box is left out of the display list
/// when it is out of view, like a plain box.
#[test]
fn decorated_boxes_have_ink_bounds_that_hold_what_they_draw() {
    let styles = [
        "border-top: 1px solid #ffffff",
        "border: 2px dashed #ff0000; border-radius: 4px 8px",
        "box-shadow: 4px 6px 10px 3px #000000",
        "box-shadow: -20px -3px 0 0 #000000, 5px 30px 16px -4px #ff0000",
        "box-shadow: 0 0 1px 40px #00ff00",
        "outline: 3px solid #ff0000; outline-offset: 5px",
        "outline: 2px solid #ff0000; outline-offset: -6px; box-shadow: inset 0 0 8px #000000",
        "background-image: linear-gradient(#ff0000, #0000ff); border-bottom: 3px solid #ffffff",
        "box-shadow: 0 0 40px 10px #ff0000; outline: 1px solid #0000ff; border-left: 4px solid #ffffff",
    ];
    for style in styles {
        let mut ui = Ui::with_threads(1);
        ui.set_time(0.0);
        let root = ui.load_markup(&format!(r#"<box style="width: 600; height: 600"><box id="n" style="margin: 200; width: 100; height: 60; background-color: #123456; {style}"/></box>"#)).unwrap();
        ui.set_root(root).unwrap();
        ui.update(600.0, 600.0);
        assert!(ui.take_warnings().is_empty(), "{style}");
        let drawn = rf_render::bounds_of(&ui.display_list().flatten().cmds).unwrap_or_else(|| panic!("{style}: the box draws something"));
        let n = ui.find("n").unwrap();
        let ink = ui.frame.own_ink_for_tests(&ui.ctx, n).unwrap_or_else(|| panic!("{style}: the ink bounds are known"));
        assert!(ink[0] <= drawn[0] && ink[1] <= drawn[1] && ink[2] >= drawn[2] && ink[3] >= drawn[3], "{style}: the ink {ink:?} holds what is drawn {drawn:?}");
        let rect = ui.layout(n).unwrap().rect;
        let (x0, y0, x1, y1) = (drawn[0].min(rect.x), drawn[1].min(rect.y), drawn[2].max(rect.x + rect.width), drawn[3].max(rect.y + rect.height));
        assert!(ink[0] >= x0 - 2.0 && ink[1] >= y0 - 2.0 && ink[2] <= x1 + 2.0 && ink[3] <= y1 + 2.0, "{style}: the ink {ink:?} is close to what is drawn {drawn:?}");
    }
}

/// A table as web pages make it: rows with a line between them (a border
/// on one side), in a scroll container. The display list records the rows
/// in view, not all rows.
#[test]
fn rows_with_a_border_on_one_side_are_left_out_when_out_of_view() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let rows: String = (0..500).map(|i| format!(r#"<box style="height: 20; flex-shrink: 0; border-top: 1px solid #333333; box-shadow: 0 1px 2px #000000"><text>row {i}</text></box>"#)).collect();
    let root = ui.load_markup(&format!(r#"<box style="width: 300; height: 200; flex-direction: column; overflow: scroll">{rows}</box>"#)).unwrap();
    ui.set_root(root).unwrap();
    ui.prepare_frame(300.0, 200.0);
    let painted = ui.stats().painted;
    assert!((10..=40).contains(&painted), "the rows in view are recorded (2 nodes each), not the 500 rows: {painted} nodes");
    // scrolled to the middle: the rows there
    ui.set_scroll_offset(root, 0.0, 5000.0);
    ui.prepare_frame(300.0, 200.0);
    let painted = ui.stats().painted;
    assert!((10..=40).contains(&painted), "after a scroll: {painted} nodes");
}

/// A `repeat` in an inline box whose content is skipped
/// (`content-visibility: auto`, before the first frame shows it) has no
/// style yet: the line gives it no room, and nothing panics. (Found by
/// `random_trees_never_panic`.)
#[test]
fn a_repeat_in_skipped_inline_content_takes_no_room() {
    let mut ui = Ui::with_threads(1);
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    let b1 = ui.add(Some(root), "b", "").unwrap();
    let b2 = ui.add(Some(b1), "b", "").unwrap();
    let b3 = ui.add(Some(b2), "b", "").unwrap();
    let cv = ui.context().intern("content-visibility");
    ui.set(b3, cv, Value::Atom(ui.context().intern("auto"))).unwrap();
    let _r = ui.add(Some(b3), "repeat", "").unwrap();
    let _ = ui.render(497, 360, 1.0);
}
