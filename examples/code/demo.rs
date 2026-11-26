//! The code editor demo (examples/code/code.rfml): a file tree, tabs with
//! one `code-editor` each, a find bar and a status bar. Shared by the
//! window app (apps/code) and its tests, so there is one copy of this code.
//!
//! Files come from the Ui's asset source with `Ui::load_file`: they are
//! read on a thread and arrive at a later update, so a big file never
//! blocks a frame.
//!
//! With a folder on disk ([`load_folder`]) the editors get language
//! servers (`rf-lsp`): live diagnostics, completion, hover, signature
//! help, go to definition (in another file too: it opens in a tab),
//! references, rename, format and fixes, with the server's state in the
//! status bar. The sample project in the binary ([`load`]) has no files on
//! disk for a server, so a small "language service" made of plain word
//! lists shows the editor services there: completions, hover text, go to
//! definition, signature help and diagnostics. It also answers when no
//! server takes a file.
#![allow(dead_code)]

use renderfi::{Action, AssetEvent, AssetSink, AssetSource, NodeId, Ui};
use rf_lsp::{Config, Goto, Location, Lsp, LspEvent};
use rf_widgets::code::{self, CodeEvent, CompletionItem, CompletionKind, Completions, Diagnostic, FindOptions, Marker, MarkerKind, Pos, Severity, SignatureHelp};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Receiver;

/// The folder of the files shown in the tree.
pub const PROJECT: &str = "project";

/// Something only the window can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Put this text on the clipboard.
    Copy(String),
    /// Read the clipboard and give it to the focused editor (`Ui::insert_text`).
    Paste,
}

struct Tab {
    path: String,
    tab: NodeId,
    editor: NodeId,
    /// The text is in (the file arrived).
    loaded: bool,
}

/// Something in the pick bar: a place (a reference) or a fix.
enum Pick {
    Place(Location),
    Fix(usize),
}

/// The callback that wakes the window's event loop.
pub type WakeFn = Arc<dyn Fn() + Send + Sync>;

pub struct Demo {
    tabs: Vec<Tab>,
    current: Option<usize>,
    dark: bool,
    minimap: bool,
    find: FindOptions,
    /// File rows of the tree by path.
    rows: Vec<(String, NodeId)>,
    /// Where the tree's files are in the asset source ("project", or ""
    /// for a folder).
    prefix: String,
    /// The folder on disk (None: the sample project in the binary).
    root: Option<PathBuf>,
    lsp: Option<Lsp>,
    /// Places to show once their file is in: (tab path, place).
    reveal: Vec<(String, Location)>,
    picks: Vec<Pick>,
    pick_nodes: Vec<NodeId>,
    /// The editor and place of the rename being typed.
    renaming: Option<(NodeId, usize)>,
    /// The file list of a folder, made on a thread.
    listing: Option<Receiver<Vec<String>>>,
    wake: Option<WakeFn>,
}

/// Folders the tree leaves out (build output, dependencies).
const SKIP: &[&str] = &["target", "node_modules", "build", "out", "dist", "__pycache__"];
/// Most files the tree lists.
const MAX_FILES: usize = 5000;

const UI_DARK: &str = ":root { --bg: #1d1f23; --panel: #25272c; --fg: #d8dbe0; --muted: #8a909a; --line: #34373e; --button: #33363d; --button-hover: #3d4048; --field: #1b1d21; --accent: #3c74d6; --accent-fg: #ffffff }\n";
const UI_LIGHT: &str = ":root { --bg: #f4f5f7; --panel: #e9ebef; --fg: #24292f; --muted: #6a717c; --line: #d0d4da; --button: #dcdfe4; --button-hover: #cfd3d9; --field: #ffffff; --accent: #2f6fd6; --accent-fg: #ffffff }\n";

/// The theme sheet: the app's colors and the code colors.
fn theme(dark: bool) -> String {
    let code = if dark { &rf_syntax::theme::DARK } else { &rf_syntax::theme::LIGHT };
    format!("{}{}", if dark { UI_DARK } else { UI_LIGHT }, code.css(":root"))
}

/// Register the widgets, load the markup, make it the root and fill the
/// file tree from the asset folder `project`.
pub fn load(ui: &mut Ui) -> Demo {
    let mut demo = build(ui, PROJECT);
    let files = ui.asset_list(PROJECT);
    demo.fill_tree(ui, files);
    demo
}

