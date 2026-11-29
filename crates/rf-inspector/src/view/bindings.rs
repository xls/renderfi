//! The data bindings: the Bindings part of the Props tab (what the
//! selected node reads and writes) and the Signals tab (every signal as a
//! tree, its value to edit, who reads it, and the change log). Like the
//! rest of the panel they reach the app only through protocol calls (the
//! `Signals` domain), so they work for an app in another process too.

use super::{MAX_SIGNALS, Ref, Tab, View, button, obj, text_of};
use crate::link::Link;
use renderfi::Builder;
use rf_inspect::Json;
use std::collections::HashSet;

/// Most writes the change log view lists.
const MAX_WRITES: usize = 200;

/// What the Signals tab shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SigView {
    /// The signals as a tree, with their values.
    #[default]
    Values,
    /// The change log: each write with its time, values and source.
    Changes,
}

/// The Signals tab's own state.
#[derive(Default)]
pub(crate) struct SigState {
    /// The text of the search field.
    pub search: String,
    /// Groups (path prefixes) that are closed.
    pub closed: HashSet<String>,
    /// The signal (or group) on show below its row.
    pub selected: Option<String>,
    pub view: SigView,
    /// `Signals.getLog`'s answer (also the log's state and the undo steps).
    pub log: Json,
    /// The reader nodes marked in the app.
    pub marked: Vec<u64>,
    /// Scroll the selected signal into view at the next sync.
    pub reveal: bool,
    /// The rows of the selected list as JSON text.
    pub list_json: String,
}

/// A value as short text: text in quotes, numbers and booleans as they are.
pub(super) fn shown(v: &Json) -> String {
    match v {
        Json::Null => "(no value)".to_string(),
        Json::Str(s) => format!("{s:?}"),
        other => other.to_string(),
    }
}

/// The value a typed text gives, by the kind of the value it replaces: a
/// number must be a number, text stays text, no value takes JSON or text.
pub(super) fn typed(old: &Json, text: &str) -> Result<Json, String> {
    let t = text.trim();
    match old {
        Json::Int(_) | Json::Num(_) => match (t.parse::<i64>(), t.parse::<f64>()) {
            (Ok(i), _) => Ok(Json::Int(i)),
            (_, Ok(f)) if f.is_finite() => Ok(Json::Num(f)),
            _ => Err(format!("'{t}' is not a number")),
        },
        Json::Bool(_) => match t {
            "true" => Ok(Json::Bool(true)),
            "false" => Ok(Json::Bool(false)),
            _ => Err(format!("'{t}' is not true or false")),
        },
        Json::Str(_) => Ok(Json::Str(text.to_string())),
        _ => Ok(Json::parse(t).ok().filter(|j| !matches!(j, Json::Arr(_) | Json::Obj(_))).unwrap_or_else(|| Json::Str(text.to_string()))),
    }
}

/// How a source of a write reads: `handler on-click {n = n + 1}  line 4`.
fn source_text(s: &Json) -> String {
    let place = match (s.get("file").as_str(), s.get("line").as_u64()) {
        (Some(f), Some(l)) => format!("  {f}:{l}"),
        (None, Some(l)) => format!("  line {l}"),
        _ => String::new(),
    };
    match s.get("kind").as_str() {
        Some("handler") => format!("handler {} {{{}}}{place}", s.get("property").as_str().unwrap_or("on-*"), text_of(s.get("expression"))),
        Some("two-way") => format!("two-way {} of {}", text_of(s.get("property")), text_of(s.get("description"))),
        Some("c-api") => "C API".to_string(),
        Some("code") => "code".to_string(),
        Some("thread") => "another thread".to_string(),
        Some("tool") => "inspector".to_string(),
        Some(other) => other.to_string(),
        None => String::new(),
    }
}

/// The groups of a path: `a.b.c` has `a` and `a.b`.
fn groups(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('.').map(move |(i, _)| &path[..i])
}

