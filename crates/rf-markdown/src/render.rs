//! Blocks to renderfi nodes: a text node with spans for each run of
//! inline styles, boxes for block structure, inline image boxes.

use crate::block::{Align, Block};
use crate::highlight::Highlighter;
use crate::inline::{self, Inline};
use renderfi::{Error, NodeId, Ui};
use std::ops::Range;

/// The internal action of text with links: [`crate::Markdown::handle`] turns it into the app's.
pub const LINK_ACTION: &str = "md:link";

/// What building needs besides the UI.
pub(crate) struct Build<'a> {
    pub highlighter: &'a dyn Highlighter,
    /// Image names used by the new nodes (`src` of `md-image`), to load.
    pub images: Vec<String>,
    /// Image `src` to the name the image is loaded under.
    pub image_name: &'a dyn Fn(&str) -> String,
    /// Nodes made (for statistics).
    pub nodes: usize,
    tokens: Vec<(Range<usize>, &'static str)>,
}

impl<'a> Build<'a> {
    pub fn new(highlighter: &'a dyn Highlighter, image_name: &'a dyn Fn(&str) -> String) -> Build<'a> {
        Build { highlighter, images: Vec::new(), image_name, nodes: 0, tokens: Vec::new() }
    }

    fn add(&mut self, ui: &mut Ui, parent: Option<NodeId>, ty: &str, class: &str) -> Result<NodeId, Error> {
        let n = ui.add(parent, ty, "")?;
        if !class.is_empty() {
            ui.set(n, "class", class)?;
        }
        self.nodes += 1;
        Ok(n)
    }

    /// Make the nodes of a block under `parent` (None: unattached).
    pub fn block(&mut self, ui: &mut Ui, parent: Option<NodeId>, b: &Block, depth: usize) -> Result<NodeId, Error> {
        match b {
            Block::Heading { level, text } => {
                let n = self.add(ui, parent, "md-heading", &format!("h{level}"))?;
                ui.set(n, "level", *level as i64)?;
                self.inlines(ui, n, &inline::parse(text))?;
                Ok(n)
            }
            Block::Paragraph(text) => {
                let n = self.add(ui, parent, "md-p", "")?;
                self.inlines(ui, n, &inline::parse(text))?;
                Ok(n)
            }
            Block::Code { lang, text } => {
                let n = self.add(ui, parent, "md-code", "")?;
                if !lang.is_empty() {
                    ui.set(n, "label", format!("{lang} code"))?;
                }
                let t = self.add(ui, Some(n), "md-code-text", "")?;
                self.code(ui, t, lang, text.strip_suffix('\n').unwrap_or(text))?;
                Ok(n)
            }
            Block::Quote(inner) => {
                let n = self.add(ui, parent, "md-quote", "")?;
                self.add(ui, Some(n), "md-quote-bar", "")?;
                let body = self.add(ui, Some(n), "md-quote-body", "")?;
                for b in inner {
                    self.block(ui, Some(body), b, depth)?;
                }
                Ok(n)
            }
            Block::List { ordered, start, tight, items } => {
                let n = self.add(ui, parent, "md-list", if *tight { "" } else { "loose" })?;
                let bullets = ["•", "◦", "▪"];
                for (k, item) in items.iter().enumerate() {
                    let row = self.add(ui, Some(n), "md-item", "")?;
                    match item.task {
                        Some(done) => {
                            let t = self.add(ui, Some(row), "md-task", if done { "done" } else { "" })?;
                            ui.set(t, "checked", done)?;
                            if done {
                                let check = self.add(ui, Some(t), "svg", "")?;
                                ui.set(check, "src", "md-check")?;
                            }
                        }
                        None => {
                            let m = self.add(ui, Some(row), "md-marker", if *ordered { "number" } else { "" })?;
                            let text = if *ordered { format!("{}.", start + k as u64) } else { bullets[depth % bullets.len()].to_string() };
                            ui.set(m, "text", text)?;
                        }
                    }
                    let body = self.add(ui, Some(row), "md-item-body", "")?;
                    for b in &item.blocks {
                        self.block(ui, Some(body), b, depth + 1)?;
                    }
                }
                Ok(n)
            }
            Block::Table { align, head, rows } => {
                let n = self.add(ui, parent, "md-table", "")?;
                ui.set_style(n, &format!("grid-template-columns: repeat({}, auto)", align.len().max(1)))?;
                let mut cell = |this: &mut Self, text: &str, class: &str, a: Align| -> Result<(), Error> {
                    let c = this.add(ui, Some(n), "md-cell", class)?;
                    match a {
                        Align::Center => ui.set_style(c, "text-align: center")?,
                        Align::Right => ui.set_style(c, "text-align: end")?,
                        _ => {}
                    }
                    this.inlines(ui, c, &inline::parse(text))
                };
                for (k, h) in head.iter().enumerate() {
                    cell(self, h, "th", align[k])?;
                }
                for (r, row) in rows.iter().enumerate() {
                    for (k, c) in row.iter().enumerate() {
                        cell(self, c, if r % 2 == 1 { "odd" } else { "" }, align[k])?;
                    }
                }
                Ok(n)
            }
            Block::Rule => self.add(ui, parent, "md-hr", ""),
            Block::Math(tex) => self.math(ui, parent, tex, true),
        }
    }

    /// The content of a text node: plain text as its `text`, styled runs
    /// as `md-span` children, images as `md-image` boxes in the text.
    pub fn inlines(&mut self, ui: &mut Ui, text: NodeId, list: &[Inline]) -> Result<(), Error> {
        let mut runs: Vec<Run> = Vec::new();
        flatten(list, Style::default(), &mut runs);
        if runs.iter().all(|r| r.style == Style::default() && r.embed.is_none()) {
            let all: String = runs.iter().map(|r| r.text.as_str()).collect();
            ui.set(text, "text", all)?;
            return Ok(());
        }
        let mut links = false;
        for r in runs {
            match r.embed {
                Some(Embed::Image(src, alt)) => {
                    let img = self.add(ui, Some(text), "md-image", "")?;
                    let name = (self.image_name)(&src);
                    ui.set(img, "src", name.as_str())?;
                    ui.set(img, "label", alt)?;
                    self.images.push(name);
                    continue;
                }
                Some(Embed::Math(tex, display)) => {
                    self.math(ui, Some(text), &tex, display)?;
                    continue;
                }
                None => {}
            }
            let s = self.add(ui, Some(text), "md-span", &r.style.class())?;
            ui.set(s, "text", r.text)?;
            if let Some(href) = r.style.href {
                ui.set(s, "href", href)?;
                links = true;
            }
        }
        if links {
            ui.set(text, "on-click", LINK_ACTION)?;
        }
        Ok(())
    }

    /// A formula: a `math` node of rf-math. The type is registered with
    /// the first formula, so a document without math never loads the math
    /// font. Without the `math` feature the TeX source is shown as code.
    fn math(&mut self, ui: &mut Ui, parent: Option<NodeId>, tex: &str, display: bool) -> Result<NodeId, Error> {
        #[cfg(feature = "math")]
        {
            rf_math::register(ui)?;
            let n = self.add(ui, parent, "math", if display { "md-math block" } else { "md-math" })?;
            ui.set(n, "tex", tex)?;
            Ok(n)
        }
        #[cfg(not(feature = "math"))]
        {
            let n = self.add(ui, parent, if parent.is_some() { "md-span" } else { "md-p" }, "code")?;
            ui.set(n, "text", if display { format!("$${tex}$$") } else { format!("${tex}$") })?;
            Ok(n)
        }
    }

    /// A code block's text, with spans for the highlighter's tokens.
    fn code(&mut self, ui: &mut Ui, text: NodeId, lang: &str, code: &str) -> Result<(), Error> {
        self.tokens.clear();
        self.highlighter.highlight(lang, code, &mut self.tokens);
        if self.tokens.is_empty() {
            ui.set(text, "text", code)?;
            return Ok(());
        }
        let tokens = std::mem::take(&mut self.tokens);
        let mut at = 0;
        for (r, class) in &tokens {
            if r.start > at {
                let s = self.add(ui, Some(text), "md-span", "")?;
                ui.set(s, "text", &code[at..r.start])?;
            }
            let s = self.add(ui, Some(text), "md-span", &format!("tok-{class}"))?;
            ui.set(s, "text", &code[r.clone()])?;
            at = r.end;
        }
        if at < code.len() {
            let s = self.add(ui, Some(text), "md-span", "")?;
            ui.set(s, "text", &code[at..])?;
        }
        self.tokens = tokens;
        Ok(())
    }
}

