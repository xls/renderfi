//! The demo on the headless platform: a click on each kind's button plays
//! that kind (`Platform::haptic_calls` lists what the app played).

use rf_app::App as _;
use rf_platform as pf;

#[test]
fn each_button_plays_its_kind() {
    let mut platform = pf::Platform::headless();
    let mut app = haptics::App::default();
    app.init(&mut platform).expect("the app opens on the headless platform");
    let zero = Some(std::time::Duration::ZERO);
    for _ in 0..3 {
        rf_app::turn(&mut app, &mut platform, zero);
    }
    for (haptic, name, _) in haptics::KINDS {
        let (window, x, y) = {
            let w = app.window.as_ref().unwrap();
            let node = w.ui.find(name).unwrap_or_else(|| panic!("a button for {name}"));
            let r = w.ui.screen_rect(node).unwrap_or_else(|| panic!("{name} is laid out"));
            (w.window.id(), r.x + r.width / 2.0, r.y + r.height / 2.0)
        };
        for pressed in [true, false] {
            platform.inject(pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: pf::Modifiers::default() });
            rf_app::turn(&mut app, &mut platform, zero);
        }
        assert_eq!(platform.haptic_calls().last(), Some(&haptic), "the {name} button");
    }
    assert_eq!(platform.haptic_calls().len(), haptics::KINDS.len(), "one each, nothing else");
}

#[test]
fn the_place_to_hold_plays_a_heavy_tap_on_a_long_press_only() {
    let mut action = renderfi::Action { name: "haptic.hold".into(), event: "long-press", ..Default::default() };
    assert_eq!(haptics::haptic_of(&action), Some(pf::Haptic::Heavy));
    action.event = "click";
    assert_eq!(haptics::haptic_of(&action), None);
    action.name = "something.else".into();
    assert_eq!(haptics::haptic_of(&action), None);
}

#[test]
fn the_card_leans_with_the_device_and_runs_the_sensor() {
    let mut platform = pf::Platform::headless();
    platform.inject_device_tilt(Some([0.0, 0.0]));
    let mut app = haptics::App::default();
    app.init(&mut platform).expect("the app opens on the headless platform");
    let zero = Some(std::time::Duration::ZERO);
    for _ in 0..3 {
        rf_app::turn(&mut app, &mut platform, zero);
    }
    assert!(platform.device_tilt_running(), "the card reads the tilt");
    assert_eq!(app.window.as_ref().unwrap().ui.device_tilt(), Some([0.0, 0.0]));
}
