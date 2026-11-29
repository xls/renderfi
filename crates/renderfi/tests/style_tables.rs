//! The style tables the whole program shares (`rf_core::intern`) stay
//! small under an animation that makes a new value in every frame, and
//! every frame shows the right value.
//!
//! The test moves the clock of the tables on with the UI's clock, so an
//! hour of animation runs in seconds. It is alone in its test binary: the
//! tables belong to the process.

use renderfi::Ui;
use renderfi::style::{advance_shared_tables_clock, shared_table_sizes};

#[test]
fn an_animated_font_axis_keeps_the_style_tables_small_for_an_hour() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_stylesheet(
        "main",
        r#"@keyframes weight { from { font-variation-settings: "wght" 100, "wdth" 75 } to { font-variation-settings: "wght" 900, "wdth" 100 } }
           .moving { animation: weight 7s linear infinite; text-decoration-color: red }
           .still { font-variation-settings: "wght" 650; text-shadow: 1px 1px red, 2px 2px blue, 3px 3px green }"#,
    )
    .unwrap();
    let root = ui.add(None, "box", "flex-direction: column; width: 300; height: 100").unwrap();
    ui.set_root(root).unwrap();
    let moving = ui.add(Some(root), "text", "").unwrap();
    ui.add_class(moving, "moving").unwrap();
    ui.set(moving, renderfi::atoms::TEXT, "Hello").unwrap();
    let still = ui.add(Some(root), "text", "").unwrap();
    ui.add_class(still, "still").unwrap();
    ui.set(still, renderfi::atoms::TEXT, "World").unwrap();
    ui.update(300.0, 100.0);
    // An hour at 60 frames a second (a release build; less in a debug one).
    // The old tables were full after 65535 frames: 18 minutes.
    let frames: u64 = if cfg!(debug_assertions) { 20_000 } else { 216_000 };
    let mut most = [0usize; 3];
    for f in 1..=frames {
        let t = f as f64 / 60.0;
        ui.set_time(t);
        advance_shared_tables_clock(1.0 / 60.0);
        ui.update(300.0, 100.0);
        let sizes = shared_table_sizes();
        for (m, s) in most.iter_mut().zip(sizes) {
            *m = (*m).max(s);
        }
        if f % 997 == 0 || f == frames {
            // the value of this frame: linear from 100 to 900 in 7 s
            let p = ((t % 7.0) / 7.0) as f32;
            let l = ui.layout(moving).unwrap();
            let v = l.style.text.variations();
            let wght = v.iter().find(|(tag, _)| tag == b"wght").map(|x| x.1).expect("wght is set");
            let wdth = v.iter().find(|(tag, _)| tag == b"wdth").map(|x| x.1).expect("wdth is set");
            assert!((wght - (100.0 + 800.0 * p)).abs() < 1.0, "frame {f}: wght {wght}, not {}", 100.0 + 800.0 * p);
            assert!((wdth - (75.0 + 25.0 * p)).abs() < 0.1, "frame {f}: wdth {wdth}");
            assert_eq!(l.style.text.rare().decoration_color, 0xFFFF_0000, "frame {f}");
            // the node that does not move keeps its values all the time
            let s = ui.layout(still).unwrap();
            assert_eq!(s.style.text.variations(), vec![(*b"wght", 650.0)], "frame {f}");
            assert_eq!(s.style.text.shadows.list().len(), 3, "frame {f}");
        }
    }
    assert!(most[0] < 1000 && most[1] < 1000 && most[2] < 10, "the most values in the tables: {most:?}");
}
