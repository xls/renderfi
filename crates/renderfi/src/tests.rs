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