impl View {
    /// Ask the app for what the Signals tab shows: the signals (all, or
    /// those the search finds) and the change log. Mark the readers of the
    /// selected signal in the app.
    pub(super) fn gather_signals(&mut self, link: &mut dyn Link) -> Result<Json, String> {
        let search = self.sig.search.trim().to_string();
        let params = if search.is_empty() { Json::Null } else { obj(&[("search", search.as_str().into())]) };
        let data = link.call("Renderfi.getSignals", &params).map_err(|e| e.message)?;
        let limit = if self.sig.view == SigView::Changes { MAX_WRITES } else { 1 };
        self.sig.log = link.call("Signals.getLog", &obj(&[("limit", limit.into())])).unwrap_or_default();
        // the nodes that read the selected signal (or the signals of a group)
        let chosen = self.sig.selected.clone().unwrap_or_default();
        let mut nodes: Vec<u64> = Vec::new();
        if !chosen.is_empty() {
            for s in data.get("signals").items() {
                let path = s.get("path").as_str().unwrap_or("");
                if path == chosen || path.strip_prefix(chosen.as_str()).is_some_and(|r| r.starts_with('.')) {
                    nodes.extend(s.get("readers").items().iter().filter_map(|r| r.get("nodeId").as_u64()));
                }
            }
            nodes.sort_unstable();
            nodes.dedup();
        }
        // a selected list: its rows, to edit as JSON
        let list = data.get("signals").items().iter().any(|s| s.get("path").as_str() == Some(chosen.as_str()) && s.get("kind").as_str() == Some("list"));
        self.sig.list_json = if list { link.call("Renderfi.getSignals", &obj(&[("path", chosen.as_str().into())])).map(|j| j.get("signals").items().first().map(|s| s.get("items").to_string()).unwrap_or_default()).unwrap_or_default() } else { String::new() };
        self.mark_readers(link, nodes);
        Ok(data)
    }

    /// Mark `nodes` in the app (the readers of the selected signal).
    pub(super) fn mark_readers(&mut self, link: &mut dyn Link, nodes: Vec<u64>) {
        if nodes != self.sig.marked {
            let _ = link.call("Overlay.highlightNodes", &obj(&[("nodeIds", Json::arr(nodes.iter().copied()))]));
            self.sig.marked = nodes;
        }
    }

    /// Show `path` in the Signals tab: open its groups, select it, scroll to it.
    pub(super) fn show_signal(&mut self, path: &str) {
        for g in groups(path) {
            self.sig.closed.remove(g);
        }
        self.sig.selected = Some(path.to_string());
        self.sig.view = SigView::Values;
        self.sig.reveal = true;
        self.tab = Tab::Signals;
    }

    /// Write a signal from the panel (`Signals.setValue`): one step that
    /// `Signals.undo` takes back. A problem shows above the tab.
    pub(super) fn set_signal(&mut self, link: &mut dyn Link, field: Ref, path: &str, value: Json, text: String) {
        let params = match value {
            Json::Str(s) if matches!(field, Ref::SigJson(_)) => obj(&[("path", path.into()), ("json", s.into())]),
            v => obj(&[("path", path.into()), ("value", v)]),
        };
        match link.call("Signals.setValue", &params) {
            Ok(_) => (self.typing, self.bad) = (None, None),
            Err(e) => {
                self.flash = Some(e.message);
                (self.typing, self.bad) = (Some((field.clone(), text)), Some(field));
            }
        }
    }

    /// The value a signal has now (as `Renderfi.getSignals` gave it).
    pub(super) fn signal_value(&self, path: &str) -> Json {
        self.data.get("signals").items().iter().find(|s| s.get("path").as_str() == Some(path)).map(|s| s.get("value").clone()).unwrap_or_default()
    }

