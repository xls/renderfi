//! Use the colors of the user's own terminal, so vterm looks the same next
//! to it.
//!
//! `VTERM_THEME` picks the source: `ghostty` (also the default when its
//! config exists), or `none`. The ghostty config (`$XDG_CONFIG_HOME/ghostty/
//! config`, following `config-file` includes, `?` = optional) gives
//! `background`, `foreground`, `cursor-color`, `cursor-text`,
//! `selection-background`, `selection-foreground` and `palette = N=#rrggbb`.
//! The result is CSS for vterm's theme variables; load it after theme.css.
//!
//! Only the app does this: tests and examples keep the bundled theme, so
//! their pictures do not depend on the machine.

use std::path::{Path, PathBuf};

/// CSS with the user's terminal colors, or None (no source, or none found).
pub fn import_css() -> Option<String> {
    match std::env::var("VTERM_THEME").as_deref().map(str::trim) {
        Ok("none") => None,
        Ok("ghostty") | Ok("") | Err(_) => ghostty_config().and_then(|p| ghostty_css(&p)),
        Ok(other) => {
            eprintln!("VTERM_THEME: unknown source '{other}' (use ghostty or none)");
            None
        }
    }
}

fn ghostty_config() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    let p = base.join("ghostty/config");
    p.is_file().then_some(p)
}

/// Read a ghostty config with its includes and turn its colors into CSS.
pub fn ghostty_css(path: &Path) -> Option<String> {
    let mut vars: Vec<(String, String)> = Vec::new();
    read_ghostty(path, 0, &mut vars);
    css_of(&vars)
}

/// `key = value` lines; later values win, as in ghostty.
fn read_ghostty(path: &Path, depth: u32, vars: &mut Vec<(String, String)>) {
    if depth > 8 {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else { return };
    parse_ghostty(&text, path.parent().unwrap_or(Path::new(".")), depth, vars);
}

fn parse_ghostty(text: &str, dir: &Path, depth: u32, vars: &mut Vec<(String, String)>) {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim().trim_matches('"'));
        match key {
            "config-file" => {
                let v = value.strip_prefix('?').unwrap_or(value).trim_matches('"');
                read_ghostty(&expand(v, dir), depth + 1, vars);
            }
            "background" => set(vars, "--rf-term-bg", value),
            "foreground" => set(vars, "--rf-term-fg", value),
            "cursor-color" => set(vars, "--rf-term-cursor", value),
            "cursor-text" => set(vars, "--rf-term-cursor-text", value),
            "selection-background" => set(vars, "--rf-term-selection-bg", value),
            "selection-foreground" => set(vars, "--rf-term-selection-fg", value),
            "palette" => {
                if let Some((n, color)) = value.split_once('=')
                    && let Ok(n) = n.trim().parse::<u8>()
                    && n < 16
                {
                    set(vars, &format!("--rf-term-ansi-{n}"), color.trim());
                }
            }
            _ => {}
        }
    }
}

fn set(vars: &mut Vec<(String, String)>, name: &str, color: &str) {
    let Some(c) = hex_color(color) else { return };
    match vars.iter_mut().find(|(n, _)| n == name) {
        Some(v) => v.1 = c,
        None => vars.push((name.to_string(), c)),
    }
}

/// `#rgb`, `#rrggbb` or `rrggbb` (ghostty accepts both) as `#rrggbb`.
fn hex_color(s: &str) -> Option<String> {
    let h = s.trim().trim_start_matches('#');
    let ok = h.bytes().all(|b| b.is_ascii_hexdigit());
    match h.len() {
        6 if ok => Some(format!("#{}", h.to_ascii_lowercase())),
        3 if ok => Some(format!("#{}", h.chars().flat_map(|c| [c, c]).collect::<String>().to_ascii_lowercase())),
        _ => None,
    }
}

/// `~/x` and paths relative to the including file.
fn expand(p: &str, dir: &Path) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    let p = PathBuf::from(p);
    if p.is_absolute() { p } else { dir.join(p) }
}

fn css_of(vars: &[(String, String)]) -> Option<String> {
    if vars.is_empty() {
        return None;
    }
    let body: String = vars.iter().map(|(n, v)| format!("  {n}: {v};\n")).collect();
    Some(format!(":root {{\n{body}}}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_colors_includes_and_palette() {
        let dir = std::env::temp_dir().join(format!("vterm-theme-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("theme.conf"), "background = #1a1b26\nforeground = a9b1d6\npalette = 1=#f7768e\npalette = 15=#FFF\n").unwrap();
        std::fs::write(dir.join("config"), "# comment\nconfig-file = ?\"theme.conf\"\nconfig-file = ?missing.conf\nfont-size = 9\nforeground = #c0caf5\n").unwrap();
        let css = ghostty_css(&dir.join("config")).unwrap();
        assert!(css.contains("--rf-term-bg: #1a1b26;"), "{css}");
        // the later line wins
        assert!(css.contains("--rf-term-fg: #c0caf5;"), "{css}");
        assert!(css.contains("--rf-term-ansi-1: #f7768e;"), "{css}");
        assert!(css.contains("--rf-term-ansi-15: #ffffff;"), "{css}");
        // the CSS parses
        let mut ui = renderfi::Ui::with_threads(1);
        ui.set_stylesheet("t", &css).unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn bad_colors_are_skipped() {
        assert_eq!(hex_color("#12345"), None);
        assert_eq!(hex_color("#zzzzzz"), None);
        assert_eq!(hex_color("ABCDEF").as_deref(), Some("#abcdef"));
    }
}
