//! Milestone 1 acceptance mock: the 3D modeler layout, rendered headlessly.
//!
//!   cargo run --release -p renderfi --example modeler [-- out/modeler.png [scale]]
//!
//! Static for now (viewports are placeholders); later milestones replace them
//! with live 3D views, docking, the outliner, inspector and the animator.

use renderfi::{NodeId, Ui};
use std::time::Instant;

const BG: &str = "#1d1f23";
const PANEL: &str = "#26282d";
const HEADER: &str = "#2f3238";
const LINE: &str = "#3a3d44";
const ACCENT: &str = "#4a8cff";
const MUTED: &str = "#9aa0aa";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args.get(1).cloned().unwrap_or_else(|| "out/modeler.png".into());
    let scale: f32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1.0);
    if let Some(dir) = std::path::Path::new(&out).parent() {
        std::fs::create_dir_all(dir).ok();
    }

    let t0 = Instant::now();
    let mut ui = Ui::new();
    let root = build(&mut ui).expect("build UI");
    ui.set_root(root).unwrap();
    let build_us = t0.elapsed().as_micros();

    let (w, h) = (1600, 1000);
    let stats = ui.render_to_image(&out, &renderfi::ImageOptions { scale, ..renderfi::ImageOptions::new(w, h) }).expect("write png");
    // a second frame with no changes reuses layout
    let t1 = Instant::now();
    let again = ui.update(w as f32, h as f32);
    let idle_us = t1.elapsed().as_micros();

    println!("wrote {out} ({}x{} @{scale}x)", w, h);
    println!("  build tree     {build_us:>6} us");
    println!("  nodes          {:>6}", stats.nodes);
    println!("  style+layout   {:>6} us", stats.layout_micros);
    println!("  display list   {:>6} us ({} commands)", stats.display_list_micros, stats.commands);
    println!("  render (cpu)   {:>6} us ({} glyphs)", stats.render_micros, stats.glyphs);
    println!("  idle frame     {:>6} us (relayout: {})", idle_us, again.relayout);
    if std::env::var("RF_DUMP").is_ok() {
        print!("{}", ui.dump_tree());
    }
}

fn build(ui: &mut Ui) -> Result<NodeId, renderfi::Error> {
    let root = ui.add(None, "box", &format!("flex-direction: column; background-color: {BG}; color: #d8dbe0; font-size: 12"))?;
    ui.set(root, "id", "root")?;

    menubar(ui, root)?;
    toolbar(ui, root)?;

    let body = ui.add(Some(root), "box", "flex-grow: 1; flex-direction: row; min-height: 0")?;
    tools(ui, body)?;
    viewports(ui, body)?;
    inspector(ui, body)?;

    animator(ui, root)?;
    statusbar(ui, root)?;
    Ok(root)
}

fn menubar(ui: &mut Ui, root: NodeId) -> Result<(), renderfi::Error> {
    let bar = ui.add(Some(root), "box", &format!("height: 26; flex-direction: row; align-items: center; padding: 0 8; gap: 16; background-color: {HEADER}"))?;
    ui.set(bar, "id", "menubar")?;
    ui.add_text(bar, "renderfi Modeler", &format!("font-weight: bold; color: {ACCENT}"))?;
    for m in ["File", "Edit", "Add", "Object", "Mesh", "Render", "Window", "Help"] {
        ui.add_text(bar, m, "")?;
    }
    Ok(())
}

fn button(ui: &mut Ui, parent: NodeId, label: &str, active: bool) -> Result<NodeId, renderfi::Error> {
    let bg = if active { ACCENT } else { "#383b42" };
    let b = ui.add(
        Some(parent),
        "box",
        &format!("padding: 4 10; border-radius: 4; background-color: {bg}; border-width: 1; border-color: #00000040; justify-content: center; align-items: center"),
    )?;
    ui.add_text(b, label, if active { "color: #ffffff" } else { "" })?;
    Ok(b)
}

