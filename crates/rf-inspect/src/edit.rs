//! The protocol's methods of the layout editor (rf-editor): every
//! operation of the editor is a method, so the inspector, a remote
//! editor and an AI agent do the same things the same way.
//!
//! The methods need editor mode (`Editor.enable`, or `RF_MODE=editor`).
//! In editor mode the methods that change a node (`DOM.setAttributeValue`,
//! `CSS.setProperty` of a node's own style...) also write the change into
//! the node's markup; changes of CSS rules are undo steps.

use crate::agent::{Agent, Error, Outcome, Params, node_id, style_id, style_target};
use renderfi::{Input, Key, Mode, NodeId, StyleTarget, Ui};
use rf_editor::{Editor, HandleKind};
use rf_util::Json;

/// The editor's part of an [`Agent`].
#[derive(Default)]
pub(crate) struct Editing {
    /// Made when a method first needs it.
    editor: Option<Box<Editor>>,
    canvas: rf_editor::Canvas,
    /// The pointer edits in the app's picture.
    on: bool,
    /// The mode before `Editor.enable`.
    mode_before: Option<Mode>,
    /// Grows when the editing state changes besides the editor's own.
    seq: u64,
}

fn failed(message: String) -> Error {
    Error { code: -32000, message }
}

fn ids(nodes: &[NodeId]) -> Json {
    Json::arr(nodes.iter().copied().map(node_id))
}

impl Agent {
    /// True while the pointer edits the app (`Editor.enable`).
    pub fn editing(&self) -> bool {
        self.edit.on
    }

    /// Grows with every change of the editor: tools compare it.
    pub(crate) fn edit_version(&self) -> u64 {
        self.edit.seq + self.edit.editor.as_ref().map_or(0, |e| e.version())
    }

    /// Start or end editing in the app's picture. Starting puts the app
    /// into editor mode; ending puts it back into the mode it had. What
    /// was changed stays, and so do the undo steps.
    pub fn set_editing(&mut self, ui: &mut Ui, on: bool) {
        if on == self.edit.on {
            return;
        }
        self.edit.on = on;
        self.edit.seq += 1;
        if on {
            self.set_pick_mode(ui, false);
            if !ui.is_editor() {
                self.edit.mode_before = Some(ui.mode());
                ui.set_mode(Mode::Editor);
            }
            self.edit.editor.get_or_insert_default();
        } else {
            if let Some(mode) = self.edit.mode_before.take() {
                ui.set_mode(mode);
            }
            self.edit.canvas = rf_editor::Canvas::default();
            ui.set_marks(Vec::new());
        }
        self.edit_frame(ui);
    }

    /// A node of the app that the editor leaves alone (the inspector's
    /// own panel when it is docked in the app).
    pub fn set_edit_skip(&mut self, node: Option<NodeId>) {
        self.edit.canvas.skip = node;
    }

    /// Give the app's input to the editor first, while it edits. True
    /// when the event was the editor's: the app must not see it. As in a
    /// design tool, a click selects an element, a drag moves it, and the
    /// editor's keys edit; the wheel still scrolls the app.
    pub fn edit_event(&mut self, ui: &mut Ui, input: &Input) -> bool {
        if !self.edit.on {
            return false;
        }
        let Some(editor) = self.edit.editor.as_deref_mut() else { return false };
        let used = self.edit.canvas.event(editor, ui, input);
        // the app does not see the move, but its wheel scrolls what is under the pointer now
        if let (true, Input::PointerMove { x, y }) = (used, input) {
            ui.note_pointer(Some((*x, *y)));
        }
        self.edit_frame(ui);
        used
    }

    /// True while the editor is on with nothing selected, nothing dragged
    /// and no palette entry to place: Escape then ends editing.
    pub fn edit_idle(&self) -> bool {
        self.edit.on && !self.edit.canvas.dragging() && self.edit.canvas.armed().is_none() && self.edit.editor.as_ref().is_none_or(|e| e.selection().is_empty())
    }

    /// A pick while the editor is on selects in the editor too: the
    /// element from markup at or above the picked node.
    pub(crate) fn edit_picked(&mut self, ui: &mut Ui, node: Option<NodeId>) {
        if !self.edit.on {
            return;
        }
        let Some(editor) = self.edit.editor.as_deref_mut() else { return };
        let chosen = node.and_then(|n| editor.editable_at(ui, n));
        editor.select(ui, chosen.as_slice());
        self.edit_frame(ui);
    }

