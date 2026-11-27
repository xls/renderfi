//! Colors for code, as CSS variables.
//!
//! Every token kind has a variable ([`Kind::css_var`]: `--code-keyword`,
//! ...), and so has every part of the editor (`--code-bg`,
//! `--code-selection`, ...). A theme is a list of values for them. The
//! code editor and the Markdown viewer read the variables with the dark
//! theme's colors as fallbacks, so a theme only sets what it changes:
//!
//! ```
//! let css = rf_syntax::theme::LIGHT.css(":root");
//! assert!(css.contains("--code-keyword: #"));
//! ```

use crate::Kind;

/// A set of colors (straight alpha 0xAARRGGBB) by CSS variable.
#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub name: &'static str,
    pub colors: &'static [(&'static str, u32)],
}

impl Theme {
    /// The color of a variable, if the theme sets it.
    pub fn get(&self, var: &str) -> Option<u32> {
        self.colors.iter().find(|c| c.0 == var).map(|c| c.1)
    }

    /// The color of a token kind (plain text: `--code-fg`).
    pub fn token(&self, kind: Kind) -> u32 {
        self.get(kind.css_var()).or_else(|| self.get("--code-fg")).unwrap_or(0xFFD4_D4D4)
    }

    /// A CSS rule that sets every variable, for a theme stylesheet:
    /// `selector { --code-bg: #1e1f22ff; ... }`.
    pub fn css(&self, selector: &str) -> String {
        let mut s = format!("{selector} {{\n");
        for (var, c) in self.colors {
            s.push_str(&format!("  {var}: #{:06x}{:02x};\n", c & 0xFF_FFFF, c >> 24));
        }
        s.push_str("}\n");
        s
    }
}

/// Rules that color elements with the class `<prefix><kind>` (such as
/// `md-span.tok-keyword`) from the variables, with `fallback`'s colors.
pub fn token_rules(prefix: &str, fallback: &Theme) -> String {
    let mut s = String::new();
    for k in Kind::ALL.into_iter().skip(1) {
        let c = fallback.token(k);
        s.push_str(&format!("{prefix}{} {{ color: var({}, #{:06x}) }}\n", k.name(), k.css_var(), c & 0xFF_FFFF));
    }
    s
}

/// Dark colors (the default).
pub const DARK: Theme = Theme {
    name: "dark",
    colors: &[
        ("--code-bg", 0xFF1E_1F22),
        ("--code-fg", 0xFFD4_D7DD),
        ("--code-gutter", 0xFF1E_1F22),
        ("--code-line-number", 0xFF73_7885),
        ("--code-line-number-active", 0xFFC8_CCD4),
        ("--code-current-line", 0xFF26_282E),
        ("--code-selection", 0xFF26_4F78),
        ("--code-selection-other", 0x8826_4F78),
        ("--code-caret", 0xFFAE_CBFA),
        ("--code-match", 0x66E0_B341),
        ("--code-match-current", 0xAAE0_8A30),
        ("--code-word", 0x3394_A3B8),
        ("--code-bracket", 0x5594_A3B8),
        ("--code-indent-guide", 0xFF30_333A),
        ("--code-fold", 0xFF8A_909C),
        ("--code-folded", 0x4494_A3B8),
        ("--code-error", 0xFFF1_4C4C),
        ("--code-warning", 0xFFE0_B341),
        ("--code-info", 0xFF4A_9EFF),
        ("--code-hint", 0xFF8A_909C),
        ("--code-added", 0xFF4E_A65A),
        ("--code-modified", 0xFF3C_7FD0),
        ("--code-deleted", 0xFFD0_4848),
        ("--code-breakpoint", 0xFFE5_3E3E),
        ("--code-popup", 0xFF25_272C),
        ("--code-popup-fg", 0xFFD4_D7DD),
        ("--code-popup-border", 0xFF3A_3D44),
        ("--code-popup-selected", 0xFF04_395E),
        ("--code-scrollbar", 0x5579_7F8A),
        ("--code-minimap-slider", 0x2279_7F8A),
        ("--code-keyword", 0xFFC6_78DD),
        ("--code-type", 0xFFE5_C07B),
        ("--code-function", 0xFF61_AFEF),
        ("--code-macro", 0xFF56_B6C2),
        ("--code-string", 0xFF98_C379),
        ("--code-escape", 0xFF56_B6C2),
        ("--code-number", 0xFFD1_9A66),
        ("--code-constant", 0xFFD1_9A66),
        ("--code-comment", 0xFF7F_848E),
        ("--code-operator", 0xFF56_B6C2),
        ("--code-punctuation", 0xFFAB_B2BF),
        ("--code-variable", 0xFFE0_6C75),
        ("--code-property", 0xFFE0_6C75),
        ("--code-tag", 0xFFE0_6C75),
        ("--code-attribute", 0xFFD1_9A66),
        ("--code-heading", 0xFFE0_6C75),
        ("--code-emphasis", 0xFFC6_78DD),
        ("--code-link", 0xFF61_AFEF),
        ("--code-invalid", 0xFFF1_4C4C),
    ],
};

