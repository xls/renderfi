//! Changes to language files (`key = text` lines, `#` comments) that keep
//! the rest of the file as it is: only the bytes of one value change, and
//! a new key gets a line of its own beside the keys like it. Comments,
//! blank lines, the order and the alignment of the `=` stay.

use crate::source::TextEdit;
use std::collections::HashMap;
use std::ops::Range;

/// One `key = text` line.
struct Line {
    /// Where the line ends (before its `\r\n` or `\n`).
    end: usize,
    key: Range<usize>,
    /// The bytes of the value (it may be empty).
    value: Range<usize>,
}

fn lines(text: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut start = 0;
    for raw in text.split_inclusive('\n') {
        let end = start + raw.trim_end_matches('\n').trim_end_matches('\r').len();
        let line = &text[start..end];
        let lead = line.len() - line.trim_start().len();
        if let Some(eq) = line.find('=').filter(|_| !line.trim_start().starts_with('#') && !line.trim().is_empty()) {
            let key_text = &line[lead..eq];
            let key = start + lead..start + lead + key_text.trim_end().len();
            let after = &line[eq + 1..];
            let v_start = start + eq + 1 + (after.len() - after.trim_start().len());
            let v_end = (start + line.trim_end().len()).max(v_start);
            out.push(Line { end, key, value: v_start..v_end });
        }
        start += raw.len();
    }
    out
}

/// A text as a language file writes it: one line, `\n` for a line break.
pub fn escape(value: &str) -> String {
    value.trim().replace("\r\n", "\n").replace('\n', "\\n")
}

/// The part of a key before its last dot (`menu` of `menu.file`).
fn prefix(key: &str) -> &str {
    key.rsplit_once('.').map_or("", |(p, _)| p)
}

/// The change that gives `key` the text `value` in a language file. A key
/// that is there keeps its line; only its value changes (the last line of
/// a key that comes twice: that one wins). A new key goes after the last
/// key with the same prefix (`menu.quit` after the `menu.*` lines), else
/// after the last key that shares its first part, else at the end, laid
/// out like the line before it.
pub fn set_value(text: &str, key: &str, value: &str) -> TextEdit {
    let value = escape(value);
    let all = lines(text);
    if let Some(l) = all.iter().rev().find(|l| &text[l.key.clone()] == key) {
        // `key =` with nothing after the `=`: a space before the new value
        let text = if l.value.is_empty() && text[..l.value.start].ends_with('=') { format!(" {value}") } else { value };
        return TextEdit { range: l.value.clone(), text };
    }
    let first = |k: &str| k.split('.').next().unwrap_or("").to_string();
    let near = all
        .iter()
        .rev()
        .find(|l| !prefix(key).is_empty() && prefix(&text[l.key.clone()]) == prefix(key))
        .or_else(|| all.iter().rev().find(|l| key.contains('.') && first(&text[l.key.clone()]) == first(key)));
    let model = near.or(all.last());
    // the line is laid out like its model: the `=` in the same column when the model pads its key
    let line = match model {
        Some(m) => {
            let between = &text[m.key.end..m.value.start];
            let eq = between.find('=').unwrap_or(0);
            let (pad, after) = (&between[..eq], &between[eq + 1..]);
            let after = if after.is_empty() { " " } else { after };
            let width = text[m.key.clone()].chars().count() + pad.chars().count();
            let pad = if pad.chars().count() > 1 { " ".repeat(width.saturating_sub(key.chars().count()).max(1)) } else { pad.to_string() };
            let indent = &text[text[..m.key.start].rfind('\n').map_or(0, |i| i + 1)..m.key.start];
            format!("{indent}{key}{pad}={after}{value}")
        }
        None => format!("{key} = {value}"),
    };
    // (a file with CRLF line ends gets one for the new line too)
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let at = near.map(|n| n.end).unwrap_or(text.len());
    match at {
        0 if text.is_empty() => TextEdit { range: 0..0, text: format!("{line}{nl}") },
        // after that line (a file without a last line break gets one)
        at if at == text.len() && !text.ends_with('\n') => TextEdit { range: at..at, text: format!("{nl}{line}{nl}") },
        at if at == text.len() => TextEdit { range: at..at, text: format!("{line}{nl}") },
        at => {
            let next = at + nl.len();
            TextEdit { range: next..next, text: format!("{line}{nl}") }
        }
    }
}

