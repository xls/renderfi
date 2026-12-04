//! The code behind the Web parity demos (`assets/demos/parity`). Most
//! cards are markup and CSS only; this code fills two lists, moves the
//! drawer of the touch demo and writes what a frame cost under the lists
//! of the sleep and feed demos, from `Ui::stats`.
//!
//! | action | what it does |
//! |---|---|
//! | `parity.feed:N` | the feed gets N posts; the pressed button is `on` |
//! | `parity.drawer` | the pan of the drawer: it follows the pointer, then rests at its low or its high stop; at the high stop it gives up its claim (`parity.claim`), so the list scrolls |

use crate::feature_demo::with_class;
use renderfi::{Action, NodeId, Row, Ui};

/// The rows of the sleep demo.
const PULSES: usize = 120;
/// The posts of the feed when the demo opens.
const POSTS: usize = 100;
/// The heights of the drawer at its two stops (px).
const DRAWER_LOW: f32 = 130.0;
const DRAWER_HIGH: f32 = 270.0;
/// How often the numbers under a list change at most (seconds of the UI clock).
const EVERY: f64 = 0.25;
const WORDS: [&str; 10] = ["a new photo", "from the lake", "lunch at noon", "the build is green", "two new comments", "a long walk", "rain again", "the first snow", "a quiet day", "the train is late"];
const NAMES: [&str; 6] = ["Ana", "Bo", "Chen", "Dara", "Eli", "Femi"];

/// The most that a frame did, over a quarter second.
#[derive(Default)]
struct Most {
    styled: usize,
    laid_out: usize,
    painted: usize,
    micros: u128,
}

impl Most {
    fn add(&mut self, s: &renderfi::FrameStats) {
        self.styled = self.styled.max(s.styled);
        self.laid_out = self.laid_out.max(s.laid_out);
        self.painted = self.painted.max(s.painted);
        self.micros = self.micros.max(s.layout_micros + s.display_list_micros);
    }
}

/// The state of the Web parity demos on the stage.
#[derive(Default)]
pub struct ParityDemo {
    /// The text under the list of pulsing rows, and the list.
    sleep_out: Option<NodeId>,
    pulses: Option<NodeId>,
    /// The text under the feed, and the feed.
    feed_out: Option<NodeId>,
    feed: Option<NodeId>,
    most: Most,
    /// The UI time when the numbers may change again.
    due: f64,
    /// The scroll version at the last frame (a scroll frame changes it).
    scrolls: u64,
    /// The last update wrote the numbers: its own work is not counted.
    wrote: bool,
    /// The feed has new posts: the next frame says how many.
    feed_new: bool,
    /// The drawer's height when its pan started.
    drawer_from: f32,
}

fn pulse_row(i: usize) -> Row {
    Row::new(format!("p{i}")).with("label", format!("Row {} of {PULSES}", i + 1))
}

fn post(i: usize) -> Row {
    Row::new(format!("f{i}")).with("who", format!("{} #{}", NAMES[i % NAMES.len()], i + 1)).with("words", WORDS[(i * 7) % WORDS.len()])
}

impl ParityDemo {
    /// The demo was built: its lists get their rows (the rows of a demo
    /// that is not shown are given back).
    pub fn fill(&mut self, ui: &mut Ui, root: NodeId) {
        *self = ParityDemo::default();
        self.sleep_out = with_class(ui, root, "sleep-out").first().copied();
        ui.set_list("parity.pulses", if self.sleep_out.is_some() { (0..PULSES).map(pulse_row).collect() } else { Vec::new() });
        self.feed_out = with_class(ui, root, "feed-out").first().copied();
        self.feed = with_class(ui, root, "feed").first().copied().filter(|_| self.feed_out.is_some());
        ui.set_list("parity.posts", if self.feed_out.is_some() { (0..POSTS).map(post).collect() } else { Vec::new() });
        if !with_class(ui, root, "drawer").is_empty() {
            ui.set_data("parity.claim", "up");
        }
        self.pulses = with_class(ui, root, "pulses").first().copied();
        self.scrolls = ui.scroll_version();
        self.feed_new = true;
    }

