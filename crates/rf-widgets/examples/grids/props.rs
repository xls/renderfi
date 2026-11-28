//! The property grid: an app object described by a schema (with two
//! objects selected, so some values are mixed), and a UI node shown through
//! reflection. Also prints how long a schema of 500 fields takes.

use crate::guide::{BASE_CSS, THEME_DARK, THEME_LIGHT};
use renderfi::Ui;
use rf_widgets::Widgets;
use rf_widgets::property_grid::{Category, Field, PropValue, PropertyObject, PropertySchema};
use std::time::{Duration, Instant};

const W: f32 = 760.0;
const H: f32 = 600.0;

const PAGE: &str = r##"
<box class="app" style="flex-direction: row; gap: 12; width: 760; height: 600; padding: 12">
  <box class="card" style="width: 330; padding: 0; gap: 0; overflow: hidden">
    <text class="head">Light.003 and 1 more</text>
    <property-grid id="object" schema="light" search style="flex-grow: 1; min-height: 0"/>
  </box>
  <box class="card" style="flex-grow: 1; flex-basis: 0; padding: 0; gap: 0; overflow: hidden">
    <text class="head">node: slider #volume</text>
    <property-grid id="node" style="flex-grow: 1; min-height: 0"/>
  </box>
  <slider id="volume" value="0.4" style="position: absolute; left: -400; width: 100"/>
</box>"##;

const CSS: &str = r#"
.head { height: 28; flex-shrink: 0; padding: 6 10; font-weight: bold; background-color: var(--header); color: var(--fg) }
"#;

/// What the app edits. The grid never sees this type: only values by id.
#[derive(Clone, Copy)]
struct Light {
    kind: &'static str,
    location: [f64; 3],
    rotation: [f64; 3],
    color: u32,
    power: f64,
    angle: f64,
    shadows: bool,
    samples: i64,
    cookie: &'static str,
}

impl PropertyObject for Light {
    fn property(&self, id: &str) -> Option<PropValue> {
        Some(match id {
            "name" => "Light.003".into(),
            "kind" => self.kind.into(),
            "location" => self.location.into(),
            "rotation" => self.rotation.into(),
            "color" => self.color.into(),
            "power" => self.power.into(),
            "angle" => self.angle.into(),
            "blend" => 0.15.into(),
            "shadows" => self.shadows.into(),
            "samples" => self.samples.into(),
            "bias" => 0.002.into(),
            "cookie" => self.cookie.into(),
            "falloff.start" => 0.5.into(),
            "falloff.end" => 12.0.into(),
            "falloff.smooth" => true.into(),
            "energy" => (self.power * 0.0795).into(),
            _ => return None,
        })
    }
}

pub fn light_schema() -> PropertySchema {
    PropertySchema::new()
        .category(
            Category::new("object", "Object")
                .field(Field::text("name", "Name"))
                .field(Field::vec3("location", "Location").unit(" m").step(0.1).precision(2).labels(&["X", "Y", "Z"]).default([0.0, 0.0, 0.0]))
                .field(Field::vec3("rotation", "Rotation").unit("°").step(5.0).precision(0).labels(&["X", "Y", "Z"]).default([0.0, 0.0, 0.0])),
        )
        .category(
            Category::new("light", "Light")
                .field(Field::choice("kind", "Type", &[("point", "Point"), ("spot", "Spot"), ("sun", "Sun")]).default("point"))
                .field(Field::color("color", "Color").default(0xFFFF_FFFFu32))
                .field(Field::number("power", "Power").range(0.0, 10000.0).step(10.0).precision(0).unit(" W").default(1000.0))
                .field(Field::angle("angle", "Spot Size").range(1.0, 180.0).default(45.0).visible_when("kind", "spot"))
                .field(Field::number("blend", "Blend").range(0.0, 1.0).step(0.01).slider().default(0.15).visible_when("kind", "spot"))
                .field(Field::number("energy", "Radiant Energy").unit(" W/sr").precision(1).read_only().doc("Computed from the power."))
                .field(Field::path("cookie", "Cookie")),
        )
        .category(
            Category::new("shadow", "Shadow")
                .field(Field::bool("shadows", "Cast Shadows").default(true))
                .field(Field::int("samples", "Samples").range(1.0, 64.0).default(8).visible_when("shadows", true))
                .field(Field::number("bias", "Bias").step(0.001).precision(3).default(0.002).visible_when("shadows", true))
                .field(Field::group(
                    "falloff",
                    "Falloff",
                    vec![Field::number("falloff.start", "Start").unit(" m").precision(2), Field::number("falloff.end", "End").unit(" m").precision(2), Field::bool("falloff.smooth", "Smooth")],
                )),
        )
        .category(Category::new("custom", "Custom Properties").collapsed().field(Field::text("note", "Note")))
}

