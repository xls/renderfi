//! Editor services: what a language server (or any app code) feeds the
//! editor. The editor asks with [`super::CodeEvent`]s (a completion, a
//! hover, signature help, a definition) and the app answers through the
//! API in `code/mod.rs`. Nothing here talks to a server: `rf-lsp` (or the
//! app) does, so the editor needs no change for it.

/// What a completion item is: picks the icon in the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CompletionKind {
    #[default]
    Text,
    Keyword,
    Function,
    Method,
    Variable,
    Field,
    Property,
    Class,
    Struct,
    Interface,
    Enum,
    Module,
    Constant,
    Type,
    Snippet,
    File,
    Value,
}

impl CompletionKind {
    /// The letter of its icon and the CSS variable of its color.
    pub(crate) fn icon(self) -> (char, &'static str) {
        match self {
            CompletionKind::Text => ('t', "--rf-code-fg"),
            CompletionKind::Keyword => ('k', "--rf-code-keyword"),
            CompletionKind::Function | CompletionKind::Method => ('f', "--rf-code-function"),
            CompletionKind::Variable => ('v', "--rf-code-variable"),
            CompletionKind::Field | CompletionKind::Property => ('p', "--rf-code-property"),
            CompletionKind::Class | CompletionKind::Struct | CompletionKind::Type => ('T', "--rf-code-type"),
            CompletionKind::Interface => ('I', "--rf-code-type"),
            CompletionKind::Enum => ('E', "--rf-code-type"),
            CompletionKind::Module => ('m', "--rf-code-macro"),
            CompletionKind::Constant | CompletionKind::Value => ('c', "--rf-code-constant"),
            CompletionKind::Snippet => ('s', "--rf-code-string"),
            CompletionKind::File => ('F', "--rf-code-comment"),
        }
    }

    /// From a name (`function`, `keyword`, ...); unknown names are text.
    pub fn from_name(name: &str) -> CompletionKind {
        match name {
            "keyword" => CompletionKind::Keyword,
            "function" => CompletionKind::Function,
            "method" => CompletionKind::Method,
            "variable" => CompletionKind::Variable,
            "field" => CompletionKind::Field,
            "property" => CompletionKind::Property,
            "class" => CompletionKind::Class,
            "struct" => CompletionKind::Struct,
            "interface" => CompletionKind::Interface,
            "enum" => CompletionKind::Enum,
            "module" => CompletionKind::Module,
            "constant" => CompletionKind::Constant,
            "type" => CompletionKind::Type,
            "snippet" => CompletionKind::Snippet,
            "file" => CompletionKind::File,
            "value" => CompletionKind::Value,
            _ => CompletionKind::Text,
        }
    }
}

/// One entry of the completion list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompletionItem {
    /// What the list shows.
    pub label: String,
    pub kind: CompletionKind,
    /// Shown dimmed after the label (a type, a signature).
    pub detail: String,
    /// The text that goes in (None: the label).
    pub insert: Option<String>,
    /// The text the typed word is matched against (None: the label).
    pub filter: Option<String>,
    /// Where the replaced text starts for this item (None: the list's
    /// `start`). A language server gives each item its own range.
    pub replace_start: Option<usize>,
    /// Bytes after the caret that accepting the item also replaces (the
    /// rest of the word, for a server's "replace" range). 0: none.
    pub replace_after: usize,
    /// What the item is, in a sentence or two: shown beside the list while
    /// the item is the selected one. May be empty.
    pub doc: String,
    /// Bytes before the end of the inserted text where the caret goes
    /// (1 for `name=""`: between the quotes). 0: at the end.
    pub caret_back: usize,
    /// A color (0xAARRGGBB) drawn as a small square in the place of the
    /// kind's icon: the item is that color.
    pub color: Option<u32>,
}

impl CompletionItem {
    pub fn new(label: impl Into<String>, kind: CompletionKind) -> CompletionItem {
        CompletionItem { label: label.into(), kind, ..CompletionItem::default() }
    }

    fn filter_text(&self) -> &str {
        self.filter.as_deref().unwrap_or(&self.label)
    }
}

/// A completion list for the primary caret. Accepting an item replaces
/// `start..end` (`end` None: up to the caret) with its text. While the
/// list is open the text from `start` to the caret filters it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Completions {
    pub items: Vec<CompletionItem>,
    pub start: usize,
    pub end: Option<usize>,
}

/// Signature help: the signature of the call at the caret, with the
/// parameter being typed shown in bold.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SignatureHelp {
    pub label: String,
    /// Byte ranges of the parameters in `label`.
    pub params: Vec<(usize, usize)>,
    /// The parameter being typed (an index in `params`).
    pub active: usize,
    /// More text shown under the signature. May be empty.
    pub doc: String,
}