/// Light colors.
pub const LIGHT: Theme = Theme {
    name: "light",
    colors: &[
        ("--code-bg", 0xFFFF_FFFF),
        ("--code-fg", 0xFF24_292F),
        ("--code-gutter", 0xFFFF_FFFF),
        ("--code-line-number", 0xFF80_868F),
        ("--code-line-number-active", 0xFF24_292F),
        ("--code-current-line", 0xFFF3_F5F8),
        ("--code-selection", 0xFFB6_D7FF),
        ("--code-selection-other", 0x88B6_D7FF),
        ("--code-caret", 0xFF1F_4FBF),
        ("--code-match", 0x88F5_D06A),
        ("--code-match-current", 0xCCF0_A040),
        ("--code-word", 0x3360_6A78),
        ("--code-bracket", 0x5560_6A78),
        ("--code-indent-guide", 0xFFE6_E8EC),
        ("--code-fold", 0xFF6A_717C),
        ("--code-folded", 0x4460_6A78),
        ("--code-error", 0xFFD7_3A49),
        ("--code-warning", 0xFFB0_8800),
        ("--code-info", 0xFF03_66D6),
        ("--code-hint", 0xFF6A_737D),
        ("--code-added", 0xFF2D_A44E),
        ("--code-modified", 0xFF03_66D6),
        ("--code-deleted", 0xFFD7_3A49),
        ("--code-breakpoint", 0xFFD7_3A49),
        ("--code-popup", 0xFFFF_FFFF),
        ("--code-popup-fg", 0xFF24_292F),
        ("--code-popup-border", 0xFFD0_D7DE),
        ("--code-popup-selected", 0xFFDD_EEFF),
        ("--code-scrollbar", 0x5560_6A78),
        ("--code-minimap-slider", 0x2260_6A78),
        ("--code-keyword", 0xFFA6_26A4),
        ("--code-type", 0xFF98_6801),
        ("--code-function", 0xFF40_78F2),
        ("--code-macro", 0xFF01_84BC),
        ("--code-string", 0xFF3F_8A3E),
        ("--code-escape", 0xFF01_84BC),
        ("--code-number", 0xFF98_6801),
        ("--code-constant", 0xFF98_6801),
        ("--code-comment", 0xFF8A_8F98),
        ("--code-operator", 0xFF01_84BC),
        ("--code-punctuation", 0xFF38_3A42),
        ("--code-variable", 0xFFE4_5649),
        ("--code-property", 0xFFE4_5649),
        ("--code-tag", 0xFFE4_5649),
        ("--code-attribute", 0xFF98_6801),
        ("--code-heading", 0xFFE4_5649),
        ("--code-emphasis", 0xFFA6_26A4),
        ("--code-link", 0xFF40_78F2),
        ("--code-invalid", 0xFFD7_3A49),
    ],
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_color_in_both_themes() {
        for k in Kind::ALL {
            assert!(DARK.get(k.css_var()).is_some() && LIGHT.get(k.css_var()).is_some(), "{k:?}");
        }
        assert_eq!(DARK.colors.len(), LIGHT.colors.len());
        assert!(token_rules("x.tok-", &DARK).contains("x.tok-keyword { color: var(--code-keyword, #c678dd) }"));
        assert!(DARK.css(":root").contains("--code-bg: #1e1f22ff;"));
    }
}