    /// The Bindings part of the Props tab: each bound attribute and text
    /// with its expression, its value now and the signals it reads (a
    /// click shows the signal in the Signals tab); two-way bindings are
    /// marked; then the handlers, with the signal they write. Errors show
    /// at their binding, with the line.
    pub(super) fn bindings(&self, b: &mut Builder, refs: &mut Vec<Ref>) {
        let list = self.bindings.get("bindings").items();
        let handlers = self.bindings.get("handlers").items();
        if list.is_empty() && handlers.is_empty() {
            return;
        }
        let row = |b: &mut Builder, refs: &mut Vec<Ref>, i: usize, x: &Json, handler: bool| {
            let prop = text_of(x.get("property"));
            let kind = x.get("kind").as_str().unwrap_or("");
            let expr = text_of(x.get("expression"));
            let shown_expr = match kind {
                "text" => format!("{expr:?}"),
                _ => format!("{{{expr}}}"),
            };
            let line = x.get("line").as_u64().map(|l| match x.get("file").as_str() {
                Some(f) => format!("{f}:{l}"),
                None => format!("line {l}"),
            });
            let class = if x.get("error").is_null() { "ins-bind" } else { "ins-bind bad" };
            b.node("box").key(format!("bind{i}")).class(class).children(|b| {
                b.node("box").key("top").class("ins-bind-top").children(|b| {
                    b.text(&prop).key("prop").class("ins-bind-prop");
                    b.text(&shown_expr).key("expr").class("ins-expr");
                    if kind == "two-way" {
                        b.text("two-way").key("badge").class("ins-badge");
                    }
                    b.node("box").key("grow").class("ins-grow");
                    if let Some(l) = &line {
                        b.text(l).key("line").class("ins-place");
                    }
                });
                if !handler {
                    b.text(&format!("= {}", shown(x.get("value")))).key("value").class("ins-bind-value");
                }
                let reads = x.get("reads").items();
                let writes = x.get("writes").as_str().filter(|_| handler);
                if !reads.is_empty() || writes.is_some() {
                    b.node("box").key("reads").class("ins-chips").children(|b| {
                        if let Some(w) = writes {
                            b.text("writes").key("w").class("ins-label");
                            refs.push(Ref::SigSelect(w.to_string()));
                            b.node("box").key("wl").class("ins-sig-link").id(&format!("ins-r{}", refs.len() - 1)).set("role", "link").on_click("rf-inspector:do").children(|b| {
                                b.text(w);
                            });
                        }
                        if !reads.is_empty() {
                            b.text("reads").key("r").class("ins-label");
                        }
                        for (k, r) in reads.iter().enumerate() {
                            let path = text_of(r);
                            refs.push(Ref::SigSelect(path.clone()));
                            b.node("box").key(format!("r{k}")).class("ins-sig-link").id(&format!("ins-r{}", refs.len() - 1)).set("role", "link").on_click("rf-inspector:do").children(|b| {
                                b.text(&path);
                            });
                        }
                    });
                }
                if let Some(e) = x.get("error").as_str() {
                    b.text(e).key("error").class("ins-bind-error");
                }
            });
        };
        if !list.is_empty() {
            b.text("Bindings").key("bindings-head").class("ins-head");
            for (i, x) in list.iter().enumerate() {
                row(b, refs, i, x, false);
            }
        }
        if !handlers.is_empty() {
            b.text("Handlers").key("handlers-head").class("ins-head");
            for (i, x) in handlers.iter().enumerate() {
                row(b, refs, 1000 + i, x, true);
            }
        }
    }

    /// The Signals tab: a search field, Values or Changes, and Undo for
    /// the last edit made here.
    pub(super) fn signals_tab(&self, b: &mut Builder, refs: &mut Vec<Ref>, j: &Json) {
        let undo = self.sig.log.get("undo").as_u64().unwrap_or(0);
        b.node("box").key("bar").class("ins-actions").children(|b| {
            b.node("box").key("search").class("ins-grow").children(|b| self.field(b, refs, Ref::SigSearch, "ins-field", &self.sig.search, "search signals by path"));
            let on = |v: SigView| if self.sig.view == v { "ins-word on" } else { "ins-word" };
            button(b, refs, "values", Ref::SigView(SigView::Values), "Values", on(SigView::Values));
            button(b, refs, "changes", Ref::SigView(SigView::Changes), "Changes", on(SigView::Changes));
            let title = if undo > 0 { format!("Undo ({undo})") } else { "Undo".to_string() };
            button(b, refs, "undo", Ref::SigUndo, &title, if undo > 0 { "ins-btn" } else { "ins-btn off" });
        });
        match self.sig.view {
            SigView::Values => self.signal_tree(b, refs, j),
            SigView::Changes => self.change_log(b, refs),
        }
    }

    /// The signals as a tree of their paths: groups open and close, a
    /// signal's value is edited in place (a boolean is a switch). The
    /// selected signal shows what it is and who reads it below its row.
    fn signal_tree(&self, b: &mut Builder, refs: &mut Vec<Ref>, j: &Json) {
        let all = j.get("signals").items();
        if all.is_empty() {
            let why = if self.sig.search.trim().is_empty() { "No signals. Markup reads signals in braces ({user.name}); code writes them with set_data." } else { "No signal path has this text." };
            b.text(why).key("none").class("ins-empty");
            return;
        }
        let searching = !self.sig.search.trim().is_empty();
        let paths: HashSet<&str> = all.iter().filter_map(|s| s.get("path").as_str()).collect();
        // how many signals each group holds
        let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for p in &paths {
            for g in groups(p) {
                *counts.entry(g).or_default() += 1;
            }
        }
        let closed = |g: &str| !searching && self.sig.closed.contains(g);
        let mut shown_groups: HashSet<&str> = HashSet::new();
        let mut rows = 0;
        for s in all {
            let path = s.get("path").as_str().unwrap_or("");
            if rows >= MAX_SIGNALS {
                b.text(&format!("{} signals in all; search to find the others", all.len())).key("more").class("ins-empty");
                break;
            }
            // the groups above it that are not on show yet, down to the first closed one
            let mut hidden = false;
            for g in groups(path) {
                if !paths.contains(g) && shown_groups.insert(g) {
                    self.group_row(b, refs, g, counts.get(g).copied().unwrap_or(0));
                    rows += 1;
                }
                if closed(g) {
                    hidden = true;
                    break;
                }
            }
            if hidden {
                continue;
            }
            self.signal_row(b, refs, s, path, counts.get(path).copied().unwrap_or(0));
            rows += 1;
        }
    }