/// Show the files of `folder` on disk, with language servers from
/// `config` (`Config::load` reads the user's and the folder's settings).
/// The file list is made on a thread; it shows at a later update.
pub fn load_folder(ui: &mut Ui, folder: &Path, config: Config) -> Demo {
    let folder = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    ui.set_assets(renderfi::DirAssets::new(&folder));
    ui.set_url_source(FileUrls);
    let mut demo = build(ui, "");
    let mut lsp = Lsp::new(config);
    lsp.add_folder(&folder);
    demo.lsp = Some(lsp);
    if let Some(b) = ui.find("lsp-buttons") {
        let _ = ui.set(b, "display", "flex");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let dir = folder.clone();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        list_files(&dir, &dir, &mut out);
        out.sort();
        let _ = tx.send(out);
    });
    demo.listing = Some(rx);
    demo.root = Some(folder);
    demo
}

/// The files under `dir` (paths from `root`), without hidden files and
/// build folders, up to [`MAX_FILES`].
fn list_files(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if out.len() >= MAX_FILES || name.starts_with('.') {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() && !SKIP.contains(&name.as_str()) => list_files(root, &e.path(), out),
            Ok(t) if t.is_file() => {
                if let Ok(rel) = e.path().strip_prefix(root) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
            _ => {}
        }
    }
}

/// `file://` URLs for files outside the folder (a definition in a
/// library): read on a thread, like the folder's own files.
struct FileUrls;

impl AssetSource for FileUrls {
    fn read(&self, _path: &str) -> Option<std::borrow::Cow<'_, [u8]>> {
        None
    }
    fn is_async(&self) -> bool {
        true
    }
    fn request(&self, path: &str, sink: AssetSink) {
        let file = rf_util::uri::file_uri_to_path(path);
        std::thread::spawn(move || {
            let r = file.ok_or_else(|| "not a file URL".to_string()).and_then(|p| std::fs::read(p).map_err(|e| e.to_string()));
            sink.finish(r);
        });
    }
}

/// The markup, the theme and an empty demo.
fn build(ui: &mut Ui, prefix: &str) -> Demo {
    rf_widgets::register(ui).expect("widget types");
    let markup = match ui.read_asset("code.rfml") {
        Some(bytes) => String::from_utf8(bytes).expect("code.rfml is UTF-8"),
        None => include_str!("code.rfml").to_string(),
    };
    let root = ui.load_markup(&markup).unwrap_or_else(|e| panic!("code.rfml: {e:#?}"));
    ui.set_root(root).unwrap();
    ui.set_stylesheet("theme", &theme(true)).expect("theme");
    Demo {
        tabs: Vec::new(),
        current: None,
        dark: true,
        minimap: false,
        find: FindOptions::default(),
        rows: Vec::new(),
        prefix: prefix.to_string(),
        root: None,
        lsp: None,
        reveal: Vec::new(),
        picks: Vec::new(),
        pick_nodes: Vec::new(),
        renaming: None,
        listing: None,
        wake: None,
    }
}

impl Demo {
    /// Rows in the file tree for these asset paths (sorted).
    fn fill_tree(&mut self, ui: &mut Ui, paths: Vec<String>) {
        let files = ui.find("files").unwrap();
        let mut folder = String::new();
        for path in paths {
            let rel = path.strip_prefix(self.prefix.as_str()).unwrap_or(&path).trim_start_matches('/').to_string();
            let (dir, name) = rel.rsplit_once('/').unwrap_or(("", &rel));
            if dir != folder {
                folder = dir.to_string();
                let f = ui.add(Some(files), "text", "").unwrap();
                ui.set_class(f, "folder", true).unwrap();
                ui.set(f, "text", format!("{dir}/")).unwrap();
            }
            let row = ui.add(Some(files), "text", "").unwrap();
            ui.set_class(row, "file", true).unwrap();
            ui.set(row, "text", if dir.is_empty() { name.to_string() } else { format!("  {name}") }).unwrap();
            ui.set(row, "on-click", format!("open:{path}")).unwrap();
            self.rows.push((path, row));
        }
    }

    /// The callback that wakes the event loop when a server sent something
    /// or the file list is ready.
    pub fn set_wake_callback(&mut self, f: WakeFn) {
        if let Some(l) = &mut self.lsp {
            let w = f.clone();
            l.set_wake_callback(move || w());
        }
        self.wake = Some(f);
    }

    /// When the demo has timed work (a server restart, a refresh).
    pub fn timeout(&self) -> Option<std::time::Duration> {
        self.lsp.as_ref().and_then(|l| l.timeout())
    }

