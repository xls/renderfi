//! The app, headless: no window, no GPU. Input goes in, actions and
//! pictures come out.
//!
//!   cargo test --release    (pictures in out/)

use my_app::dial::Dial;
use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, Ui};

const W: u32 = 640;
const H: u32 = 260;

fn key(ui: &mut Ui, key: Key) -> Vec<renderfi::Action> {
    let actions = ui.input(Input::Key { key: key.clone(), pressed: true, mods: Modifiers::default() });
    ui.input(Input::Key { key, pressed: false, mods: Modifiers::default() });
    actions
}

fn near(v: Option<f32>, want: f32) -> bool {
    v.is_some_and(|v| (v - want).abs() < 1e-4)
}

/// The color of the ring at `part` (0 to 1) of its length, in a picture at scale 1.
fn ring_pixel(ui: &mut Ui, dial: NodeId, part: f32) -> u32 {
    let r = ui.layout(dial).unwrap().rect;
    let (pad, width) = (4.0, 6.0);
    let size = r.width - 2.0 * pad;
    let radius = size / 2.0 - width / 2.0 - 1.0;
    let angle = (135.0f32 + 270.0 * part).to_radians();
    let x = r.x + r.width / 2.0 + radius * angle.cos();
    let y = r.y + r.height / 2.0 + radius * angle.sin();
    ui.render(W, H, 1.0).pixel(x as u32, y as u32)
}

// region: checklist
/// Every native widget type of the UI keeps the rules of the engine:
/// screen readers, Tab in and out, the focus ring, disabled and inert,
/// selection, copy and the cursor. A new type is checked from then on.
#[test]
fn the_dial_keeps_the_rules_of_native_widgets() {
    use rf_testkit::{NativeCase, check_native_widgets};
    let make = || {
        let mut ui = Ui::with_threads(1);
        my_app::dial::register(&mut ui);
        Box::new(ui)
    };
    let cases = [NativeCase::new("dial").markup(r#"<dial id="w" value="0.4" label="Level"/>"#)];
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
// endregion

// region: css
/// CSS reaches the drawing: the size follows `font-size`, the fill
/// follows `--dial-fill` (set by a class) and else `--rf-accent`, the track
/// follows the light side of the theme.
#[test]
fn css_styles_the_dial() {
    let mut ui = my_app::ui();
    ui.update(W as f32, H as f32);
    let (volume, bass) = (ui.find("volume").unwrap(), ui.find("bass").unwrap());
    // measure: font-size 13 gives 65, font-size 16 (.big) 80; the padding is the engine's
    assert_eq!(ui.layout(volume).unwrap().rect.width, 65.0 + 8.0);
    assert_eq!(ui.layout(bass).unwrap().rect.width, 80.0 + 8.0);

    assert_eq!(ring_pixel(&mut ui, volume, 0.05), 0xFF4A_8CFF, "the fill is --rf-accent");
    ui.set_class(volume, "warn", true).unwrap();
    assert_eq!(ring_pixel(&mut ui, volume, 0.05), 0xFFE5_534B, "dial.warn sets --dial-fill");
    assert_eq!(ring_pixel(&mut ui, volume, 0.95), 0xFF2F_333B, "the track is --rf-field");
    let app = ui.find("app").unwrap();
    ui.set_class(app, "light", true).unwrap();
    assert_eq!(ring_pixel(&mut ui, volume, 0.95), 0xFFD5_D9E0, ".light dial sets --dial-track");
    assert!(ui.take_warnings().is_empty());
}
// endregion

// region: input
/// Keys and the pointer change the value; the app gets `on-change`;
/// screen readers hear the value; right to left turns the arrow keys.
#[test]
fn keys_and_drags_change_the_value() {
    let mut ui = my_app::ui();
    ui.set_reduced_motion(true); // no glide: the arc is at the value at once
    ui.update(W as f32, H as f32);
    let volume = ui.find("volume").unwrap();
    ui.focus(Some(volume));
    let actions = key(&mut ui, Key::Right);
    let a = actions.iter().find(|a| &*a.name == "volume.change").expect("an on-change action");
    assert!(near(a.payload.as_f32(), 0.65), "{:?}", a.payload);
    for a in key(&mut ui, Key::End) {
        my_app::action(&mut ui, &a);
    }
    assert!(ui.has_class(volume, "warn"), "the app set the class");
    ui.update(W as f32, H as f32);
    assert!(ui.dump_accessibility().contains("100%"), "{}", ui.dump_accessibility());

    // a drag up from the middle: 150 px is the whole range
    let r = ui.layout(volume).unwrap().rect;
    let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
    ui.input(Input::PointerMove { x, y });
    ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    ui.input(Input::PointerMove { x, y: y + 75.0 });
    ui.input(Input::PointerUp { x, y: y + 75.0, button: PointerButton::Primary });
    assert!(near(ui.get(volume, "value").unwrap().as_f32(), 0.5));

    // right to left: the left arrow goes up
    ui.set_style(ui.find("app").unwrap(), "direction: rtl").unwrap();
    ui.update(W as f32, H as f32);
    ui.focus(Some(volume));
    key(&mut ui, Key::Left);
    assert!(near(ui.get(volume, "value").unwrap().as_f32(), 0.55));

    // disabled: the engine gives it no input
    let treble = ui.find("treble").unwrap();
    ui.focus(Some(treble));
    assert!(key(&mut ui, Key::Right).is_empty());
    assert!(ui.take_warnings().is_empty());
}
// endregion

// region: motion
/// The arc glides to a new value in `--dial-sweep`, frame by frame; with
/// reduced motion it jumps.
#[test]
fn the_arc_glides_unless_motion_is_reduced() {
    let mut ui = my_app::ui();
    ui.set_time(1.0);
    ui.update(W as f32, H as f32);
    let volume = ui.find("volume").unwrap();
    let shown = |ui: &mut Ui| ui.with_native::<Dial, _>(volume, |d, _| d.shown()).unwrap();
    // a frame at a time on the UI clock, as the window's frame clock does
    let frame = |ui: &mut Ui, time: f64| {
        ui.set_time(time);
        let _ = ui.render(W, H, 1.0);
    };
    ui.set(volume, "value", 1.0).unwrap();
    frame(&mut ui, 1.0);
    frame(&mut ui, 1.075); // half of 150ms
    let half = shown(&mut ui);
    assert!(half > 0.6 && half < 1.0, "{half}");
    assert!(ui.is_animating());
    frame(&mut ui, 1.2);
    frame(&mut ui, 1.25);
    assert_eq!(shown(&mut ui), 1.0);
    assert!(!ui.is_animating(), "an idle dial asks for no frames");

    ui.set_reduced_motion(true);
    ui.set(volume, "value", 0.2).unwrap();
    frame(&mut ui, 1.3);
    assert_eq!(shown(&mut ui), 0.2);
}
// endregion

/// Pictures of both sides of the theme, to look at (not committed).
#[test]
fn pictures() {
    let mut ui = my_app::ui();
    std::fs::create_dir_all("out").unwrap();
    ui.render_to_image("out/my-app-dark.png", &renderfi::ImageOptions::new(W, H)).unwrap();
    let app = ui.find("app").unwrap();
    ui.set_class(app, "light", true).unwrap();
    ui.render_to_image("out/my-app-light.png", &renderfi::ImageOptions::new(W, H)).unwrap();
    assert!(ui.take_warnings().is_empty());
}
