//! rf-complete: code completion ("intellisense") for RFML markup and CSS,
//! read from a live UI.
//!
//! A [`Provider`] answers questions about a text and a place in it:
//!
//! - [`Provider::complete`]: what can be typed here. In markup: tag names
//!   after `<`, attributes inside a tag, attribute values (the words of an
//!   enum, `true` and `false`, colors, asset paths, action names), closing
//!   tags and binding names in `{...}`. In CSS: properties, values (the
//!   words of the property, units, functions, colors, `var()` names) and
//!   selectors (types, classes, ids, pseudo-classes, `::part()` names).
//! - [`Provider::hover`]: the doc of the tag, attribute, property or
//!   variable at a place.
//! - [`Provider::scanner`]: finds the color values and the numbers of a
//!   line, for color squares and for numbers that a drag changes.
//! - [`Provider::image_at`]: a preview of the picture that a `src="..."`
//!   or `url(...)` names, loaded the way the app loads it.
//!
//! Nothing is a fixed list: the element types, their properties and the
//! CSS properties come from the type registry of the UI (so a widget that
//! a plugin registers at run time completes like a built-in one), the
//! variables, classes and parts from the loaded stylesheets, the action
//! names and data paths from the running tree, the files from the asset
//! source. The [`Catalog`] of the registry is made once per registry; a
//! request costs the items of its own list.
//!
//! ```
//! use rf_complete::{Language, Provider};
//! let ui = renderfi::Ui::new();
//! let mut provider = Provider::new();
//! let text = "<box flex-direction=\"";
//! let list = provider.complete(&ui, Language::Markup, text, text.len()).unwrap();
//! assert!(list.items.iter().any(|i| i.label == "column"));
//! ```
//!
//! With the `editor` feature, [`Assist`] connects a provider to
//! `code-editor` widgets (rf-widgets): the completion list, the hover
//! tooltip, the color squares with the color picker, and image previews.
//! `rf-lsp` serves the same provider to other editors.

pub mod catalog;
pub mod color;
mod css;
#[cfg(feature = "editor")]
mod editor;
mod live;
mod markup;
pub mod preview;
pub mod scan;

pub use catalog::{Catalog, Group, Prop, Type};
#[cfg(feature = "editor")]
pub use editor::{Assist, script_request};
pub use live::Var;
pub use preview::ImagePreview;
pub use scan::{Scanner, Span, SpanKind};

use renderfi::Ui;
use std::sync::Arc;

/// The language of a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Language {
    /// RFML markup (also HTML-like markup with `<style>` blocks).
    Markup,
    Css,
}

impl Language {
    /// From a language name or a file extension: `rfml`, `xml`, `html`,
    /// `css`.
    pub fn from_name(name: &str) -> Option<Language> {
        match name.trim_start_matches('.').to_ascii_lowercase().as_str() {
            "rfml" | "xml" | "html" | "htm" | "markup" | "svg" => Some(Language::Markup),
            "css" => Some(Language::Css),
            _ => None,
        }
    }
}

/// What a completion item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    /// An element type.
    Tag,
    /// A markup component.
    Component,
    /// The closing tag of the open element.
    CloseTag,
    Attribute,
    /// An event handler attribute (`on-click`).
    Event,
    /// A word of an enum, `true`, `false`.
    Value,
    /// A CSS property.
    Property,
    /// A custom property (`--accent`).
    Variable,
    /// A color.
    Color,
    /// "Pick a color": puts a color in and opens the color picker on it.
    Picker,
    /// A number with its unit (`12px`).
    Unit,
    /// A CSS function (`calc()`, `var()`).
    Function,
    Class,
    Id,
    PseudoClass,
    /// A `::part()` name or a pseudo-element.
    Part,
    /// An at-rule (`@media`).
    Keyword,
    /// An asset file.
    File,
    /// A data path for `{...}`.
    Binding,
    /// An action name.
    Action,
}

