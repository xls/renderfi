//! The `Signals` domain: the data bindings of a node, the signals with
//! their readers, live edits of values (with undo), the change log, and a
//! highlight of the nodes that read a signal (`Overlay.highlightNodes`).
//!
//! The change log costs nothing until a tool turns it on
//! (`Signals.enable`): then each write is recorded with its time, old and
//! new value and its source, in a ring of the newest writes.

use crate::agent::{Agent, Error, Outcome, Params, node_id, type_name, value_json};
use renderfi::{BindingInfo, NodeId, SignalKind, SignalOp, SignalReader, SignalWrite, Ui, Value, WriteSource};
use rf_util::Json;

/// Most edit steps `Signals.undo` can take back.
const MAX_UNDO: usize = 100;

/// Most writes one `Signals.getLog` answer has (default).
const LOG_LIMIT: usize = 500;

/// A place in markup as JSON: file (when there is one), line, column.
fn place_json(j: &mut Json, place: &Option<(Option<String>, u32, u32)>) {
    if let Some((file, line, column)) = place {
        if let Some(f) = file {
            j.set("file", f.as_str());
        }
        j.set("line", *line).set("column", *column);
    }
}

fn binding_json(ui: &Ui, b: &BindingInfo) -> Json {
    let mut j = Json::obj([("property", b.property.as_str().into()), ("kind", b.kind.name().into()), ("expression", b.expression.as_str().into()), ("reads", Json::arr(b.reads.iter().map(String::as_str)))]);
    if b.kind != renderfi::BindingKind::Handler {
        j.set("value", value_json(ui, &b.value));
    }
    if let Some(w) = &b.writes {
        j.set("writes", w.as_str());
    }
    if let Some(e) = &b.error {
        j.set("error", e.as_str());
    }
    place_json(&mut j, &b.place);
    j
}

fn reader_json(ui: &Ui, r: &SignalReader) -> Json {
    match r {
        SignalReader::Property { node, property, expression } => {
            let mut o = Json::obj([("kind", "property".into()), ("nodeId", node_id(*node)), ("type", type_name(ui, *node).into()), ("property", property.as_str().into()), ("description", ui.describe(*node).into())]);
            if let Some(e) = expression {
                o.set("expression", e.as_str());
            }
            o
        }
        SignalReader::Computed(path) => Json::obj([("kind", "computed".into()), ("path", path.as_str().into())]),
        SignalReader::Watch(e) => Json::obj([("kind", "watch".into()), ("expression", e.as_str().into())]),
    }
}

/// A JSON value as a signal value: text, a number, a boolean or null.
fn scalar(v: &Json) -> Option<Value> {
    Some(match v {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Int(i) => Value::Int(*i),
        Json::Num(n) => Value::Float(*n),
        Json::Str(s) => Value::from(s.as_str()),
        _ => return None,
    })
}

