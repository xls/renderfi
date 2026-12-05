//! CSS: where a place is (a selector, a property name, a value), and what
//! can be typed there.

use crate::catalog::{Catalog, Group, Prop};
use crate::live::Names;
use crate::{Completion, FONT_EXTS, Hover, IMAGE_EXTS, Item, ItemKind, Provider, asset_items, color, name_end, name_start};
use renderfi::Ui;

/// What the text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// A stylesheet: rules with declarations.
    Sheet,
    /// The value of a `style="..."` attribute: declarations only.
    Declarations,
}

/// Where a place of a CSS text is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Place {
    /// A selector (or the start of an at-rule): the text of the selector so far.
    Selector { start: usize },
    /// The name of a property; `start` is where the name starts.
    Property { start: usize },
    /// The value of property `name`; `start` is where the value starts.
    Value { name: String, start: usize },
    /// In a comment or a string.
    Nowhere,
}

/// The pseudo-classes the engine matches, with what they mean.
const PSEUDO_CLASSES: [(&str, &str); 49] = [
    ("hover", "The pointer is over the element."),
    ("active", "The element is being pressed."),
    ("focus", "The element has the keyboard focus."),
    ("focus-visible", "The element has the focus and the focus came from the keyboard."),
    ("focus-within", "The element or one inside it has the focus."),
    ("disabled", "The element is disabled."),
    ("enabled", "The element is not disabled."),
    ("checked", "A checkbox, radio or toggle that is on."),
    ("first-child", "The first child of its parent."),
    ("last-child", "The last child of its parent."),
    ("only-child", "The only child of its parent."),
    ("first-of-type", "The first child of its type."),
    ("last-of-type", "The last child of its type."),
    ("only-of-type", "The only child of its type."),
    ("nth-child()", "The children that the formula counts: 2, odd, even, 2n+1."),
    ("nth-last-child()", "Like nth-child, counted from the end."),
    ("nth-of-type()", "Like nth-child, among the children of the same type."),
    ("nth-last-of-type()", "Like nth-of-type, counted from the end."),
    ("not()", "Elements the selector in the brackets does not match."),
    ("is()", "Elements that match one of the selectors in the brackets."),
    ("where()", "Like is(), with no specificity."),
    ("has()", "Elements with something inside (or after) that the selector matches."),
    ("empty", "An element with no children and no text."),
    ("root", "The root element."),
    ("host", "In a component's scoped style: the component itself."),
    ("placeholder-shown", "An input that shows its placeholder."),
    ("read-only", "A field the user cannot change."),
    ("read-write", "A field the user can change."),
    ("valid", "A form field whose value is valid."),
    ("invalid", "A form field whose value is not valid."),
    ("user-invalid", "A field the user changed to a value that is not valid."),
    ("user-valid", "A field the user changed to a value that is valid."),
    ("required", "A form control that must be filled."),
    ("optional", "A form control that need not be filled."),
    ("indeterminate", "A checkbox in the mixed state, a progress with no value."),
    ("in-range", "A control whose value is between its min and max."),
    ("out-of-range", "A control whose value is below its min or above its max."),
    ("default", "The default button of a dialog, a box checked at first."),
    ("modal", "A modal dialog."),
    ("popover-open", "A popup, menu or tooltip that shows in the top layer."),
    ("glass-dark", "A small liquid glass over a dark backdrop (renderfi, not the web)."),
    ("fullscreen", "The element shown fullscreen (never yet)."),
    ("drop-target", "The element a drag is over that accepts the drop."),
    ("dragging", "The element that is being dragged."),
    ("loading", "An image that is still loading."),
    ("broken", "An image that could not be loaded."),
    ("dir()", "Elements whose text direction is ltr or rtl."),
    ("lang()", "Elements in a language."),
    ("target", "The element the current link points at."),
];

const PSEUDO_ELEMENTS: [(&str, &str); 9] = [
    ("part()", "A named part of a widget or component: slider::part(thumb)."),
    ("before", "A generated node before the content of the element."),
    ("after", "A generated node after the content of the element."),
    ("placeholder", "The placeholder text of an input."),
    ("selection", "The selected text."),
    ("marker", "The marker of a list item."),
    ("backdrop", "The backdrop under a modal dialog."),
    ("first-line", "The first line of the text."),
    ("first-letter", "The first letter of the text."),
];