    /// A key for the editor's own shortcuts (Delete, Backspace, Ctrl+Z,
    /// Ctrl+Shift+Z, Ctrl+Y, Ctrl+D), typed while the inspector's panel
    /// has the keyboard and none of its text fields is edited. True when
    /// the editor used it. Other keys are not the editor's.
    pub fn edit_key(&mut self, ui: &mut Ui, input: &Input) -> bool {
        let shortcut = match input {
            Input::Key { key: Key::Delete | Key::Backspace, pressed: true, mods } => !mods.ctrl && !mods.alt,
            Input::Key { key: Key::Char(c), pressed: true, mods } => mods.ctrl && !mods.alt && matches!(c.to_ascii_lowercase(), 'z' | 'y' | 'd'),
            _ => false,
        };
        if !self.edit.on || !shortcut {
            return false;
        }
        let Some(editor) = self.edit.editor.as_deref_mut() else { return false };
        let used = self.edit.canvas.event(editor, ui, input);
        self.edit_frame(ui);
        used
    }

    /// Once per turn of the app's loop while editing (and after every
    /// change): the handles and marks follow the layout.
    pub fn edit_frame(&mut self, ui: &mut Ui) {
        if !self.edit.on {
            return;
        }
        self.refresh(ui);
        if let Some(editor) = self.edit.editor.as_deref() {
            ui.set_marks(self.edit.canvas.marks(editor, ui));
        }
    }

    /// The editor, for a method that changes something.
    pub(crate) fn editor(&mut self, ui: &Ui) -> Result<&mut Editor, Error> {
        if !ui.is_editor() {
            return Err(failed("the app is not in editor mode: call Editor.enable first (or start the app with RF_MODE=editor)".into()));
        }
        Ok(self.edit.editor.get_or_insert_default())
    }

    fn state(&mut self, ui: &Ui) -> Json {
        let status = self.edit.editor.as_ref().map(|e| e.status(ui)).unwrap_or_default();
        Json::obj([
            ("enabled", self.edit.on.into()),
            ("mode", ui.mode().name().into()),
            ("selection", ids(&status.selection)),
            ("undo", status.undo.into()),
            ("redo", status.redo.into()),
            ("dirty", status.dirty.into()),
            ("notes", Json::arr(status.notes)),
            ("inserting", self.edit.canvas.armed().map(str::to_string).into()),
        ])
    }