    /// The row of a group of paths (`cart` of `cart.qty`): its arrow, its
    /// name and how many signals it has. A click on the name selects it:
    /// its readers are marked, and it can be edited as JSON.
    fn group_row(&self, b: &mut Builder, refs: &mut Vec<Ref>, g: &str, count: usize) {
        let depth = g.matches('.').count();
        let leaf = g.rsplit('.').next().unwrap_or(g);
        let open = !self.sig.closed.contains(g);
        let sel = self.sig.selected.as_deref() == Some(g);
        b.node("box").key(format!("g:{g}")).class(if sel { "ins-sig-row group sel" } else { "ins-sig-row group" }).style(&format!("padding-left: {}", 4 + depth * 12)).children(|b| {
            refs.push(Ref::SigToggle(g.to_string()));
            b.node("box").key("arrow").class("ins-arrow").id(&format!("ins-r{}", refs.len() - 1)).on_click("rf-inspector:do").children(|b| {
                b.node("svg").set("src", if open { super::ARROW_OPEN } else { super::ARROW_CLOSED });
            });
            refs.push(Ref::SigSelect(g.to_string()));
            b.node("box").key("name").class("ins-sig-name").id(&format!("ins-r{}", refs.len() - 1)).set("role", "treeitem").on_click("rf-inspector:do").children(|b| {
                b.text(leaf).class("ins-sig-path");
            });
            b.text(&if count == 1 { "1 signal".to_string() } else { format!("{count} signals") }).key("count").class("ins-place");
        });
        if sel {
            // a record: all its values as one JSON object
            let fields: Vec<(String, Json)> = self.data.get("signals").items().iter().filter_map(|s| {
                let p = s.get("path").as_str()?;
                let rest = p.strip_prefix(g)?.strip_prefix('.')?;
                (!rest.contains('.') && s.get("kind").as_str() == Some("value")).then(|| (rest.to_string(), s.get("value").clone()))
            }).collect();
            b.node("box").key(format!("gd:{g}")).class("ins-sig-detail").style(&format!("padding-left: {}", 22 + depth * 12)).children(|b| {
                b.text("Edit as JSON (Enter writes every field as one step)").key("hint").class("ins-sig-note");
                self.field(b, refs, Ref::SigJson(g.to_string()), "ins-field", &Json::Obj(fields).to_string(), "{\"name\": \"Ada\"}");
                self.reader_rows(b, refs, g);
            });
        }
    }

