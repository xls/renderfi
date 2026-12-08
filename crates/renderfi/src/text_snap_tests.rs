//! Upright text sits on whole device pixel rows, as in Chrome and Skia: the
//! baseline of a run is snapped after the screen's scale and any transform
//! that only moves or scales it. Along `x` glyphs keep quarter pixel
//! positions.

use crate::{Surface, Ui};

const SCALES: [f32; 5] = [1.0, 1.25, 1.5, 2.0, 3.0];

/// White text "HHHH" on black, its box at `top`, in `wrap` (a style for a
/// box around it). Plain coverage (no contrast), so the pixels show the
/// outlines as they are.
fn render(top: f32, text_style: &str, wrap: &str, scale: f32) -> Surface {
    let mut ui = Ui::with_threads(1);
    ui.set_text_contrast(0.0);
    let markup = format!(
        r#"<box style="width: 120; height: 60; background-color: #000000">
             <box style="position: absolute; left: 6; top: {top}; {wrap}">
               <text style="font-size: 20; color: #ffffff; line-height: 1.2; {text_style}">HHHH</text>
             </box>
           </box>"#
    );
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui.render(120, 60, scale)
}

/// The largest green value of each row.
fn row_peaks(s: &Surface) -> Vec<u32> {
    s.rows().map(|row| row[..s.width() as usize].iter().map(|p| (p >> 8) & 0xFF).max().unwrap_or(0)).collect()
}

/// The bottom of "H" is on its baseline: the last row with ink is as full
/// as the rows of the stems above it, and the row under it is empty.
fn baseline_on_a_row(s: &Surface) -> Result<(), String> {
    let peaks = row_peaks(s);
    let last = peaks.iter().rposition(|&p| p > 0).ok_or("no ink")?;
    let stem = peaks[last.saturating_sub(3)];
    if stem < 200 || peaks[last] * 10 < stem * 9 {
        return Err(format!("the bottom row {last} is partly covered: {} of {stem} (rows {:?})", peaks[last], &peaks[last.saturating_sub(4)..]));
    }
    Ok(())
}

#[test]
fn baselines_sit_on_whole_device_pixels() {
    let mut bad = Vec::new();
    for scale in SCALES {
        for top in [0.0, 0.1, 0.25, 0.37, 0.5, 0.8] {
            for (name, text, wrap) in [
                ("hinted", "", ""),
                ("geometricPrecision", "text-rendering: geometricPrecision", ""),
                ("scaled", "", "transform: scale(1.1); transform-origin: 0 0"),
            ] {
                if let Err(e) = baseline_on_a_row(&render(top, text, wrap, scale)) {
                    bad.push(format!("{name} at {scale}x, top {top}: {e}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The pixels of `s` from row `from` on (as many rows as `rows`).
fn band(s: &Surface, from: usize, rows: usize) -> Vec<Vec<u32>> {
    s.rows().skip(from).take(rows).map(|r| r[..s.width() as usize].to_vec()).collect()
}

/// `moved` is `base` moved down by a whole number of rows: which one.
fn shift_of(base: &Surface, moved: &Surface) -> Option<usize> {
    let ink = |s: &Surface| row_peaks(s).iter().position(|&p| p > 0);
    let (a, b) = (ink(base)?, ink(moved)?);
    let rows = row_peaks(base).iter().rposition(|&p| p > 0)? + 1 - a;
    (b >= a && band(base, a, rows) == band(moved, b, rows)).then_some(b - a)
}

#[test]
fn a_fractional_translate_moves_the_same_glyph_pixels() {
    for scale in SCALES {
        for text in ["", "text-rendering: geometricPrecision"] {
            let base = render(10.0, text, "", scale);
            for dy in [0.1, 0.3, 0.45, 0.5, 0.7, 1.35] {
                let moved = render(10.0, text, &format!("transform: translate(0px, {dy}px)"), scale);
                // (the baseline at rest is not on a row in logical pixels:
                // the moved one rounds to the row above or below `dy`)
                let shift = shift_of(&base, &moved).unwrap_or_else(|| panic!("{text:?} at {scale}x, moved by {dy}: not the same glyph pixels, moved by whole rows"));
                assert!((shift as f32 - dy * scale).abs() < 1.0, "{text:?} at {scale}x, moved by {dy}: {shift} rows");
            }
        }
    }
}

#[test]
fn text_in_a_translate_animation_steps_by_whole_rows() {
    // A transition of `translate`: every frame shows the glyphs of the
    // text at rest, a whole number of rows lower, and they never go back
    // up. (No frame shows blurred glyphs between two rows.)
    for scale in [1.0, 1.5, 2.0] {
        let mut ui = Ui::with_threads(1);
        ui.set_text_contrast(0.0);
        ui.set_stylesheet("t", ".mover { transition: transform 1s linear } .mover.down { transform: translate(0px, 7.5px) }").unwrap();
        let root = ui
            .load_markup(
                r#"<box style="width: 120; height: 60; background-color: #000000">
                     <box id="m" class="mover" style="position: absolute; left: 6; top: 10">
                       <text style="font-size: 20; color: #ffffff; line-height: 1.2">HHHH</text>
                     </box>
                   </box>"#,
            )
            .unwrap();
        ui.set_root(root).unwrap();
        ui.set_time(0.0);
        let base = ui.render(120, 60, scale);
        let m = ui.find("m").unwrap();
        ui.set(m, "class", "mover down").unwrap();
        let mut last = 0;
        for i in 1..=24 {
            ui.set_time(i as f64 / 20.0);
            let s = ui.render(120, 60, scale);
            let shift = shift_of(&base, &s).unwrap_or_else(|| panic!("{scale}x, frame {i}: the glyphs are not those at rest"));
            assert!(shift >= last, "{scale}x, frame {i}: went back up from {last} to {shift}");
            last = shift;
        }
        assert!((last as f32 - 7.5 * scale).abs() < 1.0, "{scale}x: ends at its place, not {last} rows down");
    }
}
