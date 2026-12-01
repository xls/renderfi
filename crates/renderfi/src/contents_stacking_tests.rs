//! A node with no box (a bare `<show>` or `<repeat>`, a `display:
//! contents` element) changes nothing of the paint order: a positioned
//! box with a z-index in it is drawn in its stacking context as without
//! the wrapper. On a page of the HTML preset such a wrapper can be a piece
//! of a line of text (a picture in it makes it one): the display list then
//! walks from the stacking context to the box through it (litty's avatar:
//! an absolute img with `z-index: 1` in a `<show>` drew nothing).

use crate::*;

/// `red.png` (34x34, opaque red) and `blue.png` (8x8, opaque blue), made
/// here (picture files stay out of git).
struct Pictures(Vec<u8>, Vec<u8>);

impl AssetSource for Pictures {
    fn read(&self, path: &str) -> Option<std::borrow::Cow<'_, [u8]>> {
        match path {
            "red.png" => Some(std::borrow::Cow::Borrowed(&self.0)),
            "blue.png" => Some(std::borrow::Cow::Borrowed(&self.1)),
            _ => None,
        }
    }
}

fn png(ui: &Ui, size: u32, color: u32) -> Vec<u8> {
    let image = rf_image::ImageBuf::new(size, size, vec![color; (size * size) as usize]).unwrap();
    ui.image_codecs().encode(&image, "png", &Default::default()).unwrap()
}

const W: u32 = 120;
const H: u32 = 60;

