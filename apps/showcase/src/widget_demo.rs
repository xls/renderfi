//! The code behind the Widgets demos (`assets/demos/widgets`). A few
//! widgets show app data, so code fills them: a `data-grid` gets a table,
//! a `property-grid` with `schema="lamp"` gets the lamp's values, a `dock`
//! is taken over by a [`Dock`]. And the demos' markup sends a few actions
//! that need code:
//!
//! | action | what it does |
//! |---|---|
//! | `toast:info`, `toast:success`, `toast:warning`, `toast:error` | shows a toast of that kind |
//! | `toast:mail` | shows a toast with a title in the pile of the group `mail` |
//! | `toast:place` | moves the toasts to the place the select names (`skin`: the skin's choice) |
//! | `dialog:SELECTOR` | opens the dialog that matches, in the same copy of the demo |
//! | `drawer:SELECTOR` | opens or closes the drawer that matches, in the same copy |
//! | `menu:SELECTOR` | opens the context menu that matches, under the node that sent it |
//!
//! Everything else is markup and CSS.
//!
//! The docks keep their layout between runs when the window app gives a
//! saved state ([`WidgetDemo::remember`]): a layout the user made comes
//! back the next time the demo opens.

use crate::feature_demo::{self, FeatureDemo};
use crate::{in_copy, of_type, own_widget};
use renderfi::{Action, Ui};
use rf_widgets::Widgets;
use rf_widgets::datagrid::{self, Aggregate, CellValue, Column, VecSource};
use rf_widgets::dock::Dock;
use rf_widgets::property_grid::{Category, Field, PropertySchema};
use rf_widgets::toast::{ToastKind, ToastPlacement, ToastSpec};

/// How long a toast stays (seconds).
const TOAST_TIME: f64 = 4.0;

/// The state of the widgets on the stage that need code.
pub struct WidgetDemo {
    docks: Vec<Dock>,
    /// Where the dock layouts are kept between runs (the window app sets
    /// it; the tests do not, so they never read the user's files).
    saved: Option<rf_app::SavedState>,
    /// The demos of the app's parts (images, forms, the sandbox ...).
    features: FeatureDemo,
    /// The Markdown viewer's controller.
    markdown: rf_markdown::Markdown,
}

/// Register every node type the demos use: the widgets, the dock, the
/// node graph, charts, math, forms and Markdown.
pub fn register(ui: &mut Ui) -> Result<WidgetDemo, String> {
    fn err(what: &'static str) -> impl Fn(renderfi::Error) -> String {
        move |e| format!("{what}: {e}")
    }
    rf_widgets::install(ui, &rf_widgets::WidgetsInfo::unstyled()).map_err(err("widgets"))?;
    rf_nodegraph::install(ui).map_err(err("node graph"))?;
    noise_value(ui, 4.0);
    rf_charts::register(ui).map_err(err("charts"))?;
    rf_math::register(ui).map_err(err("math"))?;
    // form and field-error (rf-app-kit), and the app's own widget
    rf_app_kit::register(ui).map_err(err("forms"))?;
    own_widget::register(ui).map_err(err("dot-rating"))?;
    rf_router::register(ui).map_err(err("router"))?;
    Ok(WidgetDemo {
        docks: Vec::new(),
        saved: None,
        features: FeatureDemo::default(),
        markdown: rf_markdown::Markdown::register(ui).map_err(err("markdown"))?,
    })
}

/// The sheets that come after the skin: the Markdown viewer's look. And
/// the schema the property-grid demo names.
pub fn after_skin(ui: &mut Ui) {
    ui.set_stylesheet("markdown", rf_markdown::STYLE).expect("the Markdown style parses");
    ui.set_schema("lamp", lamp());
    feature_demo::add_images(ui);
}