    /// The language servers (None for the sample project).
    pub fn lsp(&mut self) -> Option<&mut Lsp> {
        self.lsp.as_mut()
    }

    /// The file of a tab on disk.
    fn disk_path(&self, path: &str) -> Option<PathBuf> {
        if path.starts_with("file://") {
            return rf_util::uri::file_uri_to_path(path);
        }
        Some(self.root.as_ref()?.join(path))
    }

    /// The tab path of a file on disk: from the folder, or a `file://` URL.
    fn tab_path(&self, file: &Path) -> String {
        match self.root.as_ref().and_then(|r| file.strip_prefix(r).ok()) {
            Some(rel) => rel.to_string_lossy().replace('\\', "/"),
            None => rf_util::uri::path_to_file_uri(file),
        }
    }

    /// True when a language server takes care of this editor.
    fn served(&self, ed: NodeId) -> bool {
        self.lsp.as_ref().is_some_and(|l| l.serves(ed))
    }

    /// Show a place: switch to its tab, or open the file in a new tab and
    /// show the place when it is in.
    pub fn show_location(&mut self, ui: &mut Ui, at: &Location) {
        let path = self.tab_path(&at.path);
        match self.tabs.iter().position(|t| t.path == path) {
            Some(i) if self.tabs[i].loaded => {
                self.show(ui, i);
                select_location(ui, self.tabs[i].editor, at);
            }
            _ => {
                self.reveal.retain(|r| r.0 != path);
                self.reveal.push((path.clone(), at.clone()));
                self.open(ui, &path);
            }
        }
    }

    fn show_picks(&mut self, ui: &mut Ui, title: &str, labels: Vec<String>, picks: Vec<Pick>) {
        for n in self.pick_nodes.drain(..) {
            let _ = ui.destroy(n);
        }
        let (Some(bar), Some(list)) = (ui.find("pickbar"), ui.find("picks")) else { return };
        let _ = ui.set(bar, "display", "flex");
        if let Some(t) = ui.find("pick-title") {
            let _ = ui.set(t, "text", title);
        }
        for (i, label) in labels.into_iter().enumerate().take(12) {
            let b = ui.add(Some(list), "box", "").unwrap();
            ui.set_class(b, "btn", true).unwrap();
            ui.set(b, "on-click", format!("pick:{i}")).unwrap();
            let t = ui.add(Some(b), "text", "").unwrap();
            ui.set(t, "text", label).unwrap();
            self.pick_nodes.push(b);
        }
        self.picks = picks;
    }

    fn hide(&self, ui: &mut Ui, id: &str) {
        if let Some(n) = ui.find(id) {
            let _ = ui.set(n, "display", "none");
        }
    }