const AT_RULES: [(&str, &str); 10] = [
    ("@media", "Rules for some screens: a width, dark mode, reduced motion."),
    ("@keyframes", "The steps of an animation."),
    ("@import", "Another stylesheet file."),
    ("@font-face", "A font from a file."),
    ("@property", "A custom property with a type, so it can animate."),
    ("@layer", "A cascade layer: later layers win over earlier ones."),
    ("@supports", "Rules for an engine that knows a property and value."),
    ("@container", "Rules by the size of a container element."),
    ("@scope", "Rules for the elements inside a part of the tree."),
    ("@starting-style", "The style an element starts a transition from when it appears."),
];

/// Functions for values, with the bytes the caret goes back after the insert.
const FUNCTIONS: [(&str, &str); 6] = [
    ("var()", "The value of a custom property, with a fallback."),
    ("calc()", "A sum of lengths and numbers: calc(100% - 20px)."),
    ("min()", "The smallest of its values."),
    ("max()", "The largest of its values."),
    ("clamp()", "A value kept between a least and a most: clamp(min, value, max)."),
    ("url()", "A file of the assets."),
];

const COLOR_FUNCTIONS: [(&str, &str); 6] = [
    ("rgb()", "Red, green and blue from 0 to 255, and an alpha after a slash."),
    ("hsl()", "Hue in degrees, saturation and lightness in percent."),
    ("hwb()", "Hue in degrees, whiteness and blackness in percent."),
    ("oklch()", "Lightness, chroma and hue in the OKLCH space."),
    ("color-mix()", "Two colors mixed: color-mix(in srgb, red 30%, blue)."),
    ("var()", "The value of a custom property, with a fallback."),
];

const GLOBAL_WORDS: [&str; 3] = ["inherit", "initial", "unset"];

/// Where `offset` is. `text` may start in the middle of a file.
pub(crate) fn place(text: &str, offset: usize, scope: Scope) -> Place {
    #[derive(Clone, Copy, PartialEq)]
    enum Block {
        /// Holds rules (`@media`).
        Rules,
        /// Holds declarations (a style rule).
        Decls,
    }
    let b = text.as_bytes();
    let mut stack: Vec<Block> = Vec::new();
    // the start of the selector, declaration or at-rule the place is in
    let mut seg = 0;
    let mut paren = 0i32;
    let mut i = 0;
    while i < offset {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'*') => match text[i + 2..].find("*/") {
                Some(k) if i + 2 + k + 2 <= offset => {
                    i += k + 4;
                    continue;
                }
                _ => return Place::Nowhere,
            },
            q @ (b'"' | b'\'') => {
                let mut j = i + 1;
                while j < b.len() && b[j] != q && b[j] != b'\n' {
                    j += if b[j] == b'\\' { 2 } else { 1 };
                }
                if j >= offset {
                    // in a string: only a url("...") is a place of its own
                    return if text[seg..i].trim_end().ends_with("url(") { value_place(text, seg, offset) } else { Place::Nowhere };
                }
                i = j + 1;
                continue;
            }
            b'(' => paren += 1,
            b')' => paren = (paren - 1).max(0),
            b'{' if paren == 0 => {
                let prelude = text[seg..i].trim_start();
                let rules = ["@media", "@supports", "@layer", "@container", "@scope", "@keyframes", "@starting-style"].iter().any(|a| prelude.starts_with(a));
                stack.push(if rules && !(prelude.starts_with("@starting-style") && stack.last() == Some(&Block::Decls)) { Block::Rules } else { Block::Decls });
                seg = i + 1;
            }
            b'}' if paren == 0 => {
                stack.pop();
                seg = i + 1;
            }
            b';' if paren == 0 => seg = i + 1,
            _ => {}
        }
        i += 1;
    }
    let in_decls = scope == Scope::Declarations || stack.last() == Some(&Block::Decls);
    if !in_decls {
        return Place::Selector { start: seg };
    }
    value_place(text, seg, offset)
}