    /// The row of one signal: its name, its value (a field, a switch, or
    /// text for a computed signal and a list), and when it is selected
    /// what it is and who reads it.
    fn signal_row(&self, b: &mut Builder, refs: &mut Vec<Ref>, s: &Json, path: &str, children: usize) {
        let depth = path.matches('.').count();
        let leaf = path.rsplit('.').next().unwrap_or(path);
        let kind = s.get("kind").as_str().unwrap_or("value");
        let value = s.get("value");
        let sel = self.sig.selected.as_deref() == Some(path);
        let open = !self.sig.closed.contains(path);
        b.node("box").key(format!("s:{path}")).class(if sel { "ins-sig-row sel" } else { "ins-sig-row" }).style(&format!("padding-left: {}", 4 + depth * 12)).children(|b| {
            let arrow = b.node("box").key("arrow").class("ins-arrow");
            if children > 0 {
                refs.push(Ref::SigToggle(path.to_string()));
                arrow.id(&format!("ins-r{}", refs.len() - 1)).on_click("rf-inspector:do").children(|b| {
                    b.node("svg").set("src", if open { super::ARROW_OPEN } else { super::ARROW_CLOSED });
                });
            }
            refs.push(Ref::SigSelect(path.to_string()));
            b.node("box").key("name").class("ins-sig-name").id(&format!("ins-r{}", refs.len() - 1)).set("role", "treeitem").on_click("rf-inspector:do").children(|b| {
                b.text(leaf).class(if s.get("readers").items().is_empty() { "ins-sig-path unread" } else { "ins-sig-path" });
            });
            match (kind, value) {
                ("list", _) => {
                    b.text(&format!("list of {} rows", s.get("rows").as_u64().unwrap_or(0))).key("v").class("ins-sig-text");
                }
                ("computed", _) if s.get("stale").as_bool() == Some(true) => {
                    b.text("stale").key("v").class("ins-sig-text");
                }
                ("computed", v) => {
                    b.text(&shown(v)).key("v").class("ins-sig-text computed");
                }
                (_, Json::Bool(on)) => {
                    refs.push(Ref::SigBool(path.to_string(), !on));
                    b.node("box").key("v").class(if *on { "ins-switch on" } else { "ins-switch" }).id(&format!("ins-r{}", refs.len() - 1)).set("role", "switch").set("label", path).on_click("rf-inspector:do").children(|b| {
                        b.text(if *on { "true" } else { "false" });
                    });
                }
                (_, v) => {
                    let text = match v {
                        Json::Null => String::new(),
                        Json::Str(t) => t.clone(),
                        other => other.to_string(),
                    };
                    let class = match v {
                        Json::Int(_) | Json::Num(_) => "ins-value number",
                        Json::Str(_) => "ins-value string",
                        _ => "ins-value",
                    };
                    b.node("box").key("v").class("ins-sig-field").children(|b| self.field(b, refs, Ref::SigValue(path.to_string()), class, &text, "(no value)"));
                }
            }
        });
        if sel {
            b.node("box").key(format!("d:{path}")).class("ins-sig-detail").style(&format!("padding-left: {}", 22 + depth * 12)).children(|b| self.signal_detail(b, refs, s, path));
        }
    }

    /// What the selected signal is: a computed signal's expression, what
    /// it reads and how often it ran; a list's rows as JSON to edit; and
    /// who reads it (marked in the app).
    fn signal_detail(&self, b: &mut Builder, refs: &mut Vec<Ref>, s: &Json, path: &str) {
        match s.get("kind").as_str() {
            Some("computed") => {
                b.text(&format!("computed {{{}}}", text_of(s.get("expression")))).key("expr").class("ins-expr");
                let reads = s.get("reads").items();
                if !reads.is_empty() {
                    b.node("box").key("reads").class("ins-chips").children(|b| {
                        b.text("reads").key("r").class("ins-label");
                        for (k, r) in reads.iter().enumerate() {
                            let p = text_of(r);
                            refs.push(Ref::SigSelect(p.clone()));
                            b.node("box").key(format!("r{k}")).class("ins-sig-link").id(&format!("ins-r{}", refs.len() - 1)).set("role", "link").on_click("rf-inspector:do").children(|b| {
                                b.text(&p);
                            });
                        }
                    });
                }
                let runs = s.get("runs").as_u64().unwrap_or(0);
                let when = match s.get("computedAt").as_f64() {
                    Some(t) => format!(", the last time at {t:.2} s"),
                    None => String::new(),
                };
                let stale = if s.get("stale").as_bool() == Some(true) { "; stale: computed when it is read next" } else { "" };
                let times = match runs {
                    0 => "not computed yet".to_string(),
                    1 => "computed once".to_string(),
                    n => format!("computed {n} times"),
                };
                b.text(&format!("{times}{when}{stale}")).key("runs").class("ins-sig-note");
            }
            Some("list") => {
                b.text("The rows as JSON (Enter writes them as one step; a row's key is its key or id field)").key("hint").class("ins-sig-note");
                self.field(b, refs, Ref::SigJson(path.to_string()), "ins-field", &self.sig.list_json, "[{\"key\": \"a\", \"title\": \"Milk\"}]");
            }
            _ => {}
        }
        self.reader_rows(b, refs, path);
    }

