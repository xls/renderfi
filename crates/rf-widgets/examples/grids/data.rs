//! The data grid: a parts list with every kind of column, in the dark and
//! the light theme, and one picture with groups and an open cell editor.

use crate::guide::{BASE_CSS, Harness, THEME_DARK, THEME_LIGHT};
use renderfi::{Input, Key, Modifiers, Ui};
use rf_widgets::datagrid::{self, Aggregate, CellValue, Column, SortOrder, VecSource};

const W: f32 = 1100.0;
const H: f32 = 640.0;

const PAGE: &str = r#"
<box class="app" style="width: 1100; height: 640">
  <box class="row">
    <text class="title">Parts</text>
    <text class="muted">48 rows. Click a header to sort, drag its edge to resize, type to edit.</text>
  </box>
  <data-grid id="grid" frozen-columns="1" footer row-height="26" class="sheet"/>
</box>"#;

const CATEGORIES: [&str; 4] = ["Fastener", "Bearing", "Gear", "Seal"];
const SUPPLIERS: [&str; 5] = ["Nordlicht GmbH", "Acme Industrial", "Kobayashi Seiki", "Rossi & Figli", "Northwind Parts"];
const NAMES: [&str; 12] = [
    "Hex bolt M8 x 40", "Lock nut M8", "Ball bearing 6204", "Spur gear 24T", "O-ring 22 x 2", "Washer M8", "Needle bearing HK1210", "Bevel gear 16T", "Shaft seal 25 x 40",
    "Set screw M5 x 10", "Thrust bearing 51105", "Worm gear 40T",
];
const COLORS: [u32; 6] = [0xFFB8_7333, 0xFF9A_A0AA, 0xFF4A_8CFF, 0xFF3F_B950, 0xFFE5_534B, 0xFFD2_9922];

/// The parts list: one column of every kind, sums and averages in the footer.
pub fn parts() -> VecSource {
    let mut s = VecSource::new(vec![
        Column::text("Part").width(190.0),
        Column::choice("Category", &CATEGORIES).width(100.0),
        Column::number("Stock", 0).width(80.0).thousands().aggregate(Aggregate::Sum),
        Column::number("Price", 2).width(100.0).prefix("$").thousands().aggregate(Aggregate::Average),
        Column::number("Weight", 1).width(90.0).suffix(" g").aggregate(Aggregate::Max),
        Column::bool("Active").width(70.0),
        Column::color("Finish").width(120.0),
        Column::text("Supplier").width(170.0),
        Column::text("Notes").width(260.0).not_sortable(),
    ]);
    s.extend((0..48usize).map(|i| {
        let name = NAMES[i % NAMES.len()];
        let category = match name {
            n if n.contains("bearing") => "Bearing",
            n if n.contains("gear") => "Gear",
            n if n.contains("ring") || n.contains("seal") => "Seal",
            _ => "Fastener",
        };
        vec![
            if i < NAMES.len() { name.to_string() } else { format!("{name} ({})", ["A2", "A4", "zinc"][i / NAMES.len() - 1]) }.into(),
            category.into(),
            CellValue::Number(((i * 7919 + 13) % 4800) as f64),
            CellValue::Number(((i * 2731 + 77) % 240_000) as f64 / 100.0 + 0.35),
            CellValue::Number(((i * 613 + 5) % 9000) as f64 / 10.0 + 1.2),
            (i % 5 != 3).into(),
            CellValue::Color(COLORS[i % COLORS.len()]),
            SUPPLIERS[(i * 3) % SUPPLIERS.len()].into(),
            if i % 4 == 0 { "Reorder below 500 pieces".into() } else { CellValue::Empty },
        ]
    }));
    s
}

fn open(theme: &str) -> Harness {
    let mut ui = Ui::with_threads(0);
    rf_widgets::register(&mut ui).unwrap();
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
    ui.set_stylesheet("theme", if theme == "dark" { THEME_DARK } else { THEME_LIGHT }).unwrap();
    ui.set_stylesheet("base", BASE_CSS).unwrap();
    ui.set_stylesheet("page", ".sheet { flex-grow: 1; border-radius: 6; border-width: 1; border-color: var(--line) }").unwrap();
    let mut h = Harness::new(ui, PAGE, (W, H));
    let grid = h.ui.find("grid").unwrap();
    datagrid::set_source(&mut h.ui, grid, Box::new(parts()));
    h.frame();
    h
}

fn save(h: &mut Harness, name: &str) {
    h.advance(1.0); // past the fade-in of popups
    let path = format!("out/{name}.png");
    h.ui.render_to_image(&path, &renderfi::ImageOptions::new(W as u32, H as u32)).unwrap();
    for warning in h.ui.take_warnings() {
        eprintln!("{name}: {warning}");
    }
    println!("{path}");
}

pub fn run() {
    for theme in ["dark", "light"] {
        // sorted by price, a block selected with the mouse
        let mut h = open(theme);
        let grid = h.ui.find("grid").unwrap();
        datagrid::set_sort(&mut h.ui, grid, Some((3, SortOrder::Descending)));
        h.frame();
        let from = datagrid::cell_rect(&mut h.ui, grid, 3, 2).unwrap();
        let to = datagrid::cell_rect(&mut h.ui, grid, 7, 4).unwrap();
        let mods = Modifiers::default();
        h.input(Input::PointerMove { x: from.x + 20.0, y: from.y + 10.0 });
        h.input(Input::PointerDown { x: from.x + 20.0, y: from.y + 10.0, button: renderfi::PointerButton::Primary, mods });
        h.input(Input::PointerMove { x: to.x + 20.0, y: to.y + 10.0 });
        h.input(Input::PointerUp { x: to.x + 20.0, y: to.y + 10.0, button: renderfi::PointerButton::Primary });
        save(&mut h, &format!("grids-data-{theme}"));

        // grouped by category, one group closed, the list of a choice cell open
        let mut h = open(theme);
        let grid = h.ui.find("grid").unwrap();
        datagrid::source_mut::<VecSource, _>(&mut h.ui, grid, |s| s.group_by(Some(1)));
        datagrid::set_group_collapsed(&mut h.ui, grid, 1, true);
        datagrid::select(&mut h.ui, grid, (2, 1), (2, 1));
        h.ui.focus(Some(grid));
        h.frame();
        h.press(Key::F(2), mods);
        save(&mut h, &format!("grids-data-groups-{theme}"));
    }
}
