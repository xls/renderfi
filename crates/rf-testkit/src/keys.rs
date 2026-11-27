//! Key names: `"Ctrl+Shift+Z"`, `"Enter"`, `"F2"`, `"a"`.

use renderfi::{Key, Modifiers, PointerButton};

/// Parse a key with modifiers, like `"Ctrl+S"`, `"Shift+Tab"`, `"Escape"`
/// or `"a"`. Names: Enter, Tab, Backspace, Delete, Escape (Esc), Left,
/// Right, Up, Down, Home, End, PageUp, PageDown, Space, F1 to F24, or one
/// character. Modifiers: Ctrl, Shift, Alt, Logo (Meta, Super, Cmd).
pub fn parse(combo: &str) -> Result<(Key, Modifiers), String> {
    let mut mods = Modifiers::default();
    // the last part is the key; "Ctrl++" is Ctrl and '+'
    let (head, key) = match combo.strip_suffix("++") {
        Some(h) => (h, "+"),
        None => combo.rsplit_once('+').unwrap_or(("", combo)),
    };
    for m in head.split('+').filter(|m| !m.is_empty()) {
        match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods.ctrl = true,
            "shift" => mods.shift = true,
            "alt" => mods.alt = true,
            "logo" | "meta" | "super" | "cmd" => mods.logo = true,
            _ => return Err(format!("{combo:?}: unknown modifier {m:?} (use Ctrl, Shift, Alt or Logo)")),
        }
    }
    Ok((parse_key(key).ok_or_else(|| format!("{combo:?}: unknown key {key:?}"))?, mods))
}

fn parse_key(name: &str) -> Option<Key> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Some(Key::Char(c));
    }
    Some(match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "escape" | "esc" => Key::Escape,
        "left" | "arrowleft" => Key::Left,
        "right" | "arrowright" => Key::Right,
        "up" | "arrowup" => Key::Up,
        "down" | "arrowdown" => Key::Down,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "insert" => Key::Insert,
        "space" => Key::Char(' '),
        f if f.starts_with('f') => Key::F(f[1..].parse().ok().filter(|n| (1..=24).contains(n))?),
        _ => return None,
    })
}

/// The name [`parse`] reads back: `"Ctrl+Shift+Z"`.
pub fn format(key: &Key, mods: Modifiers) -> String {
    let mut out = String::new();
    for (on, name) in [(mods.ctrl, "Ctrl+"), (mods.shift, "Shift+"), (mods.alt, "Alt+"), (mods.logo, "Logo+")] {
        if on {
            out.push_str(name);
        }
    }
    match key {
        Key::Char(' ') => out.push_str("Space"),
        Key::Char(c) => out.push(*c),
        Key::F(n) => out.push_str(&format!("F{n}")),
        Key::Other(code) => out.push_str(&format!("Other{code}")),
        k => out.push_str(&format!("{k:?}")),
    }
    out
}

/// `"primary"`, `"secondary"`, `"middle"` or `"button<n>"`.
pub(crate) fn button_name(b: PointerButton) -> String {
    match b {
        PointerButton::Primary => "primary".into(),
        PointerButton::Secondary => "secondary".into(),
        PointerButton::Middle => "middle".into(),
        PointerButton::Other(n) => format!("button{n}"),
    }
}

pub(crate) fn parse_button(name: &str) -> Option<PointerButton> {
    Some(match name {
        "primary" => PointerButton::Primary,
        "secondary" => PointerButton::Secondary,
        "middle" => PointerButton::Middle,
        n => PointerButton::Other(n.strip_prefix("button")?.parse().ok()?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_go_both_ways() {
        for combo in ["Ctrl+Shift+z", "Enter", "Shift+Tab", "F2", "Space", "Ctrl++", "a", "Alt+Left", "PageDown"] {
            let (k, m) = parse(combo).unwrap();
            assert_eq!(parse(&format(&k, m)).unwrap(), (k, m), "{combo}");
        }
        assert_eq!(parse("Esc").unwrap().0, Key::Escape);
        assert!(parse("Hyper+a").unwrap_err().contains("unknown modifier"));
        assert!(parse("F99").is_err());
    }
}