    /// The demos' actions. True when it was one.
    pub fn handle(&mut self, ui: &mut Ui, a: &Action) -> bool {
        let name = &*a.name;
        if let Some(n) = name.strip_prefix("parity.feed:") {
            if a.event == "click" {
                let n: usize = n.parse().unwrap_or(POSTS);
                ui.set_list("parity.posts", (0..n).map(post).collect());
                for s in crate::siblings(ui, a.node) {
                    let _ = ui.set_class(s, "on", s == a.node);
                }
                self.feed_new = true;
            }
            return true;
        }
        if name == "parity.drawer" {
            self.drawer(ui, a);
            return true;
        }
        false
    }

    /// The pan of the drawer: it follows the pointer between its stops,
    /// then rests at the nearer one (or the one it was thrown to). Below
    /// its high stop it claims a push up from its list
    /// (`gesture-claim="up"`): it grows first, and the list scrolls only
    /// once it is at the top.
    fn drawer(&mut self, ui: &mut Ui, a: &Action) {
        let height = |ui: &Ui| ui.layout(a.node).map_or(DRAWER_LOW, |l| l.rect.height);
        match a.event {
            "pan-start" => {
                self.drawer_from = height(ui);
                let _ = ui.set_class(a.node, "settle", false);
            }
            "pan" => {
                let h = (self.drawer_from - a.dy).clamp(DRAWER_LOW, DRAWER_HIGH);
                let _ = ui.set_style(a.node, &format!("height: {h}px"));
            }
            "pan-end" | "pan-cancel" => {
                // (where a throw would take it, a tenth of a second on)
                let aim = height(ui) - a.vy * 0.1;
                let to = if aim > (DRAWER_LOW + DRAWER_HIGH) / 2.0 { DRAWER_HIGH } else { DRAWER_LOW };
                let _ = ui.set_class(a.node, "settle", true);
                let _ = ui.set_style(a.node, &format!("height: {to}px"));
                ui.set_data("parity.claim", if to == DRAWER_HIGH { "" } else { "up" });
            }
            _ => {}
        }
    }

    /// The numbers under the feed: how many posts and nodes it has, and
    /// the most a scroll frame did (`None`: no scroll frame yet).
    fn show_feed(&mut self, ui: &mut Ui, most: Option<&Most>) {
        let Some(out) = self.feed_out else { return };
        let posts = ui.list_keys("parity.posts").len();
        let nodes = self.feed.map_or(0, |f| crate::count_nodes(ui, f));
        let text = match most {
            None => format!("{posts} posts, {nodes} nodes. Scroll the feed."),
            Some(m) => format!("{posts} posts, {nodes} nodes. A scroll frame: {} styled, {} laid out, {} painted, {:.1} ms", m.styled, m.laid_out, m.painted, m.micros as f64 / 1000.0),
        };
        self.write(ui, out, text);
    }

    fn write(&mut self, ui: &mut Ui, out: NodeId, text: String) {
        if ui.get(out, "text").ok().and_then(|v| v.as_str().map(str::to_string)).as_deref() != Some(text.as_str()) {
            let _ = ui.set(out, "text", text);
            self.wrote = true;
        }
    }

    /// After every update: the numbers of the frame that was just made
    /// (not of the update that wrote them). True: something changed.
    pub fn frame(&mut self, ui: &mut Ui) -> bool {
        if self.sleep_out.is_none() && self.feed_out.is_none() {
            return false;
        }
        if std::mem::take(&mut self.wrote) {
            return false;
        }
        let scrolls = ui.scroll_version();
        let scrolled = scrolls != self.scrolls;
        self.scrolls = scrolls;
        // the feed counts scroll frames only; the pulses every frame
        if self.sleep_out.is_some() || scrolled {
            self.most.add(&ui.stats());
        }
        if std::mem::take(&mut self.feed_new) {
            self.show_feed(ui, None);
            return self.wrote;
        }
        let now = ui.now();
        if now < self.due {
            return false;
        }
        self.due = now + EVERY;
        let most = std::mem::take(&mut self.most);
        if let Some(out) = self.sleep_out {
            let nodes = self.pulses.map_or(0, |p| crate::count_nodes(ui, p));
            let text = format!("A frame styled {} nodes at most. The list has {nodes}.", most.styled);
            self.write(ui, out, text);
        } else if most.painted > 0 || most.styled > 0 {
            self.show_feed(ui, Some(&most));
        }
        self.wrote
    }
}