pub fn run() {
    for (theme, css) in [("dark", THEME_DARK), ("light", THEME_LIGHT)] {
        let mut ui = Ui::with_threads(0);
        ui.set_time(0.0);
        rf_widgets::register(&mut ui).unwrap();
        ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
        ui.set_stylesheet("theme", css).unwrap();
        ui.set_stylesheet("base", BASE_CSS).unwrap();
        ui.set_stylesheet("page", CSS).unwrap();
        ui.set_schema("light", light_schema());
        let root = ui.load_markup(PAGE).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        let mut w = Widgets::new(&mut ui).unwrap();
        frame(&mut ui, &mut w);

        // two lights are selected: what differs shows as "—"
        let a = Light { kind: "spot", location: [1.5, 0.0, 4.2], rotation: [0.0, 35.0, 90.0], color: 0xFFFF_D28A, power: 800.0, angle: 45.0, shadows: true, samples: 8, cookie: "textures/window.png" };
        let b = Light { location: [-2.0, 0.0, 4.2], rotation: [0.0, 35.0, 15.0], power: 1200.0, ..a };
        let object = ui.find("object").unwrap();
        w.property_grid_mut(object).unwrap().show(&[&a, &b]);
        // the other grid shows a UI node through reflection
        let (node, volume) = (ui.find("node").unwrap(), ui.find("volume").unwrap());
        w.inspect(&mut ui, node, &[volume]).unwrap();
        for id in ["Flex", "Grid"] {
            w.property_grid_mut(node).unwrap().set_collapsed(id, true);
        }
        frame(&mut ui, &mut w);
        ui.set_time(1.0); // past the slides
        frame(&mut ui, &mut w);

        let path = format!("out/grids-props-{theme}.png");
        ui.render_to_image(&path, &renderfi::ImageOptions::new(W as u32, H as u32)).unwrap();
        for warning in ui.take_warnings() {
            eprintln!("props: {warning}");
        }
        println!("{path}");
    }
    timings();
}

fn frame(ui: &mut Ui, w: &mut Widgets) {
    for _ in 0..3 {
        ui.update(W, H);
        w.frame(ui);
    }
    ui.update(W, H);
}

/// 10 categories of 50 fields of mixed kinds.
fn big_schema() -> PropertySchema {
    let mut schema = PropertySchema::new();
    for c in 0..10 {
        let mut cat = Category::new(&format!("c{c}"), &format!("Category {c}"));
        for i in 0..50 {
            let id = format!("f{}", c * 50 + i);
            cat = cat.field(match i % 5 {
                0 => Field::number(&id, "Number").unit(" m"),
                1 => Field::bool(&id, "Flag"),
                2 => Field::vec3(&id, "Vector"),
                3 => Field::color(&id, "Color"),
                _ => Field::choice(&id, "Choice", &[("a", "A"), ("b", "B")]),
            });
        }
        schema = schema.category(cat);
    }
    schema
}

/// The shortest of 20 runs.
fn best(mut run: impl FnMut() -> Duration) -> Duration {
    (0..20).map(|_| run()).min().unwrap()
}

/// A schema of 500 fields: how long until the grid shows it, and what a
/// new value costs.
fn timings() {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    rf_widgets::register(&mut ui).unwrap();
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
    let root = ui.load_markup(r#"<box style="width: 400; height: 600"><property-grid id="grid" style="flex-grow: 1; min-height: 0"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let mut w = Widgets::new(&mut ui).unwrap();
    let grid = ui.find("grid").unwrap();
    let describe = best(|| {
        let t = Instant::now();
        std::hint::black_box(big_schema());
        t.elapsed()
    });
    let (mut build, mut first_frame) = (Duration::MAX, Duration::MAX);
    for _ in 0..20 {
        let schema = big_schema();
        let t = Instant::now();
        w.set_property_schema(&mut ui, grid, schema).unwrap();
        build = build.min(t.elapsed());
        let t = Instant::now();
        ui.update(400.0, 600.0);
        w.frame(&mut ui);
        ui.update(400.0, 600.0);
        first_frame = first_frame.min(t.elapsed());
    }
    let g = w.property_grid(grid).unwrap();
    let (rows, built, nodes) = (g.len(), g.built_rows(), ui.context().tree().iter().count());
    // one value changes: only its row is touched
    let mut i = 0.0;
    let one = best(|| {
        i += 1.0;
        let t = Instant::now();
        w.property_grid_mut(grid).unwrap().set_value("f0", i);
        w.frame(&mut ui);
        t.elapsed()
    });
    // values set again to what they already are: nothing to do
    let ids: Vec<String> = (0..500).step_by(5).map(|i| format!("f{i}")).collect();
    for id in &ids {
        w.property_grid_mut(grid).unwrap().set_value(id, 19.0);
    }
    w.frame(&mut ui);
    let same = best(|| {
        let t = Instant::now();
        let g = w.property_grid_mut(grid).unwrap();
        for id in &ids {
            g.set_value(id, 19.0);
        }
        w.frame(&mut ui);
        t.elapsed()
    });
    println!("property grid, {rows} fields: describe the schema {describe:?}, build {build:?} ({built} rows with editors, {nodes} nodes in the UI),");
    println!("  first layout plus the editors of the rows in view {first_frame:?}, one changed value {one:?}, 100 unchanged values {same:?}");
}
