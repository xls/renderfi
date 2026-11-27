//! [`Material`]: what the OS draws behind a transparent window.

/// What the window system draws behind a window that is transparent: the
/// desktop as it is, or blurred and tinted by the OS.
///
/// An app asks for one (`WindowDesc::material`, CSS `window-material` on the
/// root). What it gets depends on the OS, so there is a question and an
/// answer: the window says what it shows (`Window::material`), and styles
/// ask with `@media (window-material: ...)`.
///
/// - `Blur`: the desktop behind the window, blurred. Wayland compositors
///   with a blur protocol; macOS (a visual effect view).
/// - `Mica`, `Acrylic`: the Windows 11 backdrops.
/// - `Vibrancy`: the macOS materials for windows and sidebars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Material {
    /// Nothing: a transparent window shows the desktop as it is.
    #[default]
    None = 0,
    Blur = 1,
    Mica = 2,
    Acrylic = 3,
    Vibrancy = 4,
}

impl Material {
    pub const ALL: [Material; 5] = [Material::None, Material::Blur, Material::Mica, Material::Acrylic, Material::Vibrancy];

    /// `none`, `blur`, `mica`, `acrylic` or `vibrancy`.
    pub fn name(self) -> &'static str {
        match self {
            Material::None => "none",
            Material::Blur => "blur",
            Material::Mica => "mica",
            Material::Acrylic => "acrylic",
            Material::Vibrancy => "vibrancy",
        }
    }

    /// From a name as [`Material::name`] gives it (any case).
    pub fn parse(name: &str) -> Option<Material> {
        Material::ALL.into_iter().find(|m| name.trim().eq_ignore_ascii_case(m.name()))
    }

    /// The material a window system gives for a wanted one, when it has
    /// only the materials in `has`: the wanted one if it is there, else the
    /// first of `has` (the closest thing the system can do), else none.
    /// Asking for none always gives none.
    pub fn closest(self, has: &[Material]) -> Material {
        match self {
            Material::None => Material::None,
            m if has.contains(&m) => m,
            _ => has.first().copied().unwrap_or(Material::None),
        }
    }
}

/// A question about the window's material in a style
/// (`@media (window-material: ...)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MaterialQuery {
    /// `(window-material: blur)`: the window shows exactly this one
    /// (`none`: it shows no material).
    Is(Material),
    /// `(window-material: any)`: the window shows a material of the OS.
    Any,
}

impl MaterialQuery {
    /// Does a window that shows `material` fit the question?
    pub fn fits(self, material: Material) -> bool {
        match self {
            MaterialQuery::Is(m) => m == material,
            MaterialQuery::Any => material != Material::None,
        }
    }

    /// The value as written in CSS.
    pub fn name(self) -> &'static str {
        match self {
            MaterialQuery::Is(m) => m.name(),
            MaterialQuery::Any => "any",
        }
    }

    pub fn parse(name: &str) -> Option<MaterialQuery> {
        if name.trim().eq_ignore_ascii_case("any") { Some(MaterialQuery::Any) } else { Material::parse(name).map(MaterialQuery::Is) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_the_closest_material() {
        for m in Material::ALL {
            assert_eq!(Material::parse(m.name()), Some(m));
        }
        assert_eq!(Material::parse(" Mica "), Some(Material::Mica));
        assert_eq!(Material::parse("glass"), None);
        // a system with blur only gives blur for every wish but none
        assert_eq!(Material::Mica.closest(&[Material::Blur]), Material::Blur);
        assert_eq!(Material::None.closest(&[Material::Blur]), Material::None);
        assert_eq!(Material::Acrylic.closest(&[Material::Mica, Material::Acrylic]), Material::Acrylic);
        assert_eq!(Material::Blur.closest(&[]), Material::None);
    }

    #[test]
    fn questions() {
        assert!(MaterialQuery::Any.fits(Material::Blur) && !MaterialQuery::Any.fits(Material::None));
        assert!(MaterialQuery::Is(Material::None).fits(Material::None) && !MaterialQuery::Is(Material::Mica).fits(Material::Blur));
        assert_eq!(MaterialQuery::parse("ANY"), Some(MaterialQuery::Any));
        assert_eq!(MaterialQuery::parse("vibrancy").map(MaterialQuery::name), Some("vibrancy"));
    }
}
