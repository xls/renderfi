//! The protocol's `Language` domain: the languages of the app, their
//! tables side by side, which nodes use a key, and changes of one text.
//!
//! A change of a text property that comes from a language key (`text`
//! with `text-key`, `label` with `label-key`...) through
//! `DOM.setAttributeValue` or `Renderfi.setProperty` changes the key's
//! text in the active language: every node with the key shows it. With
//! `thisNode: true` only that node changes instead: its key property goes
//! and the property gets the text. In editor mode both are steps of the
//! layout editor, and the language file is written by `Editor.save`.

use crate::agent::{Agent, Error, Outcome, Params, node_id};
use renderfi::{NodeId, Ui, Value, placeholders};
use rf_util::Json;
use std::collections::HashMap;

fn failed(message: impl Into<String>) -> Error {
    Error { code: -32000, message: message.into() }
}

/// The names that `text-args` of `node` passes (`name=Ada; count=3`).
fn passed_args(ui: &Ui, node: NodeId) -> Vec<String> {
    let args = ui.context().lookup_atom("text-args").and_then(|a| ui.context().get_set(node, a)).and_then(Value::as_str).unwrap_or("");
    args.split(';').filter_map(|p| p.split_once('=')).map(|(k, _)| k.trim().to_string()).filter(|k| !k.is_empty()).collect()
}

