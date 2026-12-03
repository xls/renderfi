//! Signals for tools: the change log, the bindings of a node, and where a
//! write came from. The inspector and the protocol (rf-inspect) show them.
//!
//! The change log is off unless a tool turns it on
//! ([`Ui::set_signal_log`]). Off, a write checks one bool and records
//! nothing (`SignalStats::logged` stays 0).

use super::{Binding, Reader, Sid, Signals, Target};
use crate::{NodeId, Row, Ui, Value, expr};
use std::collections::VecDeque;

/// Who wrote a signal (the change log).
#[derive(Clone, Debug, Default, PartialEq)]
pub enum WriteSource {
    /// Rust code of the app: `Ui::set_data`, a typed `Signal`, a watch.
    #[default]
    Code,
    /// The C API (`rfWriteSignals`): C, C++ and the language bindings.
    CApi,
    /// A `SignalSender` on another thread (applied at the next update).
    Thread,
    /// A handler of markup (`on-click={open = !open}`) of this node.
    Handler { node: NodeId, expression: String },
    /// A two-way binding (`{bind path}`): the user changed this property.
    TwoWay { node: NodeId, property: String },
    /// A tool: the inspector or a protocol client (`Signals.setValue`).
    Tool,
    /// renderfi itself: the `env.*` signals.
    Renderfi,
}

impl WriteSource {
    /// A short name: `code`, `c-api`, `thread`, `handler`, `two-way`, `tool`, `renderfi`.
    pub fn kind(&self) -> &'static str {
        match self {
            WriteSource::Code => "code",
            WriteSource::CApi => "c-api",
            WriteSource::Thread => "thread",
            WriteSource::Handler { .. } => "handler",
            WriteSource::TwoWay { .. } => "two-way",
            WriteSource::Tool => "tool",
            WriteSource::Renderfi => "renderfi",
        }
    }
}

/// One write in the change log.
#[derive(Clone, Debug, PartialEq)]
pub struct SignalWrite {
    /// Grows by one with each write; it goes on after a clear.
    pub seq: u64,
    /// The UI time of the write (`Ui::now`).
    pub time: f64,
    pub path: String,
    pub old: Value,
    pub new: Value,
    /// For a list: what changed in its rows (old and new are null).
    pub list: Option<String>,
    pub source: WriteSource,
}

/// The state of the change log ([`Ui::signal_log_state`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SignalLogState {
    /// The log is there (it records unless paused).
    pub on: bool,
    pub paused: bool,
    /// Most writes it keeps; older ones go.
    pub capacity: usize,
    /// The seq the next write gets.
    pub next: u64,
    /// Writes that went because the log was full.
    pub dropped: u64,
    /// Writes in the log now.
    pub len: usize,
}

/// The newest writes, as a ring.
pub(crate) struct ChangeLog {
    entries: VecDeque<SignalWrite>,
    capacity: usize,
    next: u64,
    dropped: u64,
    paused: bool,
}

/// What a binding of a node is ([`BindingInfo`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingKind {
    /// `attr={path}`: the property takes the signal's value.
    Path,
    /// `attr={bind path}`: and a change by the user writes the signal.
    TwoWay,
    /// `attr={expression}`.
    Expression,
    /// Text with bindings: `<text>Hello {user.name}</text>`.
    Text,
    /// `style={...}`: CSS declarations.
    Style,
    /// `--name={...}`: a custom property.
    Variable,
    /// `on-click={open = !open}`: a handler that writes a signal.
    Handler,
}

impl BindingKind {
    /// `path`, `two-way`, `expression`, `text`, `style`, `variable`, `handler`.
    pub fn name(self) -> &'static str {
        match self {
            BindingKind::Path => "path",
            BindingKind::TwoWay => "two-way",
            BindingKind::Expression => "expression",
            BindingKind::Text => "text",
            BindingKind::Style => "style",
            BindingKind::Variable => "variable",
            BindingKind::Handler => "handler",
        }
    }
}

/// One binding of a node, as tools show it ([`Ui::node_bindings`]).
#[derive(Clone, Debug, PartialEq)]
pub struct BindingInfo {
    /// The attribute: `text`, `class`, `style`, `--level`, `on-click`.
    pub property: String,
    pub kind: BindingKind,
    /// What is between the braces (for a text: the whole text with its braces).
    pub expression: String,
    /// Its value now (null for a handler).
    pub value: Value,
    /// The signal paths it reads.
    pub reads: Vec<String>,
    /// The signal it writes: a two-way binding's path, a handler's target.
    pub writes: Option<String>,
    /// Why it does not work: its last value could not be used (a type an
    /// operator cannot take, a value the property cannot take). An
    /// expression that does not parse is an error of the load, with its
    /// line.
    pub error: Option<String>,
    /// Where it is in markup: file (`None`: markup given as text), line,
    /// column. Needs source positions (debug and editor mode).
    pub place: Option<(Option<String>, u32, u32)>,
}

/// Most writes the change log keeps when a tool asks for 0.
pub const DEFAULT_LOG: usize = 1000;