/// One entry of a completion list.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub label: String,
    pub kind: ItemKind,
    /// A few words shown after the label: the kind of a property, the
    /// value of a variable.
    pub detail: String,
    /// What it is, from the registry.
    pub doc: String,
    /// The text that goes in (None: the label).
    pub insert: Option<String>,
    /// Bytes before the end of the inserted text where the caret goes
    /// (1 for `name=""`).
    pub caret_back: usize,
    /// Ask for a list again after the item went in (an attribute then
    /// shows its values, a property too).
    pub again: bool,
    /// The color of a color item (0xAARRGGBB).
    pub color: Option<u32>,
}

impl Item {
    pub fn new(label: impl Into<String>, kind: ItemKind) -> Item {
        Item { label: label.into(), kind, detail: String::new(), doc: String::new(), insert: None, caret_back: 0, again: false, color: None }
    }

    pub(crate) fn detail(mut self, detail: impl Into<String>) -> Item {
        self.detail = detail.into();
        self
    }

    pub(crate) fn doc(mut self, doc: impl Into<String>) -> Item {
        self.doc = doc.into();
        self
    }

    pub(crate) fn insert(mut self, text: impl Into<String>, caret_back: usize, again: bool) -> Item {
        self.insert = Some(text.into());
        self.caret_back = caret_back;
        self.again = again;
        self
    }

    /// The text that goes in.
    pub fn text(&self) -> &str {
        self.insert.as_deref().unwrap_or(&self.label)
    }
}

/// A completion list: the items, and the range of the text they replace
/// (`start..end`; `end` is the place asked about).
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub items: Vec<Item>,
    pub start: usize,
    pub end: usize,
}

impl Completion {
    pub fn labels(&self) -> Vec<&str> {
        self.items.iter().map(|i| i.label.as_str()).collect()
    }

    pub fn item(&self, label: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.label == label)
    }
}

/// The doc of what is at a place: the range it is about and the text.
#[derive(Clone, Debug, PartialEq)]
pub struct Hover {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// Answers completion and hover requests from the registry, the
/// stylesheets, the tree and the assets of a UI. Keep one per UI.
#[derive(Default)]
pub struct Provider {
    catalog: Option<Arc<Catalog>>,
    /// How often the catalog was made.
    builds: u64,
    /// The stylesheets the variables were read from, and the variables.
    sheets: Vec<usize>,
    sheet_names: Arc<live::SheetNames>,
    /// Classes and ids of a markup text ([`Provider::set_markup`]).
    markup: live::Names,
    /// Action names the app gave ([`Provider::set_actions`]).
    actions: Vec<String>,
}

impl Provider {
    pub fn new() -> Provider {
        Provider::default()
    }

    /// The catalog of the registry of `ui`: made at the first call and
    /// again after a type was registered.
    pub fn catalog(&mut self, ui: &Ui) -> Arc<Catalog> {
        match &self.catalog {
            Some(c) if c.is_current(ui) => c.clone(),
            _ => {
                let c = Arc::new(Catalog::build(ui));
                self.builds += 1;
                self.catalog = Some(c.clone());
                c
            }
        }
    }

    /// How often the catalog was made (once per registry).
    pub fn catalog_builds(&self) -> u64 {
        self.builds
    }

    /// The markup that a CSS text is for: its classes and ids complete in
    /// selectors (with those of the running tree and the stylesheets).
    pub fn set_markup(&mut self, markup: &str) {
        self.markup = live::Names::from_markup(markup);
    }

    /// Action names of the app, for the values of `on-*` attributes (with
    /// those the running tree uses).
    pub fn set_actions(&mut self, names: impl IntoIterator<Item = impl Into<String>>) {
        self.actions = names.into_iter().map(Into::into).collect();
    }

    /// What the loaded stylesheets name: custom properties, classes, ids
    /// and parts. Read again only when a stylesheet changed.
    pub(crate) fn sheet_names(&mut self, ui: &Ui) -> Arc<live::SheetNames> {
        let key: Vec<usize> = ui.stylesheets().map(|(_, s)| Arc::as_ptr(s) as usize).collect();
        if key != self.sheets {
            self.sheet_names = Arc::new(live::SheetNames::read(ui));
            self.sheets = key;
        }
        self.sheet_names.clone()
    }