impl WidgetDemo {
    /// Fill the widgets below `root` (one build of the stage).
    pub fn fill(&mut self, ui: &mut Ui, widgets: &mut Widgets, root: renderfi::NodeId) {
        for grid in of_type(ui, root, "data-grid") {
            datagrid::set_source(ui, grid, Box::new(orders()));
        }
        for grid in of_type(ui, root, "property-grid") {
            // the schema is the one the markup names; the values are the app's
            let _ = widgets.set_property_schema(ui, grid, lamp());
            if let Some(g) = widgets.property_grid_mut(grid) {
                g.set_value("name", "Desk lamp");
                g.set_value("kind", "spot");
                g.set_value("color", 0xFFFF_D28Au32);
                g.set_value("power", 650.0);
                g.set_value("spread", 45.0);
                g.set_value("shadows", true);
                g.set_value("samples", 64);
            }
        }
        for dock in of_type(ui, root, "dock") {
            if let Ok(mut d) = Dock::attach(ui, dock) {
                // the layout of the last run (a damaged one changes nothing)
                if let Some(layout) = self.saved.as_ref().and_then(|s| s.dock(&dock_key(self.docks.len()))) {
                    let _ = d.restore(ui, layout);
                }
                self.docks.push(d);
            }
        }
        self.features.fill(ui, widgets, root);
    }

    /// The stage is about to be built again: let go of its docks and close
    /// what lies over it (an open dialog moved to the root, a popup).
    pub fn clear(&mut self, ui: &mut Ui, widgets: &mut Widgets) {
        self.docks.clear();
        self.features.clear(ui);
        widgets.close_popup(ui);
        for d in widgets.open_dialogs().into_iter().chain(widgets.open_drawers()) {
            let _ = ui.set(d, "open", false);
        }
    }

    /// An action of the widgets on the stage. True when it was one.
    pub fn handle(&mut self, ui: &mut Ui, widgets: &mut Widgets, a: &Action) -> bool {
        if let Some(i) = self.docks.iter_mut().position(|d| d.handle(ui, a)) {
            // a drop, a resize or a tab click may have changed the layout:
            // keep it (the saved state writes once the changes stop)
            if matches!(a.event, "drag-end" | "click")
                && let Some(saved) = &mut self.saved
            {
                saved.set_dock(&dock_key(i), &self.docks[i].save(ui));
            }
            return true;
        }
        if self.features.handle(ui, widgets, a) {
            return true;
        }
        match self.markdown.handle(ui, a) {
            (Some(link), _) => {
                let url = link.payload.as_str().unwrap_or("").to_string();
                let _ = widgets.toast(ui, &format!("Link: {url}"), ToastKind::Info, TOAST_TIME);
                return true;
            }
            (None, true) => return true,
            (None, false) => {}
        }
        let name = &*a.name;
        if name == "graph:scale" {
            // the slider in the Noise node of the node graph: its value shows in the node
            let scale = ui.get(a.node, "value").ok().and_then(|v| v.as_f32()).unwrap_or(0.0);
            noise_value(ui, scale);
            return true;
        }
        if name == "toast:mail" {
            let spec = ToastSpec { title: "Mail", text: "A new message from Ana", group: "mail", timeout: 8.0, ..Default::default() };
            let _ = widgets.show_toast(ui, &spec);
            return true;
        }
        if name == "toast:place" {
            let place = ui.get(a.node, "value").ok().and_then(|v| v.as_str().and_then(ToastPlacement::parse));
            let _ = widgets.set_toast_placement(ui, place);
            return true;
        }
        if let Some(kind) = name.strip_prefix("toast:") {
            let (kind, text) = match kind {
                "success" => (ToastKind::Success, "Saved scene.blend"),
                "warning" => (ToastKind::Warning, "The disk is almost full"),
                "error" => (ToastKind::Error, "Render failed: no camera"),
                _ => (ToastKind::Info, "12 objects deleted"),
            };
            if let Ok(t) = widgets.toast(ui, text, kind, TOAST_TIME)
                && kind == ToastKind::Info
            {
                let _ = widgets.toast_action(ui, t, "Undo", "toast:success");
            }
            return true;
        }
        if let Some(selector) = name.strip_prefix("dialog:") {
            if let Some(dialog) = in_copy(ui, a.node, selector) {
                let _ = ui.set(dialog, "open", true);
            }
            return true;
        }
        if let Some(selector) = name.strip_prefix("drawer:") {
            if let Some(drawer) = in_copy(ui, a.node, selector) {
                let open = rf_widgets::drawer::is_open(ui, drawer);
                let _ = widgets.set_drawer_open(ui, drawer, !open);
            }
            return true;
        }
        if let Some(selector) = name.strip_prefix("menu:") {
            if let (Some(menu), Some(r)) = (in_copy(ui, a.node, selector), ui.screen_rect(a.node)) {
                let _ = widgets.open_context_menu(ui, menu, r.x, r.y + r.height);
            }
            return true;
        }
        false
    }

