//! Rich text in text fields: the ground for a rich text editor.
//!
//! A field's buffer (`rf_text::TextBuffer`) holds styled runs
//! ([`Attrs`]: bold, italic, underline, colour, link). Edits keep and split
//! them, typed text takes the style before it (or one chosen at the caret),
//! and the field is drawn with one text piece per run. This file has the
//! API on top: styles on the selection, the styled text, and copy and paste
//! as HTML (the app moves the data to and from the clipboard).
//!
//! A plain field has no runs and pays nothing for any of this.

use crate::edit::{Kind, Step};
use crate::{Action, NodeId, Ui};
use rf_text::{Attrs, RichText};

/// A style that [`Ui::field_toggle_style`] turns on and off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldStyle {
    Bold,
    Italic,
    Underline,
}

impl FieldStyle {
    fn of(self, a: &Attrs) -> bool {
        match self {
            FieldStyle::Bold => a.bold,
            FieldStyle::Italic => a.italic,
            FieldStyle::Underline => a.underline,
        }
    }

    fn set(self, a: &mut Attrs, on: bool) {
        match self {
            FieldStyle::Bold => a.bold = on,
            FieldStyle::Italic => a.italic = on,
            FieldStyle::Underline => a.underline = on,
        }
    }
}

impl Ui {
    /// Let a field take styles from the keyboard (Ctrl+B, Ctrl+I, Ctrl+U)
    /// and paste HTML with its styles. The `field_*` functions below work
    /// on any field.
    pub fn set_rich_text(&mut self, node: NodeId, on: bool) {
        self.field(node).rich = on;
    }

    /// The range a style change applies to: the selection when `node` is
    /// edited, else all its text.
    fn style_range(&mut self, node: NodeId) -> (usize, usize) {
        match self.edit_state().filter(|e| e.node == node) {
            Some(e) => e.selection(),
            None => (0, self.field(node).doc.len()),
        }
    }

    /// Change the style of the selection (or of all the text of a field
    /// not being edited) with `f`, as one undo step. With only a caret the
    /// style is kept for the next typed text.
    fn restyle_field(&mut self, node: NodeId, f: &dyn Fn(&mut Attrs)) {
        let (a, b) = self.style_range(node);
        let edited = self.input.edit.filter(|e| e.node == node);
        if let Some(e) = edited.filter(|_| a == b) {
            let mut t = self.typing_attrs(&e, a);
            f(&mut t);
            self.input.typing = Some((e.caret, t));
            return;
        }
        let field = self.field(node);
        let version = field.version;
        let removed = field.doc.slice_rich(a, b);
        let change = field.doc.restyle(a, b, f);
        let inserted = field.doc.slice_rich(a, b);
        let before = edited.map_or((b, a), |e| (e.caret, e.anchor));
        self.record(node, version, Step { at: a, removed, inserted, before, kind: Kind::Other });
        self.field_changed(node, change, false);
    }

    /// Turn `style` on for the selection of the edited field `node` when
    /// some of it lacks it, else off. For a field not being edited: for
    /// all its text. With only a caret: for the next typed text. Returns
    /// whether the style is now on.
    pub fn field_toggle_style(&mut self, node: NodeId, style: FieldStyle) -> bool {
        let (a, b) = self.style_range(node);
        let on = match self.input.edit.filter(|e| e.node == node && a == b) {
            Some(e) => !style.of(&self.typing_attrs(&e, a)),
            None => !self.doc_view(node).all_attrs(a, b, &|x| style.of(x)),
        };
        self.restyle_field(node, &|x| style.set(x, on));
        on
    }

    /// Give the selection (as for [`Ui::field_toggle_style`]) a colour
    /// (straight alpha 0xAARRGGBB), or the field's own colour again (None).
    pub fn field_set_color(&mut self, node: NodeId, color: Option<u32>) {
        self.restyle_field(node, &|x| x.color = color);
    }

    /// Make the selection (as for [`Ui::field_toggle_style`]) a link to
    /// `target`, or plain text again (None). Links are drawn underlined.
    pub fn field_set_link(&mut self, node: NodeId, target: Option<&str>) {
        let link = target.map(std::sync::Arc::<str>::from);
        self.restyle_field(node, &|x| x.link = link.clone());
    }

