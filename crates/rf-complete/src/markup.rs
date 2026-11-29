//! Markup: where a place is (a tag name, an attribute, a value, a
//! binding), and what can be typed there.

use crate::catalog::{Catalog, Group, Type};
use crate::live::Names;
use crate::{Completion, FONT_EXTS, Hover, IMAGE_EXTS, Item, ItemKind, Provider, asset_items, css, name_end};
use renderfi::Ui;

/// Where a place of a markup text is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Place {
    /// The name of an opening tag (after `<`); `start` is where the name starts.
    Tag { start: usize },
    /// The name of a closing tag (after `</`).
    Close { start: usize, lt: usize },
    /// An attribute name inside the tag of `tag`; `used` are the
    /// attributes the tag has already.
    Attr { tag: String, start: usize, used: Vec<String> },
    /// The value of attribute `attr` of `tag`; `start` is after the quote.
    Value { tag: String, attr: String, start: usize },
    /// A data path in `{...}`; `start` is after the brace.
    Binding { start: usize },
    /// CSS in a `<style>` block, from `start`.
    Style { start: usize },
    /// Text between tags, a comment.
    Text,
}

/// Bytes of tag and attribute names (`ui:card`, `on-click`, `x.y`).
fn is_tag_name(b: u8) -> bool {
    crate::is_name(b) || b == b':' || b == b'.'
}

fn tag_name_start(text: &str, offset: usize) -> usize {
    let b = text.as_bytes();
    let mut i = offset;
    while i > 0 && is_tag_name(b[i - 1]) {
        i -= 1;
    }
    i
}

pub(crate) fn place(text: &str, offset: usize) -> Place {
    let before = &text[..offset];
    let lt = before.rfind('<');
    let gt = before.rfind('>');
    let b = text.as_bytes();
    // the last `<` before the place that no `>` closes: inside a tag
    let inside = match (lt, gt) {
        (Some(l), Some(g)) if g > l => tag_open_at(text, l, offset),
        (Some(_), _) => true,
        (None, _) => false,
    };
    if !inside || lt.is_none() {
        // a <style> block that is still open: CSS
        if let Some(s) = before.rfind("<style")
            && !before[s..].contains("</style")
            && let Some(close) = before[s..].find('>')
        {
            return Place::Style { start: s + close + 1 };
        }
        // a binding in the text: `{name`
        let line = before.rfind('\n').map_or(0, |i| i + 1);
        if let Some(open) = before[line..].rfind('{').map(|i| line + i)
            && !before[open..].contains('}')
            && before[open + 1..].bytes().all(|c| crate::is_name(c) || c == b'.')
        {
            return Place::Binding { start: open + 1 };
        }
        return Place::Text;
    }
    let lt = lt.unwrap_or(0);
    let mut i = lt + 1;
    if before[i..].starts_with('!') || before[i..].starts_with('?') {
        return Place::Text;
    }
    if before[i..].starts_with('/') {
        return Place::Close { start: i + 1, lt };
    }
    let name_end = (i..offset).find(|&k| !is_tag_name(b[k])).unwrap_or(offset);
    if name_end == offset {
        return Place::Tag { start: i };
    }
    let tag = text[i..name_end].to_string();
    let mut used = Vec::new();
    i = name_end;
    loop {
        while i < offset && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= offset {
            return Place::Attr { tag, start: offset, used };
        }
        let attr_start = i;
        while i < offset && is_tag_name(b[i]) {
            i += 1;
        }
        if i >= offset {
            return Place::Attr { tag, start: attr_start, used };
        }
        let attr = text[attr_start..i].to_string();
        while i < offset && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= offset || b[i] != b'=' {
            if attr.is_empty() {
                i += 1; // a stray character
            } else {
                used.push(attr);
            }
            continue;
        }
        i += 1;
        while i < offset && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= offset {
            // `name=` with no quote yet
            return Place::Value { tag, attr, start: offset };
        }
        match b[i] {
            q @ (b'"' | b'\'') => match text[i + 1..offset].find(q as char) {
                Some(k) => i += k + 2,
                None => {
                    let start = i + 1;
                    return if text[start..offset].starts_with('{') { Place::Binding { start: start + 1 } } else { Place::Value { tag, attr, start } };
                }
            },
            b'{' => match text[i + 1..offset].find('}') {
                Some(k) => i += k + 2,
                None => return Place::Binding { start: i + 1 },
            },
            _ => {
                let start = i;
                while i < offset && !b[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i >= offset {
                    return Place::Value { tag, attr, start };
                }
            }
        }
        used.push(attr);
    }
}

/// Is the tag that starts at `lt` still open at `offset`? (A `>` inside a
/// quoted value does not close it.)
fn tag_open_at(text: &str, lt: usize, offset: usize) -> bool {
    let b = text.as_bytes();
    let mut quote = 0u8;
    for &c in &b[lt..offset] {
        match c {
            b'"' | b'\'' if quote == 0 => quote = c,
            c if c == quote => quote = 0,
            b'>' if quote == 0 => return false,
            _ => {}
        }
    }
    true
}

/// The elements that are open at `offset` (innermost last).
pub(crate) fn open_elements(text: &str, offset: usize) -> Vec<&str> {
    let b = text.as_bytes();
    let mut stack: Vec<&str> = Vec::new();
    let mut i = 0;
    while let Some(k) = text[i..offset].find('<') {
        let lt = i + k;
        i = lt + 1;
        if text[i..].starts_with("!--") {
            i = text[i..offset].find("-->").map_or(offset, |e| i + e + 3);
            continue;
        }
        let closing = text[i..].starts_with('/');
        let name_from = i + usize::from(closing);
        let name_to = (name_from..offset).find(|&j| !is_tag_name(b[j])).unwrap_or(offset);
        let name = &text[name_from..name_to];
        if name.is_empty() {
            continue;
        }
        // the end of the tag, past quoted values
        let (mut j, mut quote) = (name_to, 0u8);
        while j < offset && (quote != 0 || b[j] != b'>') {
            match b[j] {
                c @ (b'"' | b'\'') if quote == 0 => quote = c,
                c if c == quote => quote = 0,
                _ => {}
            }
            j += 1;
        }
        if j >= offset {
            break; // the tag the place is in
        }
        if closing {
            if let Some(at) = stack.iter().rposition(|n| *n == name) {
                stack.truncate(at);
            }
        } else if b[j - 1] != b'/' {
            stack.push(name);
        }
        i = j + 1;
    }
    stack
}

fn tag_item(t: &Type) -> Item {
    Item::new(&t.name, if t.group == Group::Component { ItemKind::Component } else { ItemKind::Tag }).detail(t.group.name()).doc(t.hover())
}

/// The kind of files an attribute names, by its name.
fn file_exts(attr: &str, tag: &str) -> Option<&'static [&'static str]> {
    match attr {
        "src" if tag == "include" => Some(&["rfml", "xml", "html"]),
        "src" | "icon" | "poster" | "image" | "background-image" | "mask-image" => Some(&IMAGE_EXTS),
        "href" => Some(&["css", "rfml"]),
        "font" | "font-file" => Some(&FONT_EXTS),
        _ => None,
    }
}

