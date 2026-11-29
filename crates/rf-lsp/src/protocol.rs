//! LSP data to editor data and back, with no process and no Ui: positions
//! in UTF-8 or UTF-16, completion items, hover text, signatures,
//! diagnostics, semantic tokens (and their deltas), text edits and inlay
//! hints. Every function here is plain data in, data out, so the tests
//! check each mapping on its own.

use rf_util::Json;
use rf_widgets::code::{CompletionItem, CompletionKind, Diagnostic, Doc, InlayHint, Pos, SemanticToken, Severity, SignatureHelp, TextEdit, col_from_utf16, utf16_col};
use std::path::PathBuf;

/// An object from `key => value` pairs (values go through `Json::from`).
macro_rules! obj {
    ($($k:expr => $v:expr),* $(,)?) => {
        rf_util::Json::Obj(vec![$(($k.to_string(), rf_util::Json::from($v))),*])
    };
}
pub(crate) use obj;

/// How columns are counted: the server and the client agree on it at
/// `initialize`. UTF-8 columns are the editor's own byte columns; UTF-16
/// (the LSP default) go through the editor's conversion helpers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    #[default]
    Utf16,
}

impl Encoding {
    pub fn name(self) -> &'static str {
        match self {
            Encoding::Utf8 => "utf-8",
            Encoding::Utf16 => "utf-16",
        }
    }

    /// The byte column of column `units` in `line` (clamped to the line
    /// and to a character start).
    pub fn byte_col(self, line: &str, units: usize) -> usize {
        match self {
            Encoding::Utf8 => {
                let mut c = units.min(line.len());
                while !line.is_char_boundary(c) {
                    c -= 1;
                }
                c
            }
            Encoding::Utf16 => col_from_utf16(line, units),
        }
    }

    /// The column of byte column `col` in `line`, in this encoding.
    pub fn units(self, line: &str, col: usize) -> usize {
        match self {
            Encoding::Utf8 => col.min(line.len()),
            Encoding::Utf16 => utf16_col(line, col),
        }
    }
}

/// Lines of a document: the editor's [`Doc`], or a string in tests.
pub trait Lines {
    fn line(&self, i: usize) -> &str;
    fn line_start(&self, i: usize) -> usize;
}

impl Lines for Doc {
    fn line(&self, i: usize) -> &str {
        Doc::line(self, i)
    }
    fn line_start(&self, i: usize) -> usize {
        Doc::line_start(self, i)
    }
}

/// A text as lines (for tests and files that are not in an editor).
pub struct TextLines {
    text: String,
    starts: Vec<usize>,
}

impl TextLines {
    pub fn new(text: &str) -> TextLines {
        let starts = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
        TextLines { text: text.to_string(), starts }
    }
}

impl Lines for TextLines {
    fn line(&self, i: usize) -> &str {
        let Some(&s) = self.starts.get(i) else { return "" };
        let e = self.starts.get(i + 1).map_or(self.text.len(), |e| e - 1);
        &self.text[s..e]
    }
    fn line_start(&self, i: usize) -> usize {
        self.starts.get(i).copied().unwrap_or(self.text.len())
    }
}

/// An LSP `Position` as (line, column in the encoding's units).
pub fn position(p: &Json) -> (usize, usize) {
    (p.get("line").as_u64().unwrap_or(0) as usize, p.get("character").as_u64().unwrap_or(0) as usize)
}

/// An LSP `Position` for (line, units).
pub fn lsp_position(line: usize, units: usize) -> Json {
    obj! { "line" => line, "character" => units }
}

/// An LSP `Range` from two (line, units) places.
pub fn lsp_range(a: (usize, usize), b: (usize, usize)) -> Json {
    obj! { "start" => lsp_position(a.0, a.1), "end" => lsp_position(b.0, b.1) }
}

/// The editor place of an LSP position.
pub fn to_pos(lines: &impl Lines, enc: Encoding, p: &Json) -> Pos {
    let (line, units) = position(p);
    Pos::new(line, enc.byte_col(lines.line(line), units))
}

/// The byte offset of an LSP position.
pub fn to_offset(lines: &impl Lines, enc: Encoding, p: &Json) -> usize {
    let (line, units) = position(p);
    lines.line_start(line) + enc.byte_col(lines.line(line), units)
}

