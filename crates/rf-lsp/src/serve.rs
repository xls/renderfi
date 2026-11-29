//! A language server for RFML markup and CSS: the other side of the
//! protocol. Editors such as VS Code, Neovim or Helix start it and get the
//! completion, the hover docs and the color values that the `code-editor`
//! widget gets from the same provider (`rf-complete`).
//!
//! The answers come from a `Ui`: its type registry, its stylesheets and
//! its assets. The program `rfml-language-server` makes a `Ui` with the
//! widgets of rf-widgets. An app that has widgets of its own serves its
//! own registry: it makes its `Ui` as always and calls [`run`], for
//! example when it is started with `--language-server`.
//!
//! ```no_run
//! let mut ui = renderfi::Ui::new();
//! // ... register the app's widgets and components ...
//! let (stdin, stdout) = (std::io::stdin(), std::io::stdout());
//! rf_lsp::serve::run(&mut ui, &mut stdin.lock(), &mut stdout.lock()).unwrap();
//! ```
//!
//! What it answers: `textDocument/completion`, `textDocument/hover` (with
//! a picture for image paths), `textDocument/documentColor` and
//! `textDocument/colorPresentation` (the editor's own color squares and
//! picker). Documents are synced whole. A CSS document is also a
//! stylesheet of the `Ui`, so its variables complete in the other
//! documents; the classes and ids of the markup documents complete in CSS.

use crate::framing::{read_message, write_message};
use renderfi::Ui;
use rf_complete::color::{self, Notation};
use rf_complete::{Item, ItemKind, Language, Provider};
use rf_util::Json;
use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};

/// The text before a place that a request looks at, at most.
const WINDOW: usize = 64 * 1024;

struct Doc {
    language: Language,
    text: String,
    /// Where each line starts.
    lines: Vec<usize>,
}

impl Doc {
    fn new(language: Language, text: String) -> Doc {
        let lines = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
        Doc { language, text, lines }
    }

    fn line(&self, i: usize) -> &str {
        let start = self.lines[i];
        let end = self.lines.get(i + 1).map_or(self.text.len(), |e| e - 1);
        self.text[start..end].trim_end_matches('\r')
    }

    /// The byte offset of an LSP position (a line and UTF-16 units).
    fn offset(&self, pos: &Json) -> usize {
        let line = (pos.get("line").as_u64().unwrap_or(0) as usize).min(self.lines.len() - 1);
        let mut units = pos.get("character").as_u64().unwrap_or(0) as usize;
        let text = self.line(line);
        let mut col = 0;
        for c in text.chars() {
            if units < c.len_utf16() {
                break;
            }
            units -= c.len_utf16();
            col += c.len_utf8();
        }
        self.lines[line] + col
    }

    fn position(&self, offset: usize) -> Json {
        let line = self.lines.partition_point(|&s| s <= offset) - 1;
        let col = offset - self.lines[line];
        let text = self.line(line);
        let units: usize = text[..col.min(text.len())].chars().map(char::len_utf16).sum();
        obj([("line", line.into()), ("character", units.into())])
    }

    fn range(&self, start: usize, end: usize) -> Json {
        obj([("start", self.position(start)), ("end", self.position(end))])
    }

    /// The part of the text a request about `offset` looks at: where it
    /// starts and where it ends (the end of the line of `offset`).
    fn window(&self, offset: usize) -> (usize, usize) {
        let from = self.lines[self.lines.partition_point(|&s| s <= offset.saturating_sub(WINDOW)) - 1];
        let line = self.lines.partition_point(|&s| s <= offset) - 1;
        (from, self.lines[line] + self.line(line).len())
    }
}

fn obj<const N: usize>(pairs: [(&str, Json); N]) -> Json {
    Json::obj(pairs)
}

fn language_of(uri: &str, id: &str) -> Option<Language> {
    Language::from_name(id).or_else(|| uri.rsplit_once('.').and_then(|(_, ext)| Language::from_name(ext)))
}