    /// The style at the caret of the edited field `node` (what typing
    /// would give), or at the start of a field not being edited.
    pub fn field_style(&self, node: NodeId) -> Attrs {
        match self.fitted_edit().filter(|e| e.node == node) {
            Some(e) => self.typing_attrs(&e, e.caret),
            None => self.doc_view(node).attrs_at(0),
        }
    }

    /// The text of a field with its styles.
    pub fn field_rich_text(&self, node: NodeId) -> RichText {
        let doc = self.doc_view(node);
        doc.slice_rich(0, doc.len())
    }

    /// The text of a field as HTML (`<b>`, `<i>`, `<u>`, `<a href>`,
    /// `<span style="color">`, `<br>`).
    pub fn field_html(&self, node: NodeId) -> String {
        to_html(&self.field_rich_text(node))
    }

    /// Replace all the text of a field with styled text from HTML (one undo
    /// step). Returns the `on-change` action.
    pub fn set_field_html(&mut self, node: NodeId, html: &str) -> Vec<Action> {
        let t = from_html(html);
        let field = self.field(node);
        let (version, len) = (field.version, field.doc.len());
        let removed = field.doc.slice_rich(0, len);
        let change = field.doc.replace(0, len, &t);
        let caret = t.len();
        self.record(node, version, Step { at: 0, removed, inserted: t, before: (0, 0), kind: Kind::Other });
        if let Some(e) = self.input.edit.as_mut().filter(|e| e.node == node) {
            (e.caret, e.anchor, e.upstream) = (caret, caret, false);
        }
        let mut out = self.field_changed(node, change, true);
        self.filter_actions(&mut out); // sandboxed documents (sandbox.rs)
        out
    }

    /// The selection for the clipboard, whatever holds it: the text of
    /// the edited field (with HTML when the text has styles or the field
    /// is rich; nothing for a password), else the selection of the focused
    /// native widget that keeps one (the code editor), else the selected
    /// plain text with the native widgets in it (a formula alone gives its
    /// source and MathML). None when nothing is selected. An app that
    /// serves the clipboard itself puts them there
    /// (`text/plain;charset=utf-8` and `text/html`).
    pub fn copy_selection(&self) -> Option<Clip> {
        if self.input.edit.is_none() {
            if let Some(host) = self.rich_focused() {
                return self.rich_clip(host);
            }
            return self.unedited_clip();
        }
        let (n, a, b) = self.selection().filter(|&(n, a, b)| a < b && !self.is_password(n))?;
        let doc = self.doc_view(n);
        let rich = doc.slice_rich(a, b);
        let html = (!rich.is_plain() || self.frame.fields.synced(&self.ctx, n).is_some_and(|f| f.rich)).then(|| to_html(&rich));
        Some(Clip { text: rich.text, html })
    }

    /// Paste clipboard data into the edited field: the HTML with its styles
    /// into a rich textarea, else the text (or the HTML without its tags
    /// when there is no text). Returns the `on-change` action. (The public
    /// door is `Ui::paste`, in clipboard.rs.)
    pub(crate) fn paste_field(&mut self, text: Option<&str>, html: Option<&str>) -> Vec<Action> {
        let Some(e) = self.edit_state() else { return Vec::new() };
        if self.field(e.node).rich
            && self.is_textarea(e.node)
            && let Some(h) = html
        {
            let t = from_html(h);
            return self.replace(e, e.selection(), &t, Kind::Other);
        }
        match text.map(str::to_string).or_else(|| html.map(|h| from_html(h).text)) {
            Some(t) => self.insert_text(&t),
            None => Vec::new(),
        }
    }
}

/// Text for the clipboard: plain, and as HTML for styled text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub text: String,
    pub html: Option<String>,
}

/// `s` with `&`, `<`, `>` and `"` written as entities.
fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