    /// The custom properties (`--name`) of the loaded stylesheets, by name,
    /// with their values in effect at the root.
    pub fn variables(&mut self, ui: &Ui) -> Vec<Var> {
        self.sheet_names(ui).vars.clone()
    }

    /// What can be typed at `offset` of `text`. None: nothing to offer.
    /// `text` can be a part of a file that ends at or after `offset`: the
    /// answer's range is in it.
    pub fn complete(&mut self, ui: &Ui, language: Language, text: &str, offset: usize) -> Option<Completion> {
        let offset = floor(text, offset);
        let list = match language {
            Language::Markup => markup::complete(self, ui, text, offset),
            Language::Css => css::complete(self, ui, text, offset, css::Scope::Sheet),
        }?;
        (!list.items.is_empty()).then_some(list)
    }

    /// The doc of what is at `offset` of `text`.
    pub fn hover(&mut self, ui: &Ui, language: Language, text: &str, offset: usize) -> Option<Hover> {
        let offset = floor(text, offset);
        match language {
            Language::Markup => markup::hover(self, ui, text, offset),
            Language::Css => css::hover(self, ui, text, offset, css::Scope::Sheet),
        }
    }

    /// The scanner for the lines of a text in `language`: it finds color
    /// values and numbers. It is a snapshot: make a new one when the
    /// stylesheets changed (the colors of `var()` values) or a type was
    /// registered.
    pub fn scanner(&mut self, ui: &Ui, language: Language) -> Scanner {
        let catalog = self.catalog(ui);
        let names = self.sheet_names(ui);
        Scanner::new(language, &catalog, &names.vars)
    }

    /// The picture that the `src="..."`, `icon="..."` or `url(...)` at
    /// `offset` names: the range of the name and the preview. Loads the
    /// picture through the UI, as the app does. None: no picture is named there.
    pub fn image_at(&mut self, ui: &mut Ui, language: Language, text: &str, offset: usize) -> Option<(usize, usize, ImagePreview)> {
        let offset = floor(text, offset);
        let (start, end) = match language {
            Language::Markup => markup::image_source(text, offset),
            Language::Css => css::url_at(text, offset),
        }?;
        Some((start, end, preview::image_preview(ui, &text[start..end])))
    }
}

/// `offset` moved down to a character boundary of `text`.
pub(crate) fn floor(text: &str, offset: usize) -> usize {
    let mut o = offset.min(text.len());
    while !text.is_char_boundary(o) {
        o -= 1;
    }
    o
}

/// Bytes that are part of a CSS or markup name.
pub(crate) fn is_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b >= 0x80
}

/// The start of the name that ends at `offset`.
pub(crate) fn name_start(text: &str, offset: usize) -> usize {
    let b = text.as_bytes();
    let mut i = offset;
    while i > 0 && is_name(b[i - 1]) {
        i -= 1;
    }
    i
}

/// The end of the name that starts at or before `offset`.
pub(crate) fn name_end(text: &str, offset: usize) -> usize {
    let b = text.as_bytes();
    let mut i = offset;
    while i < b.len() && is_name(b[i]) {
        i += 1;
    }
    i
}

/// Asset files with one of the extensions `exts` (all files when empty).
pub(crate) fn asset_items(ui: &Ui, exts: &[&str]) -> Vec<Item> {
    const MOST: usize = 2000;
    ui.asset_list("")
        .into_iter()
        .filter(|p| exts.is_empty() || p.rsplit_once('.').is_some_and(|(_, e)| exts.contains(&e.to_ascii_lowercase().as_str())))
        .take(MOST)
        .map(|p| {
            let ext = p.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
            Item::new(p, ItemKind::File).detail(ext)
        })
        .collect()
}

pub(crate) const IMAGE_EXTS: [&str; 14] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "qoi", "tga", "tif", "tiff", "ico", "dds", "hdr"];
pub(crate) const FONT_EXTS: [&str; 4] = ["ttf", "otf", "ttc", "woff2"];