/// What the nodes with `key` pass that `text` does not show any more.
fn dropped(ui: &Ui, key: &str, text: &str) -> Vec<String> {
    let shown = placeholders(text);
    let mut out: Vec<String> = Vec::new();
    for (node, prop) in ui.key_usage(key) {
        if prop != "text-key" {
            continue;
        }
        for name in passed_args(ui, node) {
            if !shown.contains(&name.as_str()) && !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// The file of a language and whether a save can write it.
fn file_of(ui: &Ui, code: &str) -> (Option<String>, bool) {
    let file = ui.language_file_of(code).map(str::to_string);
    let writable = file.as_ref().is_some_and(|f| ui.asset_file_path(f).is_some());
    (file, writable)
}

impl Agent {
    /// The methods of the `Language` domain, and the changes of keyed
    /// text properties. `None`: `method` is not one of them.
    pub(crate) fn lang_call(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Option<Result<Outcome, Error>> {
        let p = Params(params);
        let done = match method {
            "Language.getLanguages" => Ok(self.languages_json(ui)),
            "Language.getTable" => self.table_json(ui, &p),
            "Language.getKeyUsage" => p.str("key").map(|key| {
                let nodes = ui.key_usage(key).into_iter().map(|(n, prop)| Json::obj([("nodeId", node_id(n)), ("property", prop.into()), ("description", ui.describe(n).into())]));
                Json::obj([("key", key.into()), ("nodes", Json::arr(nodes))])
            }),
            "Language.setLanguage" => (|| {
                match params.get("code") {
                    Json::Null => ui.clear_language(),
                    j => ui.use_language(j.as_str().ok_or_else(|| Error::params("code is the code of a loaded language, or null"))?).map_err(failed)?,
                }
                Ok(self.languages_json(ui))
            })(),
            "Language.setTranslation" => (|| {
                let (key, text) = (p.str("key")?, p.str("text")?);
                let code = match p.opt_str("code") {
                    Some(c) => c.to_string(),
                    None => ui.language().map(str::to_string).ok_or_else(|| failed("no language is active: give code"))?,
                };
                self.translate(ui, &code, key, text)
            })(),
            "DOM.setAttributeValue" | "Renderfi.setProperty" => {
                let node = match p.node(ui) {
                    Ok(n) => n,
                    Err(e) => return Some(Err(e)),
                };
                let name = p.opt_str("name")?;
                let text = params.get("value").as_str()?;
                // a property with a language key, while a language is on show
                let (_, key) = ui.language_key_of(node, name)?;
                let code = ui.language()?.to_string();
                if p.flag("thisNode", false) {
                    self.own_text(ui, node, name, text)
                } else {
                    self.translate(ui, &code, &key, text).map(|mut j| {
                        j.set("note", format!("{name} shows the language key '{key}': its text in '{code}' changed, for every node that uses the key (thisNode: true changes only this node)"));
                        j
                    })
                }
            }
            _ => return None,
        };
        Some(done.map(Outcome::Done))
    }

    /// Change the text of `key` in language `code`: through the layout
    /// editor in editor mode (an undo step, written by `Editor.save`),
    /// else in the running app only.
    fn translate(&mut self, ui: &mut Ui, code: &str, key: &str, text: &str) -> Result<Json, Error> {
        let editing = ui.is_editor();
        let file = if editing { Some(self.editor(ui)?.set_translation(ui, Some(code), key, text).map_err(failed)?) } else {
            ui.set_translation(code, key, Some(text.trim())).map_err(failed)?;
            None
        };
        let (path, writable) = file_of(ui, code);
        let mut j = Json::obj([("code", code.into()), ("key", key.into()), ("text", text.trim().into()), ("file", file.or(path).into()), ("writable", writable.into()), ("writeBack", editing.into())]);
        if !editing {
            j.set("hint", "changed in the running app only: in editor mode (Editor.enable) the change is written to the language file by Editor.save");
        }
        let lost = dropped(ui, key, text);
        if !lost.is_empty() {
            let names: Vec<String> = lost.iter().map(|n| format!("{{{n}}}")).collect();
            j.set("warning", format!("the text drops {}, which the markup passes (text-args)", names.join(", ")));
        }
        Ok(j)
    }

    /// "Edit only this node": the key property goes, the property gets the text.
    fn own_text(&mut self, ui: &mut Ui, node: NodeId, name: &str, text: &str) -> Result<Json, Error> {
        let key_prop = format!("{name}-key");
        if ui.is_editor() && self.editor(ui)?.editable(ui, node) {
            self.editor(ui)?.set_own_text(ui, node, name, text).map_err(failed)?;
        } else {
            ui.set(node, key_prop.as_str(), Value::Null).map_err(|e| failed(format!("{key_prop}: {e}")))?;
            ui.set(node, name, text).map_err(|e| failed(format!("{name}: {e}")))?;
        }
        Ok(Json::obj([("thisNode", true.into()), ("removed", key_prop.into())]))
    }

    fn languages_json(&self, ui: &Ui) -> Json {
        let list = ui.languages().into_iter().map(|l| {
            let (file, writable) = file_of(ui, &l.code);
            Json::obj([("code", l.code.into()), ("file", file.into()), ("writable", writable.into()), ("keys", l.keys.into()), ("active", l.active.into())])
        });
        Json::obj([("active", ui.language().map(str::to_string).into()), ("languages", Json::arr(list))])
    }

    /// `Language.getTable`: every key of every language side by side.
    fn table_json(&self, ui: &Ui, p: &Params) -> Result<Json, Error> {
        let codes: Vec<String> = match p.opt_str("code") {
            Some(c) if ui.language_table(c).is_none() => return Err(failed(format!("no language '{c}' is loaded"))),
            Some(c) => vec![c.to_string()],
            None => ui.language_codes(),
        };
        let all = ui.language_codes();
        let search = p.opt_str("search").map(str::to_lowercase).filter(|s| !s.is_empty());
        // the keys the nodes use (inside nodeId, when given), counted
        let scope = p.opt_node(ui)?;
        let tree = ui.context().tree();
        let mut used: HashMap<String, usize> = HashMap::new();
        for n in tree.iter() {
            if scope.is_some_and(|s| s != n.id && !tree.is_ancestor(s, n.id)) {
                continue;
            }
            for (_, key) in ui.language_keys(n.id) {
                *used.entry(key).or_default() += 1;
            }
        }
        let mut keys: Vec<&String> = all.iter().filter_map(|c| ui.language_table(c)).flat_map(|t| t.keys()).collect();
        if scope.is_some() {
            keys = used.keys().collect();
        }
        keys.sort();
        keys.dedup();
        let rows = keys.into_iter().filter_map(|key| {
            let value = |c: &String| ui.language_table(c).and_then(|t| t.get(key));
            if let Some(s) = &search
                && !key.to_lowercase().contains(s.as_str())
                && !all.iter().any(|c| value(c).is_some_and(|v| v.to_lowercase().contains(s.as_str())))
            {
                return None;
            }
            let values = Json::Obj(codes.iter().filter_map(|c| Some((c.clone(), Json::Str(value(c)?.clone())))).collect());
            let missing: Vec<&str> = all.iter().filter(|c| value(c).is_none()).map(String::as_str).collect();
            let params: Vec<&str> = all.iter().filter_map(value).flat_map(|v| placeholders(v)).fold(Vec::new(), |mut acc, n| {
                if !acc.contains(&n) {
                    acc.push(n);
                }
                acc
            });
            Some(Json::obj([("key", key.as_str().into()), ("values", values), ("missing", Json::arr(missing)), ("used", used.get(key).copied().unwrap_or(0).into()), ("placeholders", Json::arr(params))]))
        });
        Ok(Json::obj([("active", ui.language().map(str::to_string).into()), ("languages", Json::arr(all.iter().map(String::as_str))), ("keys", Json::arr(rows))]))
    }

    /// What `Renderfi.getProperties` tells about property `name` of
    /// `node` when it comes from a language key: the key, the active
    /// language, its text there (null: the language lacks the key; the
    /// property's own value shows), the placeholders of the text and the
    /// names the node passes.
    pub(crate) fn keyed_json(ui: &Ui, node: NodeId, name: &str) -> Option<Json> {
        let (key_prop, key) = ui.language_key_of(node, name)?;
        let code = ui.language()?;
        let template = ui.translate(&key);
        let (file, writable) = file_of(ui, code);
        let params: Vec<&str> = template.map(placeholders).unwrap_or_default();
        Some(Json::obj([
            ("keyProperty", key_prop.into()),
            ("key", key.as_str().into()),
            ("language", code.into()),
            ("template", template.map(str::to_string).into()),
            ("file", file.into()),
            ("writable", writable.into()),
            ("placeholders", Json::arr(params)),
            ("args", Json::arr(if name == "text" { passed_args(ui, node) } else { Vec::new() })),
        ]))
    }
}