fn toolbar(ui: &mut Ui, root: NodeId) -> Result<(), renderfi::Error> {
    let bar = ui.add(
        Some(root),
        "box",
        &format!("height: 38; flex-direction: row; align-items: center; padding: 0 8; gap: 6; background-color: {PANEL}; border-width: 0"),
    )?;
    ui.set(bar, "id", "toolbar")?;
    for (i, l) in ["Select", "Move", "Rotate", "Scale"].iter().enumerate() {
        button(ui, bar, l, i == 1)?;
    }
    ui.add(Some(bar), "box", &format!("width: 1; height: 22; background-color: {LINE}; margin: 0 6"))?;
    button(ui, bar, "Snap: Grid", false)?;
    button(ui, bar, "Pivot: Median", false)?;
    ui.add(Some(bar), "box", "flex-grow: 1")?;
    button(ui, bar, "Solid", true)?;
    button(ui, bar, "Wire", false)?;
    button(ui, bar, "Material", false)?;
    Ok(())
}

fn tools(ui: &mut Ui, body: NodeId) -> Result<(), renderfi::Error> {
    let col = ui.add(
        Some(body),
        "box",
        &format!("width: 46; flex-direction: column; align-items: center; padding: 8 0; gap: 6; background-color: {PANEL}"),
    )?;
    ui.set(col, "id", "tools")?;
    for (i, t) in ["S", "M", "R", "Sc", "Ex", "In", "Kn", "Lp"].iter().enumerate() {
        let b = ui.add(
            Some(col),
            "box",
            &format!(
                "width: 32; height: 32; border-radius: 6; justify-content: center; align-items: center; background-color: {}",
                if i == 1 { ACCENT } else { "#34373d" }
            ),
        )?;
        ui.add_text(b, t, "font-weight: bold; font-size: 11")?;
    }
    Ok(())
}

fn viewports(ui: &mut Ui, body: NodeId) -> Result<(), renderfi::Error> {
    let grid = ui.add(Some(body), "box", "flex-grow: 1; flex-direction: column; gap: 2; padding: 2; min-width: 0")?;
    ui.set(grid, "id", "viewports")?;
    let names = [["Top", "Front"], ["Right", "Perspective"]];
    for row_names in names {
        let row = ui.add(Some(grid), "box", "flex-grow: 1; flex-direction: row; gap: 2; min-height: 0")?;
        for name in row_names {
            let persp = name == "Perspective";
            let vp = ui.add(
                Some(row),
                "box",
                &format!(
                    "flex-grow: 1; flex-basis: 0; overflow: hidden; border-radius: 3; border-width: 1; border-color: {}; background-color: {}; background-gradient-to: {}",
                    if persp { ACCENT } else { LINE },
                    if persp { "#3b4150" } else { "#2c2f36" },
                    if persp { "#22252b" } else { "#26292f" },
                ),
            )?;
            ui.set(vp, "id", format!("viewport-{}", name.to_lowercase()))?;
            // header overlay
            let head = ui.add(Some(vp), "box", "position: absolute; left: 8; top: 6; flex-direction: row; gap: 8")?;
            ui.add_text(head, name, "font-weight: bold")?;
            ui.add_text(head, if persp { "User Persp · Solid" } else { "Orthographic" }, &format!("color: {MUTED}"))?;
            // fake grid lines
            for i in 1..8 {
                let pct = i as f32 * 12.5;
                ui.add(Some(vp), "box", &format!("position: absolute; left: 0; right: 0; top: {pct}%; height: 1; background-color: #ffffff0d"))?;
                ui.add(Some(vp), "box", &format!("position: absolute; top: 0; bottom: 0; left: {pct}%; width: 1; background-color: #ffffff0d"))?;
            }
            // axis lines
            ui.add(Some(vp), "box", "position: absolute; left: 0; right: 0; top: 50%; height: 2; background-color: #c8404066")?;
            ui.add(Some(vp), "box", "position: absolute; top: 0; bottom: 0; left: 50%; width: 2; background-color: #40c84066")?;
            // a "selected object"
            ui.add(
                Some(vp),
                "box",
                &format!("position: absolute; left: 42%; top: 38%; width: 16%; height: 24%; border-radius: {}; background-color: #8a8f9a; border-width: 2; border-color: #ffa040", if persp { 10 } else { 2 }),
            )?;
        }
    }
    Ok(())
}

