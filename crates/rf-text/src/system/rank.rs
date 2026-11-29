//! Name lists and scores for matching and fallback. The ranking is
//! described in the docs of the `system` module.

use super::{FaceInfo, Want};

/// Colour emoji families, best first. Also the list of the generic "emoji".
const EMOJI: &[&str] = &[
    "noto color emoji",
    "twemoji",
    "twitter color emoji",
    "twemoji mozilla",
    "apple color emoji",
    "segoe ui emoji",
    "joypixels",
    "openmoji color",
];

const SERIF: &[&str] = &[
    "noto serif",
    "dejavu serif",
    "liberation serif",
    "times new roman",
    "nimbus roman",
    "tinos",
    "georgia",
    "times",
    "freeserif",
];

const SANS: &[&str] = &[
    "noto sans",
    "dejavu sans",
    "liberation sans",
    "arial",
    "helvetica neue",
    "helvetica",
    "nimbus sans",
    "roboto",
    "inter",
    "cantarell",
    "segoe ui",
    "ubuntu",
    "open sans",
    "freesans",
];

const MONO: &[&str] = &[
    "noto sans mono",
    "dejavu sans mono",
    "liberation mono",
    "jetbrains mono",
    "cascadia mono",
    "cascadia code",
    "consolas",
    "menlo",
    "sf mono",
    "source code pro",
    "fira mono",
    "fira code",
    "ubuntu mono",
    "hack",
    "courier new",
    "nimbus mono ps",
    "courier",
    "freemono",
];

/// The UI font of the system first: on macOS the system font (its file
/// names it ".SF NS" or "System Font"), on Windows Segoe UI.
#[cfg(target_os = "macos")]
const SYSTEM_UI: &[&str] = &[".sf ns", "system font", "sf pro text", "sf pro", "helvetica neue", "inter"];
#[cfg(windows)]
const SYSTEM_UI: &[&str] = &["segoe ui variable", "segoe ui", "inter"];
#[cfg(not(any(target_os = "macos", windows)))]
const SYSTEM_UI: &[&str] = &["inter", "adwaita sans", "cantarell", "segoe ui", "sf pro text", "roboto", "ubuntu"];

/// The families to try for a CSS generic family name (lowercase), best
/// first. A second list is tried after the first. `None`: not a generic name.
pub(super) fn generic_families(generic: &str) -> Option<[&'static [&'static str]; 2]> {
    Some(match generic {
        "serif" => [SERIF, &[]],
        "ui-serif" => [&["new york"], SERIF],
        "sans-serif" => [SANS, &[]],
        "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" => [SYSTEM_UI, SANS],
        "ui-rounded" => [&["sf pro rounded", "nunito", "varela round", "quicksand"], SANS],
        "monospace" | "ui-monospace" => [MONO, &[]],
        "cursive" => [
            &["comic neue", "comic sans ms", "apple chancery", "z003", "urw chancery l", "brush script mt", "snell roundhand"],
            &[],
        ],
        "fantasy" => [&["impact", "papyrus", "luckiest guy", "copperplate", "herculanum"], &[]],
        "emoji" => [EMOJI, &["noto emoji"]],
        "math" => [&["stix two math", "latin modern math", "cambria math", "noto sans math", "dejavu math tex gyre"], &[]],
        "fangsong" => [&["fangsong", "stfangsong", "ar pl ukai cn", "noto serif cjk sc"], &[]],
        _ => return None,
    })
}

// Family traits, found once per family from its lowercase name.
const BAD: u32 = 1;
const NOTO_SANS: u32 = 1 << 1;
const NOTO_SANS_MONO: u32 = 1 << 2;
const NOTO_SERIF: u32 = 1 << 3;
const SERIF_NAME: u32 = 1 << 4;
const SANS_NAME: u32 = 1 << 5;
const NARROW: u32 = 1 << 6;
/// A CJK family ("Noto Sans CJK JP"): its Latin and symbols are a last choice.
const CJK: u32 = 1 << 7;
/// Bits 8..12: place in the emoji list (0: not in it, higher is better).
const EMOJI_SHIFT: u32 = 8;
/// Bits 12..15: the CJK region of the family (a `Region`, 0: none).
const REGION_SHIFT: u32 = 12;

