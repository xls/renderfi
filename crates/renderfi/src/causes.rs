//! What made the work of a frame: the list changes and the signal writes
//! that the updates of the frame followed, with the markup that built
//! nodes for them and what that cost (`Ui::frame_causes`,
//! `Ui::frame_report`).
//!
//! A frame that lands a page of 20 cards in a feed takes 10 ms. The
//! zones of the profiler say "ui.style" and "ui.layout"; this says why:
//! "list news.rows: 20 rows put in at 40, the row markup of
//! news.rfml:31 made 3,840 nodes in 1.4 ms". A port agent reads it from
//! `Ui::frame_report`, from the inspection protocol
//! (`Profiler.getUpdateCauses`), or as zones of the profiler's timeline
//! (`list <file>:<line>`, one name for each row markup).
//!
//! Cost: one record per list change and one per round of signal writes,
//! made where the work is done anyway. Nothing per node.

use crate::{FrameWork, Ui};

/// What changed (see [`UpdateCause`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CauseKind {
    /// Rows of a list were put in, taken out or moved (`splice_list`,
    /// `move_list_row`): its `<repeat>`s built and removed only those.
    ListChange,
    /// A list was set as a whole (`set_list`, or more changes at once
    /// than a repeat follows one by one): its repeats matched all rows by
    /// key.
    ListSet,
    /// Signals were written: the bound properties and expressions that
    /// read them were set again.
    Signals,
}

/// One cause of the work of a frame.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateCause {
    pub kind: CauseKind,
    /// The list's path, or the first signal that was written.
    pub path: String,
    /// Signals: how many other signals were written in the same round.
    pub more: usize,
    /// Lists: the rows put in, taken out and moved.
    pub added: usize,
    pub removed: usize,
    pub moved: usize,
    /// Lists: where the first change was (its row index).
    pub index: usize,
    /// The markup of the rows: `file:line` of the row's first element
    /// (`<markup>:line` for markup given as text). Empty for signals.
    pub markup: String,
    /// Nodes made and destroyed for it.
    pub nodes_made: usize,
    pub nodes_gone: usize,
    /// Signals: bound expressions and properties set again.
    pub bindings: usize,
    /// The time it took to follow it (build the nodes, bind them, set the
    /// properties). The styles and the layout of what it made come later,
    /// in one pass for the whole frame: see [`FrameWork`].
    pub micros: u64,
}

impl UpdateCause {
    pub(crate) fn new(kind: CauseKind, path: &str) -> UpdateCause {
        UpdateCause { kind, path: path.to_string(), more: 0, added: 0, removed: 0, moved: 0, index: 0, markup: String::new(), nodes_made: 0, nodes_gone: 0, bindings: 0, micros: 0 }
    }

    /// One line of words.
    pub fn describe(&self) -> String {
        let ms = self.micros as f64 / 1000.0;
        match self.kind {
            CauseKind::Signals => {
                let more = if self.more > 0 { format!(" and {} more", self.more) } else { String::new() };
                format!("signals {}{more}: {} bindings set again in {ms:.2} ms", self.path, self.bindings)
            }
            CauseKind::ListChange | CauseKind::ListSet => {
                let what = match (self.kind, self.added, self.removed, self.moved) {
                    (CauseKind::ListSet, ..) => "set as a whole".to_string(),
                    (_, a, r, m) => {
                        let mut parts = Vec::new();
                        if a > 0 {
                            parts.push(format!("{a} rows put in"));
                        }
                        if r > 0 {
                            parts.push(format!("{r} taken out"));
                        }
                        if m > 0 {
                            parts.push(format!("{m} moved"));
                        }
                        format!("{} at {}", parts.join(", "), self.index)
                    }
                };
                let markup = if self.markup.is_empty() { String::new() } else { format!(" ({})", self.markup) };
                format!("list {}: {what}; the row markup{markup} made {} nodes, {} went, in {ms:.2} ms", self.path, self.nodes_made, self.nodes_gone)
            }
        }
    }
}

/// A frame that did work: its work and its causes ([`Ui::recent_frames`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameRecord {
    /// [`Ui::now`] when the frame's work began.
    pub time: f64,
    pub work: FrameWork,
    pub causes: Vec<UpdateCause>,
}

