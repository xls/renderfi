//! How the user set up the desktop: dark or light, the accent color, less
//! motion, more contrast. See [`crate::Platform::appearance`].
//!
//! The types and the small parsers here have no OS code. Each backend
//! reads its own settings:
//!
//! | backend | source |
//! |---|---|
//! | Windows | the registry (`AppsUseLightTheme`), DWM (accent), `SystemParametersInfo` |
//! | Wayland, X11 | the settings portal (`org.freedesktop.portal.Settings`), else `GTK_THEME` |
//! | headless | what `Platform::inject_appearance` set |

/// Dark or light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorScheme {
    /// The system does not say, or the user has no preference.
    #[default]
    NoPreference,
    Light,
    Dark,
}

impl ColorScheme {
    /// From a name: the values of `RF_COLOR_SCHEME`.
    pub fn parse(name: &str) -> Option<ColorScheme> {
        Some(match name.trim().to_ascii_lowercase().as_str() {
            "dark" => ColorScheme::Dark,
            "light" => ColorScheme::Light,
            "none" | "no-preference" => ColorScheme::NoPreference,
            _ => return None,
        })
    }

    /// From the `color-scheme` value of the settings portal
    /// (`org.freedesktop.appearance`): 1 is dark, 2 is light.
    pub fn from_portal(value: u32) -> ColorScheme {
        match value {
            1 => ColorScheme::Dark,
            2 => ColorScheme::Light,
            _ => ColorScheme::NoPreference,
        }
    }

    /// From a GTK theme name (`GTK_THEME=Adwaita:dark`, `Yaru-dark`).
    pub fn from_gtk_theme(theme: &str) -> ColorScheme {
        let theme = theme.trim().to_ascii_lowercase();
        if theme.is_empty() {
            ColorScheme::NoPreference
        } else if theme.ends_with(":dark") || theme.ends_with("-dark") || theme.ends_with("_dark") {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        }
    }
}

/// The user's desktop settings that an app should follow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Appearance {
    pub scheme: ColorScheme,
    /// The accent color (selections, focus rings, default buttons) as
    /// sRGB red, green, blue. `None` when the system has none.
    pub accent: Option<[u8; 3]>,
    /// The user turned animations off: show changes at once.
    pub reduced_motion: bool,
    /// The user asked for strong contrast (a high contrast theme).
    pub high_contrast: bool,
}

impl Appearance {
    /// True when the user asked for a dark look.
    pub fn is_dark(&self) -> bool {
        self.scheme == ColorScheme::Dark
    }

    /// The same settings with `RF_COLOR_SCHEME` (`dark` or `light`)
    /// applied, when it is set. For trying a look without changing the
    /// system settings.
    pub(crate) fn with_env(mut self) -> Appearance {
        static FORCED: std::sync::OnceLock<Option<ColorScheme>> = std::sync::OnceLock::new();
        if let Some(scheme) = FORCED.get_or_init(|| std::env::var("RF_COLOR_SCHEME").ok().and_then(|v| ColorScheme::parse(&v))) {
            self.scheme = *scheme;
        }
        self
    }
}

/// An accent color from the three numbers of the settings portal
/// (`accent-color`: red, green, blue from 0 to 1). Values outside that
/// range mean "no accent color".
// Only the Linux backends and the tests use this.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn accent_from_portal(rgb: [f64; 3]) -> Option<[u8; 3]> {
    rgb.iter().all(|c| (0.0..=1.0).contains(c)).then(|| rgb.map(|c| (c * 255.0).round() as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(ColorScheme::parse("dark"), Some(ColorScheme::Dark));
        assert_eq!(ColorScheme::parse(" Light "), Some(ColorScheme::Light));
        assert_eq!(ColorScheme::parse("none"), Some(ColorScheme::NoPreference));
        assert_eq!(ColorScheme::parse("blue"), None);
    }

    #[test]
    fn portal_values() {
        assert_eq!(ColorScheme::from_portal(0), ColorScheme::NoPreference);
        assert_eq!(ColorScheme::from_portal(1), ColorScheme::Dark);
        assert_eq!(ColorScheme::from_portal(2), ColorScheme::Light);
        assert_eq!(ColorScheme::from_portal(7), ColorScheme::NoPreference);
        assert_eq!(accent_from_portal([1.0, 0.5, 0.0]), Some([255, 128, 0]));
        // GNOME sends numbers out of range when there is no accent color
        assert_eq!(accent_from_portal([-1.0, 0.0, 0.0]), None);
        assert_eq!(accent_from_portal([0.2, 1.5, 0.0]), None);
    }

    #[test]
    fn gtk_themes() {
        assert_eq!(ColorScheme::from_gtk_theme("Adwaita:dark"), ColorScheme::Dark);
        assert_eq!(ColorScheme::from_gtk_theme("Yaru-dark"), ColorScheme::Dark);
        assert_eq!(ColorScheme::from_gtk_theme("Adwaita"), ColorScheme::Light);
        assert_eq!(ColorScheme::from_gtk_theme(""), ColorScheme::NoPreference);
    }

    #[test]
    fn dark() {
        assert!(!Appearance::default().is_dark());
        assert!(Appearance { scheme: ColorScheme::Dark, ..Default::default() }.is_dark());
    }
}
