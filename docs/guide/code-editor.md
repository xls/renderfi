# Code editor

`code-editor` is a code editor for IDEs, shader editors and tools: syntax colors, line numbers, folding, many carets, find and replace with regexes, a minimap, diagnostics, and the hooks a language server needs.

It is a [native widget](native-widgets.md) in `rf-widgets` (`rf_widgets::code`). One node draws the gutter, the text, the selections, the scroll bar and the popups. The text is an `rf_text::TextBuffer`, so typing, Ctrl+D and scrolling cost the same in ten lines and in a million.

```html
<box style="flex-direction: column; height: 240">
  <code-editor id="src" language="rust" minimap
               on-change="src.change" on-cursor="src.cursor" on-save="src.save"
               on-clipboard="src.clip" on-find="src.find" on-request="src.ask" on-gutter="src.gutter"
               style="flex-grow: 1; font-size: 13"/>
</box>
```

`rf_widgets::register` adds the type. Size the editor with CSS. Its font is `mono` unless CSS says otherwise.

| attribute | default | meaning |
|---|---|---|
| `language` | | a language name or file extension: `rust`, `rs`, `c`, `cpp`, `json`, `css`, `xml`, `rfml`, `html`, `md`, `glsl`, `hlsl`, `wgsl`, `py`, `js`, `ts`, `tsx`... Empty: plain text |
| `text` | | the text, for small texts in markup (use `code::set_text` for files) |
| `line-numbers` | true | the line numbers in the gutter |
| `minimap` | false | the minimap at the right (also `--code-minimap: on` in CSS) |
| `read-only` | false | the text cannot change; carets, selection and copy still work |
| `tab-size` | 4 | spaces per indent level |
| `use-tabs` | false | Tab inserts a tab character, not spaces |
| `multi-cursor-modifier` | `ctrl` | `ctrl`: Ctrl/Cmd+click adds a caret and Alt+click goes to the definition. `alt`: the other way round |
| `completion-triggers` | `.` | characters that ask for completions when typed |
| `on-change` | | the text changed (payload `change`, or `resync`) |
| `on-cursor` | | a caret or selection moved (`cursor`) |
| `on-save` | | Ctrl+S (`save`) |
| `on-clipboard` | | copy, cut, paste happened (`copy`, `cut`, `paste`); the clipboard itself works with no app code |
| `on-find` | | Ctrl+F, Ctrl+H (`find`, `replace`): show your find bar |
| `on-request` | | the editor asks the app (`completion`, `hover`, `signature`, `definition`) |
| `on-gutter` | | the marker column was clicked (`gutter`) |

The actions have the event `"emit"`, like those of every native widget. The details come from `code::take_events`.

## Showing a file

```rust
// from: crates/renderfi/examples/guide_code.rs#code-markup
const EDITOR: &str = r##"
<box class="app">
  <code-editor id="src" class="grow" language="rust"
               on-change="src.change" on-save="src.save" on-clipboard="src.clip"
               on-request="src.ask" on-gutter="src.gutter"/>
</box>"##;

const SOURCE: &str = "fn area(w: f32, h: f32) -> f32 {\n    w * h\n}\n\nfn main() {\n    let a = area(3.0, 4.0);\n    println!(\"{a}\");\n}\n";

/// Show a file: the text, a problem and a breakpoint. The language came
/// from the markup; `code::set_language` changes it.
pub fn open(ui: &mut Ui, src: NodeId) {
    code::set_text(ui, src, SOURCE);
    code::set_diagnostics(
        ui,
        src,
        vec![Diagnostic { start: Pos::new(5, 8), end: Pos::new(5, 9), severity: Severity::Warning, message: "unused variable `a`".into(), source: "rustc".into() }],
    );
    code::set_markers(ui, src, vec![Marker { line: 5, kind: MarkerKind::Breakpoint }]);
}
```

`code::set_text` starts over: undo, folds, diagnostics and markers go. For a file from disk or the network, use `ui.load_file(path)`: it never blocks, and the bytes arrive as `AssetEvent::File` from `ui.asset_events()` at a later update ([assets](assets.md)). The `apps/code` example does this for a file tree with tabs.

## Keys and mouse