impl Signals {
    fn push_log(&mut self, path: String, old: Value, new: Value, list: Option<String>) {
        let Some(log) = self.log.as_deref_mut() else { return };
        self.stats.logged += 1;
        if log.entries.len() >= log.capacity {
            log.entries.pop_front();
            log.dropped += 1;
        }
        log.entries.push_back(SignalWrite { seq: log.next, time: self.now, path, old, new, list, source: self.source.clone() });
        log.next += 1;
    }

    /// Record a write of a value (the log is on).
    pub(super) fn log_write(&mut self, s: Sid, value: &Value) {
        let sig = &self.sigs[s as usize];
        let (path, old) = (sig.path.to_string(), sig.value.clone());
        // (the text of a password field: dots)
        let (old, new) = if sig.secret { (super::masked(&old), super::masked(value)) } else { (old, value.clone()) };
        self.push_log(path, old, new, None);
    }

    /// Record a change of the rows of a list (the log is on).
    pub(super) fn log_list(&mut self, list: Sid, change: Option<&crate::data::ListChange>) {
        let sig = &self.sigs[list as usize];
        let rows = sig.list.as_ref().map_or(0, |l| l.keys.len());
        let what = match change {
            None => format!("{rows} rows"),
            Some(crate::data::ListChange::Splice { index, removed, added, .. }) => format!("at {index}: {removed} out, {} in ({rows} rows)", added.len()),
            Some(crate::data::ListChange::Move { from, to, .. }) => format!("row {from} moved to {to}"),
        };
        let path = sig.path.to_string();
        self.push_log(path, Value::Null, Value::Null, Some(what));
    }

    /// The value of a binding's expression now, for tools.
    fn binding_value(&self, b: &Binding) -> Value {
        b.expr.eval(&mut Reader { signals: self, sigs: &b.sigs }).0
    }
}

impl Ui {
    // ---- the change log ----------------------------------------------------------

    /// Turn the change log on (it keeps the newest `capacity` writes; 0
    /// takes [`DEFAULT_LOG`]) or off (`None`: its writes are forgotten).
    /// Each write of a signal is recorded with its time, path, old and new
    /// value and its source ([`WriteSource`]). Off, a write costs one
    /// branch more. Tools turn it on while they show it.
    pub fn set_signal_log(&mut self, capacity: Option<usize>) {
        match capacity {
            None => self.signals.log = None,
            Some(c) => {
                let capacity = if c == 0 { DEFAULT_LOG } else { c };
                let log = self.signals.log.get_or_insert_with(|| Box::new(ChangeLog { entries: VecDeque::new(), capacity, next: 0, dropped: 0, paused: false }));
                log.capacity = capacity;
                while log.entries.len() > capacity {
                    log.entries.pop_front();
                    log.dropped += 1;
                }
                self.signals.now = self.now();
            }
        }
        self.signals.logging = self.signals.log.as_ref().is_some_and(|l| !l.paused);
    }

    /// Stop recording writes for a while (the log keeps what it has), or go on.
    pub fn pause_signal_log(&mut self, paused: bool) {
        if let Some(log) = self.signals.log.as_deref_mut() {
            log.paused = paused;
        }
        self.signals.logging = self.signals.log.as_ref().is_some_and(|l| !l.paused);
    }

    /// Forget the writes in the log (the numbers go on).
    pub fn clear_signal_log(&mut self) {
        if let Some(log) = self.signals.log.as_deref_mut() {
            log.entries.clear();
        }
    }

    pub fn signal_log_state(&self) -> SignalLogState {
        match self.signals.log.as_deref() {
            None => SignalLogState::default(),
            Some(l) => SignalLogState { on: true, paused: l.paused, capacity: l.capacity, next: l.next, dropped: l.dropped, len: l.entries.len() },
        }
    }

    /// The writes in the log with a seq of `since` or more, oldest first.
    pub fn signal_log(&self, since: u64) -> impl Iterator<Item = &SignalWrite> {
        self.signals.log.as_deref().into_iter().flat_map(move |l| {
            // (the seqs follow each other: skip to the first wanted one)
            let first = l.entries.front().map_or(0, |e| e.seq);
            l.entries.iter().skip(since.saturating_sub(first) as usize)
        })
    }

    /// [`Ui::write_signals`] with the source the change log names. The C
    /// API writes with [`WriteSource::CApi`], tools with [`WriteSource::Tool`].
    pub fn write_signals_from(&mut self, source: WriteSource, ops: Vec<super::SignalOp>) -> Result<(), String> {
        if !self.signals.logging {
            return self.write_signals(ops);
        }
        let mut out = Ok(());
        self.write_as(source, |ui| out = ui.write_signals(ops));
        out
    }

    /// Run `f` with the writes in it named as coming from `source` (the log is on).
    pub(super) fn write_as(&mut self, source: WriteSource, f: impl FnOnce(&mut Ui)) {
        self.signals.now = self.now();
        let before = std::mem::replace(&mut self.signals.source, source);
        f(self);
        self.signals.source = before;
    }