fn section(ui: &mut Ui, parent: NodeId, title: &str, open: bool) -> Result<NodeId, renderfi::Error> {
    let head = ui.add(
        Some(parent),
        "box",
        &format!("height: 24; flex-direction: row; align-items: center; padding: 0 8; gap: 6; background-color: {HEADER}; border-radius: 3"),
    )?;
    ui.add_text(head, if open { "▾" } else { "▸" }, &format!("color: {MUTED}"))?;
    ui.add_text(head, title, "font-weight: bold")?;
    let body = ui.add(Some(parent), "box", &format!("flex-direction: column; padding: 6 8; gap: 4; display: {}", if open { "flex" } else { "none" }))?;
    Ok(body)
}

fn field(ui: &mut Ui, parent: NodeId, label: &str, values: &[&str]) -> Result<(), renderfi::Error> {
    let row = ui.add(Some(parent), "box", "flex-direction: row; align-items: center; gap: 4; height: 22")?;
    ui.add_text(row, label, &format!("width: 72; color: {MUTED}"))?;
    for (i, v) in values.iter().enumerate() {
        let c = ["#c85050", "#50b450", "#5080dc", "#888888"][i.min(3)];
        let f = ui.add(
            Some(row),
            "box",
            &format!("flex-grow: 1; flex-basis: 0; height: 20; padding: 0 6; border-radius: 3; background-color: #1b1d21; border-width: 1; border-color: {c}55; justify-content: flex-end; align-items: center"),
        )?;
        ui.add_text(f, v, "font-family: mono; font-size: 11; text-align: end")?;
    }
    Ok(())
}

fn inspector(ui: &mut Ui, body: NodeId) -> Result<(), renderfi::Error> {
    let panel = ui.add(
        Some(body),
        "box",
        &format!("width: 320; flex-direction: column; padding: 6; gap: 4; background-color: {PANEL}; overflow: hidden"),
    )?;
    ui.set(panel, "id", "inspector")?;

    let outliner = section(ui, panel, "Outliner", true)?;
    let items = [
        (0, "Scene Collection", false),
        (1, "Camera", false),
        (1, "Light", false),
        (1, "Cube", true),
        (2, "Bevel modifier", false),
        (1, "Suzanne", false),
        (1, "Ground plane", false),
    ];
    for (depth, name, sel) in items {
        let row = ui.add(
            Some(outliner),
            "box",
            &format!(
                "height: 20; flex-direction: row; align-items: center; padding: 0 0 0 {}; border-radius: 3; background-color: {}",
                6 + depth * 14,
                if sel { "#4a8cff55" } else { "transparent" }
            ),
        )?;
        ui.add_text(row, name, if sel { "color: #ffffff" } else { "" })?;
    }

    let tr = section(ui, panel, "Transform", true)?;
    field(ui, tr, "Location", &["0.000", "1.250", "0.000"])?;
    field(ui, tr, "Rotation", &["0°", "45°", "0°"])?;
    field(ui, tr, "Scale", &["1.000", "1.000", "1.000"])?;
    field(ui, tr, "Dimensions", &["2.00 m", "2.00 m", "2.00 m"])?;

    let mat = section(ui, panel, "Material", true)?;
    let sw = ui.add(Some(mat), "box", "flex-direction: row; gap: 8; align-items: center")?;
    ui.add(Some(sw), "box", "width: 40; height: 40; border-radius: 20; background-color: #e0a060; background-gradient-to: #6a3a18")?;
    let txt = ui.add(Some(sw), "box", "flex-direction: column; flex-grow: 1; flex-basis: 0; min-width: 0")?;
    ui.add_text(txt, "Copper (Principled)", "font-weight: bold")?;
    ui.add_text(txt, "Metallic 1.0 · Roughness 0.35 · IOR 1.45. Text wraps inside the panel when it is long enough.", &format!("color: {MUTED}"))?;

    section(ui, panel, "Modifiers", false)?;
    section(ui, panel, "Physics", false)?;
    section(ui, panel, "Render", false)?;
    Ok(())
}