/// Last-resort, low quality and icon fonts. Used only when nothing else has
/// the character (or for private use characters).
const BAD_NAMES: &[&str] = &[
    "last resort",
    "lastresort",
    "unifont",
    "nerd font",
    "font awesome",
    "fontawesome",
    "symbols nerd",
    "material icons",
    "material symbols",
    "material design icons",
    "omarchy",
    "icomoon",
    "octicons",
    "codicon",
    "devicons",
    "weather icons",
    "powerline",
    "adobe blank",
    "adobe notdef",
    "tofu",
];

const NARROW_NAMES: &[&str] = &["condensed", "narrow", "compressed", "display", " ui"];

/// Serif families that do not have "serif" in the name.
const SERIF_NAMES: &[&str] =
    &["times", "nimbus roman", "tinos", "georgia", "garamond", "palatino", "cambria", "baskerville", "libertin", "bodoni"];

/// The regional variants of the big CJK families ("Noto Sans CJK JP").
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
enum Region {
    Sc = 1,
    Tc,
    Hk,
    Kr,
    Jp,
}

/// The variant a locale wants: Japanese when it is not Chinese or Korean.
fn locale_region(locale: &str) -> Region {
    let l = locale.to_ascii_lowercase().replace('-', "_");
    if l.starts_with("zh_tw") || l.starts_with("zh_hant") {
        Region::Tc
    } else if l.starts_with("zh_hk") || l.starts_with("zh_mo") {
        Region::Hk
    } else if l.starts_with("zh") {
        Region::Sc
    } else if l.starts_with("ko") {
        Region::Kr
    } else {
        Region::Jp
    }
}

/// The traits of a family, from its lowercase name.
pub(super) fn family_traits(name: &str) -> u32 {
    let has = |list: &[&str]| list.iter().any(|n| name.contains(n));
    let mut t = 0;
    if has(BAD_NAMES) {
        t |= BAD;
    }
    if name.starts_with("noto sans mono") {
        t |= NOTO_SANS_MONO;
    }
    if name.starts_with("noto sans") {
        t |= NOTO_SANS;
    }
    if name.starts_with("noto serif") {
        t |= NOTO_SERIF;
    }
    let sans_serif = name.contains("sans serif") || name.contains("sans-serif");
    if (name.contains("serif") && !sans_serif) || has(SERIF_NAMES) {
        t |= SERIF_NAME;
    } else if SANS.iter().any(|n| name.starts_with(n)) {
        t |= SANS_NAME;
    }
    if has(NARROW_NAMES) {
        t |= NARROW;
    }
    if let Some(i) = EMOJI.iter().position(|n| *n == name) {
        t |= ((EMOJI.len() - i) as u32) << EMOJI_SHIFT;
    }
    let region = match name.rsplit(' ').next() {
        Some("sc") => Some(Region::Sc),
        Some("tc") => Some(Region::Tc),
        Some("hk") => Some(Region::Hk),
        Some("kr") => Some(Region::Kr),
        Some("jp") => Some(Region::Jp),
        _ => None,
    };
    if region.is_some() || name.contains(" cjk") || name.starts_with("source han") {
        t |= CJK;
    }
    t | region.map_or(0, |r| (r as u32) << REGION_SHIFT)
}

/// Han, kana, Hangul and CJK punctuation: the regional variants differ here.
fn is_cjk(c: u32) -> bool {
    matches!(c,
        0x1100..=0x11FF       // Hangul Jamo
        | 0x2E80..=0x2FDF     // radicals
        | 0x3000..=0x33FF     // punctuation, kana, bopomofo, enclosed, compatibility
        | 0x3400..=0x4DBF     // Han extension A
        | 0x4E00..=0x9FFF     // Han
        | 0xA960..=0xA97F     // Hangul Jamo extended A
        | 0xAC00..=0xD7FF     // Hangul
        | 0xF900..=0xFAFF     // compatibility Han
        | 0xFE30..=0xFE4F     // compatibility forms
        | 0xFF00..=0xFFEF     // full width and half width forms
        | 0x20000..=0x323AF   // Han extensions B and later
    )
}