    /// What the language servers want done.
    fn lsp_events(&mut self, ui: &mut Ui) {
        let Some(l) = &mut self.lsp else { return };
        for e in l.take_events() {
            match e {
                LspEvent::Show(at) => self.show_location(ui, &at),
                LspEvent::Locations { title, list } => {
                    let labels = list.iter().map(|l| format!("{}:{}", l.path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned()), l.start.0 + 1)).collect();
                    self.show_picks(ui, &title, labels, list.into_iter().map(Pick::Place).collect());
                }
                LspEvent::CodeActions { titles, .. } if titles.is_empty() => self.message(ui, "no fixes here"),
                LspEvent::CodeActions { titles, .. } => {
                    let picks = (0..titles.len()).map(Pick::Fix).collect();
                    self.show_picks(ui, "Fixes", titles, picks);
                }
                LspEvent::RenameReady { node, offset, placeholder } => {
                    self.renaming = Some((node, offset));
                    if let (Some(bar), Some(input)) = (ui.find("renamebar"), ui.find("rename")) {
                        let _ = ui.set(bar, "display", "flex");
                        let _ = ui.set(input, "text", placeholder);
                        ui.focus(Some(input));
                    }
                }
                LspEvent::Message { text, .. } => self.message(ui, &text),
                LspEvent::Edited { files, not_open } if not_open.is_empty() => self.message(ui, &format!("changed {files} open file(s)")),
                LspEvent::Edited { files, not_open } => self.message(ui, &format!("changed {files} open file(s); {} more need opening", not_open.len())),
                LspEvent::Status => self.status(ui),
            }
        }
    }

    /// The caret of the current editor.
    fn caret(&self, ui: &mut Ui) -> Option<(NodeId, usize)> {
        let ed = self.editor()?;
        Some((ed, code::selections(ui, ed).first().map_or(0, |s| s.1)))
    }

    /// The editor of the current tab.
    pub fn editor(&self) -> Option<NodeId> {
        self.current.map(|i| self.tabs[i].editor)
    }

    /// The file of this tab arrived.
    pub fn is_loaded(&self, path: &str) -> bool {
        self.tabs.iter().any(|t| t.path == path && t.loaded)
    }

    pub fn open_paths(&self) -> Vec<String> {
        self.tabs.iter().map(|t| t.path.clone()).collect()
    }

    /// Open a file in a tab (or show its tab). It loads in the background.
    pub fn open(&mut self, ui: &mut Ui, path: &str) {
        if let Some(i) = self.tabs.iter().position(|t| t.path == path) {
            self.show(ui, i);
            return;
        }
        let tabs = ui.find("tabs").unwrap();
        let editors = ui.find("editors").unwrap();
        let tab = ui.add(Some(tabs), "box", "").unwrap();
        ui.set_class(tab, "tab", true).unwrap();
        ui.set(tab, "on-click", format!("tab:{path}")).unwrap();
        let name = path.rsplit('/').next().unwrap_or(path);
        let label = ui.add(Some(tab), "text", "").unwrap();
        ui.set(label, "text", name).unwrap();
        let close = ui.add(Some(tab), "box", "").unwrap();
        ui.set_class(close, "tab-close", true).unwrap();
        ui.set(close, "on-click", format!("close:{path}")).unwrap();
        let x = ui.add(Some(close), "text", "").unwrap();
        ui.set(x, "text", "x").unwrap();
        let editor = ui.add(Some(editors), "code-editor", "").unwrap();
        let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
        for (prop, v) in [("on-change", "ed.change"), ("on-cursor", "ed.cursor"), ("on-save", "ed.save"), ("on-clipboard", "ed.clip"), ("on-find", "ed.find"), ("on-request", "ed.ask"), ("on-gutter", "ed.gutter")] {
            ui.set(editor, prop, v).unwrap();
        }
        ui.set(editor, "language", ext).unwrap();
        ui.set(editor, "minimap", self.minimap).unwrap();
        ui.set(editor, "read-only", true).unwrap();
        if let Err(e) = ui.load_file(path) {
            self.message(ui, &e);
        }
        self.tabs.push(Tab { path: path.to_string(), tab, editor, loaded: false });
        self.show(ui, self.tabs.len() - 1);
        self.message(ui, &format!("loading {name}..."));
    }

    fn show(&mut self, ui: &mut Ui, i: usize) {
        self.current = Some(i);
        for (k, t) in self.tabs.iter().enumerate() {
            let _ = ui.set_class(t.tab, "current", k == i);
            let _ = ui.set(t.editor, "display", if k == i { "flex" } else { "none" });
        }
        for (p, row) in &self.rows {
            let _ = ui.set_class(*row, "open", *p == self.tabs[i].path);
        }
        if let Some(e) = ui.find("empty") {
            let _ = ui.set(e, "display", "none");
        }
        ui.focus(Some(self.tabs[i].editor));
        self.status(ui);
    }

    fn close(&mut self, ui: &mut Ui, path: &str) {
        let Some(i) = self.tabs.iter().position(|t| t.path == path) else { return };
        let t = self.tabs.remove(i);
        if let Some(l) = &mut self.lsp {
            l.close(t.editor);
        }
        let _ = ui.destroy(t.tab);
        let _ = ui.destroy(t.editor);
        if self.tabs.is_empty() {
            self.current = None;
            if let Some(e) = ui.find("empty") {
                let _ = ui.set(e, "display", "flex");
            }
            for (_, row) in &self.rows {
                let _ = ui.set_class(*row, "open", false);
            }
        } else {
            self.show(ui, i.min(self.tabs.len() - 1));
        }
    }

    fn message(&self, ui: &mut Ui, text: &str) {
        if let Some(n) = ui.find("status-msg") {
            let _ = ui.set(n, "text", text);
        }
    }

    /// The status bar: caret place, language, problems.
    fn status(&self, ui: &mut Ui) {
        let Some(ed) = self.editor() else { return };
        let head = code::selections(ui, ed).first().map_or(0, |s| s.1);
        let (pos, carets, lang, problems) = code::with_doc(ui, ed, |d| (d.pos(head), d.sels.len(), d.grammar().map_or("Plain text".to_string(), |g| g.name.clone()), d.diagnostics.len())).unwrap();
        let col = code::with_doc(ui, ed, |d| d.line(pos.line)[..pos.col].chars().count()).unwrap_or(0);
        let place = if carets > 1 { format!("Ln {}, Col {} ({carets} carets)", pos.line + 1, col + 1) } else { format!("Ln {}, Col {}", pos.line + 1, col + 1) };
        let server = self.lsp.as_ref().map_or(String::new(), |l| l.status_text(ed));
        for (id, text) in [("status-pos", place), ("status-lang", lang), ("status-problems", format!("{problems} problem{}", if problems == 1 { "" } else { "s" })), ("status-lsp", server)] {
            if let Some(n) = ui.find(id) {
                let _ = ui.set(n, "text", text);
            }
        }
    }

    /// Files that arrived: into their editors. Call it after each update.
    /// True when one arrived (the UI changed).
    pub fn after_update(&mut self, ui: &mut Ui) -> bool {
        let mut any = false;
        if let Some(files) = self.listing.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.listing = None;
            self.fill_tree(ui, files);
            any = true;
        }
        for e in ui.asset_events() {
            let AssetEvent::File { path, data } = e else { continue };
            let Some(i) = self.tabs.iter().position(|t| t.path == path) else { continue };
            match data {
                Ok(bytes) => {
                    let ed = self.tabs[i].editor;
                    let text = String::from_utf8_lossy(&bytes);
                    code::set_text(ui, ed, &text);
                    let _ = ui.set(ed, "read-only", false);
                    self.tabs[i].loaded = true;
                    code::take_events(ui, ed);
                    let file = self.disk_path(&path);
                    let served = match (&mut self.lsp, file) {
                        (Some(l), Some(file)) => l.open(ui, ed, &file),
                        _ => false,
                    };
                    if !served {
                        lint(ui, ed);
                    }
                    if let Some(k) = self.reveal.iter().position(|r| r.0 == path) {
                        let (_, at) = self.reveal.remove(k);
                        select_location(ui, ed, &at);
                    }
                    let lines = code::with_doc(ui, ed, |d| d.line_count()).unwrap_or(0);
                    self.message(ui, &format!("{path}: {lines} lines"));
                }
                Err(err) => self.message(ui, &format!("{path}: {err}")),
            }
            any = true;
            self.status(ui);
        }
        if let Some(l) = &mut self.lsp {
            any |= l.update(ui);
            self.lsp_events(ui);
        }
        any
    }

    fn find_options_changed(&mut self, ui: &mut Ui) {
        for (id, on) in [("find-regex", self.find.regex), ("find-case", self.find.case_sensitive), ("find-word", self.find.whole_word)] {
            if let Some(n) = ui.find(id) {
                let _ = ui.set_class(n, "on", on);
            }
        }
        self.run_find(ui);
    }

    fn run_find(&mut self, ui: &mut Ui) {
        let (Some(ed), Some(input)) = (self.editor(), ui.find("find")) else { return };
        let query = ui.get(input, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        let text = match code::find(ui, ed, &query, self.find) {
            Ok(0) if query.is_empty() => String::new(),
            Ok(0) => "No results".into(),
            Ok(n) => format!("{} of {n}", code::find_position(ui, ed).map_or(1, |p| p.0 + 1)),
            Err(e) => e,
        };
        if let Some(n) = ui.find("find-count") {
            let _ = ui.set(n, "text", text);
        }
    }

    fn replacement(&self, ui: &Ui) -> String {
        ui.find("replace").and_then(|r| ui.get(r, "text").ok()).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
    }

    /// App logic. Call it with every action `Ui::input` returns; it says
    /// what the window must do with the clipboard.
    pub fn handle(&mut self, ui: &mut Ui, a: &Action) -> Vec<Effect> {
        let mut out = Vec::new();
        let name = &*a.name;
        if let Some(path) = name.strip_prefix("open:").filter(|_| a.event == "click") {
            self.open(ui, path);
            return out;
        }
        if let Some(path) = name.strip_prefix("tab:").filter(|_| a.event == "click") {
            if let Some(i) = self.tabs.iter().position(|t| t.path == path) {
                self.show(ui, i);
            }
            return out;
        }
        if let Some(path) = name.strip_prefix("close:").filter(|_| a.event == "click") {
            self.close(ui, path);
            return out;
        }
        match (name, a.event) {
            ("view.theme", "click") => {
                self.dark = !self.dark;
                ui.set_stylesheet("theme", &theme(self.dark)).expect("theme");
            }
            ("view.minimap", "click") => {
                self.minimap = !self.minimap;
                for t in &self.tabs {
                    let _ = ui.set(t.editor, "minimap", self.minimap);
                }
                if let Some(b) = ui.find("minimap-btn") {
                    let _ = ui.set_class(b, "on", self.minimap);
                }
            }
            ("fold.all", "click") => {
                if let Some(ed) = self.editor() {
                    code::fold_all(ui, ed);
                }
            }
            ("fold.none", "click") => {
                if let Some(ed) = self.editor() {
                    code::unfold_all(ui, ed);
                }
            }
            ("find.open", "click") => self.open_find(ui),
            ("find.close", "click") => {
                if let Some(bar) = ui.find("findbar") {
                    let _ = ui.set(bar, "display", "none");
                }
                if let Some(ed) = self.editor() {
                    let _ = code::find(ui, ed, "", self.find);
                    ui.focus(Some(ed));
                }
            }
            ("find.query", "change") => self.run_find(ui),
            ("find.regex", "click") => {
                self.find.regex = !self.find.regex;
                self.find_options_changed(ui);
            }
            ("find.case", "click") => {
                self.find.case_sensitive = !self.find.case_sensitive;
                self.find_options_changed(ui);
            }
            ("find.word", "click") => {
                self.find.whole_word = !self.find.whole_word;
                self.find_options_changed(ui);
            }
            ("find.next" | "find.prev", "click" | "submit") => {
                if let Some(ed) = self.editor() {
                    code::find_next(ui, ed, name == "find.prev");
                    let pos = code::find_position(ui, ed);
                    if let (Some((i, n)), Some(c)) = (pos, ui.find("find-count")) {
                        let _ = ui.set(c, "text", format!("{} of {n}", i + 1));
                    }
                }
            }
            ("find.replace", "click" | "submit") => {
                if let Some(ed) = self.editor() {
                    let with = self.replacement(ui);
                    code::replace_next(ui, ed, &with);
                }
            }
            ("find.all", "click") => {
                if let Some(ed) = self.editor() {
                    let with = self.replacement(ui);
                    let n = code::replace_all(ui, ed, &with);
                    self.message(ui, &format!("replaced {n}"));
                    self.run_find(ui);
                }
            }
            (_, "emit") if name.starts_with("ed.") => {
                let ed = a.node;
                for ev in code::take_events(ui, ed) {
                    // the server answers requests it takes; the word lists
                    // the rest
                    let took = self.lsp.as_mut().is_some_and(|l| l.handle(ui, ed, &ev));
                    if !took {
                        self.editor_event(ui, ed, ev, &mut out);
                    }
                }
                self.status(ui);
            }
            ("lsp.format", "click") => {
                if let Some((ed, _)) = self.caret(ui)
                    && !self.lsp.as_mut().is_some_and(|l| l.format(ui, ed))
                {
                    self.message(ui, "no formatter for this file");
                }
            }
            ("lsp.rename", "click") => {
                if let Some((ed, at)) = self.caret(ui)
                    && !self.lsp.as_mut().is_some_and(|l| l.prepare_rename(ui, ed, at))
                {
                    self.message(ui, "no rename for this file");
                }
            }
            ("lsp.references", "click") => {
                if let Some((ed, at)) = self.caret(ui)
                    && !self.lsp.as_mut().is_some_and(|l| l.goto(ui, ed, at, Goto::References))
                {
                    self.message(ui, "no references for this file");
                }
            }
            ("lsp.actions", "click") => {
                if let Some((ed, _)) = self.caret(ui)
                    && !self.lsp.as_mut().is_some_and(|l| l.code_actions(ui, ed))
                {
                    self.message(ui, "no fixes for this file");
                }
            }
            ("rename.go", "click" | "submit") => {
                let to = ui.find("rename").and_then(|r| ui.get(r, "text").ok()).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
                self.hide(ui, "renamebar");
                if let (Some((ed, at)), Some(l)) = (self.renaming.take(), &mut self.lsp)
                    && !to.is_empty()
                {
                    l.rename(ui, ed, at, &to);
                    ui.focus(Some(ed));
                }
            }
            ("rename.close", "click") => {
                self.renaming = None;
                self.hide(ui, "renamebar");
            }
            ("pick.close", "click") => self.hide(ui, "pickbar"),
            (_, "click") if name.starts_with("pick:") => {
                let i: usize = name["pick:".len()..].parse().unwrap_or(usize::MAX);
                self.hide(ui, "pickbar");
                match self.picks.get(i) {
                    Some(Pick::Place(at)) => {
                        let at = at.clone();
                        self.show_location(ui, &at);
                    }
                    Some(Pick::Fix(k)) => {
                        let k = *k;
                        if let Some(l) = &mut self.lsp {
                            l.apply_code_action(ui, k);
                        }
                    }
                    None => {}
                }
            }
            _ => {}
        }
        out
    }

    fn open_find(&mut self, ui: &mut Ui) {
        if let Some(bar) = ui.find("findbar") {
            let _ = ui.set(bar, "display", "flex");
        }
        // the selected text, when there is one, is the query
        if let (Some(ed), Some(input)) = (self.editor(), ui.find("find")) {
            let sel = code::selections(ui, ed)[0];
            let text = code::with_doc(ui, ed, |d| d.slice(sel.0.min(sel.1), sel.0.max(sel.1))).unwrap_or_default();
            if !text.is_empty() && !text.contains('\n') {
                let _ = ui.set(input, "text", text);
            }
            ui.focus(Some(input));
            self.run_find(ui);
        }
    }

    fn editor_event(&mut self, ui: &mut Ui, ed: NodeId, ev: CodeEvent, out: &mut Vec<Effect>) {
        match ev {
            CodeEvent::Copy(text) | CodeEvent::Cut(text) => out.push(Effect::Copy(text)),
            CodeEvent::Paste => out.push(Effect::Paste),
            CodeEvent::Save => {
                if !self.served(ed) {
                    lint(ui, ed);
                }
                self.message(ui, "saved (the demo keeps files in memory)");
            }
            CodeEvent::Find { .. } => self.open_find(ui),
            CodeEvent::GutterClick { line } => {
                let mut markers = code::with_doc(ui, ed, |d| d.markers.clone()).unwrap_or_default();
                match markers.iter().position(|m| m.line == line && m.kind == MarkerKind::Breakpoint) {
                    Some(i) => {
                        markers.remove(i);
                    }
                    None => markers.push(Marker { line, kind: MarkerKind::Breakpoint }),
                }
                code::set_markers(ui, ed, markers);
            }
            CodeEvent::Completion { offset, .. } => complete(ui, ed, offset),
            CodeEvent::Hover { offset } => hover(ui, ed, offset),
            CodeEvent::Definition { offset } => {
                if let Some(at) = definition(ui, ed, offset) {
                    code::set_selections(ui, ed, &[(at, at)]);
                }
            }
            CodeEvent::Signature { offset, .. } => {
                let help = signature(ui, ed, offset);
                code::set_signature(ui, ed, help);
            }
            _ => {}
        }
    }
}