/// A language table as the text of a file: one line per key, sorted (for
/// a language the app gave in code, which has no file).
pub fn render(table: &HashMap<String, String>) -> String {
    let mut keys: Vec<&String> = table.keys().collect();
    keys.sort();
    keys.into_iter().map(|k| format!("{k} = {}\n", escape(&table[k]))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::apply;

    const FILE: &str = "# English (also the text written in the markup)\napp.title = renderfi Modeler\nmenu.file = File\nmenu.edit = Edit\n\n# tools\ntool.select   = Select\ntool.move     = Move\nstatus.selection = {name} selected · {verts} vertices\n";

    fn edit(text: &str, key: &str, value: &str) -> String {
        apply(text, vec![set_value(text, key, value)])
    }

    #[test]
    fn a_value_changes_alone() {
        assert_eq!(edit(FILE, "menu.file", "Datei"), FILE.replace("menu.file = File", "menu.file = Datei"));
        assert_eq!(edit(FILE, "tool.move", "Shift"), FILE.replace("tool.move     = Move", "tool.move     = Shift"));
        assert_eq!(edit(FILE, "status.selection", "{name}: {verts}"), FILE.replace("{name} selected · {verts} vertices", "{name}: {verts}"));
        assert_eq!(edit(FILE, "menu.edit", "two\nlines"), FILE.replace("menu.edit = Edit", "menu.edit = two\\nlines"));
        // CRLF files keep their line ends; a key with no value gets one
        let crlf = "a = 1\r\nb =\r\n";
        assert_eq!(edit(crlf, "a", "2"), "a = 2\r\nb =\r\n");
        assert_eq!(edit(crlf, "b", "x"), "a = 1\r\nb = x\r\n");
        assert_eq!(edit(crlf, "c", "3"), "a = 1\r\nb =\r\nc = 3\r\n");
        assert_eq!(edit("x.a = 1\r\ny = 2\r\n", "x.b", "3"), "x.a = 1\r\nx.b = 3\r\ny = 2\r\n");
    }

    #[test]
    fn a_new_key_goes_beside_its_kind() {
        assert_eq!(edit(FILE, "menu.view", "View"), FILE.replace("menu.edit = Edit\n", "menu.edit = Edit\nmenu.view = View\n"));
        // the `=` lines up with an aligned model
        assert_eq!(edit(FILE, "tool.scale", "Scale"), FILE.replace("tool.move     = Move\n", "tool.move     = Move\ntool.scale    = Scale\n"));
        // no key like it: at the end
        assert_eq!(edit(FILE, "panel.tools", "Tools"), format!("{FILE}panel.tools = Tools\n"));
        assert_eq!(edit("a = 1", "b", "2"), "a = 1\nb = 2\n");
        assert_eq!(edit("", "b", "2"), "b = 2\n");
        // the result reads back as the table it should be
        let t = renderfi::parse_language(&edit(&edit(FILE, "menu.view", "View"), "menu.file", "Datei"));
        assert_eq!((t["menu.view"].as_str(), t["menu.file"].as_str(), t["tool.move"].as_str()), ("View", "Datei", "Move"));
    }

    #[test]
    fn right_to_left_text_round_trips() {
        let ar = "# Arabic\nmenu.file = ملف\nmenu.edit = تحرير\n";
        let new = edit(ar, "menu.file", "ملف جديد");
        assert_eq!(new, ar.replace("= ملف\n", "= ملف جديد\n"));
        assert_eq!(renderfi::parse_language(&new)["menu.file"], "ملف جديد");
        let added = edit(ar, "menu.view", "عرض");
        assert_eq!(added, format!("{ar}menu.view = عرض\n"));
    }

    #[test]
    fn a_table_in_code_renders_sorted() {
        let t = renderfi::parse_language("b = 2\na = one\\ntwo");
        assert_eq!(render(&t), "a = one\\ntwo\nb = 2\n");
    }
}