/// Styled text as HTML: each run in its tags, line breaks as `<br>`.
pub(crate) fn to_html(t: &RichText) -> String {
    let mut out = String::new();
    for (r, a) in t.spans() {
        let mut close: Vec<&str> = Vec::new();
        if let Some(link) = &a.link {
            out.push_str("<a href=\"");
            escape(link, &mut out);
            out.push_str("\">");
            close.push("</a>");
        }
        if let Some(c) = a.color {
            let (r, g, b, al) = ((c >> 16) & 255, (c >> 8) & 255, c & 255, c >> 24);
            if al == 255 {
                out.push_str(&format!("<span style=\"color: #{r:02x}{g:02x}{b:02x}\">"));
            } else {
                out.push_str(&format!("<span style=\"color: #{r:02x}{g:02x}{b:02x}{al:02x}\">"));
            }
            close.push("</span>");
        }
        for (on, open, end) in [(a.bold, "<b>", "</b>"), (a.italic, "<i>", "</i>"), (a.underline, "<u>", "</u>")] {
            if on {
                out.push_str(open);
                close.push(end);
            }
        }
        for (i, line) in t.text[r].split('\n').enumerate() {
            if i > 0 {
                out.push_str("<br>");
            }
            escape(line, &mut out);
        }
        for c in close.iter().rev() {
            out.push_str(c);
        }
    }
    out
}

/// The value of attribute `name` in the inside of a tag (`a href="x"`).
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(k) = lower[from..].find(name) {
        let at = from + k;
        from = at + name.len();
        let before_ok = at > 0 && lower.as_bytes()[at - 1].is_ascii_whitespace();
        let rest = tag[from..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let rest = rest[1..].trim_start();
        return Some(match rest.chars().next() {
            Some(q @ ('"' | '\'')) => rest[1..].split(q).next().unwrap_or(""),
            _ => rest.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or(""),
        });
    }
    None
}

/// The `color` in a `style` attribute.
fn style_color(style: &str) -> Option<u32> {
    style.split(';').find_map(|d| {
        let (k, v) = d.split_once(':')?;
        (k.trim().eq_ignore_ascii_case("color")).then(|| rf_core::value::parse_color(v.trim()))?
    })
}

