//! The platform's pointing devices reach CSS: `apply_appearance` sets what
//! `@media (pointer)`, `(hover)`, `(any-pointer)` and `(any-hover)` see.

use renderfi::Ui;
use rf_platform as pf;

/// The width of `#a` under these devices.
fn width_with(devices: pf::PointerDevices) -> f32 {
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box>
              <style>
                #a { width: 10 }
                @media (pointer: coarse) and (hover: none) { #a { width: 20 } }
                @media (pointer: fine) and (any-pointer: coarse) { #a { width: 30 } }
                @media (any-pointer: none) { #a { width: 40 } }
              </style>
              <box id="a" style="height: 10"/>
            </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    rf_app::apply_appearance(&mut ui, &pf::Appearance { pointer: devices, ..pf::Appearance::default() });
    ui.update(200.0, 200.0);
    let a = ui.find("a").unwrap();
    ui.layout(a).unwrap().rect.width
}

#[test]
fn a_phone_a_laptop_with_a_touch_screen_and_a_desktop() {
    assert_eq!(width_with(pf::PointerDevices::MOUSE), 10.0, "a desktop: fine, hovers, no finger");
    assert_eq!(width_with(pf::PointerDevices::from_devices(false, true)), 20.0, "a phone: coarse and no hover");
    assert_eq!(width_with(pf::PointerDevices::from_devices(true, true)), 30.0, "a laptop with a touch screen: fine, and a finger too");
    assert_eq!(width_with(pf::PointerDevices::from_devices(false, false)), 40.0, "no pointer at all");
}