/// Select a place in an editor that shows its file.
fn select_location(ui: &mut Ui, ed: NodeId, at: &Location) {
    if let Some((a, b)) = code::with_doc(ui, ed, |d| at.range_in(d)) {
        code::set_selections(ui, ed, &[(a, b)]);
        ui.focus(Some(ed));
    }
}

/// The word that ends at `offset` (its start) and the whole word around it.
fn word_around(ui: &mut Ui, ed: NodeId, offset: usize) -> (usize, String) {
    code::with_doc(ui, ed, |d| {
        let (a, b) = d.word_at(offset);
        let w = d.slice(a, b);
        if w.chars().all(|c| c.is_alphanumeric() || c == '_') { (a, w) } else { (offset, String::new()) }
    })
    .unwrap_or_default()
}

/// Completions: the language's keywords and types, and the words of the
/// file (the first 20,000 lines).
fn complete(ui: &mut Ui, ed: NodeId, offset: usize) {
    let items = code::with_doc(ui, ed, |d| {
        let mut seen = std::collections::HashSet::new();
        let mut items = Vec::new();
        if let Some(g) = d.grammar() {
            for (w, k) in g.words() {
                if seen.insert(w.to_string()) {
                    let kind = match k {
                        rf_syntax::Kind::Type => CompletionKind::Type,
                        rf_syntax::Kind::Constant => CompletionKind::Constant,
                        _ => CompletionKind::Keyword,
                    };
                    items.push(CompletionItem::new(w, kind));
                }
            }
        }
        for l in 0..d.line_count().min(20_000) {
            let line = d.line(l);
            for w in line.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| w.len() >= 3 && !w.starts_with(|c: char| c.is_ascii_digit())) {
                if seen.insert(w.to_string()) {
                    let call = line.contains(&format!("{w}("));
                    items.push(CompletionItem { detail: if call { "function".into() } else { String::new() }, ..CompletionItem::new(w, if call { CompletionKind::Function } else { CompletionKind::Variable }) });
                }
            }
        }
        items
    })
    .unwrap_or_default();
    // the list replaces the word being typed
    let start = code::with_doc(ui, ed, |d| {
        let p = d.pos(offset);
        let line = d.line(p.line);
        let s = line[..p.col].rfind(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(0, |i| i + 1);
        d.line_start(p.line) + s
    })
    .unwrap_or(offset);
    code::set_completions(ui, ed, Some(Completions { items, start, end: None }));
}

