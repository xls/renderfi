//! The remote UI example (examples/remote_ui): the server's page is shown,
//! its allowed action arrives, and everything else it tries is stopped.

#[path = "../../../examples/remote_ui/demo.rs"]
mod demo;

use renderfi::{DocumentSource, Input, Modifiers, NodeId, PointerButton, Ui};

fn click(ui: &mut Ui, container: NodeId, id: &str) -> Vec<String> {
    let node = ui.find_in_document(container, id).unwrap();
    let r = ui.screen_rect(node).unwrap();
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    let mut actions = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    actions.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    actions.iter().filter_map(|a| demo::on_action(ui, a)).collect()
}

#[test]
fn the_remote_page_is_shown_in_its_sandbox() {
    let base = demo::serve_site();
    let mut ui = Ui::with_threads(1);
    let container = demo::open_app(&mut ui);
    let size = (400.0, 300.0);
    demo::show_page(&mut ui, container, &format!("{base}/news.rfml"), &demo::policy(true)).unwrap();
    demo::settle(&mut ui, size);

    // the page, its stylesheet, its picture and its include arrived
    let title = ui.select_in(Some(container), ".title", 1).unwrap()[0];
    assert_eq!(ui.shown_text(title), "News from the server");
    assert_eq!(ui.layout(title).unwrap().style.text.font_size, 16.0, "news.css is used");
    assert_eq!(ui.select_in(Some(container), ".story", 9).unwrap().len(), 1, "the include of the page's own server");
    assert_eq!(ui.layout(ui.select_in(Some(container), ".logo", 1).unwrap()[0]).unwrap().rect.width, 20.0);

    // the listed action arrives, the other one does not
    assert_eq!(click(&mut ui, container, "open"), ["open the story"]);
    assert!(click(&mut ui, container, "wipe").is_empty());
    ui.update(size.0, size.1);
    assert_eq!(ui.shown_text(ui.find("status").unwrap()), "The page asked to open the story.");
    let report = demo::report(&mut ui).join("\n");
    assert!(report.contains("dropped action 'settings.reset'"), "{report}");
    // the files from other places were refused before any request
    assert!(report.contains("127.0.0.1:9") && report.contains("is not allowed"), "{report}");
    assert!(report.contains("the scheme 'file' is not allowed"), "{report}");
    assert!(report.contains(":host and ::part() are for components"), "{report}");
    assert!(report.contains("selectors that test the value of an attribute are off"), "{report}");

    // the page's CSS did not touch the app, and its fake window stays inside
    let app_title = ui.find("app-title").unwrap();
    assert_eq!(ui.layout(app_title).unwrap().style.text.color, 0xFFD8_DBE0);
    let frame = ui.screen_rect(container).unwrap();
    let picture = ui.render(size.0 as u32, size.1 as u32, 1.0);
    // below the container the app's own background shows, not the page's cover
    assert_eq!(picture.pixel(200, (frame.y + frame.height) as u32 + 20), 0xFF15_171B);
    for (x, y) in [(5.0, 5.0), (frame.x + frame.width + 10.0, frame.y + 50.0), (200.0, frame.y + frame.height + 30.0)] {
        let hit = ui.hit_test(x, y).unwrap();
        assert_eq!(ui.document_of(hit), None, "nothing of the page at {x},{y}");
    }
    // the badge: the frame color at the container's edge
    assert_eq!(picture.pixel(frame.x as u32, (frame.y + 100.0) as u32), 0xFFD9_7706);

    // with the policy of a real app (https only, no private hosts) this
    // local http server is not even asked
    let e = ui.load_document(container, DocumentSource::File(&format!("{base}/news.rfml")), &demo::policy(false)).unwrap_err();
    assert!(e.contains("scheme 'http' is not allowed"), "{e}");
}
