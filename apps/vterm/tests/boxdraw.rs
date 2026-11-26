//! Box drawing, blocks and Powerline are shapes that fill their cells: no
//! gap pixels between cells or rows, at 1x and 2x.

use renderfi::Ui;
use vterm::Vterm;

const W: f32 = 400.0;
const H: f32 = 240.0;
const RED: u32 = 0xFFFF_0000;

fn render(scale: f32) -> (renderfi::Surface, Vterm, Ui) {
    let mut ui = Ui::with_threads(1);
    let mut vt = Vterm::new(&mut ui, W, H);
    vt.set_scale(&mut ui, scale);
    vt.resize(&mut ui, W, H);
    let red = "\x1b[38;2;255;0;0m";
    // rows 0-3: a vertical line in column 0 and a horizontal line in row 4
    vt.feed(format!("{red}│\r\n┃\r\n║\r\n│\r\n──────────\r\n").as_bytes());
    // rows 5-7: a 3x3 block of full blocks
    vt.feed("███\r\n███\r\n███\r\n".as_bytes());
    // row 8: a blue Powerline segment ending in an arrow with the same color
    vt.feed("\x1b[0m\x1b[30;44m user \x1b[34;49m\u{e0b0}\x1b[0m\r\n".as_bytes());
    // row 9: a table border made of mixed pieces
    vt.feed(format!("{red}┌─┬─═╦═━┳━┐\x1b[0m").as_bytes());
    vt.sync(&mut ui);
    let s = ui.render((W * scale) as u32, (H * scale) as u32, scale);
    (s, vt, ui)
}

/// Device pixel rectangle of cell (col, row).
fn cell(vt: &Vterm, ui: &Ui, col: usize, row: usize, scale: f32) -> (u32, u32, u32, u32) {
    let (x, y, w, h) = vt.view.cell_rect(ui, col, row).unwrap();
    let r = |v: f32| (v * scale).round() as u32;
    (r(x), r(y), r(x + w), r(y + h))
}

fn check(scale: f32) {
    let (s, vt, ui) = render(scale);
    let blue = vt.view.palette().unwrap().ansi[4];
    // the vertical lines: every device row from the top of row 0 to the bottom of row 3 has red in column 0
    let (x0, y0, x1, _) = cell(&vt, &ui, 0, 0, scale);
    let (_, _, _, y1) = cell(&vt, &ui, 0, 3, scale);
    for y in y0..y1 {
        assert!((x0..x1).any(|x| s.pixel(x, y) == RED), "scale {scale}: gap at device row {y} of the vertical line");
    }
    // the horizontal line: every device column of 10 cells has red in row 4
    let (x0, y0, _, y1) = cell(&vt, &ui, 0, 4, scale);
    let (_, _, x1, _) = cell(&vt, &ui, 9, 4, scale);
    for x in x0..x1 {
        assert!((y0..y1).any(|y| s.pixel(x, y) == RED), "scale {scale}: gap at device column {x} of the horizontal line");
    }
    // full blocks: every pixel of the 3x3 cells is red
    let (x0, y0, _, _) = cell(&vt, &ui, 0, 5, scale);
    let (_, _, x1, y1) = cell(&vt, &ui, 2, 7, scale);
    for y in y0..y1 {
        for x in x0..x1 {
            assert_eq!(s.pixel(x, y), RED, "scale {scale}: block pixel {x},{y}");
        }
    }
    // Powerline: the segment's background meets the arrow with no seam
    // (the triangle's tips at the top and bottom rows are antialiased)
    let (ax, ay0, _, ay1) = cell(&vt, &ui, 6, 8, scale);
    for y in ay0..ay1 {
        assert_eq!(s.pixel(ax - 1, y), blue, "scale {scale}: background before the arrow");
        if y >= ay0 + (ay1 - ay0) / 4 && y < ay1 - (ay1 - ay0) / 4 {
            assert_eq!(s.pixel(ax, y), blue, "scale {scale}: arrow's first column at {y}");
        }
    }
    // the table border: one unbroken run of red along its middle rows
    // (from the middle of the first corner to the middle of the last one)
    let (c0, y0, c1, y1) = cell(&vt, &ui, 0, 9, scale);
    let (d0, _, d1, _) = cell(&vt, &ui, 10, 9, scale);
    for x in (c0 + c1) / 2 + 1..(d0 + d1) / 2 {
        assert!((y0..y1).any(|y| s.pixel(x, y) == RED), "scale {scale}: gap in the border at device column {x}");
    }
}

#[test]
fn no_gaps_at_1x() {
    check(1.0);
}

#[test]
fn no_gaps_at_2x() {
    check(2.0);
}

#[test]
fn no_gaps_at_fractional_scale() {
    check(1.25);
}