/// The page `body` (the HTML preset, black), laid out, its pictures in.
fn page(body: &str, setup: impl FnOnce(&mut Ui)) -> Ui {
    let src = format!("<link rel=\"preset\" href=\"html\">\n<html><body style=\"margin:0;background:#000\">{body}</body></html>");
    let mut ui = Ui::with_threads(1);
    let pictures = Pictures(png(&ui, 34, 0xFFFF_0000), png(&ui, 8, 0xFF00_00FF));
    ui.set_assets(pictures);
    setup(&mut ui);
    let root = ui.load_markup(&src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    settle(&mut ui);
    ui
}

/// Updates until every picture is decoded (5 s at most).
fn settle(ui: &mut Ui) {
    ui.set_time(0.0);
    ui.update(W as f32, H as f32);
    for _ in 0..5000 {
        if ui.assets_pending() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
        ui.update(W as f32, H as f32);
    }
    ui.update(W as f32, H as f32);
}

fn picture(ui: &mut Ui) -> Surface {
    ui.render(W, H, 1.0)
}

/// The pixels of `color` (0xRRGGBB).
fn count(s: &Surface, color: u32) -> usize {
    pixels(s, |p| p & 0xFF_FFFF == color)
}

/// The pixels for which `f` holds.
fn pixels(s: &Surface, f: impl Fn(u32) -> bool) -> usize {
    (0..s.height()).flat_map(|y| (0..s.width()).map(move |x| (x, y))).filter(|&(x, y)| f(s.pixel(x, y))).count()
}

/// The number of pixels that differ.
fn differ(a: &Surface, b: &Surface) -> usize {
    (0..a.height()).flat_map(|y| (0..a.width()).map(move |x| (x, y))).filter(|&(x, y)| a.pixel(x, y) != b.pixel(x, y)).count()
}

/// The avatar of the probe: a positioned inline-block with `inner` in it.
fn avatar(inner: &str, more: &str) -> String {
    format!("<div style=\"position:relative;display:inline-block;width:32px;height:32px;margin:10px;{more}\">{inner}</div>")
}

const ABS: &str = "position:absolute;left:-1px;top:-1px;width:34px;height:34px";

/// The probe and its variants: the picture is drawn in all of them.
#[test]
fn an_absolute_picture_with_a_z_index_in_a_show_is_drawn() {
    let img = |z: &str, pos: &str| format!("<img alt=\"\" src=\"red.png\" style=\"{pos}{z}\">");
    let cases = [
        ("show, absolute, z-index", avatar(&format!("<show when={{true}}>{}</show>", img(";z-index:1", ABS)), "")),
        ("no show", avatar(&img(";z-index:1", ABS), "")),
        ("show, static", avatar(&format!("<show when={{true}}>{}</show>", img("", "width:34px;height:34px")), "")),
        ("show, absolute, no z-index", avatar(&format!("<show when={{true}}>{}</show>", img("", ABS)), "")),
        ("nested shows", avatar(&format!("<show when={{true}}><show when={{true}}>{}</show></show>", img(";z-index:1", ABS)), "")),
        ("show, z-index 0", avatar(&format!("<show when={{true}}>{}</show>", img(";z-index:0", ABS)), "")),
        ("show, z-index 5", avatar(&format!("<show when={{true}}>{}</show>", img(";z-index:5", ABS)), "")),
        ("show, z-index -1", avatar(&format!("<show when={{true}}>{}</show>", img(";z-index:-1", ABS)), "")),
        ("display: contents span", avatar(&format!("<span style=\"display:contents\">{}</span>", img(";z-index:1", ABS)), "")),
        ("display: contents span in a show", avatar(&format!("<show when={{true}}><span style=\"display:contents\">{}</span></show>", img(";z-index:1", ABS)), "")),
        ("display: contents div", avatar(&format!("<div style=\"display:contents\">{}</div>", img(";z-index:1", ABS)), "")),
        ("span", avatar(&format!("<span>{}</span>", img(";z-index:1", ABS)), "")),
        ("show in a span", avatar(&format!("<span><show when={{true}}>{}</show></span>", img(";z-index:1", ABS)), "")),
        ("text beside the show", avatar(&format!("a<show when={{true}}>{}</show>", img(";z-index:1", ABS)), "color:transparent")),
        ("sticky in a show", avatar(&format!("<show when={{true}}>{}</show>", img(";z-index:1", "position:sticky;top:0;width:34px;height:34px")), "")),
        ("fixed in a show", avatar(&format!("<show when={{true}}>{}</show>", img(";z-index:1", "position:fixed;left:9px;top:9px;width:34px;height:34px")), "")),
        ("an inline-block with a transform in a show", avatar(&format!("<show when={{true}}><span style=\"display:inline-block;transform:translateX(0px)\">{}</span></show>", img(";z-index:1", ABS)), "")),
        ("an inline-block with opacity in a show", avatar(&format!("<show when={{true}}><span style=\"display:inline-block;opacity:0.99\">{}</span></show>", img(";z-index:1", ABS)), "")),
        ("isolated, show", avatar(&format!("<show when={{true}}>{}</show>", img(";z-index:1", ABS)), "isolation:isolate")),
    ];
    let mut failed = Vec::new();
    for (name, body) in &cases {
        let mut ui = page(body, |_| {});
        let s = picture(&mut ui);
        // (red, also a little faded)
        let red = pixels(&s, |p| (p >> 16) & 0xFF > 0xF0 && p & 0xFFFF == 0);
        // (34 x 34, a little less where an edge falls between pixels)
        if red < 30 * 30 {
            failed.push(format!("{name}: {red} red pixels\n{}", ui.dump_tree()));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A span with opacity (a stacking context, drawn by its text) around
/// the picture, with words beside it so that it is a piece of a line:
/// the picture is drawn, faded as without the show (and as a static
/// picture in the span).
#[test]
fn a_span_with_opacity_around_the_picture() {
    let pic = format!("<img alt=\"\" src=\"red.png\" style=\"{ABS};z-index:1\">");
    let span = format!("<span style=\"opacity:0.5\">{pic}</span>");
    let mut with = page(&avatar(&format!("a<show when={{true}}>{span}</show>"), "color:transparent"), |_| {});
    let mut without = page(&avatar(&format!("a{span}"), "color:transparent"), |_| {});
    let (a, b) = (picture(&mut with), picture(&mut without));
    assert_eq!(differ(&a, &b), 0, "{}", with.dump_tree());
    let p = a.pixel(26, 26) & 0xFF_FFFF;
    // a static picture in the span fades too
    let mut fixed = page(&avatar("a<span style=\"opacity:0.5\"><img alt=\"\" src=\"red.png\" style=\"width:34px;height:34px\"></span>", "color:transparent"), |_| {});
    let s = picture(&mut fixed);
    assert!(pixels(&s, |p| p & 0xFF_FFFF == 0xff0000) == 0 && pixels(&s, |p| (p >> 16) & 0xFF > 0x40 && p & 0xFFFF == 0) > 30 * 30, "{}", fixed.dump_tree());
    assert!(p >> 16 > 0x40 && p >> 16 < 0xF0 && p & 0xFFFF == 0, "0x{p:06x}\n{}", with.dump_tree());
}

/// The probe written with a show and without it: the same picture, and
/// the picture is the topmost node in its middle.
#[test]
fn the_show_changes_nothing_of_the_picture() {
    let pic = format!("<img id=\"pic\" alt=\"\" src=\"red.png\" style=\"{ABS};z-index:1\">");
    let mut with = page(&avatar(&format!("<show when={{true}}>{pic}</show>"), ""), |_| {});
    let mut without = page(&avatar(&pic, ""), |_| {});
    assert_eq!(differ(&picture(&mut with), &picture(&mut without)), 0);
    for ui in [&with, &without] {
        let at = ui.node_at(26.0, 26.0);
        assert_eq!(at, ui.select("#pic").unwrap().first().copied(), "{}", ui.dump_tree());
    }
}

/// `z-index: -1` in a show: behind the background of its parent when the
/// parent is no stacking context, in front of it when it is one; as
/// without the show.
#[test]
fn a_negative_z_index_in_a_show_keeps_its_place() {
    let pic = format!("<img alt=\"\" src=\"red.png\" style=\"{ABS};z-index:-1\">");
    for (more, red) in [("background:#00f", false), ("background:#00f;isolation:isolate", true)] {
        let mut with = page(&avatar(&format!("<show when={{true}}>{pic}</show>"), more), |_| {});
        let mut without = page(&avatar(&pic, more), |_| {});
        let (a, b) = (picture(&mut with), picture(&mut without));
        assert_eq!(differ(&a, &b), 0, "{more}:\n{}", with.dump_tree());
        // (the middle of the avatar)
        let want = if red { 0xff0000 } else { 0x0000ff };
        assert_eq!(a.pixel(26, 26) & 0xFF_FFFF, want, "{more}");
    }
}

/// A `<repeat>` of absolute pictures with z-indexes that overlap: drawn
/// in the order of their z-indexes, as the same pictures written out.
#[test]
fn a_repeat_of_absolute_pictures_with_z_indexes() {
    let css = "<style>.p{position:absolute;top:0;width:34px;height:34px}.a{left:0;z-index:3}.b{left:10px;z-index:1}.c{left:20px;z-index:2}</style>";
    let with = format!("{css}<div style=\"position:relative;width:60px;height:34px\"><repeat each={{rows}}><img alt=\"\" src={{item.src}} class={{item.c}}></repeat></div>");
    let without = format!("{css}<div style=\"position:relative;width:60px;height:34px\"><img alt=\"\" src=\"red.png\" class=\"p a\"><img alt=\"\" src=\"blue.png\" class=\"p b\"><img alt=\"\" src=\"red.png\" class=\"p c\"></div>");
    let rows = |ui: &mut Ui| {
        let r = [("a", "red.png", "p a"), ("b", "blue.png", "p b"), ("c", "red.png", "p c")];
        ui.set_list("rows", r.iter().map(|(k, s, c)| Row::new(*k).with("src", *s).with("c", *c)).collect());
    };
    let mut a = page(&with, rows);
    let mut b = page(&without, |_| {});
    let (pa, pb) = (picture(&mut a), picture(&mut b));
    assert_eq!(differ(&pa, &pb), 0, "{}", a.dump_tree());
    // the blue one (z-index 1) is under both red ones
    assert!(count(&pa, 0x0000ff) == 0, "{}", a.dump_tree());
}

/// The show turned off and on again: the picture of each step is the one
/// of a fresh page in that state.
#[test]
fn toggling_the_show_draws_as_a_fresh_page() {
    let body = avatar(&format!("<show when={{on}}><img alt=\"\" src=\"red.png\" style=\"{ABS};z-index:1\"></show>"), "");
    let mut ui = page(&body, |ui| ui.set_data("on", true));
    for (step, on) in [false, true, false, true].into_iter().enumerate() {
        ui.set_data("on", on);
        settle(&mut ui);
        let got = picture(&mut ui);
        let mut fresh = page(&body, |ui| ui.set_data("on", on));
        let want = picture(&mut fresh);
        assert_eq!(differ(&got, &want), 0, "step {step} (on: {on}):\n{}", ui.dump_tree());
        assert_eq!(count(&got, 0xff0000) > 0, on, "step {step}");
    }
}

/// A table of boxes that overlap (positioned with z-indexes, negative
/// too, and static ones), each wrapped in zero to three nodes with no box
/// (bare shows, `display: contents` spans and divs) at random: the
/// picture is the one without the wrappers. `RF_SEED`, `RF_CASES`.
#[test]
fn wrappers_without_a_box_keep_the_paint_order() {
    let cases: u64 = rf_util::env::number("RF_CASES").unwrap_or(40);
    let first: u64 = rf_util::env::number("RF_SEED").unwrap_or(1);
    let colors = ["#f00", "#0f0", "#00f", "#ff0", "#0ff", "#f0f"];
    let zs = ["", ";z-index:-1", ";z-index:0", ";z-index:1", ";z-index:2"];
    let positions = ["position:absolute", "position:relative", "position:sticky", ""];
    for seed in first..first + cases {
        let mut r = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = |n: usize| {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            (r % n as u64) as usize
        };
        // the parent: a stacking context or not, with a background or not,
        // or a 3D space (`preserve-3d`, the perspective above it) with
        // boxes turned in it
        let parent = ["", "isolation:isolate;", "background:#888;", "background:#888;isolation:isolate;", "transform-style:preserve-3d;"][next(5)];
        let space = parent.starts_with("transform-style");
        let line = next(2) == 0;
        let mut plain = String::new();
        let mut wrapped = String::new();
        for k in 0..2 + next(4) {
            let (x, y) = (next(40), next(20));
            let pos = positions[next(positions.len())];
            let z = if pos.is_empty() { "" } else { zs[next(zs.len())] };
            let (w, h) = (20 + next(30), 15 + next(25));
            let turn = if space { ["", ";transform:rotateY(50deg)", ";transform:rotateY(-60deg)", ";transform:rotateX(40deg) translateZ(10px)"][next(4)] } else { "" };
            // an img (a box in a line of text), a span block or a button
            let el = match next(3) {
                0 => {
                    let src = if next(2) == 0 { "red.png" } else { "blue.png" };
                    format!("<img alt=\"\" src=\"{src}\" style=\"{pos};left:{x}px;top:{y}px;width:{w}px;height:{h}px{z}{turn}\">")
                }
                1 => format!("<span style=\"display:inline-block;{pos};left:{x}px;top:{y}px;width:{w}px;height:{h}px;background:{}{z}{turn}\"></span>", colors[k % colors.len()]),
                _ => format!("<button type=\"button\" style=\"{pos};left:{x}px;top:{y}px;width:{w}px;height:{h}px;padding:0;border:0;background:{}{z}{turn}\"></button>", colors[k % colors.len()]),
            };
            plain.push_str(&el);
            let mut el = el;
            for _ in 0..next(4) {
                // (a span with `display: contents` only in a line with
                // words, and no div with it: the markup decides by the tag
                // what is a line, and a div is a block, which splits it)
                el = match next(2) {
                    1 if line => format!("<span style=\"display:contents\">{el}</span>"),
                    _ => format!("<show when={{true}}>{el}</show>"),
                };
            }
            wrapped.push_str(&el);
        }
        // (loose text makes the boxes pieces of a line)
        let text = if line { "<span style=\"color:transparent\">a</span>" } else { "" };
        let page_of = |inner: &str| format!("<div style=\"perspective:200px\"><div style=\"position:relative;width:100px;height:50px;{parent}\">{text}{inner}</div></div>");
        let (a, b) = (page_of(&plain), page_of(&wrapped));
        let mut pa = page(&a, |_| {});
        let mut pb = page(&b, |_| {});
        let n = differ(&picture(&mut pa), &picture(&mut pb));
        assert_eq!(n, 0, "seed {seed}: {n} pixels differ\nwithout wrappers: {a}\nwith wrappers: {b}\n{}\n{}", pa.dump_tree(), pb.dump_tree());
    }
}

const SHELF: &str = "<style>.stage{display:flex;padding:5px 20px;perspective:150px}.book{position:relative;width:40px;height:50px;transform-style:preserve-3d}.spine{position:absolute;top:0;left:5px;width:30px;height:100%;padding:0;border:0;background:#0f0;backface-visibility:hidden;transform:rotateY(-60deg)}</style>";

/// The 3D shelf of gap 300 (litty's Play page): in a `preserve-3d` book,
/// a spine turned -60deg in a `<show>` (a button, which makes the show a
/// piece of a line; next to a false show that holds a button; beside
/// words; in a repeat) is turned in 3D as without the show: the same
/// picture, the same box on screen, hit where it is drawn.
#[test]
fn a_show_in_a_3d_space_keeps_it() {
    let spine = |tag: &str| format!("<{tag} id=\"s\" class=\"spine\"></{tag}>");
    let page_of = |book: &str| format!("{SHELF}<div class=\"stage\"><div class=\"book\">{book}</div></div>");
    let button = spine("button");
    let words = "<span style=\"color:transparent\">a</span>";
    let cases = [
        (format!("<show when={{true}}>{button}</show>"), button.clone()),
        (format!("<show when={{true}}><show when={{true}}>{button}</show></show>"), button.clone()),
        (format!("<show when={{true}}>{}</show><show when={{false}}>{button}</show>", spine("span")), spine("span")),
        (format!("<span style=\"display:contents\">{button}</span>"), button.clone()),
        (format!("{words}<show when={{true}}>{button}</show>"), format!("{words}{button}")),
        ("<repeat each={rows}><button id={item.id} class=\"spine\"></button></repeat>".to_string(), button.clone()),
    ];
    let rows = |ui: &mut Ui| ui.set_list("rows", vec![Row::new("s").with("id", "s")]);
    for (with, without) in &cases {
        let mut a = page(&page_of(with), rows);
        let mut b = page(&page_of(without), |_| {});
        let (pa, pb) = (picture(&mut a), picture(&mut b));
        assert_eq!(differ(&pa, &pb), 0, "{with}\n{}\n{}", a.dump_tree(), b.dump_tree());
        // turned: narrower than the flat 30 px box, taller at its near edge
        let id = a.select("#s").unwrap()[0];
        let r = a.screen_rect(id).unwrap();
        let other = b.screen_rect(b.select("#s").unwrap()[0]).unwrap();
        assert!(r.width < 25.0 && r.height > 50.0, "{with}: {r:?}\n{}", a.dump_tree());
        assert_eq!(format!("{r:?}"), format!("{other:?}"), "{with}");
        // hit where it is drawn
        let (mx, my) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        assert_eq!(a.node_at(mx, my), Some(id), "{with}: {mx} {my}");
    }
}

/// The shelf's shows turned off and on: each step draws as a fresh page,
/// the spine turned whenever it is there.
#[test]
fn toggling_a_show_in_a_3d_space_draws_as_a_fresh_page() {
    let body = format!("{SHELF}<div class=\"stage\"><div class=\"book\"><show when={{on}}><button class=\"spine\"></button></show><show when={{!on}}><span class=\"spine\"></span></show></div></div>");
    let mut ui = page(&body, |ui| ui.set_data("on", false));
    for (step, on) in [true, false, true].into_iter().enumerate() {
        ui.set_data("on", on);
        settle(&mut ui);
        let got = picture(&mut ui);
        let mut fresh = page(&body, |ui| ui.set_data("on", on));
        assert_eq!(differ(&got, &picture(&mut fresh)), 0, "step {step} (on: {on}):\n{}", ui.dump_tree());
        let r = ui.screen_rect(ui.select(".spine").unwrap()[0]).unwrap();
        assert!(r.width < 25.0, "step {step}: {r:?}\n{}", ui.dump_tree());
    }
}