/// `s` with its entities decoded.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(k) = rest.find('&') {
        out.push_str(&rest[..k]);
        rest = &rest[k + 1..];
        match entity(rest) {
            Some((c, n)) => {
                out.push(c);
                rest = &rest[n..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

/// Decode one entity at the start of `s` (after its `&`): the character
/// and the bytes it took (with the `;`).
fn entity(s: &str) -> Option<(char, usize)> {
    let end = s.find(';').filter(|&e| e <= 10)?;
    let body = &s[..end];
    let c = match body {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => {
            let n = body.strip_prefix('#')?;
            let v = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(v)?
        }
    };
    Some((c, end + 1))
}

/// Styled text from HTML, as the clipboard of a browser or an office app
/// gives it. Known: `b`, `strong`, `i`, `em`, `u`, `ins`, `a href`,
/// `span` and `font` with a colour, `br`, and block elements (`p`, `div`,
/// `li`, headings, ...) as line breaks; `pre` keeps its spaces. Other tags
/// are skipped, and so is the content of `head`, `style` and `script`.
/// Spaces collapse as in HTML.
pub(crate) fn from_html(html: &str) -> RichText {
    const BLOCKS: &[&str] = &["p", "div", "li", "ul", "ol", "h1", "h2", "h3", "h4", "h5", "h6", "tr", "blockquote", "pre", "table"];
    let mut out = RichText::default();
    // open elements: (tag, style inside it)
    let mut stack: Vec<(String, Attrs)> = Vec::new();
    let mut pre = 0usize;
    let mut rest = html;
    let attrs_of = |stack: &[(String, Attrs)]| stack.last().map_or_else(Attrs::default, |s| s.1.clone());
    // a line break (`force`: even after another), without the space before it
    let newline = |out: &mut RichText, force: bool, a: &Attrs| {
        if out.text.ends_with(' ') {
            *out = out.slice(0, out.text.len() - 1);
        }
        if force || !out.text.is_empty() && !out.text.ends_with('\n') {
            out.push("\n", a);
        }
    };
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!') {
            // (a tag that is not closed runs to the end of the text)
            let (inside, after) = match rest.find('>') {
                Some(end) => (&rest[1..end], &rest[end + 1..]),
                None => (&rest[1..], ""),
            };
            rest = after;
            let closing = inside.starts_with('/');
            let body = inside.trim_start_matches('/');
            let name: String = body.chars().take_while(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
            if matches!(name.as_str(), "head" | "style" | "script" | "title") && !closing {
                // skip to the end of the element
                let close = format!("</{name}");
                rest = rest.to_ascii_lowercase().find(&close).map_or("", |k| &rest[k..]);
                if let Some(e) = rest.find('>') {
                    rest = &rest[e + 1..];
                }
                continue;
            }
            if name == "br" {
                newline(&mut out, true, &attrs_of(&stack));
                continue;
            }
            let block = BLOCKS.contains(&name.as_str());
            if block {
                newline(&mut out, false, &Attrs::default());
                if name == "pre" {
                    pre = if closing { pre.saturating_sub(1) } else { pre + 1 };
                }
            }
            if closing {
                if let Some(k) = stack.iter().rposition(|(t, _)| *t == name) {
                    stack.truncate(k);
                }
                continue;
            }
            if body.ends_with('/') {
                continue;
            }
            let mut a = attrs_of(&stack);
            match name.as_str() {
                "b" | "strong" => a.bold = true,
                "i" | "em" => a.italic = true,
                "u" | "ins" => a.underline = true,
                "a" => a.link = attr(body, "href").map(|h| unescape(h).into()),
                "font" => a.color = attr(body, "color").and_then(rf_core::value::parse_color).or(a.color),
                _ => {}
            }
            if let Some(c) = attr(body, "style").and_then(style_color) {
                a.color = Some(c);
            }
            if let Some(w) = attr(body, "style").and_then(|s| s.split(';').find_map(|d| d.split_once(':').filter(|(k, _)| k.trim() == "font-weight").map(|(_, v)| v.trim().to_string()))) {
                a.bold = w == "bold" || w.parse::<u32>().is_ok_and(|n| n >= 600);
            }
            stack.push((name, a));
            continue;
        }
        let c = if let Some(r) = rest.strip_prefix('&') {
            match entity(r) {
                Some((c, n)) => {
                    rest = &r[n..];
                    c
                }
                None => {
                    rest = r;
                    '&'
                }
            }
        } else {
            let c = rest.chars().next().unwrap();
            rest = &rest[c.len_utf8()..];
            c
        };
        let a = attrs_of(&stack);
        if pre == 0 && c.is_ascii_whitespace() {
            // a run of spaces is one space, none at the start of a line
            if !out.text.is_empty() && !out.text.ends_with([' ', '\n']) {
                out.push(" ", &a);
            }
            continue;
        }
        let mut buf = [0u8; 4];
        out.push(c.encode_utf8(&mut buf), &a);
    }
    // no line break or space at the end
    while out.text.ends_with(['\n', ' ']) {
        let n = out.text.len() - 1;
        out = out.slice(0, n);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, a: Attrs) -> RichText {
        let mut t = RichText::default();
        t.push(text, &a);
        t
    }

    #[test]
    fn html_goes_out_and_comes_back() {
        let bold = Attrs { bold: true, ..Attrs::default() };
        let mut t = run("plain ", Attrs::default());
        t.push_rich(&run("bold", bold.clone()));
        t.push_rich(&run(" <&>\nlink", Attrs { link: Some("https://x.org/?a=1&b=2".into()), color: Some(0xFF11_2233), ..Attrs::default() }));
        let html = to_html(&t);
        assert_eq!(html, "plain <b>bold</b><a href=\"https://x.org/?a=1&amp;b=2\"><span style=\"color: #112233\"> &lt;&amp;&gt;<br>link</span></a>");
        assert_eq!(from_html(&html), t);
    }

    #[test]
    fn html_from_other_apps() {
        // a browser's clipboard: a whole page with a fragment, blocks and spaces
        let html = "<html><head><style>p { color: red }</style></head><body><!--StartFragment--><p>One <strong>two</strong>\n  three</p><p><em>four</em><br>five&nbsp;&#x21;</p><div><font color=\"#00ff00\">green</font> <span style=\"font-weight: 700\">heavy</span></div><!--EndFragment--></body></html>";
        let t = from_html(html);
        assert_eq!(t.text, "One two three\nfour\nfive\u{a0}!\ngreen heavy");
        let at = |s: &str| t.attrs_at(t.text.find(s).unwrap() + 1);
        assert!(at("two").bold && !at("three").bold);
        assert!(at("four").italic);
        assert_eq!(at("green").color, Some(0xFF00_FF00));
        assert!(at("heavy").bold);
        // pre keeps its spaces and line breaks
        assert_eq!(from_html("<pre>a  b\nc</pre>").text, "a  b\nc");
    }
}