    /// Who reads `path` (and the paths below it): a click on a node selects it.
    fn reader_rows(&self, b: &mut Builder, refs: &mut Vec<Ref>, path: &str) {
        let mut any = false;
        for s in self.data.get("signals").items() {
            let p = s.get("path").as_str().unwrap_or("");
            if p != path && !p.strip_prefix(path).is_some_and(|r| r.starts_with('.')) {
                continue;
            }
            for (i, r) in s.get("readers").items().iter().enumerate().take(20) {
                any = true;
                let key = format!("rd:{p}:{i}");
                match (r.get("kind").as_str(), r.get("nodeId").as_u64()) {
                    (Some("property"), Some(node)) => {
                        let e = r.get("expression").as_str().map(|e| format!("  {{{e}}}")).unwrap_or_default();
                        refs.push(Ref::Select(node));
                        b.node("box").key(key).class("ins-reader-link").id(&format!("ins-r{}", refs.len() - 1)).set("role", "link").on_click("rf-inspector:do").children(|b| {
                            b.text(&format!("<- {} of {}{e}", text_of(r.get("property")), text_of(r.get("description"))));
                        });
                    }
                    (Some("computed"), _) => {
                        let target = text_of(r.get("path"));
                        refs.push(Ref::SigSelect(target.clone()));
                        b.node("box").key(key).class("ins-reader-link").id(&format!("ins-r{}", refs.len() - 1)).set("role", "link").on_click("rf-inspector:do").children(|b| {
                            b.text(&format!("<- computed {target}"));
                        });
                    }
                    _ => {
                        let e = r.get("expression").as_str().filter(|e| !e.is_empty()).map(|e| format!(" on {{{e}}}")).unwrap_or_default();
                        b.text(&format!("<- a watch{e}")).key(key).class("ins-reader");
                    }
                }
            }
        }
        if any {
            if !self.sig.marked.is_empty() {
                b.text(&format!("marked in the app: {} reading nodes", self.sig.marked.len())).key("marked").class("ins-sig-note");
            }
        } else {
            b.text("(no readers)").key("noreaders").class("ins-reader");
        }
    }

    /// The change log: each write, newest first, with its time, its old
    /// and new value and where it came from. Pause and Clear.
    fn change_log(&self, b: &mut Builder, refs: &mut Vec<Ref>) {
        let log = &self.sig.log;
        let paused = log.get("paused").as_bool() == Some(true);
        b.node("box").key("logbar").class("ins-actions").children(|b| {
            button(b, refs, "pause", Ref::SigLogPause, if paused { "Resume" } else { "Pause" }, if paused { "ins-btn on" } else { "ins-btn" });
            button(b, refs, "clear", Ref::SigLogClear, "Clear", "ins-btn");
            b.node("box").key("grow").class("ins-grow");
            let dropped = log.get("dropped").as_u64().unwrap_or(0);
            let count = log.get("count").as_u64().unwrap_or(0);
            let text = if dropped > 0 { format!("{count} writes kept, {dropped} older ones gone") } else { format!("{count} writes") };
            b.text(&text).key("count").class("ins-place");
        });
        if log.get("enabled").as_bool() != Some(true) {
            b.text("The change log is off.").key("off").class("ins-empty");
            return;
        }
        let entries = log.get("entries").items();
        if entries.is_empty() {
            b.text("No writes yet. Each write of a signal shows here with its time, its old and new value and where it came from.").key("none").class("ins-empty");
            return;
        }
        for e in entries.iter().rev() {
            let seq = e.get("seq").as_u64().unwrap_or(0);
            let path = text_of(e.get("path"));
            let change = match e.get("list").as_str() {
                Some(what) => format!("list: {what}"),
                None => format!("{} -> {}", shown(e.get("old")), shown(e.get("new"))),
            };
            b.node("box").key(format!("w{seq}")).class("ins-write").children(|b| {
                b.node("box").key("top").class("ins-write-top").children(|b| {
                    b.text(&format!("{:.2}s", e.get("time").as_f64().unwrap_or(0.0))).key("t").class("ins-write-time");
                    refs.push(Ref::SigSelect(path.clone()));
                    b.node("box").key("p").class("ins-sig-link").id(&format!("ins-r{}", refs.len() - 1)).set("role", "link").on_click("rf-inspector:do").children(|b| {
                        b.text(&path);
                    });
                    b.text(&change).key("c").class("ins-write-change");
                });
                let source = e.get("source");
                match source.get("nodeId").as_u64() {
                    Some(node) => {
                        refs.push(Ref::Select(node));
                        b.node("box").key("s").class("ins-write-source link").id(&format!("ins-r{}", refs.len() - 1)).set("role", "link").on_click("rf-inspector:do").children(|b| {
                            b.text(&source_text(source));
                        });
                    }
                    None => {
                    b.text(&source_text(source)).key("s").class("ins-write-source");
                }
                }
            });
        }
    }
}