fn is_private_use(c: u32) -> bool {
    matches!(c, 0xE000..=0xF8FF | 0xF0000..=0x10FFFF)
}

/// What a character and a locale mean for the score.
#[derive(Clone, Copy)]
pub(super) struct CharClass {
    private_use: bool,
    /// The wanted region, for CJK characters.
    region: Option<Region>,
}

impl CharClass {
    pub fn new(c: char, locale: &str) -> CharClass {
        let c = c as u32;
        CharClass { private_use: is_private_use(c), region: is_cjk(c).then(|| locale_region(locale)) }
    }
}

/// The fallback score of a face (higher is better). `traits` are the
/// traits of its family. The fields, from the highest rank down:
/// emoji / quality, colour, family class, CJK region, normal width,
/// weight distance, italic.
pub(super) fn score(face: &FaceInfo, traits: u32, class: CharClass, want: &Want) -> u32 {
    let has = |bit: u32| traits & bit != 0;
    let good = (!has(BAD) || class.private_use) as u32;
    let (first, second) = if want.emoji {
        // Colour faces first, by the emoji list (1: a colour face not in it).
        (if face.color { 1 + ((traits >> EMOJI_SHIFT) & 15) } else { 0 }, good)
    } else {
        (good, !face.color as u32)
    };
    let mono = face.monospace || has(NOTO_SANS_MONO);
    let family = if want.monospace {
        (mono as u32) * 4 + (has(NOTO_SANS_MONO) as u32) * 2 + has(NOTO_SANS) as u32
    } else if want.serif {
        match () {
            _ if has(NOTO_SERIF) => 3,
            _ if has(SERIF_NAME) => 2,
            _ if !mono => 1,
            _ => 0,
        }
    } else {
        match () {
            _ if mono || has(SERIF_NAME) => 0,
            _ if has(NOTO_SANS) => 3,
            _ if has(SANS_NAME) => 2,
            _ => 1,
        }
    };
    let region = match class.region {
        Some(r) => (traits >> REGION_SHIFT) & 7 == r as u32,
        // Not a CJK character: a font made for the script comes first.
        None => !has(CJK),
    } as u32;
    let normal = (!has(NARROW) && face.width == 5) as u32;
    let weight = 1000 - (face.weight.abs_diff(want.weight) as u32).min(1000);
    let italic = (face.italic == want.italic) as u32;
    (first << 17) | (second << 16) | (family << 13) | (region << 12) | (normal << 11) | (weight << 1) | italic
}

/// The CSS rule for font weights: how far a face of weight `have` is from
/// the weight `want` (100 to 900; lower is better, 0 is the weight itself).
/// Wanted 400 to 500: weights up to 500 first, then lighter ones, then
/// heavier ones. Below 400: lighter first. Above 500: heavier first.
pub fn weight_distance(have: u16, want: u16) -> u32 {
    let w = have as u32;
    let d = want.clamp(1, 1000) as u32;
    if (400..=500).contains(&d) {
        match () {
            _ if w >= d && w <= 500 => w - d,
            _ if w < d => 1000 + (d - w),
            _ => 2000 + (w - d),
        }
    } else if (d < 400 && w <= d) || (d > 500 && w >= d) {
        w.abs_diff(d)
    } else {
        1000 + w.abs_diff(d)
    }
}

/// CSS font matching inside one family: how far `face` is from what is
/// wanted (lower is better). Order: width, style, then weight.
pub(super) fn match_distance(face: &FaceInfo, want: &Want) -> u32 {
    let weight = weight_distance(face.weight, want.weight);
    let width = (face.width as u32).abs_diff(5);
    let style = (face.italic != want.italic) as u32;
    (width << 16) | (style << 15) | weight
}