pub(crate) fn complete(p: &mut Provider, ui: &Ui, text: &str, offset: usize) -> Option<Completion> {
    let catalog = p.catalog(ui);
    let list = |items: Vec<Item>, start: usize| Some(Completion { items, start, end: offset });
    match place(text, offset) {
        Place::Text => None,
        Place::Style { start } => {
            let mut c = css::complete(p, ui, &text[start..], offset - start, css::Scope::Sheet)?;
            c.start += start;
            c.end += start;
            Some(c)
        }
        Place::Tag { start } => {
            let mut items: Vec<Item> = catalog.tags().map(tag_item).collect();
            // the closing tag of the open element, first in line
            if let Some(open) = open_elements(text, start.saturating_sub(1)).last() {
                items.insert(0, Item::new(format!("/{open}"), ItemKind::CloseTag).detail("close").insert(format!("/{open}>"), 0, false));
            }
            list(items, start)
        }
        Place::Close { start, lt } => {
            let open = open_elements(text, lt);
            list(open.iter().rev().enumerate().map(|(i, n)| Item::new(*n, ItemKind::CloseTag).detail(if i == 0 { "the open element" } else { "an outer element" }).insert(format!("{n}>"), 0, false)).collect(), start)
        }
        Place::Attr { tag, start, used } => {
            let mut items = Vec::new();
            if let Some(t) = catalog.type_named(&tag) {
                for a in t.props.iter().filter(|a| !used.contains(&a.name)) {
                    let kind = if a.event { ItemKind::Event } else { ItemKind::Attribute };
                    // a bool can stand alone: `<code-editor minimap>`
                    let item = Item::new(&a.name, kind).detail(a.kind).doc(a.hover());
                    items.push(if a.kind == "bool" { item } else { item.insert(format!("{}=\"\"", a.name), 1, true) });
                }
            }
            items.extend(css::property_items(&catalog, true).into_iter().filter(|i| !used.contains(&i.label)));
            list(items, start)
        }
        Place::Binding { start } => list(ui.data_paths().into_iter().map(|path| Item::new(path, ItemKind::Binding).detail("data")).collect(), start),
        Place::Value { tag, attr, start } => value(p, ui, &catalog, text, offset, &tag, &attr, start),
    }
}

