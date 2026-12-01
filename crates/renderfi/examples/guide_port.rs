//! A React app ported to renderfi (.claude/skills/port-web-app).
//!
//! The web app is `examples/port/web/App.jsx` with `app.css`. The port is
//! `examples/port/tasks.rfml` (the markup, with the HTML preset), the same
//! `app.css`, and the code below. The state is in signals: the markup reads
//! and writes them, and the code only adds and removes tasks and saves.
//!
//!   cargo run --release -p renderfi --example guide_port   # -> out/guide/port.png

#[path = "../tests/common/guide.rs"]
mod common;

use common::Harness;
use renderfi::{Action, MeasureTextInfo, Row, Ui, Watch, WhiteSpace};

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
/// React's `useState` values are signals: `tasks` (a list) and `draft`. The
/// markup reads and writes them; the checkbox of a row writes the row's
/// `done` itself. What is left for code is what the event handlers of the
/// React component did to the list: add a task, remove a task.
#[derive(Default)]
pub struct Tasks {
    next_id: u32,
}

impl Tasks {
    /// A row of the list signal: the key is React's `key`.
    fn row(id: u32, title: &str, done: bool) -> Row {
        Row::new(id.to_string()).with("title", title).with("done", done).with("remove", format!("task.remove:{id}"))
    }

    /// The event handlers of the React components are one `match` over the
    /// actions that `ui.input` returns. True: it was an action of the tasks.
    pub fn action(&mut self, ui: &mut Ui, a: &Action) -> bool {
        let (name, id) = a.name.split_once(':').unwrap_or((&a.name, ""));
        match name {
            "task.add" => {
                // the draft is a signal that the field writes (text={bind draft})
                let title = ui.data("draft").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
                if title.is_empty() {
                    return false;
                }
                self.next_id += 1;
                let end = ui.list_keys("tasks").len();
                ui.splice_list("tasks", end, 0, vec![Tasks::row(self.next_id, &title, false)]); // setTasks([...tasks, task])
                ui.set_data("draft", ""); // setDraft("")
            }
            "task.remove" => {
                let Some(at) = ui.list_keys("tasks").iter().position(|k| k == id) else { return false };
                ui.splice_list("tasks", at, 1, Vec::new()); // setTasks(tasks.filter(...))
            }
            _ => return false,
        }
        true
    }
}
// endregion

// region: storage
impl Tasks {
    /// `JSON.stringify(tasks)` for `localStorage.setItem("tasks", ..)`: the
    /// list signal as text.
    pub fn to_text(ui: &Ui) -> String {
        let field = |key: &str, name: &str| ui.data(&format!("tasks.{key}.{name}")).cloned().unwrap_or_default();
        ui.list_keys("tasks").iter().map(|k| format!("{k}\t{}\t{}\n", field(k, "done") == true.into(), field(k, "title").as_str().unwrap_or(""))).collect()
    }

    /// The other way, for the text of `Storage::get_item` at the start: it
    /// fills the list signal.
    pub fn from_text(ui: &mut Ui, text: &str) -> Tasks {
        let mut out = Tasks::default();
        let mut rows = Vec::new();
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(id), Some(done), Some(title)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let Ok(id) = id.parse() else { continue };
            out.next_id = out.next_id.max(id);
            rows.push(Tasks::row(id, title, done == "true"));
        }
        ui.set_list("tasks", rows);
        out
    }

    /// React's `useEffect(() => localStorage.setItem(...), [tasks])` is a
    /// watch: work outside the UI that runs when the state changed, once per
    /// frame. `save` gets the text (an app gives it to rf-net's
    /// `Storage::set_item`). There is no list of dependencies: the watch
    /// hears every signal below `tasks`.
    pub fn save_on_change(ui: &mut Ui, mut save: impl FnMut(String) + Send + 'static) {
        ui.watch(Watch::prefix("tasks"), move |ui, _| save(Tasks::to_text(ui))).expect("a path");
    }
}
// endregion

