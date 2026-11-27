//! G. app: an editor-like shell with panels, a tree and a property list.

use bench_egui::{ACCENT, PANEL, Scenario, cell, egui, run};
use egui::{Frame, Label, Rect, Sense, TextEdit, pos2, vec2};

const NODES: usize = 300;
const PROPS: usize = 100;
const MENUS: [&str; 6] = ["File", "Edit", "View", "Object", "Window", "Help"];
const TABS: [&str; 4] = ["Scene", "Graph", "Script", "Render"];

struct App {
    selected: Option<usize>,
    tab: usize,
    nodes: Vec<String>,
    props: Vec<(String, String)>,
}

impl App {
    fn tree(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, name) in self.nodes.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
            if self.selected == Some(i) {
                ui.painter().rect_filled(rect, 0.0, ACCENT);
            }
            let indent = (i % 4) as f32 * 16.0 + 4.0;
            cell(ui, Rect::from_min_max(pos2(rect.left() + indent, rect.top()), rect.max), Label::new(name.as_str()));
            if response.clicked() {
                self.selected = Some(i);
            }
        }
    }

    fn properties(&mut self, ui: &mut egui::Ui) {
        for (label, value) in &mut self.props {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(110.0, 22.0), Sense::hover());
                cell(ui, rect, Label::new(label.as_str()));
                ui.add(TextEdit::singleline(value).desired_width(150.0));
            });
        }
    }

    fn views(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for (i, name) in TABS.iter().enumerate() {
                if ui.selectable_label(self.tab == i, *name).clicked() {
                    self.tab = i;
                }
            }
        });
        let gap = 8.0;
        let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let w = (area.width() - gap) / 2.0;
        let h = (area.height() - gap) / 2.0;
        for n in 0..4 {
            let min = area.min + vec2((n % 2) as f32 * (w + gap), (n / 2) as f32 * (h + gap));
            let rect = Rect::from_min_size(min, vec2(w, h));
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                Frame::new().fill(PANEL).corner_radius(4.0).inner_margin(8.0).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    ui.label(format!("View {}", n + 1));
                });
            });
        }
    }
}

impl Scenario for App {
    const NAME: &'static str = "app";
    const FRAMES: usize = 300;

    fn step(&mut self, k: usize) {
        self.selected = Some(k % NODES);
        self.props[k % PROPS].1 = k.to_string();
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("menu").show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                for name in MENUS {
                    ui.menu_button(name, |ui| {
                        let _ = ui.button("Close");
                    });
                }
            });
        });
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                for i in 1..=24 {
                    ui.add_sized([28.0, 28.0], egui::Button::new(format!("T{i}")));
                }
            });
        });
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Ready");
                ui.separator();
                ui.label(format!("{NODES} nodes"));
                ui.separator();
                ui.label(format!("{PROPS} properties"));
            });
        });
        egui::Panel::left("tree").exact_size(260.0).resizable(false).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.tree(ui));
        });
        egui::Panel::right("props").exact_size(300.0).resizable(false).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.properties(ui));
        });
        egui::CentralPanel::default().show(ui, |ui| self.views(ui));
    }
}

fn main() {
    let nodes = (0..NODES).map(|i| format!("Node {i}")).collect();
    let props = (0..PROPS).map(|i| (format!("Property {i}"), format!("{:.1}", i as f64 * 1.5))).collect();
    run(move |_| App { selected: None, tab: 0, nodes, props });
}