#[allow(clippy::too_many_arguments)]
fn value(p: &mut Provider, ui: &Ui, catalog: &Catalog, text: &str, offset: usize, tag: &str, attr: &str, start: usize) -> Option<Completion> {
    let list = |items: Vec<Item>, start: usize| Some(Completion { items, start, end: offset });
    let typed = &text[start..offset];
    match attr {
        "style" => {
            let mut c = css::complete(p, ui, typed, typed.len(), css::Scope::Declarations)?;
            c.start += start;
            c.end += start;
            return Some(c);
        }
        "class" => {
            let mut names = p.sheet_names(ui).names.clone();
            names.merge(&Names::from_tree(ui));
            let word = typed.rfind(char::is_whitespace).map_or(start, |i| start + i + 1);
            return list(names.classes.into_iter().map(|c| Item::new(c, ItemKind::Class)).collect(), word);
        }
        _ => {}
    }
    if let Some(exts) = file_exts(attr, tag) {
        return list(asset_items(ui, exts), start);
    }
    let prop = catalog.attribute(tag, attr)?;
    if prop.event {
        let mut names: Vec<String> = Names::from_tree(ui).actions.into_iter().chain(p.actions.iter().cloned()).collect();
        names.sort();
        names.dedup();
        return list(names.into_iter().map(|a| Item::new(a, ItemKind::Action).detail("action")).collect(), start);
    }
    // a property with several values (`padding="4 8"`): the last word
    let word = if prop.takes_length() || prop.kind == "shorthand" { typed.rfind(char::is_whitespace).map_or(start, |i| start + i + 1) } else { start };
    if text[..offset].ends_with('#') || text[word..offset].starts_with('#') {
        return None;
    }
    list(css::value_items(p, ui, prop, &text[word..offset], false), word)
}

pub(crate) fn hover(p: &mut Provider, ui: &Ui, text: &str, offset: usize) -> Option<Hover> {
    let b = text.as_bytes();
    let mut start = tag_name_start(text, offset);
    let mut end = offset;
    while end < b.len() && is_tag_name(b[end]) {
        end += 1;
    }
    if start == end {
        return None;
    }
    let catalog = p.catalog(ui);
    match place(text, end) {
        Place::Tag { .. } | Place::Close { .. } => {
            let t = catalog.type_named(&text[start..end])?;
            Some(Hover { start, end, text: t.hover() })
        }
        Place::Attr { tag, .. } => {
            let prop = catalog.attribute(&tag, &text[start..end])?;
            Some(Hover { start, end, text: prop.hover() })
        }
        Place::Value { tag, attr, start: value_start } => {
            if attr == "style" {
                let h = css::hover(p, ui, &text[value_start..], offset - value_start, css::Scope::Declarations)?;
                return Some(Hover { start: h.start + value_start, end: h.end + value_start, text: h.text });
            }
            // a word of the value: the attribute it is a value of
            start = start.max(value_start);
            end = name_end(text, start).max(start);
            let prop = catalog.attribute(&tag, &attr)?;
            let word = &text[start..end];
            (prop.values.iter().any(|v| v == word) || prop.kind == "bool").then(|| Hover { start, end, text: format!("{word}: a value of {}", prop.hover()) })
        }
        Place::Style { start: s } => {
            let h = css::hover(p, ui, &text[s..], offset - s, css::Scope::Sheet)?;
            Some(Hover { start: h.start + s, end: h.end + s, text: h.text })
        }
        Place::Binding { .. } | Place::Text => None,
    }
}

/// The picture name in the `src="..."`, `icon="..."` or `url(...)` that
/// `offset` is in: its range.
pub(crate) fn image_source(text: &str, offset: usize) -> Option<(usize, usize)> {
    if let Some(r) = css::url_at(text, offset) {
        return Some(r);
    }
    let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[offset..].find('\n').map_or(text.len(), |i| offset + i);
    let line = &text[line_start..line_end];
    let base = line.as_ptr() as usize;
    crate::live::attributes(line).find_map(|(name, value)| {
        let from = line_start + (value.as_ptr() as usize - base);
        let hit = offset >= from && offset <= from + value.len();
        let names_picture = matches!(name, "src" | "icon" | "poster" | "image");
        (hit && names_picture && !value.is_empty() && !value.starts_with('{') && !value.ends_with(".rfml") && !value.ends_with(".css")).then_some((from, from + value.len()))
    })
}