/// A picture in the hover tooltip, over its text (an image preview).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HoverPicture {
    /// The name of an app image (`Ui::set_image`, a loaded image), or for
    /// `vector` the name or the source of an SVG.
    pub src: String,
    pub vector: bool,
    /// The size it is drawn at.
    pub width: f32,
    pub height: f32,
}

/// What an [`Inline`] is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InlineKind {
    /// A color value (0xAARRGGBB, straight alpha): a small square filled
    /// with the color is drawn before it. A click on the square opens the
    /// color picker, which writes the picked color over the value.
    Color(u32),
    /// A number: a sideways drag that starts on it changes it.
    Number,
}

/// A range of one line that the editor decorates. `start..end` are byte
/// columns of the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Inline {
    pub start: usize,
    pub end: usize,
    pub kind: InlineKind,
}

/// Finds the color values and the numbers of a line
/// ([`super::set_line_decorator`]). The editor asks for the lines it
/// shows, when it shows them, and keeps the answer while the line's text
/// stays the same. The decorations are drawn only: the text, the columns
/// and the events of the editor are the same with and without them.
pub trait LineDecorator: Send + Sync {
    /// Add the decorations of `line`, sorted by `start`; they must not overlap.
    fn decorate(&self, line: &str, out: &mut Vec<Inline>);

    /// The text for the color `argb` (0xAARRGGBB) in the place of the
    /// color value `old`, in the notation of `old` where it can be kept.
    /// The default writes `#rrggbb` (or `#rrggbbaa`).
    fn recolor(&self, old: &str, argb: u32) -> String {
        let _ = old;
        if argb >> 24 == 0xFF { format!("#{:06x}", argb & 0x00FF_FFFF) } else { format!("#{:06x}{:02x}", argb & 0x00FF_FFFF, argb >> 24) }
    }
}

/// How well `query` matches `text`: None when its characters are not all
/// in it in order (case is ignored). Higher is better: a match at the
/// start and runs of characters count more.
pub(crate) fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let mut score = 0;
    let mut run = 0;
    let mut chars = text.char_indices().peekable();
    let mut first = None;
    for q in query.chars() {
        let ql = q.to_lowercase().next().unwrap_or(q);
        loop {
            let (i, c) = chars.next()?;
            if c.to_lowercase().next().unwrap_or(c) == ql {
                first.get_or_insert(i);
                run += 1;
                score += run * 2 + if c == q { 1 } else { 0 };
                break;
            }
            run = 0;
        }
    }
    if first == Some(0) {
        score += 20;
    }
    Some(score - text.len() as i32 / 8)
}

/// The open completion list in the view.
pub(crate) struct CompletionPopup {
    pub list: Completions,
    /// Indices of the items that match, best first.
    pub shown: Vec<usize>,
    pub selected: usize,
    /// The first row shown.
    pub top: usize,
}

impl CompletionPopup {
    pub fn new(list: Completions) -> CompletionPopup {
        CompletionPopup { list, shown: Vec::new(), selected: 0, top: 0 }
    }

    /// Filter by the typed text.
    pub fn filter(&mut self, typed: &str) {
        let mut v: Vec<(i32, usize)> = self.list.items.iter().enumerate().filter_map(|(i, it)| fuzzy_score(typed, it.filter_text()).map(|s| (s, i))).collect();
        v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        self.shown = v.into_iter().map(|x| x.1).collect();
        self.selected = 0;
        self.top = 0;
    }

    pub fn current(&self) -> Option<&CompletionItem> {
        self.shown.get(self.selected).map(|&i| &self.list.items[i])
    }

    /// Move the selection by `d` rows, keeping it in a window of `rows`.
    pub fn step(&mut self, d: isize, rows: usize) {
        if self.shown.is_empty() {
            return;
        }
        let n = self.shown.len() as isize;
        self.selected = (self.selected as isize + d).rem_euclid(n) as usize;
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + rows {
            self.top = self.selected + 1 - rows;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_filter_ranks_prefixes_first() {
        assert!(fuzzy_score("psh", "push").is_some());
        assert!(fuzzy_score("hsp", "push").is_none());
        let mut p = CompletionPopup::new(Completions {
            items: ["map_err", "push", "as_ptr", "pop", "Push"].iter().map(|l| CompletionItem::new(*l, CompletionKind::Method)).collect(),
            start: 0,
            end: None,
        });
        p.filter("p");
        let labels: Vec<&str> = p.shown.iter().map(|&i| p.list.items[i].label.as_str()).collect();
        assert_eq!(&labels[..3], ["push", "pop", "Push"]);
        assert!(labels.contains(&"map_err") && labels.contains(&"as_ptr"));
        p.filter("pu");
        assert_eq!(p.current().unwrap().label, "push");
        p.step(-1, 5);
        assert_eq!(p.current().unwrap().label, "Push", "Up from the top goes round");
    }
}