/// A place inside a declaration that starts at `seg`: its name or its value.
fn value_place(text: &str, seg: usize, offset: usize) -> Place {
    let decl = &text[seg..offset];
    // (a colon inside brackets is not the one after the name)
    let mut depth = 0;
    let colon = decl.bytes().position(|c| {
        match c {
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        c == b':' && depth == 0
    });
    match colon {
        Some(c) => {
            let name = decl[..c].trim();
            // `a:hover {` inside a rule is a nested rule's selector
            if name.contains(['.', '#', '&', '>', ' ', '[']) {
                return Place::Selector { start: seg };
            }
            Place::Value { name: name.to_ascii_lowercase(), start: seg + c + 1 }
        }
        None => Place::Property { start: seg + (decl.len() - decl.trim_start().len()) },
    }
}

fn prop_item(p: &Prop, in_markup: bool) -> Item {
    let insert = if in_markup { format!("{}=\"\"", p.name) } else { format!("{}: ", p.name) };
    Item::new(&p.name, ItemKind::Property).detail(p.kind).doc(p.hover()).insert(insert, usize::from(in_markup), true)
}

/// The CSS properties as items (for a sheet, or as attributes of an element).
pub(crate) fn property_items(catalog: &Catalog, in_markup: bool) -> Vec<Item> {
    catalog.css.iter().map(|p| prop_item(p, in_markup)).collect()
}

fn var_items(p: &mut Provider, ui: &Ui, wrap: bool) -> Vec<Item> {
    p.sheet_names(ui)
        .vars
        .iter()
        .map(|v| {
            let mut item = Item::new(&v.name, ItemKind::Variable).detail(&v.value).doc(format!("{}: {}\n\nA custom property of the stylesheet \"{}\".", v.name, v.value, v.sheet));
            item.color = v.color;
            if wrap {
                item.insert = Some(format!("var({})", v.name));
            }
            item
        })
        .collect()
}

fn picker_item() -> Item {
    Item::new("Pick a color...", ItemKind::Picker).detail("color picker").doc("Puts a color in and opens the color picker on it.").insert("#808080", 0, false)
}

fn color_items(items: &mut Vec<Item>) {
    for (name, text) in COLOR_FUNCTIONS {
        if !items.iter().any(|i| i.label == name) {
            items.push(Item::new(name, ItemKind::Function).doc(text).insert(name, 1, name == "var()"));
        }
    }
    for (name, rgb) in std::iter::once(&("transparent", 0u32)).chain(renderfi::named_colors()) {
        let argb = if *name == "transparent" { 0 } else { 0xFF00_0000 | rgb };
        let mut item = Item::new(*name, ItemKind::Color).detail(color::format(argb, color::Notation::Hex { upper: false, short: false }));
        item.color = Some(argb);
        items.push(item);
    }
}

/// The values a property (or an attribute of its kind) takes. `typed` is
/// the word being typed.
pub(crate) fn value_items(p: &mut Provider, ui: &Ui, prop: &Prop, typed: &str, in_css: bool) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    // a number: the units
    if !typed.is_empty() && typed.bytes().all(|c| c.is_ascii_digit() || c == b'.' || c == b'-') && typed.bytes().any(|c| c.is_ascii_digit()) {
        let time = prop.name.contains("duration") || prop.name.contains("delay") || prop.name.starts_with("transition") || prop.name.starts_with("animation");
        if time || prop.takes_length() || prop.kind == "shorthand" || prop.kind == "string" {
            let units: &[(&str, &str)] = if time {
                &[("s", "seconds"), ("ms", "milliseconds")]
            } else {
                &[("px", "pixels"), ("%", "percent of the parent"), ("em", "the font size"), ("rem", "the root font size"), ("vw", "percent of the window width"), ("vh", "percent of the window height"), ("fr", "a share of the free room of a grid"), ("deg", "degrees")]
            };
            items.extend(units.iter().map(|(u, what)| Item::new(format!("{typed}{u}"), ItemKind::Unit).detail(*what)));
        }
        return items;
    }
    let doc = prop.hover();
    match prop.kind {
        "bool" => items.extend(["true", "false"].map(|w| Item::new(w, ItemKind::Value).doc(&doc))),
        _ => items.extend(prop.values.iter().map(|w| Item::new(w, ItemKind::Value).detail(if *w == prop.default { "default" } else { "" }).doc(&doc))),
    }
    if prop.takes_length() && !items.iter().any(|i| i.label == "auto") && prop.default == "auto" {
        items.push(Item::new("auto", ItemKind::Value).detail("default").doc(&doc));
    }
    if prop.takes_color() {
        items.push(picker_item());
        let mut vars = var_items(p, ui, true);
        vars.retain(|v| v.color.is_some());
        items.extend(vars);
        color_items(&mut items);
    } else if in_css {
        items.extend(var_items(p, ui, true));
    }
    if in_css {
        for (name, text) in FUNCTIONS {
            let fits = match name {
                "url()" => prop.name.contains("image") || prop.name == "background" || prop.name == "src" || prop.name == "cursor",
                "var()" => true,
                _ => prop.takes_length() || prop.kind == "float" || prop.kind == "shorthand",
            };
            if fits && !items.iter().any(|i| i.label == name) {
                items.push(Item::new(name, ItemKind::Function).doc(text).insert(name, 1, matches!(name, "var()" | "url()")));
            }
        }
        items.extend(GLOBAL_WORDS.map(|w| Item::new(w, ItemKind::Value).detail("any property")));
    }
    items
}