/// The LSP number of an item kind.
fn kind_number(kind: ItemKind) -> i64 {
    match kind {
        ItemKind::Tag => 7,
        ItemKind::Component => 9,
        ItemKind::CloseTag | ItemKind::Keyword | ItemKind::PseudoClass => 14,
        ItemKind::Attribute | ItemKind::Part => 5,
        ItemKind::Event => 23,
        ItemKind::Value => 12,
        ItemKind::Property => 10,
        ItemKind::Variable | ItemKind::Binding => 6,
        ItemKind::Color | ItemKind::Picker => 16,
        ItemKind::Unit => 11,
        ItemKind::Function | ItemKind::Action => 3,
        ItemKind::Class => 7,
        ItemKind::Id => 21,
        ItemKind::File => 17,
    }
}

/// `text` as an LSP snippet with the caret `back` bytes before its end.
fn snippet(text: &str, back: usize) -> String {
    let at = text.len() - back.min(text.len());
    let esc = |s: &str| s.replace('\\', "\\\\").replace('$', "\\$").replace('}', "\\}");
    format!("{}$0{}", esc(&text[..at]), esc(&text[at..]))
}

/// The server: the open documents and the provider. Give it each message
/// of the client ([`Server::handle`]).
pub struct Server {
    provider: Provider,
    docs: BTreeMap<String, Doc>,
    /// The client is VS Code: it can be asked to show the next list.
    vscode: bool,
    shutdown: bool,
    exited: bool,
}

impl Default for Server {
    fn default() -> Server {
        Server::new()
    }
}

impl Server {
    pub fn new() -> Server {
        Server { provider: Provider::new(), docs: BTreeMap::new(), vscode: false, shutdown: false, exited: false }
    }

    /// The client sent `exit`: stop reading.
    pub fn exited(&self) -> bool {
        self.exited
    }

    /// The client sent `shutdown` before `exit` (the exit code is 0 then).
    pub fn shut_down(&self) -> bool {
        self.shutdown
    }

    /// One message of the client. The answer to send, if the message was
    /// a request.
    pub fn handle(&mut self, ui: &mut Ui, message: &Json) -> Option<Json> {
        let method = message.get("method").as_str()?;
        let params = message.get("params");
        let id = message.get("id");
        let result = match method {
            "initialize" => {
                self.vscode = params.get("clientInfo").get("name").as_str().is_some_and(|n| n.contains("Code"));
                // the workspace folder is the asset folder, unless the app set one
                if !ui.has_assets()
                    && let Some(root) = params.get("rootUri").as_str().and_then(rf_util::uri::file_uri_to_path)
                {
                    ui.set_assets(renderfi::DirAssets::new(root));
                }
                Ok(initialize_result())
            }
            "shutdown" => {
                self.shutdown = true;
                Ok(Json::Null)
            }
            "exit" => {
                self.exited = true;
                return None;
            }
            "textDocument/didOpen" => {
                let d = params.get("textDocument");
                if let (Some(uri), Some(text)) = (d.get("uri").as_str(), d.get("text").as_str())
                    && let Some(language) = language_of(uri, d.get("languageId").as_str().unwrap_or(""))
                {
                    self.docs.insert(uri.to_string(), Doc::new(language, text.to_string()));
                    self.sync(ui, uri);
                }
                return None;
            }
            "textDocument/didChange" => {
                let uri = params.get("textDocument").get("uri").as_str()?;
                // (documents are synced whole: the last change is the text)
                let text = params.get("contentChanges").items().last()?.get("text").as_str()?;
                let language = self.docs.get(uri)?.language;
                self.docs.insert(uri.to_string(), Doc::new(language, text.to_string()));
                self.sync(ui, uri);
                return None;
            }
            "textDocument/didClose" => {
                let uri = params.get("textDocument").get("uri").as_str()?;
                if self.docs.remove(uri).is_some_and(|d| d.language == Language::Css) {
                    ui.remove_stylesheet(uri);
                }
                return None;
            }
            "textDocument/completion" => Ok(self.completion(ui, params).unwrap_or(Json::Null)),
            "textDocument/hover" => Ok(self.hover(ui, params).unwrap_or(Json::Null)),
            "textDocument/documentColor" => Ok(self.colors(ui, params).unwrap_or_else(|| Json::Arr(Vec::new()))),
            "textDocument/colorPresentation" => Ok(self.presentations(params).unwrap_or_else(|| Json::Arr(Vec::new()))),
            _ if id.is_null() => return None,
            _ => Err(obj([("code", Json::Int(-32601)), ("message", format!("{method} is not served").into())])),
        };
        if id.is_null() {
            return None;
        }
        let mut answer = obj([("jsonrpc", "2.0".into()), ("id", id.clone())]);
        match result {
            Ok(r) => answer.set("result", r),
            Err(e) => answer.set("error", e),
        };
        Some(answer)
    }