impl FrameRecord {
    /// The work and the causes as lines of text (see [`Ui::frame_report`]).
    pub fn report(&self) -> String {
        let s = &self.work.sum;
        let ms = |us: u128| us as f64 / 1000.0;
        let made: usize = self.causes.iter().map(|c| c.nodes_made).sum();
        let mut out = format!(
            "frame: {} updates, {:.2} ms: style {:.2} ms ({} nodes styled{}), layout {:.2} ms ({} laid out), text {:.2} ms; display list {:.2} ms\n",
            self.work.updates,
            ms(s.layout_micros),
            ms(s.style_micros),
            s.styled,
            if made > 0 { format!(", {made} nodes made") } else { String::new() },
            ms(s.flex_micros),
            s.laid_out,
            ms(s.text_micros),
            ms(s.display_list_micros)
        );
        for c in &self.causes {
            out.push_str("  ");
            out.push_str(&c.describe());
            out.push('\n');
        }
        if self.causes.is_empty() {
            out.push_str("  (no list change and no signal write: styles, sizes, input or time)\n");
        }
        out
    }
}

/// The causes of the frame being made, and the last frames that did work.
#[derive(Default)]
pub(crate) struct Causes {
    pub list: Vec<UpdateCause>,
    /// When the frame being made began (`Ui::now`).
    pub time: f64,
    /// The last [`RECENT`] frames that did work, the oldest first.
    pub recent: std::collections::VecDeque<FrameRecord>,
}

impl Causes {
    /// The frame is over: keep it when it did work, and start the next.
    pub(crate) fn close(&mut self, work: &FrameWork) {
        if work.updates > 0 || !self.list.is_empty() {
            if self.recent.len() == RECENT {
                self.recent.pop_front();
            }
            self.recent.push_back(FrameRecord { time: self.time, work: *work, causes: std::mem::take(&mut self.list) });
        }
        self.list.clear();
    }
}

/// Most causes kept for one frame (a frame that writes thousands of
/// signals one round at a time keeps the first ones and counts the rest).
const MOST: usize = 64;
/// Frames kept in [`Causes::recent`].
const RECENT: usize = 32;

impl Ui {
    /// What the updates of the frame followed: each list change and each
    /// round of signal writes, with the markup that made nodes for it and
    /// what that cost. Read it after `prepare_frame` or `render`, with
    /// [`Ui::frame_work`] (the styles, the layout and the text of the
    /// whole frame). See [`Ui::frame_report`] for both as text.
    pub fn frame_causes(&self) -> Vec<UpdateCause> {
        self.frame.causes.list.clone()
    }

    /// The work of the last frame and what caused it, as lines of text: a
    /// port agent finds a costly frame's markup and state change here.
    ///
    /// ```text
    /// frame: 1 updates, 8.36 ms: style 3.52 ms (4002 nodes styled, 3800 nodes made), layout 3.43 ms (2965 laid out), text 1.40 ms; display list 0.22 ms
    ///   list feed.rows: 20 rows put in at 20; the row markup (news.rfml:31) made 3800 nodes, 0 went, in 1.20 ms
    /// ```
    pub fn frame_report(&self) -> String {
        FrameRecord { time: self.frame.causes.time, work: self.frame_work(), causes: self.frame.causes.list.clone() }.report()
    }

    /// The last 32 frames that did work (an update or a list change), the
    /// oldest first, without the frame being made: their work and causes.
    /// A tool that looks after the fact finds the slow ones here
    /// (`Profiler.getFrames` of the inspection protocol).
    pub fn recent_frames(&self) -> Vec<FrameRecord> {
        self.frame.causes.recent.iter().cloned().collect()
    }

    /// Note a cause of the frame being made.
    pub(crate) fn add_cause(&mut self, cause: UpdateCause) {
        self.open_frame_work();
        let list = &mut self.frame.causes.list;
        if list.len() < MOST {
            list.push(cause);
        } else if let Some(last) = list.last_mut() {
            last.more += 1;
        }
    }

    /// A cause starts the work of a new frame when the last one is over.
    fn open_frame_work(&mut self) {
        let now = self.now();
        if self.frame.open_work() {
            self.frame.causes.time = now;
        }
    }

    /// At the start of an update: the time of a frame that may start
    /// (the last one stays readable until this one does work).
    pub(crate) fn note_frame_start(&mut self) {
        if self.frame.work_closed() {
            self.frame.causes.time = self.now();
        }
    }
}