pub fn main() {
    measure_text();
    // the size of the browser window the web app was compared at
    let mut h = Harness::new(port_ui(), MARKUP, (520.0, 360.0));
    let mut state = Tasks::from_text(&mut h.ui, "1\ttrue\tWrite the page\n2\tfalse\tPort it\n");
    let saved = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let store = saved.clone();
    Tasks::save_on_change(&mut h.ui, move |text| store.lock().unwrap().push(text));
    h.frame();
    h.no_problems("the port");
    assert_eq!(h.ui.select(".task").unwrap().len(), 2);
    assert_eq!(h.ui.select(".task.done").unwrap().len(), 1);
    let count = h.ui.find("count").unwrap();
    assert_eq!(h.ui.text_content(count).trim(), "1 of 2 done");
    saved.lock().unwrap().clear();

    // the user checks the second task: the checkbox writes the row's signal.
    // No action reaches the app; the class, the count and the storage follow.
    let boxes = h.ui.select(".task checkbox").unwrap();
    let at = h.center_of(boxes[1]);
    let actions = h.click_at(at, renderfi::PointerButton::Primary);
    assert!(!actions.iter().any(|a| state.action(&mut h.ui, a)), "{actions:?}");
    h.frame();
    assert_eq!(h.ui.select(".task.done").unwrap().len(), 2);
    assert_eq!(h.ui.text_content(count).trim(), "2 of 2 done");
    assert_eq!(*saved.lock().unwrap(), ["1\ttrue\tWrite the page\n2\ttrue\tPort it\n"], "the watch saved once");

    // a new task through the form: the field wrote the draft, the action adds it
    h.type_into("draft", "Ship it");
    let actions = h.press_on("draft", renderfi::Key::Enter);
    assert!(actions.iter().fold(false, |c, a| state.action(&mut h.ui, a) | c), "{actions:?}");
    h.frame();
    assert_eq!(h.ui.select(".task").unwrap().len(), 3);
    assert_eq!(h.ui.text_content(count).trim(), "2 of 3 done");
    assert_eq!(h.ui.get(h.ui.find("draft").unwrap(), "text").unwrap().as_str(), Some(""), "the draft signal was cleared, and the field followed");
    assert_eq!(saved.lock().unwrap().last().map(String::as_str), Some("1\ttrue\tWrite the page\n2\ttrue\tPort it\n3\tfalse\tShip it\n"));
    // the look: the card is centered, and the rules inside the component apply
    let rect = |h: &Harness, sel: &str| h.ui.layout(h.ui.select(sel).unwrap()[0]).unwrap().rect;
    let card = rect(&h, ".app");
    // (app.css has no box-sizing reset: the card is a content box, as in the
    // browser, 416 + 2 x 20 padding + 2 x 1 border, in a 520 px window)
    assert_eq!((card.x, card.width), (31.0, 458.0), "max-width: 26rem; margin: 2rem auto");
    assert!(rect(&h, ".remove").x > card.x + card.width - 60.0, "the label grows, the remove button is at the right");
    h.png("port");
}

// region: measure-text
/// A title that fits its box, as a React app does with a hidden span or
/// `canvas.measureText`: measure the text at one size, then pick the size
/// that fits. No layout pass runs; the numbers are the ones layout gives a
/// span with that style, and the same text again costs a lookup.
pub fn fitted_title(ui: &Ui, title: &str, room: f32) -> f32 {
    let at_32 = ui.measure_text(&MeasureTextInfo { text: title, style: "600 32px sans-serif", ..Default::default() }).unwrap();
    let size = (32.0 * room / at_32.width).clamp(12.0, 32.0).floor();
    // the size chosen fits: one line, no wider than the room
    let style = format!("font: 600 {size}px sans-serif");
    let m = ui.measure_text(&MeasureTextInfo { text: title, style: &style, max_width: Some(room), white_space: WhiteSpace::Nowrap, ..Default::default() }).unwrap();
    assert!(m.width <= room && m.line_count == 1);
    size
}
// endregion

/// The size [`fitted_title`] picks gives the span laid out with it the
/// width that was measured.
pub fn measure_text() {
    let mut ui = port_ui();
    let root = ui.load_markup(r#"<link rel="preset" href="html"><body><div style="display: flex; align-items: flex-start"><span id="t">Quarterly report</span></div></body>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let size = fitted_title(&ui, "Quarterly report", 150.0);
    let t = ui.find("t").unwrap();
    ui.set_style(t, &format!("font: 600 {size}px sans-serif")).unwrap();
    ui.update(400.0, 300.0);
    let m = ui.measure_text(&MeasureTextInfo { text: "Quarterly report", style: &format!("600 {size}px sans-serif"), ..Default::default() }).unwrap();
    assert_eq!(ui.layout(t).unwrap().rect.width, m.width);
}
