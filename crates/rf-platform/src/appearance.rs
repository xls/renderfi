//! Helpers for [`Appearance`] (see [`crate::Platform::appearance`]): the
//! `RF_COLOR_SCHEME` override and the small parsers of the Linux settings.
//! No OS code, so the tests run on every OS.
//!
//! Each backend reads its own settings:
//!
//! | backend | source |
//! |---|---|
//! | Windows | the registry (`AppsUseLightTheme`), DWM (accent), `SystemParametersInfo` |
//! | Wayland, X11 | the settings portal (`org.freedesktop.portal.Settings`), else `GTK_THEME` |
//! | macOS | `NSApplication.effectiveAppearance`, `NSColor.controlAccentColor` |
//! | headless | what `Platform::inject_appearance` set |

// The parsers are only used by the Linux backends and the tests.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use crate::Appearance;

/// Dark (`Some(true)`) or light from a name: the values of
/// `RF_COLOR_SCHEME`.
pub fn parse_scheme(name: &str) -> Option<bool> {
    match name.trim().to_ascii_lowercase().as_str() {
        "dark" => Some(true),
        "light" => Some(false),
        _ => None,
    }
}

/// `a` with `RF_COLOR_SCHEME` (`dark` or `light`) and `RF_SCROLLBAR_JUMP`
/// (`1` or `0`) applied, when they are set. For trying a look or a
/// behaviour without changing the system settings.
pub fn with_env(mut a: Appearance) -> Appearance {
    static FORCED: std::sync::OnceLock<(Option<bool>, Option<bool>)> = std::sync::OnceLock::new();
    let (dark, jump) = FORCED.get_or_init(|| {
        let var = |name: &str| std::env::var(name).ok();
        (var("RF_COLOR_SCHEME").and_then(|v| parse_scheme(&v)), var("RF_SCROLLBAR_JUMP").and_then(|v| parse_flag(&v)))
    });
    if let Some(dark) = dark {
        a.dark = *dark;
    }
    if let Some(jump) = jump {
        a.scroll_jump = *jump;
    }
    a
}

/// On or off from `1`, `true`, `yes`, `on` or `0`, `false`, `no`, `off`.
pub fn parse_flag(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// An accent color as 0xAARRGGBB (opaque) from red, green and blue.
pub fn accent_rgb(r: u8, g: u8, b: u8) -> u32 {
    0xFF00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// Dark mode from the `color-scheme` value of the settings portal
/// (`org.freedesktop.appearance`): 1 is dark; 2 (light) and 0 (no
/// preference) are not.
pub fn dark_from_portal(value: u32) -> bool {
    value == 1
}

/// Dark mode from a GTK theme name (`GTK_THEME=Adwaita:dark`, `Yaru-dark`).
pub fn dark_from_gtk_theme(theme: &str) -> bool {
    let theme = theme.trim().to_ascii_lowercase();
    theme.ends_with(":dark") || theme.ends_with("-dark") || theme.ends_with("_dark")
}

/// An accent color from the three numbers of the settings portal
/// (`accent-color`: red, green, blue from 0 to 1). Values outside that
/// range mean "no accent color".
pub fn accent_from_portal(rgb: [f64; 3]) -> Option<u32> {
    let byte = |c: f64| (c * 255.0).round() as u8;
    rgb.iter().all(|c| (0.0..=1.0).contains(c)).then(|| accent_rgb(byte(rgb[0]), byte(rgb[1]), byte(rgb[2])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags() {
        assert_eq!((parse_flag(" 1"), parse_flag("Off"), parse_flag("maybe")), (Some(true), Some(false), None));
    }

    #[test]
    fn names() {
        assert_eq!(parse_scheme("dark"), Some(true));
        assert_eq!(parse_scheme(" Light "), Some(false));
        assert_eq!(parse_scheme("blue"), None);
    }

    #[test]
    fn portal_values() {
        assert!(!dark_from_portal(0));
        assert!(dark_from_portal(1));
        assert!(!dark_from_portal(2));
        assert_eq!(accent_from_portal([1.0, 0.5, 0.0]), Some(0xFFFF_8000));
        // GNOME sends numbers out of range when there is no accent color
        assert_eq!(accent_from_portal([-1.0, 0.0, 0.0]), None);
        assert_eq!(accent_from_portal([0.2, 1.5, 0.0]), None);
    }

    #[test]
    fn gtk_themes() {
        assert!(dark_from_gtk_theme("Adwaita:dark"));
        assert!(dark_from_gtk_theme("Yaru-dark"));
        assert!(!dark_from_gtk_theme("Adwaita"));
        assert!(!dark_from_gtk_theme(""));
    }
}