/// The byte range of an LSP range.
pub fn to_range(lines: &impl Lines, enc: Encoding, r: &Json) -> (usize, usize) {
    let a = to_offset(lines, enc, r.get("start"));
    let b = to_offset(lines, enc, r.get("end"));
    (a, b.max(a))
}

/// The LSP position of a byte offset.
pub fn from_offset(doc: &Doc, enc: Encoding, offset: usize) -> Json {
    let p = doc.pos(offset);
    lsp_position(p.line, enc.units(doc.line(p.line), p.col))
}

/// The LSP range of a byte range.
pub fn range_of(doc: &Doc, enc: Encoding, a: usize, b: usize) -> Json {
    obj! { "start" => from_offset(doc, enc, a), "end" => from_offset(doc, enc, b) }
}

// ---- text -----------------------------------------------------------------------

/// Plain text of hover contents or documentation: a string, a
/// `MarkupContent`, a `MarkedString` or an array of them. Markdown code
/// fences are dropped (their code stays).
pub fn markup_text(v: &Json) -> String {
    let raw = match v {
        Json::Str(s) => s.clone(),
        Json::Arr(items) => items.iter().map(markup_text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n"),
        Json::Obj(_) => v.get("value").as_str().unwrap_or("").to_string(),
        _ => String::new(),
    };
    let mut out = String::with_capacity(raw.len());
    for line in raw.lines() {
        if line.trim_start().starts_with("```") {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
    }
    out.trim().to_string()
}

/// The text a snippet puts in: `${1:name}` gives `name`, `$1`, `$0` and
/// `${2}` give nothing, `${1|a,b|}` gives `a`, `\$` gives `$`.
pub fn snippet_text(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    // the stack of open `${` groups: true when the group's text is kept
    let mut depth = 0usize;
    while i < b.len() {
        match b[i] {
            b'\\' if i + 1 < b.len() && matches!(b[i + 1], b'$' | b'}' | b'\\' | b',' | b'|') => {
                out.push(b[i + 1] as char);
                i += 2;
            }
            b'$' if i + 1 < b.len() && b[i + 1].is_ascii_digit() => {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            b'$' if i + 1 < b.len() && b[i + 1] == b'{' => {
                i += 2;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                    i += 1;
                }
                match b.get(i) {
                    Some(b':') => {
                        i += 1;
                        depth += 1;
                    }
                    Some(b'|') => {
                        // a choice: keep the first one
                        let rest = &s[i + 1..];
                        let end = rest.find(['|', ',']).unwrap_or(rest.len());
                        out.push_str(&rest[..end]);
                        i += 1 + rest.find("|}").map_or(rest.len(), |e| e + 2);
                    }
                    Some(b'}') => i += 1,
                    _ => depth += 1,
                }
            }
            b'}' if depth > 0 => {
                depth -= 1;
                i += 1;
            }
            _ => {
                let c = s[i..].chars().next().unwrap_or(' ');
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

// ---- completion -------------------------------------------------------------------

/// The editor's kind for an LSP `CompletionItemKind` number.
pub fn completion_kind(n: i64) -> CompletionKind {
    match n {
        2 => CompletionKind::Method,
        3 | 4 => CompletionKind::Function,
        5 => CompletionKind::Field,
        6 => CompletionKind::Variable,
        7 => CompletionKind::Class,
        8 => CompletionKind::Interface,
        9 => CompletionKind::Module,
        10 => CompletionKind::Property,
        12 | 20 => CompletionKind::Value,
        13 => CompletionKind::Enum,
        14 => CompletionKind::Keyword,
        15 => CompletionKind::Snippet,
        17 | 19 => CompletionKind::File,
        21 => CompletionKind::Constant,
        22 => CompletionKind::Struct,
        25 => CompletionKind::Type,
        _ => CompletionKind::Text,
    }
}

/// A completion answer made ready for the editor.
#[derive(Clone, Debug, Default)]
pub struct CompletionList {
    pub items: Vec<CompletionItem>,
    /// The server's items in the same order (for resolve and their
    /// `additionalTextEdits`).
    pub raw: Vec<Json>,
    /// Where the typed word starts: the list filters on the text from here.
    pub start: usize,
    /// The server wants to be asked again as the word grows.
    pub incomplete: bool,
}

/// Turn a completion answer (`CompletionItem[]` or `CompletionList`) into
/// editor items. `offset` is the caret when it was asked, `word_start`
/// the start of the word there. Each item's range (its `textEdit`, or the
/// list's `itemDefaults.editRange`) becomes `replace_start` and
/// `replace_after`; with an insert-or-replace edit the insert range is
/// used, or the replace range when `replace` is true.
pub fn completion_list(result: &Json, lines: &impl Lines, enc: Encoding, offset: usize, word_start: usize, replace: bool) -> CompletionList {
    let (items, incomplete, defaults) = match result {
        Json::Arr(items) => (&items[..], false, &Json::Null),
        _ => (result.get("items").items(), result.get("isIncomplete").as_bool().unwrap_or(false), result.get("itemDefaults")),
    };
    let default_range = defaults.get("editRange");
    let default_format = defaults.get("insertTextFormat").as_i64();
    let mut order: Vec<usize> = (0..items.len()).collect();
    // the server's order is its sortText (or the label)
    let key = |i: usize| items[i].get("sortText").as_str().or(items[i].get("label").as_str()).unwrap_or("");
    order.sort_by(|&a, &b| key(a).cmp(key(b)));
    let mut out = CompletionList { items: Vec::with_capacity(items.len()), raw: Vec::with_capacity(items.len()), start: word_start, incomplete };
    for i in order {
        let it = &items[i];
        let label = it.get("label").as_str().unwrap_or("").to_string();
        let snippet = it.get("insertTextFormat").as_i64().or(default_format) == Some(2);
        let edit = it.get("textEdit");
        let (new_text, range) = if !edit.is_null() {
            let r = if !edit.get("range").is_null() {
                edit.get("range")
            } else if replace {
                edit.get("replace")
            } else {
                edit.get("insert")
            };
            (edit.get("newText").as_str().map(str::to_string), r)
        } else {
            let text = it.get("insertText").as_str().or(it.get("textEditText").as_str()).map(str::to_string);
            let r = if default_range.get("start").is_null() {
                if replace { default_range.get("replace") } else { default_range.get("insert") }
            } else {
                default_range
            };
            (text, r)
        };
        let (mut replace_start, mut replace_after) = (None, 0);
        if !range.is_null() {
            let (a, b) = to_range(lines, enc, range);
            if a != word_start {
                replace_start = Some(a.min(offset));
            }
            replace_after = b.saturating_sub(offset);
        }
        let insert = new_text.map(|t| if snippet { snippet_text(&t) } else { t });
        let mut detail = it.get("detail").as_str().unwrap_or("").to_string();
        if let Some(d) = it.get("labelDetails").get("detail").as_str().filter(|_| detail.is_empty()) {
            detail = d.trim().to_string();
        }
        out.items.push(CompletionItem {
            insert: insert.filter(|t| *t != label),
            filter: it.get("filterText").as_str().map(str::to_string),
            kind: completion_kind(it.get("kind").as_i64().unwrap_or(1)),
            detail,
            label,
            replace_start,
            replace_after,
            doc: {
                let d = it.get("documentation");
                d.as_str().or(d.get("value").as_str()).unwrap_or("").to_string()
            },
            caret_back: 0,
            color: None,
        });
        out.raw.push(it.clone());
    }
    // a common start of all items' ranges is the list's start
    if let Some(s) = out.items.first().and_then(|i| i.replace_start)
        && out.items.iter().all(|i| i.replace_start == Some(s))
    {
        out.start = s;
        for i in &mut out.items {
            i.replace_start = None;
        }
    }
    out
}

// ---- hover and signature help ---------------------------------------------------------

/// A hover answer: the byte range it is about (None: not given) and the text.
pub fn hover(result: &Json, lines: &impl Lines, enc: Encoding) -> Option<(Option<(usize, usize)>, String)> {
    let text = markup_text(result.get("contents"));
    if text.is_empty() {
        return None;
    }
    let r = result.get("range");
    Some(((!r.is_null()).then(|| to_range(lines, enc, r)), text))
}

/// A signature help answer: the active signature with its parameters as
/// byte ranges in the label.
pub fn signature(result: &Json, enc: Encoding) -> Option<SignatureHelp> {
    let sigs = result.get("signatures").items();
    let active = result.get("activeSignature").as_u64().unwrap_or(0) as usize;
    let sig = sigs.get(active).or(sigs.first())?;
    let label = sig.get("label").as_str()?.to_string();
    let mut params = Vec::new();
    let mut from = 0;
    for p in sig.get("parameters").items() {
        match p.get("label") {
            Json::Str(s) => {
                if let Some(i) = label[from..].find(s.as_str()) {
                    params.push((from + i, from + i + s.len()));
                    from += i + s.len();
                }
            }
            Json::Arr(pair) if pair.len() == 2 => {
                let a = enc.byte_col(&label, pair[0].as_u64().unwrap_or(0) as usize);
                let b = enc.byte_col(&label, pair[1].as_u64().unwrap_or(0) as usize);
                params.push((a, b.max(a)));
            }
            _ => {}
        }
    }
    let param = sig.get("activeParameter").as_u64().or(result.get("activeParameter").as_u64()).unwrap_or(0) as usize;
    Some(SignatureHelp { label, params, active: param, doc: markup_text(sig.get("documentation")) })
}

// ---- locations ----------------------------------------------------------------------

/// A place in a file, from a definition, a reference or a symbol. The
/// columns are the server's (see [`Location::encoding`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Location {
    pub path: PathBuf,
    pub uri: String,
    /// Start and end as (line, column in `encoding`).
    pub start: (usize, usize),
    pub end: (usize, usize),
    pub encoding: Encoding,
}

impl Location {
    /// The byte range in a document of this file.
    pub fn range_in(&self, lines: &impl Lines) -> (usize, usize) {
        let off = |(l, u): (usize, usize)| lines.line_start(l) + self.encoding.byte_col(lines.line(l), u);
        let a = off(self.start);
        (a, off(self.end).max(a))
    }
}

/// `Location`, `Location[]` or `LocationLink[]` (or null) as locations.
pub fn locations(result: &Json, enc: Encoding) -> Vec<Location> {
    let one = |v: &Json| -> Option<Location> {
        let uri = v.get("uri").as_str().or(v.get("targetUri").as_str())?;
        let range = if v.get("range").is_null() {
            let sel = v.get("targetSelectionRange");
            if sel.is_null() { v.get("targetRange") } else { sel }
        } else {
            v.get("range")
        };
        Some(Location { path: rf_util::uri::file_uri_to_path(uri)?, uri: uri.to_string(), start: position(range.get("start")), end: position(range.get("end")), encoding: enc })
    };
    match result {
        Json::Arr(items) => items.iter().filter_map(one).collect(),
        Json::Obj(_) => one(result).into_iter().collect(),
        _ => Vec::new(),
    }
}

// ---- diagnostics --------------------------------------------------------------------

/// The editor's diagnostics for the `diagnostics` array of
/// `textDocument/publishDiagnostics`.
pub fn diagnostics(list: &Json, lines: &impl Lines, enc: Encoding) -> Vec<Diagnostic> {
    list.items()
        .iter()
        .map(|d| {
            let r = d.get("range");
            let severity = match d.get("severity").as_i64() {
                Some(2) => Severity::Warning,
                Some(3) => Severity::Info,
                Some(4) => Severity::Hint,
                _ => Severity::Error,
            };
            let mut message = d.get("message").as_str().unwrap_or("").to_string();
            if let Some(code) = d.get("code").as_str().map(str::to_string).or_else(|| d.get("code").as_i64().map(|c| c.to_string())) {
                message = format!("{message} [{code}]");
            }
            Diagnostic { start: to_pos(lines, enc, r.get("start")), end: to_pos(lines, enc, r.get("end")), severity, message, source: d.get("source").as_str().unwrap_or("").to_string() }
        })
        .collect()
}

// ---- semantic tokens ----------------------------------------------------------------

/// The server's token types, as editor colors (None: no color of ours).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Legend {
    pub kinds: Vec<Option<rf_syntax::Kind>>,
}

impl Legend {
    /// From `semanticTokensProvider.legend`.
    pub fn new(legend: &Json) -> Legend {
        use rf_syntax::Kind as K;
        let kinds = legend
            .get("tokenTypes")
            .items()
            .iter()
            .map(|t| match t.as_str().unwrap_or("") {
                "namespace" | "type" | "class" | "enum" | "interface" | "struct" | "typeParameter" | "builtinType" | "typeAlias" | "selfTypeKeyword" => Some(K::Type),
                "parameter" | "variable" => Some(K::Variable),
                "property" | "event" => Some(K::Property),
                "enumMember" | "boolean" | "constParameter" => Some(K::Constant),
                "function" | "method" => Some(K::Function),
                "macro" => Some(K::Macro),
                "keyword" | "modifier" | "selfKeyword" => Some(K::Keyword),
                "comment" => Some(K::Comment),
                "string" | "regexp" => Some(K::String),
                "escapeSequence" | "formatSpecifier" => Some(K::Escape),
                "number" => Some(K::Number),
                "operator" => Some(K::Operator),
                "decorator" | "attribute" | "derive" => Some(K::Attribute),
                "label" | "lifetime" => Some(K::Tag),
                _ => None,
            })
            .collect();
        Legend { kinds }
    }
}

/// Apply a `SemanticTokensDelta`'s edits to the data of the last answer.
pub fn apply_token_edits(data: &mut Vec<u32>, edits: &Json) {
    let mut edits: Vec<&Json> = edits.items().iter().collect();
    // from the last to the first, so the starts stay right
    edits.sort_by_key(|e| std::cmp::Reverse(e.get("start").as_u64().unwrap_or(0)));
    for e in edits {
        let start = (e.get("start").as_u64().unwrap_or(0) as usize).min(data.len());
        let end = (start + e.get("deleteCount").as_u64().unwrap_or(0) as usize).min(data.len());
        let new = e.get("data").items().iter().map(|v| v.as_u64().unwrap_or(0) as u32);
        data.splice(start..end, new);
    }
}

/// The numbers of a `data` array.
pub fn token_data(v: &Json) -> Vec<u32> {
    v.items().iter().map(|n| n.as_u64().unwrap_or(0) as u32).collect()
}

/// Decode semantic token data (5 numbers per token, places relative to
/// the token before) into editor tokens. Each line is walked once, so a
/// line with many tokens costs its length, not length times tokens.
pub fn decode_tokens(data: &[u32], legend: &Legend, lines: &impl Lines, enc: Encoding) -> Vec<SemanticToken> {
    let mut out = Vec::with_capacity(data.len() / 5);
    let (mut line, mut start) = (0usize, 0usize);
    // the walk over the current line: (units, bytes) done so far
    let mut cursor = (0usize, 0usize);
    let mut text = lines.line(0);
    for t in data.as_chunks::<5>().0 {
        if t[0] > 0 {
            line += t[0] as usize;
            start = 0;
            text = lines.line(line);
            cursor = (0, 0);
        }
        start += t[1] as usize;
        let Some(kind) = legend.kinds.get(t[3] as usize).copied().flatten() else { continue };
        let a = walk(text, enc, &mut cursor, start);
        let mut end_cursor = cursor;
        let b = walk(text, enc, &mut end_cursor, start + t[2] as usize);
        out.push(SemanticToken { start: Pos::new(line, a), end: Pos::new(line, b), kind });
    }
    out
}

/// Move `cursor` (units, bytes) forward to column `units` of `line`;
/// returns its byte column. Going back starts over from the line start.
fn walk(line: &str, enc: Encoding, cursor: &mut (usize, usize), units: usize) -> usize {
    if enc == Encoding::Utf8 {
        return Encoding::Utf8.byte_col(line, units);
    }
    if units < cursor.0 {
        *cursor = (0, 0);
    }
    let (mut u, mut b) = *cursor;
    for c in line[b..].chars() {
        if u >= units {
            break;
        }
        u += c.len_utf16();
        b += c.len_utf8();
    }
    *cursor = (u, b);
    b
}

// ---- edits and hints -------------------------------------------------------------------

/// `TextEdit[]` as editor edits (byte ranges of the current text).
pub fn text_edits(edits: &Json, lines: &impl Lines, enc: Encoding) -> Vec<TextEdit> {
    edits
        .items()
        .iter()
        .map(|e| {
            let (a, b) = to_range(lines, enc, e.get("range"));
            TextEdit::new(a, b, e.get("newText").as_str().unwrap_or(""))
        })
        .collect()
}

/// Inlay hints as editor hints: a label (its parts joined) at a place.
pub fn inlay_hints(result: &Json, lines: &impl Lines, enc: Encoding) -> Vec<InlayHint> {
    result
        .items()
        .iter()
        .map(|h| {
            let label = match h.get("label") {
                Json::Str(s) => s.clone(),
                parts => parts.items().iter().filter_map(|p| p.get("value").as_str()).collect(),
            };
            let pad = |key: &str| if h.get(key).as_bool() == Some(true) { " " } else { "" };
            InlayHint { at: to_pos(lines, enc, h.get("position")), label: format!("{}{label}{}", pad("paddingLeft"), pad("paddingRight")) }
        })
        .collect()
}

/// The edits of a `WorkspaceEdit` by file: `changes` and the text edits of
/// `documentChanges`. File operations (create, rename, delete) are not
/// done; their count comes back second.
pub fn workspace_edit(edit: &Json) -> (Vec<(PathBuf, Json)>, usize) {
    let mut files: Vec<(PathBuf, Json)> = Vec::new();
    let mut skipped = 0;
    let mut add = |uri: &str, edits: &Json| {
        if let Some(p) = rf_util::uri::file_uri_to_path(uri) {
            match files.iter_mut().find(|f| f.0 == p) {
                Some(f) => {
                    if let Json::Arr(a) = &mut f.1 {
                        a.extend(edits.items().iter().cloned());
                    }
                }
                None => files.push((p, Json::Arr(edits.items().to_vec()))),
            }
        }
    };
    for (uri, edits) in edit.get("changes").pairs() {
        add(uri, edits);
    }
    for change in edit.get("documentChanges").items() {
        match change.get("textDocument").get("uri").as_str() {
            Some(uri) => add(uri, change.get("edits")),
            None => skipped += 1,
        }
    }
    (files, skipped)
}

/// What the client can do, sent with `initialize`.
pub fn client_capabilities() -> Json {
    let markup = Json::arr(["plaintext", "markdown"]);
    obj! {
        "general" => obj! { "positionEncodings" => Json::arr(["utf-8", "utf-16"]) },
        "workspace" => obj! {
            "applyEdit" => true,
            "workspaceEdit" => obj! { "documentChanges" => true },
            "workspaceFolders" => true,
            "configuration" => true,
            "semanticTokens" => obj! { "refreshSupport" => true },
            "inlayHint" => obj! { "refreshSupport" => true },
            "didChangeConfiguration" => obj! { "dynamicRegistration" => false },
        },
        "textDocument" => obj! {
            "synchronization" => obj! { "didSave" => true, "willSave" => false },
            "completion" => obj! {
                "completionItem" => obj! {
                    "snippetSupport" => true,
                    "insertReplaceSupport" => true,
                    "labelDetailsSupport" => true,
                    "documentationFormat" => markup.clone(),
                    "resolveSupport" => obj! { "properties" => Json::arr(["documentation", "detail", "additionalTextEdits"]) },
                },
                "completionList" => obj! { "itemDefaults" => Json::arr(["editRange", "insertTextFormat"]) },
                "contextSupport" => true,
            },
            "hover" => obj! { "contentFormat" => markup.clone() },
            "signatureHelp" => obj! { "signatureInformation" => obj! { "documentationFormat" => markup, "parameterInformation" => obj! { "labelOffsetSupport" => true }, "activeParameterSupport" => true } },
            "definition" => obj! { "linkSupport" => true },
            "declaration" => obj! { "linkSupport" => true },
            "typeDefinition" => obj! { "linkSupport" => true },
            "references" => obj! {},
            "publishDiagnostics" => obj! { "relatedInformation" => false, "versionSupport" => true },
            "formatting" => obj! {},
            "rangeFormatting" => obj! {},
            "rename" => obj! { "prepareSupport" => true },
            "codeAction" => obj! {
                "codeActionLiteralSupport" => obj! { "codeActionKind" => obj! { "valueSet" => Json::arr(["", "quickfix", "refactor", "refactor.extract", "refactor.inline", "refactor.rewrite", "source", "source.organizeImports"]) } },
                "resolveSupport" => obj! { "properties" => Json::arr(["edit"]) },
                "dataSupport" => true,
            },
            "semanticTokens" => obj! {
                "requests" => obj! { "full" => obj! { "delta" => true }, "range" => false },
                "tokenTypes" => Json::arr(["namespace", "type", "class", "enum", "interface", "struct", "typeParameter", "parameter", "variable", "property", "enumMember", "event", "function", "method", "macro", "keyword", "modifier", "comment", "string", "number", "regexp", "operator", "decorator"]),
                "tokenModifiers" => Json::arr(["declaration", "definition", "readonly", "static", "deprecated", "abstract", "async", "modification", "documentation", "defaultLibrary"]),
                "formats" => Json::arr(["relative"]),
                "multilineTokenSupport" => false,
                "overlappingTokenSupport" => false,
            },
            "inlayHint" => obj! {},
        },
        "window" => obj! { "workDoneProgress" => true, "showMessage" => obj! {} },
        // clangd's older way to agree on the encoding
        "offsetEncoding" => Json::arr(["utf-8", "utf-16"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_columns_with_emoji_and_cjk() {
        let lines = TextLines::new("let s = \"😀漢字\"; x\nb");
        // 😀 is 2 UTF-16 units and 4 bytes; 漢 and 字 are 1 unit and 3 bytes
        let p = |l: usize, c: usize| lsp_position(l, c);
        assert_eq!(to_offset(&lines, Encoding::Utf16, &p(0, 9)), 9);
        assert_eq!(to_offset(&lines, Encoding::Utf16, &p(0, 11)), 13, "after the emoji");
        assert_eq!(to_offset(&lines, Encoding::Utf16, &p(0, 13)), 19, "after the CJK");
        assert_eq!(to_offset(&lines, Encoding::Utf16, &p(0, 10)), 13, "inside the pair goes to a character end");
        assert_eq!(to_offset(&lines, Encoding::Utf8, &p(0, 13)), 13);
        assert_eq!(to_offset(&lines, Encoding::Utf8, &p(0, 11)), 9, "inside a character goes to its start");
        assert_eq!(to_offset(&lines, Encoding::Utf16, &p(1, 5)), lines.line_start(1) + 1, "clamped to the line");
        assert_eq!(Encoding::Utf16.units("😀漢字", 7), 3);
    }

    #[test]
    fn snippets_become_text() {
        assert_eq!(snippet_text("push(${1:value})$0"), "push(value)");
        assert_eq!(snippet_text("fn ${1:name}(${2}) {\n\t$0\n}"), "fn name() {\n\t\n}");
        assert_eq!(snippet_text("${1|one,two|} \\$x"), "one $x");
        assert_eq!(snippet_text("${1:a ${2:b}} c"), "a b c");
    }

    #[test]
    fn markup_drops_fences() {
        let v = Json::parse(r#"{"kind":"markdown","value":"```rust\nfn f()\n```\nDoes f."}"#).unwrap();
        assert_eq!(markup_text(&v), "fn f()\nDoes f.");
        let v = Json::parse(r#"["a", {"language":"c","value":"int x"}]"#).unwrap();
        assert_eq!(markup_text(&v), "a\n\nint x");
    }

    #[test]
    fn token_deltas_and_decoding() {
        let legend = Legend::new(&Json::parse(r#"{"tokenTypes":["function","variable","unknownThing"]}"#).unwrap());
        let lines = TextLines::new("😀 ab cd\nx");
        // "ab" at units 3..5 (after the emoji and a space), "cd" 6..8, "x" on line 1
        let mut data = vec![0, 3, 2, 0, 0, 0, 3, 2, 1, 0, 1, 0, 1, 2, 0];
        let t = decode_tokens(&data, &legend, &lines, Encoding::Utf16);
        assert_eq!(t.len(), 2, "unknown types get no color");
        assert_eq!((t[0].start, t[0].end, t[0].kind), (Pos::new(0, 5), Pos::new(0, 7), rf_syntax::Kind::Function));
        assert_eq!((t[1].start, t[1].end), (Pos::new(0, 8), Pos::new(0, 10)));
        // a delta: the second token becomes a function, one is added at the end
        apply_token_edits(&mut data, &Json::parse(r#"[{"start":8,"deleteCount":1,"data":[0]},{"start":15,"deleteCount":0,"data":[0,2,1,1,0]}]"#).unwrap());
        assert_eq!(data, [0, 3, 2, 0, 0, 0, 3, 2, 0, 0, 1, 0, 1, 2, 0, 0, 2, 1, 1, 0]);
    }

    #[test]
    fn locations_of_every_shape() {
        let one = Json::parse(r#"{"uri":"file:///a/b.rs","range":{"start":{"line":1,"character":2},"end":{"line":1,"character":4}}}"#).unwrap();
        let links = Json::parse(r#"[{"targetUri":"file:///c.rs","targetRange":{"start":{"line":0,"character":0},"end":{"line":9,"character":0}},"targetSelectionRange":{"start":{"line":3,"character":4},"end":{"line":3,"character":8}}}]"#).unwrap();
        assert_eq!(locations(&one, Encoding::Utf8)[0].start, (1, 2));
        let l = &locations(&links, Encoding::Utf16)[0];
        assert_eq!((l.path.to_str(), l.start, l.end), (Some("/c.rs"), (3, 4), (3, 8)));
        assert!(locations(&Json::Null, Encoding::Utf8).is_empty());
    }
}
