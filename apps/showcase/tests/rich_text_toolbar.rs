//! The toolbar of the rich text demo in the showcase's real window loop
//! (`rf_app::turn` on the headless platform), in every skin: the color
//! pickers keep a swatch you can see, and the size select shows "Size".
//! (The pickers once shrank to thin slivers: a color-picker with no width
//! had no size of its own. And `<option value="">Size</option>` had the
//! value "Size", so a select with the value "" showed nothing.)
//! Pictures go to out/rich-text-toolbar-<skin>.png.
use rf_app::{App as _, Flow};
use rf_platform as pf;
use std::time::Duration;

const DISPLAY: Duration = Duration::from_micros(16667);

fn turns(app: &mut showcase::app::App, platform: &mut pf::Platform, n: usize) {
    for _ in 0..n {
        platform.advance_clock(DISPLAY);
        assert_eq!(rf_app::turn(app, platform, Some(Duration::ZERO)), Flow::Continue);
    }
}

#[test]
fn the_pickers_keep_their_swatch_and_the_size_select_has_its_label() {
    let mut platform = pf::Platform::headless();
    platform.set_virtual_clock(DISPLAY);
    let mut app = showcase::app::App::new();
    app.init(&mut platform).expect("a headless window");
    turns(&mut app, &mut platform, 10);
    let demo = showcase::demos::find("input/rich-text").unwrap();
    let stage = &mut app.window().ui;
    stage.show.open(&mut stage.ui, demo);
    turns(&mut app, &mut platform, 30);
    for skin in ["default", "harbor", "mono", "slate", "platform"] {
        let stage = &mut app.window().ui;
        assert!(stage.show.set_skin(&mut stage.ui, skin, rf_widgets::skin::Scheme::Light), "the skin {skin}");
        turns(&mut app, &mut platform, 30);
        let ui = &mut app.window().ui.ui;
        for id in ["rt-color", "rt-highlight"] {
            let picker = ui.find(id).unwrap();
            let r = ui.screen_rect(picker).unwrap();
            assert!(r.width >= 24.0, "{skin}: #{id} is {} wide", r.width);
            let swatch = ui.select(&format!("#{id} color-swatch")).unwrap()[0];
            let s = ui.screen_rect(swatch).unwrap();
            assert!(s.width >= 20.0 && s.height >= 10.0, "{skin}: the swatch of #{id} is {s:?}");
        }
        let label = ui.select("#rt-size select-text").unwrap()[0];
        assert_eq!(ui.get(label, "text").unwrap().as_str(), Some("Size"), "{skin}: the size select's label");
        let size = ui.find("rt-size").unwrap();
        assert_eq!(rf_widgets::select::index(ui, size), Some(0), "{skin}: the value \"\" is the first option");
        let r = ui.screen_rect(ui.find("rich-doc").unwrap()).unwrap();
        std::fs::create_dir_all("../../out").ok();
        let _ = ui.render(1280, (r.y + 40.0) as u32, 1.0).save(std::path::Path::new(&format!("../../out/rich-text-toolbar-{skin}.png")));
    }
}