| keys | what they do |
|---|---|
| arrows, Home, End, Page Up/Down, Ctrl+arrows | move the carets (Shift: select). Home goes to the first character, then to the line start |
| Ctrl+click (or Alt+click, see `multi-cursor-modifier`) | add a caret |
| Ctrl+D | select the word, then add the next match of the selection |
| Ctrl+Shift+L | select every match of the selection |
| Ctrl+Alt+Up/Down | add a caret on the line above or below |
| Alt+drag, Shift+Alt+drag | a column: one selection per line |
| Ctrl+C, Ctrl+X, Ctrl+V (Cmd on macOS; also Ctrl+Insert, Shift+Delete, Shift+Insert on Windows and Linux) | copy, cut and paste at every caret (see [the clipboard](#events-and-the-clipboard)) |
| Ctrl+A | select all |
| Ctrl+Z, Ctrl+Shift+Z, Ctrl+Y | undo and redo; a command at many carets is one step |
| Tab, Shift+Tab, Ctrl+], Ctrl+[ | indent and outdent the selected lines |
| Ctrl+/ | comment or uncomment the lines (the language's line or block comment) |
| Alt+Up/Down | move the lines up or down |
| Shift+Alt+Up/Down | copy the lines |
| Ctrl+Shift+K | delete the lines (Ctrl+X and Shift+Delete with no selection cut them) |
| Ctrl+Enter | a new line below |
| Ctrl+Shift+[ , Ctrl+Shift+] | fold and unfold the block at the caret |
| Ctrl+Shift+\ | jump to the matching bracket |
| Ctrl+Space | ask for completions |
| F12, Alt+click | ask for the definition |
| F3, Shift+F3 | next and previous match |
| Escape | close a popup, then go back to one caret |
| double click, triple click | select a word, a line; a drag after it extends by words or lines |
| middle click (Linux) | paste the primary selection there |
| right click | the edit menu: Undo, Redo, Cut, Copy, Paste, Select All (rf-widgets, [widgets](widgets.md#the-edit-menu)) |

The keys of copy, paste, select all, undo and redo are the platform's (one table for every editable widget: `renderfi::EditKeys`, see [the app loop](app-loop.md#clipboard)). Each key above written with Ctrl is Cmd on macOS.

Typing has the usual aids: Enter keeps the indent (one more after `{`, and between `{}` the closing bracket gets its own line), an opening bracket or quote gets its closing one (or wraps the selection), a typed closing bracket steps over the one that is there, and Backspace between a pair takes both.

## Events and the clipboard

Copy, cut and paste work with no app code in a window with `AppWindow` (and in the C API's `rfRun`): the editor gives the copied text to the UI as a clipboard request, rf-app puts it on the clipboard, and pasted text comes back to the editor. With many carets, copy gives one line per caret (empty carets copy their whole lines), and a paste with as many lines as carets gives each caret its line; else every caret gets all of it. A big paste is one edit. On Linux the selection is also the primary selection, and a middle click pastes it.

The editor still sends `CodeEvent::Copy`, `Cut` and `Paste` (action `on-clipboard`), so an app can show a message. An app that keeps the clipboard itself turns this off with `ui.set_clipboard_keys(false)` and answers the events, as this example does (its clipboard is a `String`):

```rust
// from: crates/renderfi/examples/guide_code.rs#code-events
/// The app's part: saving, breakpoints and language services. Call it
/// with every action of the editor (event "emit"). Copy and paste work by
/// themselves in a window (rf-app serves the clipboard); this app keeps
/// the clipboard itself, a `String`, so it turned that off with
/// `ui.set_clipboard_keys(false)`.
pub fn on_action(ui: &mut Ui, src: NodeId, a: &Action, clipboard: &mut String) {
    if !a.name.starts_with("src.") {
        return;
    }
    for event in code::take_events(ui, src) {
        match event {
            // (only for an app that keeps the clipboard itself)
            CodeEvent::Copy(text) | CodeEvent::Cut(text) => *clipboard = text,
            CodeEvent::Paste => code::paste(ui, src, clipboard),
            CodeEvent::Save => {
                let text = code::text(ui, src).unwrap_or_default();
                ui.set_data("src.status", format!("saved {} bytes", text.len()));
            }
            CodeEvent::GutterClick { line } => code::set_markers(ui, src, vec![Marker { line, kind: MarkerKind::Breakpoint }]),
            CodeEvent::Completion { .. } | CodeEvent::Hover { .. } | CodeEvent::Signature { .. } | CodeEvent::Definition { .. } => {
                language_service(ui, src, &event)
            }
            _ => {}
        }
    }
}
```

## Find and replace

`code::find` searches as plain text or as a regex and shows every match in the text and on the scroll bar. The regex engine is `rf_syntax::regex`: no backtracking (a lazy DFA finds the lines with a match, a Pike VM the match), with classes, groups, alternation, anchors, `\b` and repeats. Matches stay on one line.

```rust
// from: crates/renderfi/examples/guide_code.rs#code-find
/// Find with a regex, then replace every match as one undo step.
pub fn rename_parameter(ui: &mut Ui, src: NodeId) -> usize {
    let options = FindOptions { regex: true, case_sensitive: true, whole_word: true };
    let found = code::find(ui, src, r"w|width", options).expect("a valid regex");
    assert_eq!(found, 2);
    code::replace_all(ui, src, "width")
}
```

Your app makes the find bar (an `input` and a few buttons; `apps/code` has one) and calls `find`, `find_next`, `find_position`, `replace_next` and `replace_all`. In the replacement, `$1` is group 1 and `$$` a dollar sign.

## Folding, markers and diagnostics

- **Folding.** The arrows in the gutter fold a block: from a line whose brackets stay open to the line before the closing bracket, or by indentation for Python, XML and Markdown (the grammar says which). `code::set_fold_ranges` gives ranges of your own (a language server's folding ranges); `fold`, `unfold`, `fold_all`, `unfold_all` and `folded` work from code. Folded lines take no layout and no time.
- **Markers.** `code::set_markers` puts breakpoints, bookmarks, git changes (added, modified, deleted) and the current line of a debugger in the gutter. A click on the marker column sends `CodeEvent::GutterClick`.
- **Diagnostics.** `code::set_diagnostics` draws squiggly lines (errors, warnings, info; hints get a thin line) and shows the message when the pointer rests on them.

Markers, diagnostics, folds and find matches move with the text when it changes.

## Themes

The editor reads CSS variables, with the dark theme's colors as fallbacks. Token colors are `--code-keyword`, `--code-type`, `--code-function`, `--code-macro`, `--code-string`, `--code-escape`, `--code-number`, `--code-constant`, `--code-comment`, `--code-operator`, `--code-punctuation`, `--code-variable`, `--code-property`, `--code-tag`, `--code-attribute`, `--code-heading`, `--code-emphasis`, `--code-link` and `--code-invalid`. The editor's parts are `--code-bg`, `--code-fg`, `--code-gutter`, `--code-line-number`, `--code-line-number-active`, `--code-current-line`, `--code-selection`, `--code-caret`, `--code-match`, `--code-match-current`, `--code-bracket`, `--code-indent-guide`, `--code-fold`, `--code-error`, `--code-warning`, `--code-info`, `--code-hint`, `--code-added`, `--code-modified`, `--code-deleted`, `--code-breakpoint`, `--code-popup` and a few more.

`rf_syntax::theme::DARK` and `LIGHT` hold all of them: `LIGHT.css(":root")` is a stylesheet for your theme sheet. The Markdown viewer colors its code blocks with the same variables.

```css
:root { --code-keyword: #d73a49; --code-string: #032f62; --code-bg: #fafbfc }
```

## Languages

Built in: Rust, C and C++, JSON, CSS, XML (RFML, HTML, SVG), Markdown, GLSL, HLSL and WGSL, Python, and JavaScript and TypeScript. A grammar is a small data file: states with regex rules (the longest match wins), word lists, and the comment and bracket characters that folding and Ctrl+/ use. The tokenizer keeps the state at the end of each line, so an edit tokenizes from the changed line only until a line ends in the same state as before.

```rust
// from: crates/renderfi/examples/guide_code.rs#code-grammar
/// A grammar is a small data file: states with regex rules and word lists.
const INI: &str = r#"
name INI
aliases ini cfg
comment ;
constant true false
state main
  ;.*                 comment
  \[[^\]]*\]          heading
  [A-Za-z_][\w.]*(?=\s*=)  property
  =                   operator
  "[^"]*"             string
  [0-9]+(\.[0-9]+)?   number
  [A-Za-z_]\w*        word
"#;

pub fn add_ini_grammar() {
    let grammar = rf_syntax::Grammar::parse(INI).expect("a valid grammar");
    rf_syntax::register(grammar);
    // every editor and Markdown code block can now color INI files
    assert!(rf_syntax::grammar("cfg").is_some());
}
```

The format is described in `rf_syntax::grammar`; the built-in files are in `crates/rf-syntax/src/grammars`.

## Editor services

Everything a language server gives goes through the editor's API, so an LSP client plugs in without changes to the editor: `rf-lsp` does (see [Language servers](#language-servers)). The editor asks with events; the app answers.

| the editor sends | the app answers with |
|---|---|
| `CodeEvent::Completion { offset, trigger }`: a word started, a trigger character, or Ctrl+Space | `code::set_completions`: items with a label, kind (the icon), detail, insert text and filter text, and the range they replace (the list's, or the item's own: `replace_start`, `replace_after`). Typing goes on filtering the list (fuzzy); Enter or Tab puts the item in and sends `CodeEvent::CompletionAccepted { index }` |
| `CodeEvent::Hover { offset }`: the pointer rests | `code::set_hover(range, text)`: shown in a tooltip, with the diagnostics there |
| `CodeEvent::Signature { offset, trigger }`: `(` or `,` was typed | `code::set_signature`: the signature with the current parameter in color |
| `CodeEvent::Definition { offset }`: Alt+click (or Ctrl+click) or F12 | `code::go_to_line` or `code::set_selections` on the definition |
| `CodeEvent::Change`: the range replaced (bytes, line and byte column, and UTF-16 columns) and the new text, in the order applied | `textDocument/didChange` with incremental changes |
| | `code::set_diagnostics`, `set_semantic_tokens` (colors that win over the tokenizer), `set_fold_ranges`, `apply_edits` (formatting and code actions, one undo step), `set_inlay_hints` |

LSP counts columns in UTF-16 code units. Change events carry both; `code::pos_utf16` and `code::offset_utf16` convert a place either way, and `code::utf16_col` and `col_from_utf16` do it for one line's text.

```rust
// from: crates/renderfi/examples/guide_code.rs#code-services
/// What a language server does, made of fixed answers: an LSP client
/// (rf-lsp) has the same shape. It gets the request, asks the server,
/// and answers with the code:: functions.
pub fn language_service(ui: &mut Ui, src: NodeId, request: &CodeEvent) {
    match *request {
        CodeEvent::Completion { offset, .. } => {
            // the word being typed is replaced by the item chosen
            let start = code::with_doc(ui, src, |d| d.word_at(offset).0).unwrap();
            let items = vec![
                CompletionItem { detail: "fn(f32, f32) -> f32".into(), ..CompletionItem::new("area", CompletionKind::Function) },
                CompletionItem::new("as_ref", CompletionKind::Method),
            ];
            code::set_completions(ui, src, Some(Completions { items, start, end: None }));
        }
        CodeEvent::Hover { offset } => {
            let (a, b) = code::with_doc(ui, src, |d| d.word_at(offset)).unwrap();
            code::set_hover(ui, src, (a, b), "fn area(w: f32, h: f32) -> f32");
        }
        CodeEvent::Signature { .. } => {
            let label = "area(w: f32, h: f32) -> f32".to_string();
            code::set_signature(ui, src, Some(SignatureHelp { label, params: vec![(5, 11), (13, 19)], active: 0, doc: String::new() }));
        }
        CodeEvent::Definition { .. } => code::go_to_line(ui, src, 0),
        _ => {}
    }
}

/// LSP counts columns in UTF-16 code units: a change event has both.
/// This makes the `contentChanges` entry of `textDocument/didChange`.
pub fn lsp_change(event: &CodeEvent) -> Option<String> {
    let CodeEvent::Change(c) = event else { return None };
    Some(format!(
        r#"{{"range":{{"start":{{"line":{},"character":{}}},"end":{{"line":{},"character":{}}}}},"text":{:?}}}"#,
        c.start.line, c.start_utf16, c.end.line, c.end_utf16, c.text
    ))
}

/// A formatter's edits (or `textDocument/formatting`) are one undo step.
/// Positions from a server convert with `code::offset_utf16`.
pub fn format_document(ui: &mut Ui, src: NodeId) {
    let at = code::offset_utf16(ui, src, 1, 4);
    code::apply_edits(ui, src, vec![TextEdit::new(at, at + 5, "(w * h)")]);
    // semantic tokens color ranges over the tokenizer
    code::set_semantic_tokens(ui, src, vec![SemanticToken { start: Pos::new(1, 5), end: Pos::new(1, 6), kind: rf_syntax::Kind::Variable }]);
}
```

Inlay hints are kept and moved with edits, but not drawn yet.

## Language servers

`rf-lsp` connects editors to language servers: programs such as rust-analyzer or clangd that know a language. A server gives diagnostics, completion, hover text, signature help, definitions, references, semantic colors, inlay hints, formatting, rename and fixes ("code actions"). The client speaks the Language Server Protocol (LSP) with each server and puts the answers into the editors through the `code::` functions above.

```rust
// from: crates/renderfi/examples/guide_code.rs#code-lsp
/// Language servers for the editors of an app (rf-lsp). The config has
/// the built-in servers (used when their program is on PATH), then the
/// app's `lsp.toml`, then the folder's `.lsp.toml`.
pub fn start_servers(folder: &Path, wake: impl Fn() + Send + Sync + 'static) -> Lsp {
    let (config, problems) = Config::load("my-editor", Some(folder));
    for p in problems {
        eprintln!("{p}");
    }
    let mut lsp = Lsp::new(config);
    lsp.add_folder(folder);
    // a server answered on another thread: wake the event loop
    // (rf_platform::Waker::wake), then call after_frame
    lsp.set_wake_callback(wake);
    lsp
}

/// A file is in the editor (from `ui.load_file`): its server gets it.
/// False when no server takes its language.
pub fn file_loaded(ui: &mut Ui, lsp: &mut Lsp, src: NodeId, file: &Path, text: &str) -> bool {
    code::set_text(ui, src, text);
    lsp.open(ui, src, file)
}

/// Every editor action: the events go to the server first. It sends the
/// changes and takes the requests it can answer.
pub fn on_editor_action(ui: &mut Ui, lsp: &mut Lsp, src: NodeId) {
    for event in code::take_events(ui, src) {
        if !lsp.handle(ui, src, &event) {
            language_service(ui, src, &event);
        }
    }
}

/// After each frame (and when the wake callback ran): the answers go into
/// the editors; the app does what only it can do.
pub fn after_frame(ui: &mut Ui, lsp: &mut Lsp, status: &mut String) {
    lsp.update(ui);
    for event in lsp.take_events() {
        match event {
            // a definition in a file that is not open: open it in a tab,
            // and when it is in, `lsp.reveal(ui, tab_editor, &place)`
            LspEvent::Show(place) => *status = format!("open {}", place.path.display()),
            LspEvent::Message { text, .. } => *status = text,
            _ => {}
        }
    }
}
```

What goes where:

| the user | the client | the server's answer goes to |
|---|---|---|
| types | `didChange` with the changed ranges, one message per update for all changes | |
| saves (Ctrl+S) | `didSave` | |
| a word starts, `.`, Ctrl+Space | `completion` | the completion list. Each item replaces its own range. When an item goes in, `resolve` gets its imports |
| rests the pointer | `hover` | the tooltip |
| types `(` or `,` | `signatureHelp` | the signature popup |
| Alt+click, F12 | `definition` | the selection, or `LspEvent::Show` for another file |
| `lsp.goto(.., Goto::References)` (or `Declaration`, `TypeDefinition`) | `references` | `LspEvent::Locations` |
| `lsp.format` | `formatting` (or `rangeFormatting` for a selection) | the text, as one undo step |
| `lsp.prepare_rename`, then `lsp.rename` | `prepareRename`, `rename` | `LspEvent::RenameReady`, then every open file the rename touches (one undo step each) |
| `lsp.code_actions`, then `lsp.apply_code_action` | `codeAction`, `codeAction/resolve` | `LspEvent::CodeActions`, then the edits |
| | | diagnostics (`publishDiagnostics`), semantic tokens (whole, then deltas) and inlay hints. The editor keeps the hints but does not draw them yet |

`lsp.status_text(editor)` is the state of the editor's server in a few words, such as `rust-analyzer: indexing 40%`, for a status bar. `LspEvent::Status` says it changed. Messages of a server (`window/showMessage`) come as `LspEvent::Message`.

### Nothing waits

- Each server is a child process (`std::process`). Worker threads write to its input, read its output and parse the JSON. The UI thread only builds small messages and applies answers.
- An answer for an old text is dropped: a hover after typing, signature help, semantic tokens. A request that is no longer wanted is cancelled (`$/cancelRequest`): a second completion request cancels the first.
- Completion shows something at once. At the same word, the last list shows before the server answers. A new word (not after `.` or `::`) shows the last list of names. The server's answer then replaces the list. Typing filters the list in the editor. The server is asked again only when it said that its list is incomplete.
- Columns: the client asks for UTF-8 columns, which are the editor's own. When a server only counts UTF-16, the client converts with the editor's helpers.
- A server can end without being asked (a crash). It then starts again after 0.5 s. Each crash in a row doubles the wait, up to 30 s. The new process gets the open files again. After 6 crashes in a row, the server stays off (`State::Failed`).

Measured on a Ryzen in release mode:

- A typed character and its `didChange` cost 12 µs on the UI thread. This is the same in a file of 100,000 lines and in a small file.
- From Ctrl+Space to the list on screen: 2 ms with the test server.
- clangd answers a hover in 2 ms. It sends the first diagnostics of a small file 65 ms after the file opens.

### Which server runs

The built-in servers:

| server | languages |
|---|---|
| rust-analyzer | Rust |
| clangd | C, C++, Objective-C |
| pyright, then pylsp | Python |
| typescript-language-server | TypeScript, JavaScript |
| vscode-css-language-server | CSS, SCSS, Less |
| vscode-json-language-server | JSON |
| glsl_analyzer | GLSL |

If a server's program is not on `PATH`, the server does not run. The file's extension picks the language.

`Config::load(app, folder)` reads `lsp.toml` from the app's settings folder (`~/.config/APP` on Linux, `%APPDATA%\APP` on Windows, `~/Library/Application Support/APP` on macOS) and then `.lsp.toml` from the folder:

```toml
# a server of your own (servers from files come before the built-in ones)
[server.my-glsl]
command = "/opt/glsl/bin/server"
args = ["--stdio"]
languages = ["glsl"]
# JSON: the initializationOptions of initialize
options = {"strict": true}
# JSON: what workspace/configuration answers
settings = {"glsl": {"version": 460}}

# turn a built-in server off
[server.pylsp]
enabled = false

# more file extensions for a language
[extensions]
shader = "glsl"
```

The folder's file can change `languages`, `options`, `settings` and `enabled`, but not `command` or `args`: opening a folder never runs a program that the folder names.

### The code app

`cargo run --release -p code -- FOLDER` opens a folder with language servers: a file tree, tabs, live diagnostics, completion, hover, F12 (a definition in another file opens in a tab, through `Ui::load_file`), References, Rename, Format and Fixes in the tool bar, and the server's state in the status bar. Without a folder it shows the sample project in the binary, with the word-list service.

### From C

`rfLanguageServerConfigure` reads a config file and sets the workspace folder, `rfLanguageServerSetWakeCallback` wakes your event loop, `rfCodeEditorStartLanguageServer` gives an editor's file to its server and `rfCodeEditorStopLanguageServer` takes it back. `rfCodeEditorNextEvent` gives each event to the server too, and `rfUpdate` applies the answers. `rfCodeEditorGetLanguageServerStatus` is the text for a status bar. Definitions in other files, references, rename, format and fixes are Rust only for now.

## Big files

Measured on a Ryzen in release mode (`cargo run --release -p rf-widgets --example code_bench -- --all`), each step is the input and one frame (styles, layout, the editor's paint and the display list):

| lines | open | typing | Enter | caret down | wheel step | Ctrl+D | typing at 200 carets | find a regex |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 10,000 | 0.8 ms | 0.07 ms | 0.15 ms | 0.07 ms | 0.07 ms | 0.09 ms | 0.9 ms | 1.5 ms |
| 100,000 | 3 ms | 0.07 ms | 0.14 ms | 0.07 ms | 0.07 ms | 0.11 ms | 0.9 ms | 14 ms |
| 1,000,000 | 33 ms | 0.08 ms | 0.16 ms | 0.06 ms | 0.07 ms | 0.10 ms | 1.0 ms | 134 ms |

- Opening tokenizes what is in view; the rest is tokenized on idle frames, 4 ms at a time (a million lines take about 0.7 s in all). Lines past that point are colored from a guess until the pass gets there.
- Only the lines in view are laid out and painted. A line is laid out once and kept in the engine's text cache.
- Lines longer than 10,000 bytes are laid out up to there.

## From C

`rfCodeEditorRegister` adds the type; `rfCodeEditorSetText`, `rfCodeEditorGetText`, `rfCodeEditorSetLanguage`, `rfCodeEditorSetDiagnostics`, `rfCodeEditorSetMarkers`, `rfCodeEditorSetFoldRanges`, `rfCodeEditorFold`, `rfCodeEditorPaste` and `rfCodeEditorApplyEdits` set what the Rust API sets, and `rfCodeEditorNextEvent` reads the events (call it when an `on-*` action of the editor arrives). See [C and bindings](c-and-bindings.md).

## Not yet

- Wrapped lines (long lines scroll sideways); tab stops (a tab is four spaces wide wherever it is).
- Drawing inlay hints; snippets with placeholders in completions.
- Several languages in one file (a script in HTML, code in Markdown fences: shown as one color).
- Matches that span lines in find.