    /// The methods of the editor. `None`: `method` is not one of them
    /// (or it is a method that only changes its ways in editor mode, and
    /// the app is not editing).
    pub(crate) fn edit_call(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Option<Result<Outcome, Error>> {
        let known = method.starts_with("Editor.")
            || matches!(method, "DOM.moveTo" | "DOM.copyTo" | "DOM.removeNode" | "DOM.insertMarkup" | "DOM.wrapNodes" | "DOM.unwrapNode" | "CSS.extractClass")
            || (ui.is_editor() && self.edit.editor.is_some() && matches!(method, "DOM.setAttributeValue" | "DOM.removeAttribute" | "Renderfi.setProperty" | "CSS.setProperty" | "CSS.toggleProperty" | "CSS.setStyleText" | "CSS.addRule" | "CSS.revertEdit" | "CSS.revertAll"));
        if !known {
            return None;
        }
        let done = self.edit_method(ui, method, params);
        self.edit_frame(ui);
        done.map(|r| r.map(Outcome::Done))
    }

    /// The nodes of `nodeIds`, or the one of `nodeId`.
    fn nodes(ui: &Ui, p: &Params) -> Result<Vec<NodeId>, Error> {
        let list = p.0.get("nodeIds").items();
        if list.is_empty() {
            return Ok(vec![p.node(ui)?]);
        }
        list.iter().map(|j| p.node_of(ui, j)).collect()
    }

    fn edit_method(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Option<Result<Json, Error>> {
        let p = Params(params);
        let empty = || Json::obj::<&str>([]);
        // a method whose work is one call of the editor
        macro_rules! with {
            ($body:expr) => {{
                let run = |agent: &mut Agent, ui: &mut Ui| -> Result<Json, Error> {
                    #[allow(clippy::redundant_closure_call)]
                    ($body)(agent.editor(ui)?, ui).map_err(failed)
                };
                run(self, ui)
            }};
        }
        let opt_node = |ui: &Ui, key: &str| -> Result<Option<NodeId>, Error> {
            match params.get(key) {
                j if j.is_null() || j.as_u64() == Some(0) => Ok(None),
                j => p.node_of(ui, j).map(Some),
            }
        };
        Some(match method {
            "Editor.enable" => {
                self.set_editing(ui, true);
                Ok(self.state(ui))
            }
            "Editor.disable" => {
                self.set_editing(ui, false);
                Ok(self.state(ui))
            }
            "Editor.getState" => Ok(self.state(ui)),
            "Editor.select" => (|| {
                let nodes: Vec<NodeId> = params.get("nodeIds").items().iter().map(|j| p.node_of(ui, j)).collect::<Result<_, _>>()?;
                self.editor(ui)?.select(ui, &nodes);
                Ok(self.state(ui))
            })(),
            "Editor.getPalette" => {
                let entries = rf_editor::palette(ui).into_iter().map(|e| {
                    let props = e.props.iter().map(|p| {
                        let mut j = Json::obj([("name", p.name.as_str().into()), ("kind", p.kind.into()), ("default", p.default.as_str().into()), ("doc", p.doc.as_str().into()), ("category", p.category.as_str().into())]);
                        if !p.values.is_empty() {
                            j.set("values", Json::arr(p.values.iter().map(String::as_str)));
                        }
                        j
                    });
                    Json::obj([("name", e.name.as_str().into()), ("group", e.group.into()), ("doc", e.doc.as_str().into()), ("markup", e.markup.as_str().into()), ("properties", Json::arr(props))])
                });
                Ok(Json::obj([("entries", Json::arr(entries))]))
            }
            "Editor.getSource" => (|| {
                let node = p.node(ui)?;
                let editor = self.editor(ui)?;
                let Some(file) = editor.file_of(ui, node) else {
                    return Ok(Json::obj([("editable", false.into()), ("editableNodeId", node_id(editor.editable_at(ui, node).unwrap_or(NodeId(0))))]));
                };
                let attrs: Vec<Json> = editor.attributes_of(ui, node).into_iter().flat_map(|(n, v)| [Json::Str(n), Json::Str(v)]).collect();
                let path = ui.asset_file_path(&file).filter(|_| !file.starts_with("inline:"));
                Ok(Json::obj([
                    ("editable", true.into()),
                    ("file", file.as_str().into()),
                    ("path", path.as_ref().map(|p| p.display().to_string()).into()),
                    ("writable", path.is_some().into()),
                    ("markup", editor.markup_of(ui, node).into()),
                    ("attributes", Json::Arr(attrs)),
                ]))
            })(),
            "Editor.getHandles" => (|| {
                let node = match p.opt_node(ui)? {
                    Some(n) => n,
                    None => *self.edit.editor.as_ref().and_then(|e| e.selection().first()).ok_or_else(|| Error::params("give nodeId, or select a node first"))?,
                };
                let handles = rf_editor::handles(ui, node).into_iter().map(|h| {
                    let (kind, side) = match h.kind {
                        HandleKind::Width => ("width", None),
                        HandleKind::Height => ("height", None),
                        HandleKind::Size => ("size", None),
                        HandleKind::Padding(s) => ("padding", Some(s)),
                        HandleKind::Margin(s) => ("margin", Some(s)),
                        HandleKind::Gap { across } => ("gap", Some(across as usize)),
                    };
                    let mut j = Json::obj([("kind", kind.into()), ("rect", Json::arr([h.rect.x, h.rect.y, h.rect.width, h.rect.height])), ("x", (h.rect.x + h.rect.width / 2.0).into()), ("y", (h.rect.y + h.rect.height / 2.0).into())]);
                    if let Some(s) = side {
                        j.set(if kind == "gap" { "across" } else { "side" }, if kind == "gap" { Json::Bool(s == 1) } else { ["top", "right", "bottom", "left"][s].into() });
                    }
                    j
                });
                Ok(Json::obj([("nodeId", node_id(node)), ("handles", Json::arr(handles))]))
            })(),
            "Editor.setStyle" => (|| {
                let (node, name) = (p.node(ui)?, p.str("name")?);
                let value = params.get("value").as_str().map(str::to_string).or_else(|| params.get("value").as_f64().map(|v| v.to_string()));
                with!(|ed: &mut Editor, ui: &mut Ui| ed.set_style(ui, node, name, value.as_deref()).map(|()| empty()))
            })(),
            "Editor.beginInsert" => (|| {
                let markup = p.str("markup")?.to_string();
                self.editor(ui)?;
                self.edit.canvas.arm(Some(markup));
                self.edit.seq += 1;
                Ok(self.state(ui))
            })(),
            "Editor.cancel" => {
                self.edit.canvas.arm(None);
                self.edit.seq += 1;
                Ok(self.state(ui))
            }
            "Editor.duplicate" => (|| {
                self.editor(ui)?;
                let (editor, canvas) = (self.edit.editor.as_deref_mut().expect("just made"), &mut self.edit.canvas);
                canvas.duplicate(editor, ui).map(|n| Json::obj([("nodeIds", ids(&n))])).map_err(failed)
            })(),
            "Editor.diff" => (|| {
                let (diffs, notes) = self.editor(ui)?.diff(ui);
                let text: String = diffs.iter().map(|d| d.diff.as_str()).collect();
                let files = diffs.iter().map(|d| Json::obj([("file", d.file.as_str().into()), ("path", d.path.as_ref().map(|p| p.display().to_string()).into()), ("writable", d.path.is_some().into()), ("new", d.new.into()), ("diff", d.diff.as_str().into())]));
                Ok(Json::obj([("files", Json::arr(files)), ("notes", Json::arr(notes)), ("text", text.into())]))
            })(),
            "Editor.save" => (|| {
                let rule_file = p.opt_str("file").map(str::to_string);
                let editor = self.editor(ui)?;
                if rule_file.is_some() {
                    editor.rule_file = rule_file;
                }
                let report = editor.save(ui);
                let skipped = report.skipped.iter().map(|(file, why)| Json::obj([("file", file.as_str().into()), ("reason", why.as_str().into())]));
                Ok(Json::obj([("saved", Json::arr(report.saved.iter().map(String::as_str))), ("skipped", Json::arr(skipped))]))
            })(),
            "Editor.export" => (|| {
                let (file, path) = (p.str("file")?, p.str("path")?);
                with!(|ed: &mut Editor, ui: &mut Ui| ed.export(ui, file, std::path::Path::new(path)).map(|()| empty()))
            })(),
            "Editor.revert" | "Editor.undo" | "Editor.redo" => (|| {
                let editor = self.editor(ui)?;
                let done = match method {
                    "Editor.undo" => editor.undo(ui),
                    "Editor.redo" => editor.redo(ui),
                    _ => {
                        editor.revert(ui);
                        true
                    }
                };
                let mut state = self.state(ui);
                state.set("done", done);
                Ok(state)
            })(),
            "Editor.saveAsComponent" => (|| {
                let (node, name) = (p.node(ui)?, p.str("name")?);
                let props: Vec<String> = params.get("props").items().iter().filter_map(|j| j.as_str().map(str::to_string)).collect();
                let file = p.opt_str("file");
                with!(|ed: &mut Editor, ui: &mut Ui| ed.save_as_component(ui, node, name, &props, file).map(|(n, f)| Json::obj([("nodeId", node_id(n)), ("file", f.into())])))
            })(),
            "DOM.moveTo" | "DOM.copyTo" => (|| {
                let nodes = Agent::nodes(ui, &p)?;
                let target = opt_node(ui, "targetNodeId")?.ok_or_else(|| Error::params("the parameter 'targetNodeId' is missing"))?;
                let before = opt_node(ui, "insertBeforeNodeId")?;
                let copy = method == "DOM.copyTo";
                with!(|ed: &mut Editor, ui: &mut Ui| ed.move_to(ui, &nodes, target, before, copy).map(|n| Json::obj([("nodeId", node_id(n.first().copied().unwrap_or(NodeId(0)))), ("nodeIds", ids(&n))])))
            })(),
            "DOM.removeNode" => (|| {
                let nodes = Agent::nodes(ui, &p)?;
                with!(|ed: &mut Editor, ui: &mut Ui| ed.remove(ui, &nodes).map(|()| empty()))
            })(),
            "DOM.insertMarkup" => (|| {
                let target = opt_node(ui, "targetNodeId")?.ok_or_else(|| Error::params("the parameter 'targetNodeId' is missing"))?;
                let (before, markup) = (opt_node(ui, "insertBeforeNodeId")?, p.str("markup")?);
                with!(|ed: &mut Editor, ui: &mut Ui| ed.insert(ui, target, before, markup).map(|n| Json::obj([("nodeId", node_id(n))])))
            })(),
            "DOM.wrapNodes" => (|| {
                let nodes = Agent::nodes(ui, &p)?;
                let container = p.opt_str("container").unwrap_or("column");
                with!(|ed: &mut Editor, ui: &mut Ui| ed.wrap(ui, &nodes, container).map(|n| Json::obj([("nodeId", node_id(n))])))
            })(),
            "DOM.unwrapNode" => (|| {
                let node = p.node(ui)?;
                with!(|ed: &mut Editor, ui: &mut Ui| ed.unwrap(ui, node).map(|n| Json::obj([("nodeIds", ids(&n))])))
            })(),
            "CSS.extractClass" => (|| {
                let (node, class) = (p.node(ui)?, p.str("className")?);
                let target = self.editor(ui)?.extract_class(ui, node, class).map_err(failed)?;
                Ok(Json::obj([("styleId", style_id(ui, &target).into())]))
            })(),

            // ---- methods that also write to the markup in editor mode ----
            "DOM.setAttributeValue" | "DOM.removeAttribute" | "Renderfi.setProperty" => {
                let node = match p.node(ui) {
                    Ok(n) => n,
                    Err(e) => return Some(Err(e)),
                };
                let editor = self.edit.editor.as_deref_mut()?;
                if !editor.editable(ui, node) {
                    return None; // made in code: only the live node changes
                }
                (|| {
                    let name = p.str("name")?;
                    let value = match (method, params.get("value")) {
                        ("DOM.removeAttribute", _) | (_, Json::Null) => None,
                        (_, Json::Str(s)) => Some(s.clone()),
                        (_, other) => Some(other.to_string()),
                    };
                    // a style goes into the style attribute
                    let is_style = ui.style_properties(node).iter().any(|s| &**s == name);
                    let set = if is_style { editor.set_style(ui, node, name, value.as_deref()) } else { editor.set_attribute(ui, node, name, value.as_deref()) };
                    set.map(|()| empty()).map_err(failed)
                })()
            }
            "CSS.setProperty" | "CSS.toggleProperty" | "CSS.setStyleText" => {
                let target = match p.str("styleId").and_then(|id| style_target(ui, id)) {
                    Ok(t) => t,
                    Err(e) => return Some(Err(e)),
                };
                let editor = self.edit.editor.as_deref_mut()?;
                match target {
                    // a node's own style is an attribute of its markup
                    StyleTarget::Node(node) if editor.editable(ui, node) => (|| {
                        let set = match method {
                            "CSS.setProperty" => editor.set_style(ui, node, p.str("name")?, Some(p.str("value")?)),
                            "CSS.toggleProperty" if p.flag("disabled", true) => editor.set_style(ui, node, p.str("name")?, None),
                            "CSS.toggleProperty" => Ok(()),
                            _ => editor.set_attribute(ui, node, "style", Some(p.str("text")?)),
                        };
                        set.map(|()| Json::obj([("editId", 0u32.into())])).map_err(failed)
                    })(),
                    // a rule: the live edit, kept as an undo step
                    _ => return self.styles_step(ui, method, params),
                }
            }
            "CSS.addRule" | "CSS.revertEdit" | "CSS.revertAll" => return self.styles_step(ui, method, params),
            _ => return None,
        })
    }

    /// Run a CSS method as it is, and keep what it did to the live style
    /// edits as an undo step of the editor.
    fn styles_step(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Option<Result<Json, Error>> {
        let before = ui.style_edits().to_vec();
        let done = self.plain(ui, method, params);
        if let Some(editor) = self.edit.editor.as_deref_mut() {
            editor.record_styles(ui, before);
        }
        Some(done.map(|o| match o {
            Outcome::Done(j) | Outcome::AfterInput(j) => j,
            Outcome::Wait(_) => Json::Null,
        }))
    }
}
