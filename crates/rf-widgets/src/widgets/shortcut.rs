//! Keyboard shortcuts of menu items.
//!
//! A `menu-item` with `shortcut="Ctrl+S"` shows that text in its menu and is
//! chosen by that key, whether its menu is open or not: it sends its
//! `on-click` action, the same as a click on it. So the shown shortcut and
//! what the key does always match. Shortcuts work while no text is being
//! edited and no popup is open. Disabled items are skipped.
//!
//! The text is `Mod+Mod+Key`: modifiers Ctrl, Shift, Alt, and Cmd/Super/Meta
//! (the logo key), in any order; the key is one character or a name (Enter,
//! Tab, Space, Backspace, Delete, Escape, Left, Right, Up, Down, Home, End,
//! PageUp, PageDown, F1..F24).
//!
//! An item can have more than one shortcut, separated by commas:
//! `shortcut="Ctrl+Shift+Z, Ctrl+Y"`. Any of them chooses it; the menu
//! shows the first. (`Ctrl+,` is the comma key.)

use super::Widgets;
use renderfi::{Key, Modifiers, NodeId, Ui, Value, atoms};

/// The shortcuts of a `shortcut` text, split at commas (a comma right
/// after `+` is the comma key).
pub fn split(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.trim().is_empty() {
            return None;
        }
        let bytes = rest.as_bytes();
        let cut = (1..bytes.len()).find(|&i| bytes[i] == b',' && bytes[i - 1] != b'+');
        let (one, next) = match cut {
            Some(i) => (&rest[..i], &rest[i + 1..]),
            None => (rest, ""),
        };
        rest = next;
        Some(one.trim())
    })
}

/// The text a menu shows for a `shortcut` text: the first shortcut.
pub fn shown(text: &str) -> &str {
    split(text).next().unwrap_or("")
}

/// Parse shortcut text. None when it names no key we know.
pub fn parse(text: &str) -> Option<(Key, Modifiers)> {
    let mut mods = Modifiers::default();
    let parts: Vec<&str> = text.split('+').map(str::trim).collect();
    // "Ctrl++" means Ctrl and the plus key
    let (mod_parts, key) = match parts.as_slice() {
        [rest @ .., "", ""] => (rest, "+"),
        [rest @ .., key] => (rest, *key),
        [] => return None,
    };
    for m in mod_parts {
        match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods.ctrl = true,
            "shift" => mods.shift = true,
            "alt" | "option" => mods.alt = true,
            "cmd" | "super" | "meta" | "logo" => mods.logo = true,
            _ => return None,
        }
    }
    let mut chars = key.chars();
    let key = match (chars.next(), chars.next()) {
        (Some(c), None) => Key::Char(c.to_ascii_lowercase()),
        _ => match key.to_ascii_lowercase().as_str() {
            "enter" | "return" => Key::Enter,
            "tab" => Key::Tab,
            "space" => Key::Char(' '),
            "backspace" => Key::Backspace,
            "delete" | "del" => Key::Delete,
            "escape" | "esc" => Key::Escape,
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            "insert" => Key::Insert,
            f if f.len() > 1 && f.starts_with('f') && f[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) => Key::F(f[1..].parse().unwrap()),
            _ => return None,
        },
    };
    Some((key, mods))
}

/// True if a pressed key with these modifiers is the shortcut.
fn matches(shortcut: &(Key, Modifiers), key: &Key, mods: Modifiers) -> bool {
    let (k, m) = shortcut;
    let same_key = match (k, key) {
        (Key::Char(a), Key::Char(b)) => *a == b.to_ascii_lowercase(),
        (a, b) => a == b,
    };
    same_key && m.ctrl == mods.ctrl && m.shift == mods.shift && m.alt == mods.alt && m.logo == mods.logo
}

impl Widgets {
    /// Choose the menu item whose shortcut is this key. True if one was found.
    pub(crate) fn shortcut(&mut self, ui: &mut Ui, key: &Key, mods: Modifiers) -> bool {
        let Some(root) = ui.context().root() else { return false };
        let found = self.find_shortcut(ui, root, key, mods);
        match found {
            Some(item) => {
                self.emit(ui, item, atoms::ON_CLICK, "click");
                true
            }
            None => false,
        }
    }

    fn find_shortcut(&self, ui: &Ui, root: NodeId, key: &Key, mods: Modifiers) -> Option<NodeId> {
        let ctx = ui.context();
        let mut stack = vec![root];
        while let Some(n) = stack.pop() {
            let node = ctx.node(n)?;
            // the edit menu shows the keys of the text fields: no app shortcuts
            if self.is_edit_menu(n) {
                continue;
            }
            if node.ty == self.n.menu_item
                && let Some(Value::String(text)) = ctx.get_set(n, self.n.shortcut)
                && split(text).any(|t| parse(t).is_some_and(|s| matches(&s, key, mods)))
                && !matches!(ctx.get_set(n, atoms::DISABLED), Some(Value::Bool(true)))
            {
                return Some(n);
            }
            stack.extend(node.children.iter().rev().copied());
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shortcuts() {
        let ctrl = Modifiers { ctrl: true, ..Default::default() };
        assert_eq!(parse("Ctrl+Q"), Some((Key::Char('q'), ctrl)));
        assert_eq!(parse("Shift+Ctrl+Z"), Some((Key::Char('z'), Modifiers { ctrl: true, shift: true, ..Default::default() })));
        assert_eq!(parse("X"), Some((Key::Char('x'), Modifiers::default())));
        assert_eq!(parse("Ctrl++"), Some((Key::Char('+'), ctrl)));
        assert_eq!(parse("Delete"), Some((Key::Delete, Modifiers::default())));
        assert_eq!(parse("Ctrl+F12"), Some((Key::F(12), ctrl)));
        assert_eq!(parse("F0"), None);
        assert_eq!(parse("Hyper+Q"), None);
        assert_eq!(parse("Ctrl+F12"), Some((Key::F(12), ctrl)));
        assert_eq!(parse("F25"), None);
        assert!(matches(&parse("Shift+Ctrl+Z").unwrap(), &Key::Char('Z'), Modifiers { ctrl: true, shift: true, ..Default::default() }));
        assert!(!matches(&parse("Ctrl+Z").unwrap(), &Key::Char('z'), Modifiers { ctrl: true, shift: true, ..Default::default() }));
        // several shortcuts; a comma after + is the comma key
        assert_eq!(split("Ctrl+Shift+Z, Ctrl+Y").collect::<Vec<_>>(), ["Ctrl+Shift+Z", "Ctrl+Y"]);
        assert_eq!(split("Ctrl+,, F1").collect::<Vec<_>>(), ["Ctrl+,", "F1"]);
        assert_eq!(parse("Ctrl+,"), Some((Key::Char(','), ctrl)));
        assert_eq!(shown("Ctrl+Shift+Z, Ctrl+Y"), "Ctrl+Shift+Z");
        assert_eq!(split("").count(), 0);
    }
}
