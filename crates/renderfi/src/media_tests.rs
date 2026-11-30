//! Tests of media queries in code (media.rs): parse errors, the media
//! signals on a resize, a new scale, orientation and the settings, change
//! events once per change, markup that reads them, and no work when
//! nothing changed.

use crate::{ColorScheme, NodeId, PointerDevices, Ui, Value, Watch};

fn ui() -> Ui {
    Ui::with_threads(1)
}

fn load(ui: &mut Ui, markup: &str) -> NodeId {
    let root = ui.load_markup(markup).unwrap_or_else(|e| panic!("{}", e.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n")));
    ui.set_root(root).unwrap();
    root
}

fn media(ui: &Ui, name: &str) -> Option<bool> {
    match ui.data(&format!("media.{name}")) {
        Some(Value::Bool(b)) => Some(*b),
        _ => None,
    }
}

#[test]
fn a_query_that_does_not_parse_is_an_error() {
    let mut ui = ui();
    let e = ui.match_media("(widht < 600px)").unwrap_err();
    assert!(e.message.contains("widht"), "{e}");
    let e = ui.set_media_signal("phone", "(width < 600px) and").unwrap_err();
    assert!(e.starts_with("media signal 'phone':"), "{e}");
    assert!(ui.set_media_signal("no good", "(width < 600px)").is_err());
    assert!(ui.set_media_signal("", "(width < 600px)").is_err());
    assert!(ui.media_signals().is_empty(), "nothing was kept");
    assert_eq!(ui.data("media.phone"), None);
}

#[test]
fn match_media_tests_the_viewport_and_the_settings_of_now() {
    let mut ui = ui();
    let phone = ui.match_media("(width < 600px)").unwrap();
    let touch = ui.match_media("(pointer: coarse)").unwrap();
    assert_eq!(phone.media(), "(width < 600px)");
    ui.update(800.0, 600.0);
    assert!(!phone.matches(&ui));
    ui.update(500.0, 600.0);
    assert!(phone.matches(&ui));
    assert!(!touch.matches(&ui));
    ui.set_pointer_devices(PointerDevices::TOUCH);
    assert!(touch.matches(&ui), "a setting counts at once");
}

#[test]
fn media_signals_follow_the_viewport_and_the_settings() {
    let mut ui = ui();
    ui.update(800.0, 600.0);
    assert!(!ui.set_media_signal("phone", "(width < 600px)").unwrap());
    ui.set_media_signal("portrait", "(orientation: portrait)").unwrap();
    ui.set_media_signal("sharp", "(min-resolution: 2dppx)").unwrap();
    ui.set_media_signal("dark", "(prefers-color-scheme: dark)").unwrap();
    ui.set_media_signal("touch", "(hover: none) and (pointer: coarse)").unwrap();
    ui.set_media_signal("both", "(width < 600px), (prefers-contrast: more)").unwrap();
    for name in ["phone", "portrait", "sharp", "dark", "touch", "both"] {
        assert_eq!(media(&ui, name), Some(false), "{name}");
    }
    // a resize
    ui.update(500.0, 800.0);
    assert_eq!((media(&ui, "phone"), media(&ui, "portrait"), media(&ui, "both")), (Some(true), Some(true), Some(true)));
    ui.update(1000.0, 800.0);
    assert_eq!((media(&ui, "phone"), media(&ui, "portrait"), media(&ui, "both")), (Some(false), Some(false), Some(false)));
    // a new scale
    ui.set_pixel_scale(2.0);
    ui.update(1000.0, 800.0);
    assert_eq!(media(&ui, "sharp"), Some(true));
    // the settings
    ui.set_preferred_color_scheme(Some(ColorScheme::Dark));
    ui.set_pointer_devices(PointerDevices::TOUCH);
    ui.set_contrast(crate::Contrast::More);
    ui.update(1000.0, 800.0);
    assert_eq!((media(&ui, "dark"), media(&ui, "touch"), media(&ui, "both")), (Some(true), Some(true), Some(true)));
    ui.set_preferred_color_scheme(None);
    ui.update(1000.0, 800.0);
    assert_eq!(media(&ui, "dark"), Some(false));
}

#[test]
fn a_change_event_comes_once_per_change() {
    let mut ui = ui();
    ui.update(800.0, 600.0);
    ui.set_media_signal("phone", "(width < 600px)").unwrap();
    // (a watch made in the frame of the first write hears that write too)
    ui.update(800.0, 600.0);
    let watch = ui.watch_queued(Watch::path("media.phone")).unwrap();
    let mut changes = Vec::new();
    for w in [800.0, 700.0, 590.0, 500.0, 400.0, 400.0, 900.0, 1000.0] {
        ui.update(w, 600.0);
        while let Some(c) = ui.next_signal_change() {
            assert_eq!(c.watch, watch);
            assert_eq!(c.path, "media.phone");
            changes.push(c.value);
        }
    }
    assert_eq!(changes, vec![Value::Bool(true), Value::Bool(false)]);
}

#[test]
fn markup_follows_a_media_signal() {
    let mut ui = ui();
    ui.set_media_signal("phone", "(width < 600px)").unwrap();
    load(
        &mut ui,
        r#"<box>
          <show when={media.phone}><text id="tabs">Tabs at the bottom</text></show>
          <show when={!media.phone}><text id="side">A side bar</text></show>
          <text id="label" class={media.phone ? "small" : "big"}/>
        </box>"#,
    );
    ui.update(900.0, 600.0);
    assert!(ui.find("side").is_some() && ui.find("tabs").is_none());
    let label = ui.find("label").unwrap();
    assert_eq!(ui.get(label, "class").unwrap().as_str(), Some("big"));
    ui.update(400.0, 600.0);
    assert!(ui.find("tabs").is_some() && ui.find("side").is_none(), "the markup follows in the same update");
    assert_eq!(ui.get(label, "class").unwrap().as_str(), Some("small"));
    assert!(ui.take_warnings().is_empty());
}

#[test]
fn no_work_when_nothing_changes() {
    let mut ui = ui();
    // no media signals: nothing is tested
    ui.update(800.0, 600.0);
    assert_eq!(ui.media.rounds, 0);
    ui.set_media_signal("phone", "(width < 600px)").unwrap();
    ui.set_media_signal("wide", "(width >= 1200px)").unwrap();
    ui.update(800.0, 600.0);
    let rounds = ui.media.rounds;
    let flushes = ui.signal_stats().flushes;
    for _ in 0..10 {
        ui.update(800.0, 600.0);
    }
    assert_eq!(ui.media.rounds, rounds, "the same viewport and settings: the queries are not tested");
    assert_eq!(ui.signal_stats().flushes, flushes, "and nothing is written");
    ui.update(810.0, 600.0);
    assert_eq!(ui.media.rounds, rounds + 1, "a new size: one round");
    // the same setting again changes nothing
    ui.set_pointer_devices(PointerDevices::MOUSE);
    ui.update(810.0, 600.0);
    assert_eq!(ui.media.rounds, rounds + 1);
}

#[test]
fn a_media_signal_is_read_only_and_can_go() {
    let mut ui = ui();
    ui.update(500.0, 600.0);
    ui.set_media_signal("phone", "(width < 600px)").unwrap();
    ui.set_data("media.phone", false);
    assert_eq!(media(&ui, "phone"), Some(true));
    assert!(ui.take_warnings().iter().any(|w| w.contains("read-only")));
    assert!(ui.set_computed("media.phone", "1 > 2").is_err());
    // an app's own signal under media. is not touched
    ui.set_data("media.volume", 3);
    assert_eq!(ui.data("media.volume"), Some(&Value::Int(3)));
    // a new query for the same name
    assert!(!ui.set_media_signal("phone", "(width < 400px)").unwrap());
    assert_eq!(media(&ui, "phone"), Some(false));
    assert_eq!(ui.media_signals(), vec![("phone".to_string(), "(width < 400px)".to_string())]);
    assert!(ui.remove_media_signal("phone"));
    assert!(!ui.remove_media_signal("phone"));
    assert_eq!(ui.data("media.phone"), None);
    ui.update(300.0, 600.0);
    assert_eq!(ui.data("media.phone"), None, "a removed signal does not come back");
    ui.set_data("media.phone", true);
    assert_eq!(media(&ui, "phone"), Some(true), "and the name is free again");
}