/// The key of a row given as a JSON object: its `key` or `id` field, else its index.
fn row_key(row: &Json, index: usize) -> String {
    match row.get("key") {
        Json::Null => match row.get("id") {
            Json::Str(s) => s.clone(),
            Json::Int(i) => i.to_string(),
            _ => index.to_string(),
        },
        Json::Str(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The writes that give `path` the JSON `value`: a scalar is one write, an
/// object writes each field below the path (a record), an array of
/// objects replaces a list.
fn writes_of(path: &str, value: &Json, out: &mut Vec<SignalOp>) -> Result<(), Error> {
    match value {
        Json::Obj(fields) => {
            for (k, v) in fields {
                writes_of(&format!("{path}.{k}"), v, out)?;
            }
        }
        Json::Arr(rows) => {
            let mut list = Vec::new();
            for (i, r) in rows.iter().enumerate() {
                let Json::Obj(fields) = r else { return Err(Error::params(format!("{path}: a list is an array of objects (rows), like [{{\"key\": \"a\", \"title\": \"Milk\"}}]"))) };
                let mut row = renderfi::Row::new(row_key(r, i));
                for (k, v) in fields.iter().filter(|(k, _)| k != "key") {
                    row.fields.push((k.clone(), scalar(v).unwrap_or_else(|| Value::from(v.to_string().as_str()))));
                }
                list.push(row);
            }
            out.push(SignalOp::SetList(path.to_string(), list));
        }
        v => out.push(SignalOp::Set(path.to_string(), scalar(v).unwrap_or_default())),
    }
    Ok(())
}

/// The writes that put back what `ops` change.
fn undo_of(ui: &Ui, ops: &[SignalOp]) -> Vec<SignalOp> {
    ops.iter()
        .filter_map(|op| match op {
            SignalOp::Set(p, _) => Some(SignalOp::Set(p.clone(), ui.data(p).cloned().unwrap_or_default())),
            SignalOp::SetList(p, _) => Some(SignalOp::SetList(p.clone(), ui.list_rows(p))),
            _ => None,
        })
        .collect()
}

/// Where a write came from, as JSON (a handler names its line).
fn source_json(ui: &Ui, s: &WriteSource) -> Json {
    let mut j = Json::obj([("kind", s.kind().into())]);
    match s {
        WriteSource::Handler { node, expression } => {
            j.set("nodeId", node_id(*node)).set("expression", expression.as_str());
            if ui.context().node(*node).is_some() {
                j.set("description", ui.describe(*node));
                if let Some(h) = ui.node_bindings(*node).into_iter().find(|b| b.kind == renderfi::BindingKind::Handler && b.expression == *expression) {
                    j.set("property", h.property.as_str());
                    place_json(&mut j, &h.place);
                }
            }
        }
        WriteSource::TwoWay { node, property } => {
            j.set("nodeId", node_id(*node)).set("property", property.as_str());
            if ui.context().node(*node).is_some() {
                j.set("description", ui.describe(*node));
            }
        }
        _ => {}
    }
    j
}

fn write_json(ui: &Ui, w: &SignalWrite) -> Json {
    let mut j = Json::obj([("seq", w.seq.into()), ("time", w.time.into()), ("path", w.path.as_str().into()), ("source", source_json(ui, &w.source))]);
    match &w.list {
        Some(what) => j.set("list", what.as_str()),
        None => j.set("old", value_json(ui, &w.old)).set("new", value_json(ui, &w.new)),
    };
    j
}

impl Agent {
    /// The methods of the `Signals` domain, `Renderfi.getSignals` and
    /// `Overlay.highlightNodes`. `None`: not one of them.
    pub(crate) fn signals_call(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Option<Result<Outcome, Error>> {
        let p = Params(params);
        let done = |j: Json| Some(Ok(Outcome::Done(j)));
        let fail = |e: Error| Some(Err(e));
        match method {
            "Renderfi.getSignals" => match self.get_signals(ui, &p) {
                Ok(j) => done(j),
                Err(e) => fail(e),
            },
            "Signals.getBindings" => {
                let node = match p.node(ui) {
                    Ok(n) => n,
                    Err(e) => return fail(e),
                };
                let all = ui.node_bindings(node);
                let (handlers, bindings): (Vec<&BindingInfo>, Vec<&BindingInfo>) = all.iter().partition(|b| b.kind == renderfi::BindingKind::Handler);
                done(Json::obj([("nodeId", node_id(node)), ("bindings", Json::arr(bindings.iter().map(|b| binding_json(ui, b)))), ("handlers", Json::arr(handlers.iter().map(|b| binding_json(ui, b))))]))
            }
            "Signals.getReaders" => {
                let path = match p.str("path") {
                    Ok(x) => x,
                    Err(e) => return fail(e),
                };
                let Some(info) = ui.signal_infos().into_iter().find(|i| i.path == path) else { return fail(Error::failed(format!("there is no signal '{path}'"))) };
                let nodes: Vec<Json> = info.readers.iter().filter(|r| matches!(r, SignalReader::Property { .. })).map(|r| reader_json(ui, r)).collect();
                let others: Vec<Json> = info.readers.iter().filter(|r| !matches!(r, SignalReader::Property { .. })).map(|r| reader_json(ui, r)).collect();
                done(Json::obj([("path", path.into()), ("nodes", Json::Arr(nodes)), ("others", Json::Arr(others))]))
            }
            "Signals.setValue" => {
                let path = match p.str("path") {
                    Ok(x) => x.to_string(),
                    Err(e) => return fail(e),
                };
                // (text in `json` is parsed: a tool that has only text sends it so)
                let value = match p.opt_str("json") {
                    Some(text) => match Json::parse(text) {
                        Ok(v) => v,
                        Err(why) => return fail(Error::params(format!("the JSON does not parse: {why}"))),
                    },
                    None => params.get("value").clone(),
                };
                let mut ops = Vec::new();
                if let Err(e) = writes_of(&path, &value, &mut ops) {
                    return fail(e);
                }
                if ops.is_empty() {
                    return fail(Error::params("an empty object writes nothing"));
                }
                let undo = undo_of(ui, &ops);
                let count = ops.len();
                if let Err(why) = ui.write_signals_from(WriteSource::Tool, ops) {
                    return fail(Error::failed(why));
                }
                // the readers follow now, as at the start of a frame
                ui.flush_signals();
                self.signal_undo.push(undo);
                if self.signal_undo.len() > MAX_UNDO {
                    self.signal_undo.remove(0);
                }
                done(Json::obj([("written", count.into()), ("undo", self.signal_undo.len().into())]))
            }
            "Signals.undo" => {
                let Some(step) = self.signal_undo.pop() else { return done(Json::obj([("done", false.into()), ("undo", 0u64.into())])) };
                if let Err(why) = ui.write_signals_from(WriteSource::Tool, step) {
                    return fail(Error::failed(why));
                }
                ui.flush_signals();
                done(Json::obj([("done", true.into()), ("undo", self.signal_undo.len().into())]))
            }
            "Signals.enable" => {
                let capacity = params.get("capacity").as_u64().unwrap_or(0) as usize;
                if !ui.signal_log_state().on || capacity > 0 {
                    ui.set_signal_log(Some(capacity));
                }
                done(self.log_state(ui))
            }
            "Signals.disable" => {
                ui.set_signal_log(None);
                done(self.log_state(ui))
            }
            "Signals.pauseLog" => {
                ui.pause_signal_log(p.flag("paused", true));
                done(self.log_state(ui))
            }
            "Signals.clearLog" => {
                ui.clear_signal_log();
                done(self.log_state(ui))
            }
            "Signals.getLog" => {
                let since = params.get("since").as_u64().unwrap_or(0);
                let limit = params.get("limit").as_u64().map_or(LOG_LIMIT, |l| l as usize);
                let path = p.opt_str("path").unwrap_or("");
                // (a path names the signal and what is below it)
                let wanted = |w: &&SignalWrite| path.is_empty() || w.path == path || w.path.strip_prefix(path).is_some_and(|r| r.starts_with('.'));
                let all: Vec<&SignalWrite> = ui.signal_log(since).filter(wanted).collect();
                let skip = all.len().saturating_sub(limit);
                let entries: Vec<Json> = all[skip..].iter().map(|w| write_json(ui, w)).collect();
                let mut j = self.log_state(ui);
                j.set("entries", Json::Arr(entries));
                done(j)
            }
            "Overlay.highlightNodes" => {
                let mut nodes = Vec::new();
                for n in params.get("nodeIds").items() {
                    match p.node_of(ui, n) {
                        Ok(node) => nodes.push(node),
                        Err(e) => return fail(e),
                    }
                }
                ui.set_highlight_nodes(nodes);
                done(Json::obj::<&str>([]))
            }
            _ => None,
        }
    }

    fn log_state(&self, ui: &Ui) -> Json {
        let s = ui.signal_log_state();
        Json::obj([("enabled", s.on.into()), ("paused", s.paused.into()), ("capacity", (s.capacity as u64).into()), ("next", s.next.into()), ("dropped", s.dropped.into()), ("count", (s.len as u64).into()), ("undo", (self.signal_undo.len() as u64).into())])
    }

    /// `Renderfi.getSignals`: the signals with their values and readers.
    fn get_signals(&mut self, ui: &mut Ui, p: &Params) -> Result<Json, Error> {
        let node = p.opt_node(ui)?;
        let prefix = p.opt_str("prefix").unwrap_or("");
        let search = p.opt_str("search").unwrap_or("").to_lowercase();
        let exact = p.opt_str("path");
        let infos = ui.signal_infos();
        let lists: Vec<String> = infos.iter().filter(|i| matches!(i.kind, SignalKind::List(_))).map(|i| format!("{}.", i.path)).collect();
        let mut out = Vec::new();
        for i in &infos {
            let reads = |n: NodeId| i.readers.iter().any(|r| matches!(r, SignalReader::Property { node, .. } if *node == n));
            let row_field = prefix.is_empty() && search.is_empty() && exact.is_none() && node.is_none() && lists.iter().any(|l| i.path.starts_with(l.as_str()));
            if !i.path.starts_with(prefix) || node.is_some_and(|n| !reads(n)) || row_field || exact.is_some_and(|e| e != i.path) || (!search.is_empty() && !i.path.to_lowercase().contains(&search)) {
                continue;
            }
            let mut o = Json::obj([("path", i.path.as_str().into()), ("value", value_json(ui, &i.value)), ("readers", Json::arr(i.readers.iter().map(|r| reader_json(ui, r))))]);
            match &i.kind {
                SignalKind::Value => o.set("kind", "value"),
                SignalKind::List(rows) => {
                    o.set("kind", "list").set("rows", *rows as u64);
                    // (one list asked for by its path: its rows too)
                    if exact.is_some() {
                        let items = ui.list_rows(&i.path).into_iter().map(|r| Json::Obj(std::iter::once(("key".to_string(), Json::Str(r.key))).chain(r.fields.iter().map(|(k, v)| (k.clone(), value_json(ui, v)))).collect()));
                        o.set("items", Json::arr(items));
                    }
                    &mut o
                }
                SignalKind::Computed(e) => {
                    o.set("kind", "computed").set("expression", e.as_str()).set("stale", i.stale).set("reads", Json::arr(i.reads.iter().map(String::as_str))).set("runs", i.runs as u64);
                    if let Some(t) = i.computed_at {
                        o.set("computedAt", t);
                    }
                    &mut o
                }
            };
            out.push(o);
        }
        Ok(Json::obj([("signals", Json::Arr(out))]))
    }
}