/// The innermost function call that is open at the end of `value`: its
/// name and where its arguments start.
fn open_call(value: &str) -> Option<(&str, usize)> {
    let b = value.as_bytes();
    let mut opens: Vec<usize> = Vec::new();
    for (i, &c) in b.iter().enumerate() {
        match c {
            b'(' => opens.push(i),
            b')' => {
                opens.pop();
            }
            _ => {}
        }
    }
    let open = *opens.last()?;
    Some((&value[name_start(value, open)..open], open + 1))
}

pub(crate) fn complete(p: &mut Provider, ui: &Ui, text: &str, offset: usize, scope: Scope) -> Option<Completion> {
    let catalog = p.catalog(ui);
    let list = |items: Vec<Item>, start: usize| Some(Completion { items, start, end: offset });
    match place(text, offset, scope) {
        Place::Nowhere => None,
        Place::Property { start } => {
            let word = name_start(text, offset).max(start);
            let mut items = property_items(&catalog, false);
            if text[word..offset].starts_with("--") {
                items = var_items(p, ui, false);
                for i in &mut items {
                    i.insert = Some(format!("{}: ", i.label));
                }
            }
            list(items, word)
        }
        Place::Value { name, start } => {
            let value = &text[start..offset];
            let word = name_start(text, offset).max(start);
            if let Some((func, args)) = open_call(value) {
                let arg_start = start + args;
                match func.to_ascii_lowercase().as_str() {
                    "var" => return list(var_items(p, ui, false), word.max(arg_start)),
                    "url" => {
                        // the path so far, without its quote
                        let from = arg_start + usize::from(text[arg_start..offset].starts_with(['"', '\'']));
                        let exts: &[&str] = if name == "src" { &FONT_EXTS } else { &IMAGE_EXTS };
                        return list(asset_items(ui, exts), from);
                    }
                    "rgb" | "rgba" | "hsl" | "hsla" | "hwb" | "oklch" | "oklab" => return None,
                    _ => {}
                }
            }
            let any;
            let prop = match catalog.css_prop(&name) {
                Some(prop) => prop,
                None if name.starts_with("--") => {
                    // a custom property takes anything: offer colors and variables
                    any = Prop { name, kind: "color", values: Vec::new(), default: String::new(), doc: "A custom property: any value.".into(), category: String::new(), event: false, color: true, length: true };
                    &any
                }
                None => return None,
            };
            // a hex color being typed is left alone
            if text[..word].ends_with('#') {
                return None;
            }
            list(value_items(p, ui, prop, &text[word..offset], true), word)
        }
        Place::Selector { start } => selector(p, ui, &catalog, text, start, offset),
    }
}

/// The live names for selectors: of the stylesheets, the running tree and
/// the markup the app gave.
fn selector_names(p: &mut Provider, ui: &Ui) -> Names {
    let mut names = p.sheet_names(ui).names.clone();
    names.merge(&Names::from_tree(ui));
    names.merge(&p.markup);
    names
}