    /// Grows with every change of a signal's value, of a list's rows and
    /// of a computed signal's expression. Tools compare it.
    pub fn signal_version(&self) -> u64 {
        self.signals.version
    }

    /// The rows of a list signal, with the fields it has.
    pub fn list_rows(&self, path: &str) -> Vec<Row> {
        let Some(list) = self.signals.list(path) else { return Vec::new() };
        list.keys
            .iter()
            .map(|k| Row { key: k.clone(), fields: list.fields.iter().filter_map(|f| self.data(&format!("{path}.{k}.{f}")).map(|v| (f.clone(), v.clone()))).collect() })
            .collect()
    }

    // ---- the bindings of a node ----------------------------------------------------

    /// The bindings of `node`, in the order of its markup: each bound
    /// property and text with its expression, its value now, the signals
    /// it reads and the error it has; and its handlers that write signals.
    /// For tools (the inspector's Props tab).
    pub fn node_bindings(&self, node: NodeId) -> Vec<BindingInfo> {
        let mut out = Vec::new();
        let source = self.node_source(node);
        let place = |name: &str| {
            let s = source.as_ref()?;
            let pos = s.attrs.iter().find(|a| a.0 == name).map_or((s.line, s.column), |a| (a.1.line, a.1.col));
            Some((s.file.clone(), pos.0, pos.1))
        };
        let path = |s: Sid| self.signals.sigs[s as usize].path.to_string();
        if let Some(b) = self.signals.bound.get(&node) {
            for &(prop, s, two) in &b.props {
                let name = self.ctx.atom_name(prop).unwrap_or_default().to_string();
                let (kind, expression) = if two { (BindingKind::TwoWay, format!("bind {}", path(s))) } else { (BindingKind::Path, path(s)) };
                let value = if self.signals.sigs[s as usize].secret { super::masked(self.signals.value(s)) } else { self.signals.value(s).clone() };
                out.push(BindingInfo { place: place(&name), property: name, kind, expression, value, reads: vec![path(s)], writes: two.then(|| path(s)), error: None });
            }
            for &i in &b.binds {
                let Some(bind) = self.signals.bindings.get(i as usize).and_then(Option::as_ref) else { continue };
                let (name, kind) = match bind.target {
                    Target::Prop(_, prop) if bind.template => (self.ctx.atom_name(prop).unwrap_or_default().to_string(), BindingKind::Text),
                    Target::Prop(_, prop) => (self.ctx.atom_name(prop).unwrap_or_default().to_string(), BindingKind::Expression),
                    Target::Style(_) => ("style".to_string(), BindingKind::Style),
                    Target::Var(_, var) => (self.ctx.atom_name(var).unwrap_or_default().to_string(), BindingKind::Variable),
                    Target::Watch(_) => continue,
                };
                let at = if kind == BindingKind::Text { source.as_ref().map(|s| (s.file.clone(), s.line, s.column)) } else { place(&name) };
                let expression = if kind == BindingKind::Text { bind.expr.source.to_string() } else { bind.expr.source.trim().to_string() };
                let value = self.signals.binding_value(bind);
                let value = if bind.sigs.iter().any(|&s| self.signals.sigs[s as usize].secret) || (name == "text" && crate::frame::is_password(&self.ctx, node)) { super::masked(&value) } else { value };
                out.push(BindingInfo { property: name, kind, expression, value, reads: bind.sigs.iter().map(|&s| path(s)).collect(), writes: None, error: bind.error.as_deref().map(str::to_string), place: at });
            }
        }
        // handlers: `on-click={open = !open}` keeps `{open = !open}@scope` as its action name
        if let Some(n) = self.ctx.node(node) {
            for (atom, value) in &n.props {
                let (Some(name), Some(text)) = (self.ctx.atom_name(*atom), value.as_str()) else { continue };
                let Some((src, scope)) = text.strip_prefix('{').and_then(|t| t.rsplit_once("}@")) else { continue };
                if !name.starts_with("on-") {
                    continue;
                }
                let parsed = expr::Expr::parse(src, true);
                // (`item.x` in a row is the row's field)
                let in_row = |p: &str| match p.strip_prefix("item") {
                    Some(rest) if !scope.is_empty() && (rest.is_empty() || rest.starts_with('.')) => format!("{scope}{rest}"),
                    _ => p.to_string(),
                };
                let (reads, writes, error) = match &parsed {
                    Ok(e) => (e.names.iter().map(|n| in_row(n)).collect(), e.assign.as_deref().map(in_row), None),
                    Err(e) => (Vec::new(), None, Some(e.to_string())),
                };
                out.push(BindingInfo { place: place(&name), property: name.to_string(), kind: BindingKind::Handler, expression: src.to_string(), value: Value::Null, reads, writes, error });
            }
        }
        // (in markup order; the text of an element comes after its attributes)
        rf_util::sort::sort_by_key(&mut out, |b| b.place.as_ref().map_or((u32::MAX, true, u32::MAX), |p| (p.1, b.kind == BindingKind::Text, p.2)));
        out
    }
}

#[cfg(test)]
#[path = "signal_tools_tests.rs"]
mod tests;
