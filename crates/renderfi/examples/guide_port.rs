//! A React app ported to renderfi (.claude/skills/port-web-app).
//!
//! The web app is `examples/port/web/App.jsx` with `app.css`. The port is
//! `examples/port/tasks.rfml` (the markup, with the HTML preset), the same
//! `app.css`, and the state and logic below.
//!
//!   cargo run --release -p renderfi --example guide_port   # -> out/guide/port.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::Harness;
use renderfi::{Action, Row, Ui};

// region: load
/// The markup of the port, and the stylesheet of the web app as it is.
pub const MARKUP: &str = include_str!("../../../examples/port/tasks.rfml");
pub const WEB_CSS: &str = include_str!("../../../examples/port/web/app.css");

/// A `Ui` for the port: the widgets first (the checkbox is one), then the
/// web's CSS. The first line of the markup turns the HTML preset on.
pub fn port_ui() -> Ui {
    let mut ui = Ui::new();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).expect("widgets");
    ui.set_stylesheet("app", WEB_CSS).unwrap_or_else(|problems| panic!("app.css: {problems:?}"));
    ui
}
// endregion

// region: state
/// React's `useState` values are fields of a plain struct. The UI holds no
/// state of the app: it shows what `show` gives it.
#[derive(Default)]
pub struct Tasks {
    tasks: Vec<Task>,
    next_id: u32,
}

pub struct Task {
    id: u32,
    title: String,
    done: bool,
}

impl Tasks {
    /// What a React render does: show the state. Rows are matched by key
    /// (React's `key`), so only the rows and properties that changed are touched.
    pub fn show(&self, ui: &mut Ui) {
        let rows = self.tasks.iter().map(|t| {
            Row::new(t.id.to_string())
                .with("title", t.title.as_str())
                .with("done", t.done)
                .with("class", if t.done { "task done" } else { "task" })
                .with("id", t.id.to_string())
                .with("remove", format!("task.remove:{}", t.id))
        });
        ui.set_list("tasks", rows.collect());
        let done = self.tasks.iter().filter(|t| t.done).count();
        ui.set_data("count", format!("{done} of {} done", self.tasks.len()));
    }

    /// The event handlers of the React components are one `match` over the
    /// actions that `ui.input` returns. True: the state changed.
    pub fn action(&mut self, ui: &mut Ui, a: &Action) -> bool {
        let (name, id) = a.name.split_once(':').unwrap_or((&a.name, ""));
        // a row's action has the id in its name; the checkbox is inside the
        // component, so its task is the instance's `key`
        let key = || ui.component_host(a.node).and_then(|host| ui.get(host, "key").ok()).and_then(|v| v.as_str().map(str::to_string));
        let id: u32 = if id.is_empty() { key().unwrap_or_default().parse().unwrap_or(0) } else { id.parse().unwrap_or(0) };
        match name {
            "task.add" => {
                let Some(draft) = ui.find("draft") else { return false };
                let title = ui.get(draft, "text").ok().and_then(|v| v.as_str().map(|s| s.trim().to_string())).unwrap_or_default();
                if title.is_empty() {
                    return false;
                }
                self.next_id += 1;
                self.tasks.push(Task { id: self.next_id, title, done: false });
                ui.set(draft, "text", "").ok(); // setDraft("")
            }
            "task.toggle" => self.tasks.iter_mut().filter(|t| t.id == id).for_each(|t| t.done = !t.done),
            "task.remove" => self.tasks.retain(|t| t.id != id),
            _ => return false,
        }
        self.show(ui);
        true
    }
}
// endregion

// region: storage
impl Tasks {
    /// `JSON.stringify(tasks)` for `localStorage.setItem("tasks", ..)`: the app
    /// gives this text to rf-net's `Storage::set_item` after each change.
    pub fn to_text(&self) -> String {
        self.tasks.iter().map(|t| format!("{}\t{}\t{}\n", t.id, t.done, t.title)).collect()
    }

    /// The other way, for the text of `Storage::get_item` at the start.
    pub fn from_text(text: &str) -> Tasks {
        let mut out = Tasks::default();
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(id), Some(done), Some(title)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let Ok(id) = id.parse() else { continue };
            out.next_id = out.next_id.max(id);
            out.tasks.push(Task { id, title: title.to_string(), done: done == "true" });
        }
        out
    }
}
// endregion

pub fn main() {
    // the size of the browser window the web app was compared at
    let mut h = Harness::new(port_ui(), MARKUP, (520.0, 360.0));
    let mut state = Tasks::from_text("1\ttrue\tWrite the page\n2\tfalse\tPort it\n");
    state.show(&mut h.ui);
    h.frame();
    h.no_problems("the port");
    assert_eq!(h.ui.select(".task").unwrap().len(), 2);
    assert_eq!(h.ui.select(".task.done").unwrap().len(), 1);

    // the user checks the second task: the action comes out, the state changes, the UI shows it
    let boxes = h.ui.select(".task checkbox").unwrap();
    let at = h.center_of(boxes[1]);
    let actions = h.click_at(at, renderfi::PointerButton::Primary);
    let changed = actions.iter().fold(false, |c, a| state.action(&mut h.ui, a) | c);
    assert!(changed, "{actions:?}");
    h.frame();
    assert_eq!(h.ui.select(".task.done").unwrap().len(), 2);
    let count = h.ui.find("count").unwrap();
    assert_eq!(h.ui.shown_text(count), "2 of 2 done");
    assert_eq!(Tasks::from_text(&state.to_text()).to_text(), state.to_text());

    // a new task through the form
    h.type_into("draft", "Ship it");
    let actions = h.press_on("draft", renderfi::Key::Enter);
    assert!(actions.iter().fold(false, |c, a| state.action(&mut h.ui, a) | c), "{actions:?}");
    h.frame();
    assert_eq!(h.ui.select(".task").unwrap().len(), 3);
    // the look: the card is centered, and the rules inside the component apply
    let rect = |h: &Harness, sel: &str| h.ui.layout(h.ui.select(sel).unwrap()[0]).unwrap().rect;
    let card = rect(&h, ".app");
    assert_eq!((card.x, card.width), (52.0, 416.0), "max-width: 26rem; margin: 2rem auto");
    assert!(rect(&h, ".remove").x > card.x + card.width - 60.0, "the label grows, the remove button is at the right");
    h.png("port");
}