fn selector(p: &mut Provider, ui: &Ui, catalog: &Catalog, text: &str, start: usize, offset: usize) -> Option<Completion> {
    let b = text.as_bytes();
    let word = name_start(text, offset).max(start);
    let before = &text[start..word];
    let list = |items: Vec<Item>, start: usize| Some(Completion { items, start, end: offset });
    // at-rules: the `@` is there, the name goes in
    if before.trim_start() == "@" {
        return list(AT_RULES.iter().map(|(n, d)| Item::new(*n, ItemKind::Keyword).doc(*d).insert(format!("{} ", &n[1..]), 0, false)).collect(), word);
    }
    if before.trim_start().starts_with('@') {
        return None;
    }
    // `widget::part(` : the parts of the widget
    if let Some(open) = before.strip_suffix('(')
        && let Some(owner) = open.strip_suffix("::part")
    {
        // the type of the last compound (a state can stand between: `checkbox:checked::part(`)
        let tag = owner.rsplit([' ', '>', '+', '~', ',']).next().unwrap_or("").split([':', '.', '#', '[']).next().unwrap_or("");
        let names = selector_names(p, ui);
        let mut parts: Vec<String> = catalog.parts_of(tag).into_iter().map(str::to_string).collect();
        parts.extend(names.parts.get(tag).into_iter().flatten().cloned());
        parts.sort();
        parts.dedup();
        return list(parts.into_iter().map(|n| Item::new(n, ItemKind::Part).detail(format!("part of {tag}"))).collect(), word);
    }
    match (word > start).then(|| b[word - 1]) {
        Some(b'.') => list(selector_names(p, ui).classes.into_iter().map(|c| Item::new(c, ItemKind::Class)).collect(), word),
        Some(b'#') => list(selector_names(p, ui).ids.into_iter().map(|c| Item::new(c, ItemKind::Id)).collect(), word),
        Some(b':') if word >= start + 2 && b[word - 2] == b':' => list(PSEUDO_ELEMENTS.iter().map(|(n, d)| pseudo(n, d, ItemKind::Part)).collect(), word),
        Some(b':') => list(PSEUDO_CLASSES.iter().map(|(n, d)| pseudo(n, d, ItemKind::PseudoClass)).collect(), word),
        Some(b'(' | b'[' | b'=' | b'"' | b'\'') => None,
        _ => {
            let mut items: Vec<Item> = catalog
                .types
                .iter()
                .filter(|t| t.name != "node")
                .map(|t| Item::new(&t.name, if t.group == Group::Component { ItemKind::Component } else { ItemKind::Tag }).detail(t.group.name()).doc(t.hover()))
                .collect();
            if before.trim().is_empty() {
                items.extend(AT_RULES.iter().map(|(n, d)| Item::new(*n, ItemKind::Keyword).doc(*d).insert(format!("{n} "), 0, false)));
            }
            list(items, word)
        }
    }
}

/// A pseudo-class or pseudo-element: one with brackets puts the caret inside.
fn pseudo(name: &str, doc: &str, kind: ItemKind) -> Item {
    let call = name.ends_with("()");
    Item::new(name, kind).doc(doc).insert(name, usize::from(call), name == "part()")
}

pub(crate) fn hover(p: &mut Provider, ui: &Ui, text: &str, offset: usize, scope: Scope) -> Option<Hover> {
    let (start, end) = (name_start(text, offset), name_end(text, offset));
    if start == end {
        return None;
    }
    let word = &text[start..end];
    let catalog = p.catalog(ui);
    let hover = |t: String| Some(Hover { start, end, text: t });
    if word.starts_with("--") {
        let names = p.sheet_names(ui);
        let v = names.vars.iter().find(|v| v.name == word)?;
        return hover(format!("{}: {}\n\nA custom property of the stylesheet \"{}\".", v.name, v.value, v.sheet));
    }
    match place(text, end, scope) {
        Place::Property { .. } => hover(catalog.css_prop(&word.to_ascii_lowercase())?.hover()),
        // the name of a declaration whose colon comes after the word
        Place::Value { name, start: value_start } if end <= value_start => hover(catalog.css_prop(&name)?.hover()),
        Place::Value { name, .. } => {
            let prop = catalog.css_prop(&name)?;
            prop.values.iter().any(|v| v == word).then(|| Hover { start, end, text: format!("{word}: a value of {}\n{}", prop.name, prop.doc) })
        }
        Place::Selector { .. } => {
            let b = text.as_bytes();
            match (start > 0).then(|| b[start - 1]) {
                Some(b':') => {
                    let table: &[(&str, &str)] = if start >= 2 && b[start - 2] == b':' { &PSEUDO_ELEMENTS } else { &PSEUDO_CLASSES };
                    let (n, d) = table.iter().find(|(n, _)| n.trim_end_matches("()") == word)?;
                    hover(format!(":{n}\n{d}"))
                }
                Some(b'.' | b'#' | b'@') => None,
                _ => hover(catalog.type_named(word)?.hover()),
            }
        }
        Place::Nowhere => None,
    }
}

/// The path inside the `url(...)` that `offset` is in: its range.
pub(crate) fn url_at(text: &str, offset: usize) -> Option<(usize, usize)> {
    let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[offset..].find('\n').map_or(text.len(), |i| offset + i);
    let line = &text[line_start..line_end];
    let at = offset - line_start;
    let mut from = 0;
    while let Some(k) = line[from..].find("url(") {
        let open = from + k + 4;
        let close = line[open..].find(')').map_or(line.len(), |c| open + c);
        if at >= from + k && at <= close {
            let inner = &line[open..close];
            let path = inner.trim().trim_matches(['"', '\'']);
            let lead = inner.find(path).unwrap_or(0);
            return (!path.is_empty() && !path.starts_with("data:")).then_some((line_start + open + lead, line_start + open + lead + path.len()));
        }
        from = close.max(open);
    }
    None
}