    /// A document changed: a CSS text is a stylesheet of the UI (a text
    /// with an error keeps the sheet of before), the markup texts give
    /// their classes and ids to the CSS completion.
    fn sync(&mut self, ui: &mut Ui, uri: &str) {
        let Some(doc) = self.docs.get(uri) else { return };
        match doc.language {
            Language::Css => {
                let _ = ui.set_stylesheet(uri, &doc.text);
            }
            Language::Markup => {
                let all: String = self.docs.values().filter(|d| d.language == Language::Markup).map(|d| d.text.as_str()).collect::<Vec<_>>().join("\n");
                self.provider.set_markup(&all);
            }
        }
    }


    fn completion(&mut self, ui: &mut Ui, params: &Json) -> Option<Json> {
        let (doc, offset) = doc_and_offset(&self.docs, params)?;
        let (from, to) = doc.window(offset);
        let list = self.provider.complete(ui, doc.language, &doc.text[from..to], offset - from)?;
        let range = doc.range(from + list.start, from + list.end);
        let vscode = self.vscode;
        let items = list.items.iter().filter(|i| i.kind != ItemKind::Picker).enumerate().map(|(n, i)| completion_item(i, n, &range, vscode));
        Some(obj([("isIncomplete", false.into()), ("items", Json::Arr(items.collect()))]))
    }

    fn hover(&mut self, ui: &mut Ui, params: &Json) -> Option<Json> {
        let (doc, offset) = doc_and_offset(&self.docs, params)?;
        let (from, to) = doc.window(offset);
        let text = &doc.text[from..to];
        if let Some((a, b, preview)) = self.provider.image_at(ui, doc.language, text, offset - from) {
            // the picture itself when it is a file the editor can open
            let file = ui.asset_file_path(&preview.src).filter(|_| preview.error.is_none());
            let value = match file {
                Some(path) => format!("![{}]({})\n\n{}", preview.src, rf_util::uri::path_to_file_uri(&path), preview.caption()),
                None => preview.caption(),
            };
            return Some(obj([("contents", obj([("kind", "markdown".into()), ("value", value.into())])), ("range", doc.range(from + a, from + b))]));
        }
        let h = self.provider.hover(ui, doc.language, text, offset - from)?;
        Some(obj([("contents", obj([("kind", "plaintext".into()), ("value", h.text.into())])), ("range", doc.range(from + h.start, from + h.end))]))
    }

    fn colors(&mut self, ui: &mut Ui, params: &Json) -> Option<Json> {
        let doc = self.docs.get(params.get("textDocument").get("uri").as_str()?)?;
        let scanner = self.provider.scanner(ui, doc.language);
        let mut out = Vec::new();
        for (n, &start) in doc.lines.iter().enumerate() {
            for (a, b, argb) in scanner.colors(doc.line(n)) {
                let ch = |shift: u32| Json::Num(((argb >> shift) & 0xFF) as f64 / 255.0);
                out.push(obj([("range", doc.range(start + a, start + b)), ("color", obj([("red", ch(16)), ("green", ch(8)), ("blue", ch(0)), ("alpha", ch(24))]))]));
            }
        }
        Some(Json::Arr(out))
    }

    /// The texts a color can be written as: the notation of the value in
    /// the text first, then the others.
    fn presentations(&mut self, params: &Json) -> Option<Json> {
        let doc = self.docs.get(params.get("textDocument").get("uri").as_str()?)?;
        let c = params.get("color");
        let ch = |name: &str| ((c.get(name).as_f64().unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round() as u32) & 0xFF;
        let argb = (ch("alpha") << 24) | (ch("red") << 16) | (ch("green") << 8) | ch("blue");
        let range = params.get("range");
        let (a, b) = (doc.offset(range.get("start")), doc.offset(range.get("end")));
        let old = doc.text.get(a..b).unwrap_or("");
        let mut labels = vec![color::recolor(old, argb)];
        for n in Notation::ALL {
            let text = color::format(argb, n);
            if !labels.contains(&text) {
                labels.push(text);
            }
        }
        Some(Json::Arr(labels.into_iter().map(|l| obj([("label", l.as_str().into()), ("textEdit", obj([("range", range.clone()), ("newText", l.as_str().into())]))])).collect()))
    }
}

/// The document a request is about and the place in it.
fn doc_and_offset<'a>(docs: &'a BTreeMap<String, Doc>, params: &Json) -> Option<(&'a Doc, usize)> {
    let doc = docs.get(params.get("textDocument").get("uri").as_str()?)?;
    Some((doc, doc.offset(params.get("position"))))
}

