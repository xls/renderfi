//! A slash between values separates them, also between numbers without a
//! unit (px in renderfi): `border-radius: 30 / 12` is 30 across and 12
//! down, `font: 12/1.5 sans` is the size and the line height. Outside
//! `calc()` a slash never divides, and a value like `width: 30 / 2` is not
//! valid (the property keeps its value, as in a browser).
//! (`border-image` is not in renderfi: docs/parity.md.)

use renderfi::{NodeLayout, Ui};

/// The layout of `.t` with `css`, in a grid of 50 x 40 cells.
fn styled(css: &str) -> NodeLayout {
    let mut ui = Ui::with_threads(1);
    let markup = format!(
        r#"<box style="width: 300; height: 300; display: grid; grid-template-columns: 50 50 50 50; grid-template-rows: 40 40 40">
             <style>.t {{ {css} }}</style><box id="b" class="t"/>
           </box>"#
    );
    let root = ui.load_markup(&markup).unwrap_or_else(|e| panic!("{css}: {e:?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 400.0);
    ui.layout(ui.find("b").unwrap()).unwrap().clone()
}

/// The radii (across, down) of the four corners, in px.
fn corners(css: &str) -> Vec<Option<[f32; 2]>> {
    let l = styled(css);
    let deco = l.style.paint.deco.as_ref().expect("a box with corners of their own");
    deco.corners.iter().map(|c| c.map(|[x, y]| [x.px, y.px])).collect()
}

#[test]
fn border_radius_with_a_slash() {
    let all = |x: f32, y: f32| vec![Some([x, y]); 4];
    assert_eq!(corners("border-radius: 30 / 12"), all(30.0, 12.0));
    assert_eq!(corners("border-radius: 30/12"), all(30.0, 12.0));
    assert_eq!(corners("border-radius: 30px / 12px"), all(30.0, 12.0));
    assert_eq!(corners("border-radius: 10 20 / 5"), vec![Some([10.0, 5.0]), Some([20.0, 5.0]), Some([10.0, 5.0]), Some([20.0, 5.0])]);
    assert_eq!(corners("border-top-left-radius: 30 12")[0], Some([30.0, 12.0]));
}

#[test]
fn grid_lines_with_a_slash() {
    let rect = |css: &str| {
        let r = styled(css).rect;
        (r.x, r.y, r.width, r.height)
    };
    assert_eq!(rect("grid-area: 2 / 2 / 3 / 4"), (50.0, 40.0, 100.0, 40.0));
    assert_eq!(rect("grid-row: 2/4; grid-column: 1 / 3"), (0.0, 40.0, 100.0, 80.0));
    assert_eq!(rect("grid-column: 2 / span 2"), (50.0, 0.0, 100.0, 40.0));
}

#[test]
fn font_size_and_line_height_with_a_slash() {
    let font = |css: &str| {
        let t = styled(css).style.text;
        (t.font_size, t.line_height)
    };
    assert_eq!(font("font: 12/1.5 sans-serif"), (12.0, 1.5));
    assert_eq!(font("font: 12 / 30px sans-serif"), (12.0, 2.5));
    assert_eq!(font("font: 12px/30px sans-serif"), (12.0, 2.5));
    // (`normal`: the height from the font)
    assert_eq!(font("font: 14 sans-serif"), (14.0, 0.0));
    let l = styled("font: 700 14/2 sans-serif");
    assert_eq!((l.style.text.font_size, l.style.text.line_height, l.style.text.weight), (14.0, 2.0, 700));
}

#[test]
fn aspect_ratio_and_background_with_a_slash() {
    let l = styled("aspect-ratio: 16 / 8; width: 160; grid-row: 1 / 4");
    assert_eq!((l.rect.width, l.rect.height), (160.0, 80.0));
    let l = styled("background: linear-gradient(#f00, #00f) 10 20 / 30 40 no-repeat");
    let layer = &l.style.paint.deco.as_ref().unwrap().layers[0];
    assert_eq!((layer.x.px, layer.y.px), (10.0, 20.0));
    assert_eq!(format!("{:?}", layer.size), format!("{:?}", styled("background: linear-gradient(#f00, #00f) 10px 20px / 30px 40px no-repeat").style.paint.deco.as_ref().unwrap().layers[0].size));
}

#[test]
fn a_slash_outside_calc_never_divides() {
    // not valid: the width stays the grid cell's
    for css in ["width: 30 / 2", "width: 10 + 5", "width: 2 * 8px", "padding: 4 / 2"] {
        let l = styled(css);
        assert_eq!((l.rect.width, l.style.layout.padding.left), (50.0, rf_layout::Dimension::Px(0.0)), "{css}");
    }
    assert_eq!(styled("width: calc(30 / 2)").rect.width, 15.0);
}