fn animator(ui: &mut Ui, root: NodeId) -> Result<(), renderfi::Error> {
    let anim = ui.add(Some(root), "box", &format!("height: 190; flex-direction: column; background-color: {PANEL}; border-width: 0"))?;
    ui.set(anim, "id", "animator")?;
    let bar = ui.add(Some(anim), "box", &format!("height: 30; flex-direction: row; align-items: center; gap: 6; padding: 0 8; background-color: {HEADER}"))?;
    for (i, l) in ["|<", "<", "Play", ">", ">|"].iter().enumerate() {
        button(ui, bar, l, i == 2)?;
    }
    ui.add_text(bar, "Frame 48 / 250", "font-family: mono; margin: 0 12")?;
    ui.add(Some(bar), "box", "flex-grow: 1")?;
    button(ui, bar, "Dope Sheet", true)?;
    button(ui, bar, "Graph Editor", false)?;

    let body = ui.add(Some(anim), "box", "flex-grow: 1; flex-direction: row; min-height: 0")?;
    let names = ui.add(Some(body), "box", &format!("width: 160; flex-direction: column; padding: 22 0 0 0; background-color: {BG}"))?;
    let tracks = ui.add(Some(body), "box", "flex-grow: 1; flex-direction: column; overflow: hidden")?;
    // ruler
    let ruler = ui.add(Some(tracks), "box", &format!("height: 22; background-color: {HEADER}"))?;
    for i in 0..=25 {
        let x = i as f32 * 4.0;
        ui.add(Some(ruler), "box", &format!("position: absolute; left: {x}%; bottom: 0; width: 1; height: {}; background-color: {MUTED}", if i % 5 == 0 { 10 } else { 5 }))?;
        if i % 5 == 0 {
            let l = ui.add(Some(ruler), "box", &format!("position: absolute; left: {}%; top: 2", x + 0.3))?;
            ui.add_text(l, &(i * 10).to_string(), &format!("font-size: 10; color: {MUTED}"))?;
        }
    }
    let track_names = ["Cube · Location", "Cube · Rotation", "Cube · Scale", "Camera · Focal", "Light · Power"];
    for (ti, name) in track_names.iter().enumerate() {
        let n = ui.add(Some(names), "box", &format!("height: 24; padding: 0 8; align-items: center; background-color: {}", if ti % 2 == 0 { "#ffffff05" } else { "transparent" }))?;
        ui.add_text(n, name, "")?;
        let t = ui.add(Some(tracks), "box", &format!("height: 24; background-color: {}", if ti % 2 == 0 { "#ffffff05" } else { "transparent" }))?;
        for k in 0..6 {
            let x = 4.0 + ((k * 17 + ti * 7) % 90) as f32;
            ui.add(
                Some(t),
                "box",
                &format!("position: absolute; left: {x}%; top: 7; width: 10; height: 10; border-radius: 5; background-color: {}; border-width: 1; border-color: #00000080", if ti == 0 && k == 2 { "#ffa040" } else { "#c8ccd4" }),
            )?;
        }
    }
    // playhead
    ui.add(Some(tracks), "box", &format!("position: absolute; left: 19.2%; top: 0; bottom: 0; width: 2; background-color: {ACCENT}"))?;
    Ok(())
}

fn statusbar(ui: &mut Ui, root: NodeId) -> Result<(), renderfi::Error> {
    let bar = ui.add(Some(root), "box", &format!("height: 22; flex-direction: row; align-items: center; gap: 16; padding: 0 10; background-color: {HEADER}"))?;
    ui.set(bar, "id", "statusbar")?;
    ui.add_text(bar, "Cube selected · Verts 8 · Faces 6 · Tris 12", &format!("color: {MUTED}"))?;
    ui.add(Some(bar), "box", "flex-grow: 1")?;
    ui.add_text(bar, "backend: fatmap (CPU) · milestone 1", &format!("color: {MUTED}; font-family: mono"))?;
    Ok(())
}