/// The inline styles of a run of text.
#[derive(Clone, Debug, Default, PartialEq)]
struct Style {
    bold: bool,
    italic: bool,
    code: bool,
    strike: bool,
    href: Option<String>,
}

impl Style {
    fn class(&self) -> String {
        let mut c = Vec::new();
        for (on, name) in [(self.bold, "b"), (self.italic, "i"), (self.code, "code"), (self.strike, "del"), (self.href.is_some(), "link")] {
            if on {
                c.push(name);
            }
        }
        c.join(" ")
    }
}

/// What a run shows instead of text.
enum Embed {
    /// (src, alt)
    Image(String, String),
    /// (TeX, display style)
    Math(String, bool),
}

struct Run {
    text: String,
    style: Style,
    embed: Option<Embed>,
}

/// Inline tree to runs of one style each (neighbors with the same style merged).
fn flatten(list: &[Inline], style: Style, out: &mut Vec<Run>) {
    let push = |text: &str, style: &Style, out: &mut Vec<Run>| match out.last_mut() {
        Some(r) if r.embed.is_none() && r.style == *style => r.text.push_str(text),
        _ => out.push(Run { text: text.to_string(), style: style.clone(), embed: None }),
    };
    for i in list {
        match i {
            Inline::Text(t) => push(t, &style, out),
            Inline::Code(t) => push(t, &Style { code: true, ..style.clone() }, out),
            Inline::Emph(c) => flatten(c, Style { italic: true, ..style.clone() }, out),
            Inline::Strong(c) => flatten(c, Style { bold: true, ..style.clone() }, out),
            Inline::Strike(c) => flatten(c, Style { strike: true, ..style.clone() }, out),
            Inline::Link { href, children, .. } => flatten(children, Style { href: Some(href.clone()), ..style.clone() }, out),
            Inline::Image { src, alt, .. } => out.push(Run { text: String::new(), style: style.clone(), embed: Some(Embed::Image(src.clone(), alt.clone())) }),
            Inline::Math { tex, display } => out.push(Run { text: String::new(), style: style.clone(), embed: Some(Embed::Math(tex.clone(), *display)) }),
            Inline::Break => push("\n", &style, out),
            Inline::SoftBreak => push(" ", &style, out),
        }
    }
}
