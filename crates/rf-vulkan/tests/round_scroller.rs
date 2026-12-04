//! A scroll container with round corners and a border, with rows that
//! fill its width: each row has a button under its front (a row that
//! swipes to show an action). As in a browser, the content is cut at the
//! curve as one picture, so nothing of the hidden buttons shows at the
//! corners (it showed as a faint arc in the button's color). The border
//! shows on all four edges and corners, and the rows stay inside it (in
//! the padding box). On Vulkan and on the CPU, at 1, 2 and 3 pixels per
//! point, at the top, scrolled, between rows and at the end.

use renderfi::{Surface, Ui};
use rf_vulkan::{VulkanOptions, VulkanRenderer};

const PAGE: u32 = 0xFF20_2428;
const BORDER: u32 = 0xFFC0_4040;

/// `under`: the rows have the blue buttons under their fronts.
fn page(under: bool, border: bool) -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let border = if border { "border: 3px solid #c04040" } else { "" };
    let css = format!(
        "#list {{ position: absolute; left: 20; top: 20; width: 200; height: 120; border-radius: 10; overflow-y: auto; flex-direction: column; background-color: #181a1e; {border} }}
         .item {{ flex-shrink: 0; height: 48; border-bottom: 1px solid #3a3e46 }}
         .under {{ position: absolute; inset: 0; flex-direction: row; justify-content: flex-end }}
         .act {{ width: 140; height: 100%; background-color: #3a7bff }}
         .front {{ position: absolute; inset: 0; background-color: #262a30 }}"
    );
    ui.set_stylesheet("t", &css).unwrap();
    let row = if under { r#"<box class="item"><box class="under"><box class="act"/></box><box class="front"/></box>"# } else { r#"<box class="item"><box class="front"/></box>"# };
    let markup = format!(r#"<box style="width: 240; height: 160; background-color: #202428"><box id="list">{}</box></box>"#, row.repeat(8));
    let root = ui.load_markup(&markup).unwrap();
    ui.set_root(root).unwrap();
    ui.update(240.0, 160.0);
    ui
}

/// The pictures of the page on the CPU and (with a device) on Vulkan.
fn pictures(ui: &mut Ui, scale: f32, gpu: &mut Option<VulkanRenderer>) -> Vec<(&'static str, Surface)> {
    let (w, h) = ((240.0 * scale) as u32, (160.0 * scale) as u32);
    let (list, fonts) = ui.prepare_frame(240.0, 160.0);
    let mut cpu = Surface::new(w, h);
    rf_render::FatmapRenderer::new(0).render(list, fonts, &mut cpu, scale, PAGE);
    let mut out = vec![("CPU", cpu)];
    if let Some(gpu) = gpu.as_mut() {
        out.push(("Vulkan", gpu.render_to_surface(list, fonts, w, h, scale, PAGE).expect("Vulkan renders")));
    }
    out
}

fn near(a: u32, b: u32, by: i32) -> bool {
    (0..4).all(|i| ((a >> (i * 8)) as u8 as i32 - (b >> (i * 8)) as u8 as i32).abs() <= by)
}

#[test]
fn a_round_scroller_cuts_its_rows_as_one_picture_inside_its_border() {
    let mut gpu = match VulkanRenderer::new(&VulkanOptions::default()) {
        Ok(r) => Some(r),
        Err(e) => {
            eprintln!("SKIPPED Vulkan: no device ({e})");
            None
        }
    };
    let mut failed = Vec::new();
    for border in [false, true] {
        for scroll in [0.0f32, 48.0, 31.4, 1000.0] {
            for scale in [1.0f32, 2.0, 3.0] {
                let mut shown = Vec::new();
                for under in [false, true] {
                    let mut ui = page(under, border);
                    let list = ui.find("list").unwrap();
                    ui.set_scroll_offset(list, 0.0, scroll);
                    ui.update(240.0, 160.0);
                    shown.push(pictures(&mut ui, scale, &mut gpu));
                }
                let at = |x: f32, y: f32| ((x * scale) as u32, (y * scale) as u32);
                let case = format!("border {border}, scroll {scroll}, scale {scale}");
                for ((name, plain), (_, with)) in shown[0].iter().zip(&shown[1]) {
                    // the buttons are all under the fronts: the same picture
                    let (w, h) = (plain.width(), plain.height());
                    let leaks: Vec<(u32, u32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| plain.pixel(x, y) != with.pixel(x, y)).collect();
                    if let Some(&(x, y)) = leaks.first() {
                        failed.push(format!("{name}, {case}: the buttons under the rows show at {} pixels, first at {x}, {y}: {:08x} for {:08x}", leaks.len(), with.pixel(x, y), plain.pixel(x, y)));
                    }
                    if !border {
                        continue;
                    }
                    // the border in the middle of each edge (the rows and the
                    // scroll bar are inside it), and on the curve of each corner
                    let edges = [(120.0, 21.5), (218.5, 80.0), (120.0, 138.5), (21.5, 80.0)];
                    let curves = [(23.75, 23.75), (216.25, 23.75), (216.25, 136.25), (23.75, 136.25)];
                    for (x, y) in edges.into_iter().chain(curves) {
                        let (px, py) = at(x, y);
                        let p = with.pixel(px, py);
                        if !near(p, BORDER, 40) {
                            failed.push(format!("{name}, {case}: no border at {x}, {y}: {p:08x}"));
                        }
                    }
                    // the rows start right inside the border
                    let (px, py) = at(23.5, 44.0);
                    let inside = with.pixel(px, py);
                    if near(inside, BORDER, 40) {
                        failed.push(format!("{name}, {case}: the border is wider than 3 pixels: {inside:08x} at 23.5, 44"));
                    }
                }
            }
        }
    }
    assert!(failed.is_empty(), "{} failures:\n{}", failed.len(), failed.join("\n"));
}