fn hover(ui: &mut Ui, ed: NodeId, offset: usize) {
    let (a, w) = word_around(ui, ed, offset);
    if w.len() < 2 {
        return;
    }
    let uses = code::with_doc(ui, ed, |d| (0..d.line_count().min(50_000)).map(|l| d.line(l).matches(w.as_str()).count()).sum::<usize>()).unwrap_or(0);
    code::set_hover(ui, ed, (a, a + w.len()), &format!("{w}: {uses} uses in this file"));
}

/// Where `fn name`, `def name`, `function name`, `struct name` or
/// `class name` is in the file.
fn definition(ui: &mut Ui, ed: NodeId, offset: usize) -> Option<usize> {
    let (_, w) = word_around(ui, ed, offset);
    if w.is_empty() {
        return None;
    }
    code::with_doc(ui, ed, |d| {
        for kw in ["fn", "def", "function", "struct", "class", "enum", "trait", "type", "void", "float", "int"] {
            let needle = format!("{kw} {w}");
            if let Some(at) = d.search_text(&needle, 0) {
                return Some(at + kw.len() + 1);
            }
        }
        None
    })?
}

/// The signature of the function before the `(` at `offset`, from its
/// definition in the file.
fn signature(ui: &mut Ui, ed: NodeId, offset: usize) -> Option<SignatureHelp> {
    code::with_doc(ui, ed, |d| {
        let p = d.pos(offset);
        let line = d.line(p.line);
        let open = line[..p.col].rfind('(')?;
        let before = &line[..open];
        let name = &before[before.rfind(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(0, |i| i + 1)..];
        if name.is_empty() {
            return None;
        }
        let active = line[open..p.col].matches(',').count();
        let def = ["fn", "def", "function"].iter().find_map(|kw| d.search_text(&format!("{kw} {name}("), 0).map(|at| at + kw.len() + 1))?;
        let dp = d.pos(def);
        let dl = d.line(dp.line);
        let end = dp.col + dl[dp.col..].find(')')? + 1;
        let label = dl[dp.col..end].to_string();
        // the parameters: between the brackets, split at commas
        let first = label.find('(')? + 1;
        let mut params = Vec::new();
        let mut s = first;
        for (i, c) in label[first..].char_indices() {
            if c == ',' || c == ')' {
                if first + i > s {
                    params.push((s, first + i));
                }
                s = first + i + 2;
            }
        }
        Some(SignatureHelp { label, params, active, doc: String::new() })
    })?
}

/// Problems a small linter finds: TODO notes, trailing spaces, long lines.
fn lint(ui: &mut Ui, ed: NodeId) {
    let diags = code::with_doc(ui, ed, |d| {
        let mut out = Vec::new();
        for l in 0..d.line_count().min(100_000) {
            let line = d.line(l);
            if let Some(c) = line.find("TODO") {
                out.push(Diagnostic { start: Pos::new(l, c), end: Pos::new(l, line.len()), severity: Severity::Info, message: "a note to do something".into(), source: "lint".into() });
            }
            let trimmed = line.trim_end().len();
            if trimmed < line.len() {
                out.push(Diagnostic { start: Pos::new(l, trimmed), end: Pos::new(l, line.len()), severity: Severity::Hint, message: "spaces at the end of the line".into(), source: "lint".into() });
            }
            if line.chars().count() > 100 {
                out.push(Diagnostic { start: Pos::new(l, 0), end: Pos::new(l, line.len()), severity: Severity::Warning, message: "line longer than 100 characters".into(), source: "lint".into() });
            }
        }
        out
    })
    .unwrap_or_default();
    code::set_diagnostics(ui, ed, diags);
}