    /// Keep the docks' layouts in `saved` from now on, and restore them
    /// from it when a dock demo opens.
    pub fn remember(&mut self, saved: rf_app::SavedState) {
        self.saved = Some(saved);
    }

    /// Keep the entries of the desktop autofill store (the AutoFill demo)
    /// in the system's secret store. The window app calls it; the tests do
    /// not, so they never touch the user's secrets.
    pub fn use_system_store(&mut self) {
        self.features.autofill.use_system_store();
    }

    /// The saved state given to [`WidgetDemo::remember`].
    pub fn saved(&mut self) -> Option<&mut rf_app::SavedState> {
        self.saved.as_mut()
    }

    pub fn saved_timeout(&self) -> Option<std::time::Duration> {
        self.saved.as_ref()?.timeout()
    }

    /// After each update: new Markdown blocks, the docks' animations.
    /// True: something changed.
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        let mut changed = self.features.frame(ui);
        for d in &mut self.docks {
            changed |= d.frame(ui);
        }
        changed |= self.markdown.frame(ui);
        changed
    }

    /// When the loop must run without input (a request on its way).
    pub fn wake_at(&self) -> Option<f64> {
        self.features.wake_at()
    }
}

/// The property grid's schema: a lamp.
/// The live value in the Noise node of the node-graph demo.
fn noise_value(ui: &mut Ui, scale: f32) {
    ui.set_data("demo.graph.noise", format!("{:.2}", (scale * 0.37).sin() * 0.5 + 0.5));
}

fn lamp() -> PropertySchema {
    PropertySchema::new()
        .category(
            Category::new("light", "Light")
                .field(Field::text("name", "Name"))
                .field(Field::choice("kind", "Type", &[("point", "Point"), ("spot", "Spot"), ("sun", "Sun")]))
                .field(Field::color("color", "Color"))
                .field(Field::number("power", "Power").range(0.0, 2000.0).step(10.0).precision(0).unit(" W"))
                .field(Field::number("spread", "Spread").range(0.0, 180.0).precision(0).unit("°").slider())
                .field(Field::bool("shadows", "Shadows"))
                .field(Field::vec3("position", "Position").labels(&["X", "Y", "Z"]).read_only()),
        )
        .category(Category::new("render", "Render").field(Field::int("samples", "Samples")).collapsed())
}

/// The data grid's table: orders.
fn orders() -> VecSource {
    let mut source = VecSource::new(vec![
        Column::text("Customer").width(130.0),
        Column::choice("State", &["new", "paid", "sent"]).width(64.0),
        Column::number("Total", 2).width(90.0).prefix("$").thousands().aggregate(Aggregate::Sum),
        Column::bool("Gift").width(44.0),
        Column::color("Wrap").width(60.0),
    ]);
    let rows: [(&str, &str, f64, bool, u32); 10] = [
        ("Ada Lovelace", "paid", 1299.5, false, 0xFFE0_5A47),
        ("Grace Hopper", "new", 49.0, true, 0xFF3A_95FF),
        ("Alan Turing", "sent", 20480.0, false, 0xFF2E_B67D),
        ("Edsger Dijkstra", "paid", 310.25, false, 0xFFF2_A600),
        ("Barbara Liskov", "new", 742.8, true, 0xFF9B_7BEF),
        ("Donald Knuth", "sent", 88.0, false, 0xFFE0_5A47),
        ("Margaret Hamilton", "paid", 1969.0, true, 0xFF3A_95FF),
        ("John Backus", "new", 512.0, false, 0xFF2E_B67D),
        ("Frances Allen", "sent", 64.5, true, 0xFFF2_A600),
        ("Ken Thompson", "paid", 1024.0, false, 0xFF9B_7BEF),
    ];
    source.extend(rows.map(|(name, state, total, gift, wrap)| vec![name.into(), state.into(), total.into(), CellValue::Bool(gift), CellValue::Color(wrap)]));
    source
}

/// The name of the `i`-th dock of the stage in the saved state.
fn dock_key(i: usize) -> String {
    format!("showcase.{i}")
}