fn initialize_result() -> Json {
    let triggers = ["<", " ", "\"", "'", "/", "{", ":", ".", "-", "#", "@", "(", ","].map(Json::from);
    obj([
        (
            "capabilities",
            obj([
                // 1: the whole text with every change
                ("textDocumentSync", Json::Int(1)),
                ("completionProvider", obj([("triggerCharacters", Json::Arr(triggers.to_vec()))])),
                ("hoverProvider", true.into()),
                ("colorProvider", true.into()),
            ]),
        ),
        ("serverInfo", obj([("name", "rfml-language-server".into()), ("version", env!("CARGO_PKG_VERSION").into())])),
    ])
}

fn completion_item(i: &Item, n: usize, range: &Json, vscode: bool) -> Json {
    let text = i.text();
    let new_text = if i.caret_back > 0 { snippet(text, i.caret_back) } else { text.to_string() };
    let mut item = obj([
        ("label", i.label.as_str().into()),
        ("kind", Json::Int(kind_number(i.kind))),
        // the provider's order
        ("sortText", format!("{n:05}").into()),
        ("filterText", i.label.as_str().into()),
        ("textEdit", obj([("range", range.clone()), ("newText", new_text.into())])),
        // 1: plain text, 2: a snippet (the `$0` is where the caret goes)
        ("insertTextFormat", Json::Int(if i.caret_back > 0 { 2 } else { 1 })),
    ]);
    // (for a color, editors draw the square from a hex color in the detail)
    let detail = match i.color {
        Some(c) => color::format(c, Notation::Hex { upper: false, short: false }),
        None => i.detail.clone(),
    };
    if !detail.is_empty() {
        item.set("detail", detail);
    }
    if !i.doc.is_empty() {
        item.set("documentation", i.doc.as_str());
    }
    if i.again && vscode {
        // an attribute then shows its values
        item.set("command", obj([("title", "Suggest".into()), ("command", "editor.action.triggerSuggest".into())]));
    }
    item
}

/// Serve a client: read its messages from `input` and write the answers
/// to `output` until it sends `exit` or the stream ends. Returns true
/// when the client sent `shutdown` first (the program's exit code is 0).
pub fn run(ui: &mut Ui, input: &mut impl BufRead, output: &mut impl Write) -> io::Result<bool> {
    run_with(ui, |u| u, |_| {}, input, output)
}

/// [`run`] for a UI that something else owns, and with work before each
/// message. `ui_of` gives the UI for one message; `before` runs before
/// each message, while no UI is borrowed. The program
/// `rfml-language-server` keeps its UI in a C context this way, and
/// reloads the plugins whose files changed in `before`.
pub fn run_with<S>(state: &mut S, ui_of: impl Fn(&mut S) -> &mut Ui, mut before: impl FnMut(&mut S), input: &mut impl BufRead, output: &mut impl Write) -> io::Result<bool> {
    let mut server = Server::new();
    while !server.exited() {
        let Some(body) = read_message(input)? else { break };
        let Ok(message) = std::str::from_utf8(&body).map_err(|e| e.to_string()).and_then(Json::parse) else {
            let error = obj([("jsonrpc", "2.0".into()), ("id", Json::Null), ("error", obj([("code", Json::Int(-32700)), ("message", "the message is not JSON".into())]))]);
            write_message(output, &error.to_string())?;
            continue;
        };
        before(state);
        if let Some(answer) = server.handle(ui_of(state), &message) {
            write_message(output, &answer.to_string())?;
        }
    }
    Ok(server.shut_down())
}
