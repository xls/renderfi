//! CSS colors beyond hex and `rgb()`: the named colors, the color functions
//! of CSS Color 4 and 5 (`hsl()`, `hwb()`, `lab()`, `lch()`, `oklab()`,
//! `oklch()`, `color()`, `color-mix()`, `light-dark()` and the relative
//! forms like `rgb(from red r g b)`). All give straight alpha 0xAARRGGBB in
//! sRGB: a color outside sRGB is gamut mapped as CSS Color 4 says.

use crate::value::parse_color;
use std::cell::Cell;

/// Every CSS named color, sorted by name: (name, 0xRRGGBB).
static NAMED: &[(&str, u32)] = &[
    ("aliceblue", 0xF0F8FF),
    ("antiquewhite", 0xFAEBD7),
    ("aqua", 0x00FFFF),
    ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF),
    ("beige", 0xF5F5DC),
    ("bisque", 0xFFE4C4),
    ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD),
    ("blue", 0x0000FF),
    ("blueviolet", 0x8A2BE2),
    ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887),
    ("cadetblue", 0x5F9EA0),
    ("chartreuse", 0x7FFF00),
    ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50),
    ("cornflowerblue", 0x6495ED),
    ("cornsilk", 0xFFF8DC),
    ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF),
    ("darkblue", 0x00008B),
    ("darkcyan", 0x008B8B),
    ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9),
    ("darkgreen", 0x006400),
    ("darkgrey", 0xA9A9A9),
    ("darkkhaki", 0xBDB76B),
    ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F),
    ("darkorange", 0xFF8C00),
    ("darkorchid", 0x9932CC),
    ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A),
    ("darkseagreen", 0x8FBC8F),
    ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F),
    ("darkslategrey", 0x2F4F4F),
    ("darkturquoise", 0x00CED1),
    ("darkviolet", 0x9400D3),
    ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF),
    ("dimgray", 0x696969),
    ("dimgrey", 0x696969),
    ("dodgerblue", 0x1E90FF),
    ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0),
    ("forestgreen", 0x228B22),
    ("fuchsia", 0xFF00FF),
    ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF),
    ("gold", 0xFFD700),
    ("goldenrod", 0xDAA520),
    ("gray", 0x808080),
    ("green", 0x008000),
    ("greenyellow", 0xADFF2F),
    ("grey", 0x808080),
    ("honeydew", 0xF0FFF0),
    ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C),
    ("indigo", 0x4B0082),
    ("ivory", 0xFFFFF0),
    ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA),
    ("lavenderblush", 0xFFF0F5),
    ("lawngreen", 0x7CFC00),
    ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6),
    ("lightcoral", 0xF08080),
    ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2),
    ("lightgray", 0xD3D3D3),
    ("lightgreen", 0x90EE90),
    ("lightgrey", 0xD3D3D3),
    ("lightpink", 0xFFB6C1),
    ("lightsalmon", 0xFFA07A),
    ("lightseagreen", 0x20B2AA),
    ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899),
    ("lightsteelblue", 0xB0C4DE),
    ("lightyellow", 0xFFFFE0),
    ("lime", 0x00FF00),
    ("limegreen", 0x32CD32),
    ("linen", 0xFAF0E6),
    ("magenta", 0xFF00FF),
    ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA),
    ("mediumblue", 0x0000CD),
    ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB),
    ("mediumseagreen", 0x3CB371),
    ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A),
    ("mediumturquoise", 0x48D1CC),
    ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970),
    ("mintcream", 0xF5FFFA),
    ("mistyrose", 0xFFE4E1),
    ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD),
    ("navy", 0x000080),
    ("oldlace", 0xFDF5E6),
    ("olive", 0x808000),
    ("olivedrab", 0x6B8E23),
    ("orange", 0xFFA500),
    ("orangered", 0xFF4500),
    ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA),
    ("palegreen", 0x98FB98),
    ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093),
    ("papayawhip", 0xFFEFD5),
    ("peachpuff", 0xFFDAB9),
    ("peru", 0xCD853F),
    ("pink", 0xFFC0CB),
    ("plum", 0xDDA0DD),
    ("powderblue", 0xB0E0E6),
    ("purple", 0x800080),
    ("rebeccapurple", 0x663399),
    ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F),
    ("royalblue", 0x4169E1),
    ("saddlebrown", 0x8B4513),
    ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460),
    ("seagreen", 0x2E8B57),
    ("seashell", 0xFFF5EE),
    ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0),
    ("skyblue", 0x87CEEB),
    ("slateblue", 0x6A5ACD),
    ("slategray", 0x708090),
    ("slategrey", 0x708090),
    ("snow", 0xFFFAFA),
    ("springgreen", 0x00FF7F),
    ("steelblue", 0x4682B4),
    ("tan", 0xD2B48C),
    ("teal", 0x008080),
    ("thistle", 0xD8BFD8),
    ("tomato", 0xFF6347),
    ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE),
    ("wheat", 0xF5DEB3),
    ("white", 0xFFFFFF),
    ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00),
    ("yellowgreen", 0x9ACD32),
];

/// The named colors with their 0xRRGGBB values, in the order of the
/// alphabet (`transparent` is not in the list).
pub fn named_colors() -> &'static [(&'static str, u32)] {
    NAMED
}

/// A named color (lowercase name), or `transparent`.
pub(crate) fn named(name: &str) -> Option<u32> {
    if name == "transparent" {
        return Some(0);
    }
    NAMED.binary_search_by(|(n, _)| (*n).cmp(name)).ok().map(|i| 0xFF00_0000 | NAMED[i].1)
}



// ---------------------------------------------------------------------------
// What a color reads from the node that uses it

/// What a color function reads from the node that uses it, while its
/// style is computed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorContext {
    /// `currentColor` (inside a function: `rgb(from currentColor ...)`).
    pub current: u32,
    /// The used color scheme is dark: `light-dark()` takes its second color.
    pub dark: bool,
    /// The node's `accent-color`; None: `auto`. `-rf-accent(<color>)`
    /// reads it.
    pub accent: Option<u32>,
}

impl Default for ColorContext {
    /// Black, light, no accent: what a color means outside of a style.
    fn default() -> Self {
        ColorContext { current: 0xFF00_0000, dark: false, accent: None }
    }
}

thread_local! {
    static CONTEXT: Cell<(ColorContext, u8)> = const { Cell::new((ColorContext { current: 0xFF00_0000, dark: false, accent: None }, 0)) };
}

/// A color read `currentColor` (inside a color function).
pub const READ_CURRENT: u8 = 1;
/// A color read the color scheme (`light-dark()`).
pub const READ_SCHEME: u8 = 2;
/// A color read the accent color (`-rf-accent()`).
pub const READ_ACCENT: u8 = 4;

/// What `-rf-accent(<x>)` gives when `x` is not a color and the node has no
/// `accent-color`: the accent of the default look (rf-widgets).
pub const DEFAULT_ACCENT: u32 = 0xFF4A_8CFF;

/// Read colors in `f` with `cx`. Gives what `f` gave and what of `cx` the
/// colors read ([`READ_CURRENT`], [`READ_SCHEME`], [`READ_ACCENT`]).
/// Outside of this, the context is [`ColorContext::default`].
pub fn with_context<R>(cx: ColorContext, f: impl FnOnce() -> R) -> (R, u8) {
    let old = CONTEXT.replace((cx, 0));
    let r = f();
    let read = CONTEXT.get().1;
    // (an outer reader learns it too)
    CONTEXT.set((old.0, old.1 | read));
    (r, read)
}

/// [`with_context`] with another `currentColor` and the rest as it is.
pub fn with_current<R>(current: u32, f: impl FnOnce() -> R) -> R {
    with_context(ColorContext { current, ..CONTEXT.get().0 }, f).0
}

/// `currentColor`: the text color of the context (see [`with_context`]).
pub fn current() -> u32 {
    context(READ_CURRENT).current
}

fn context(bit: u8) -> ColorContext {
    let (cx, read) = CONTEXT.get();
    CONTEXT.set((cx, read | bit));
    cx
}

// ---------------------------------------------------------------------------
// Color spaces

/// The color spaces of CSS Color 4 that renderfi reads.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Space {
    Srgb,
    SrgbLinear,
    DisplayP3,
    A98,
    ProPhoto,
    Rec2020,
    XyzD50,
    XyzD65,
    Lab,
    Lch,
    Oklab,
    Oklch,
    Hsl,
    Hwb,
}

/// A color in its own space. A channel that is `none` (missing) is NaN.
/// sRGB-like channels are 0 to 1, `hsl` and `hwb` are [hue, 0 to 1, 0 to 1],
/// `lab` and `lch` lightness is 0 to 100, `oklab` and `oklch` 0 to 1.
#[derive(Clone, Copy, Debug)]
struct Col {
    space: Space,
    c: [f64; 3],
    alpha: f64,
}

type M3 = [[f64; 3]; 3];

fn mul(m: &M3, v: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2])
}

// The matrices of CSS Color 4 (its sample code), to and from XYZ.
const SRGB_TO_XYZ: M3 = [
    [506752.0 / 1228815.0, 87881.0 / 245763.0, 12673.0 / 70218.0],
    [87098.0 / 409605.0, 175762.0 / 245763.0, 12673.0 / 175545.0],
    [7918.0 / 409605.0, 87881.0 / 737289.0, 1001167.0 / 1053270.0],
];
const XYZ_TO_SRGB: M3 = [
    [12831.0 / 3959.0, -329.0 / 214.0, -1974.0 / 3959.0],
    [-851781.0 / 878810.0, 1648619.0 / 878810.0, 36519.0 / 878810.0],
    [705.0 / 12673.0, -2585.0 / 12673.0, 705.0 / 667.0],
];
const P3_TO_XYZ: M3 = [
    [608311.0 / 1250200.0, 189793.0 / 714400.0, 198249.0 / 1000160.0],
    [35783.0 / 156275.0, 247089.0 / 357200.0, 198249.0 / 2500400.0],
    [0.0, 32229.0 / 714400.0, 5220557.0 / 5000800.0],
];
const XYZ_TO_P3: M3 = [
    [446124.0 / 178915.0, -333277.0 / 357830.0, -72051.0 / 178915.0],
    [-14852.0 / 17905.0, 63121.0 / 35810.0, 423.0 / 17905.0],
    [11844.0 / 330415.0, -50337.0 / 660830.0, 316169.0 / 330415.0],
];
const A98_TO_XYZ: M3 = [
    [573536.0 / 994567.0, 263643.0 / 1420810.0, 187206.0 / 994567.0],
    [591459.0 / 1989134.0, 6239551.0 / 9945670.0, 374412.0 / 4972835.0],
    [53769.0 / 1989134.0, 351524.0 / 4972835.0, 4929758.0 / 4972835.0],
];
const XYZ_TO_A98: M3 = [
    [1829569.0 / 896150.0, -506331.0 / 896150.0, -308931.0 / 896150.0],
    [-851781.0 / 878810.0, 1648619.0 / 878810.0, 36519.0 / 878810.0],
    [16779.0 / 1248040.0, -147721.0 / 1248040.0, 1266979.0 / 1248040.0],
];
const PROPHOTO_TO_XYZ50: M3 = [
    [0.797_766_644_900_642_3, 0.135_181_297_400_533_08, 0.031_347_734_128_392_2],
    [0.288_074_828_819_401_3, 0.711_835_234_241_873, 0.000_089_936_938_725_64],
    [0.0, 0.0, 0.825_104_602_510_460_2],
];
const XYZ50_TO_PROPHOTO: M3 = [
    [1.345_798_973_102_828_1, -0.255_580_100_079_975_34, -0.051_106_285_067_534_01],
    [-0.544_622_493_902_834_7, 1.508_232_741_313_278_1, 0.020_536_032_391_479_73],
    [0.0, 0.0, 1.211_967_545_638_945_4],
];
const REC2020_TO_XYZ: M3 = [
    [63426534.0 / 99577255.0, 20160776.0 / 139408157.0, 47086771.0 / 278816314.0],
    [26158966.0 / 99577255.0, 472592308.0 / 697040785.0, 8267143.0 / 139408157.0],
    [0.0, 19567812.0 / 697040785.0, 295819943.0 / 278816314.0],
];
const XYZ_TO_REC2020: M3 = [
    [30757411.0 / 17917100.0, -6372589.0 / 17917100.0, -4539589.0 / 17917100.0],
    [-19765991.0 / 29648200.0, 47925759.0 / 29648200.0, 467509.0 / 29648200.0],
    [792561.0 / 44930125.0, -1921689.0 / 44930125.0, 42328811.0 / 44930125.0],
];
/// The Bradford step between the white points D50 and D65.
const D50_TO_D65: M3 = [
    [0.955_473_421_488_075, -0.023_098_454_948_764_71, 0.063_259_243_200_570_72],
    [-0.028_369_709_333_863_7, 1.009_995_398_081_304_1, 0.021_041_441_191_917_323],
    [0.012_314_014_864_481_998, -0.020_507_649_298_898_964, 1.330_365_926_242_124],
];
const D65_TO_D50: M3 = [
    [1.047_929_792_544_996_9, 0.022_946_870_601_609_652, -0.050_192_266_289_205_24],
    [0.029_627_808_770_055_99, 0.990_434_426_753_879_9, -0.017_073_799_063_418_826],
    [-0.009_243_040_646_204_504, 0.015_055_191_490_298_152, 0.751_874_281_428_137_1],
];
const XYZ_TO_LMS: M3 = [
    [0.819_022_437_996_703, 0.361_906_260_052_890_4, -0.128_873_781_520_987_9],
    [0.032_983_653_932_388_5, 0.929_286_861_586_343_4, 0.036_144_666_350_642_4],
    [0.048_177_189_359_624_2, 0.264_239_531_752_730_8, 0.633_547_828_469_430_9],
];
const LMS_TO_OKLAB: M3 = [
    [0.210_454_268_309_314, 0.793_617_774_702_305_4, -0.004_072_043_011_619_3],
    [1.977_998_532_431_168_4, -2.428_592_242_048_58, 0.450_593_709_617_411],
    [0.025_904_042_465_547_8, 0.782_771_712_457_529_6, -0.808_675_766_083_111],
];
const OKLAB_TO_LMS: M3 = [
    [1.0, 0.396_337_777_376_174_9, 0.215_803_757_309_913_6],
    [1.0, -0.105_561_345_815_658_6, -0.063_854_172_825_813_3],
    [1.0, -0.089_484_177_529_811_9, -1.291_485_548_019_409_2],
];
const LMS_TO_XYZ: M3 = [
    [1.226_879_875_845_924_3, -0.557_814_994_460_217_1, 0.281_391_045_665_964_7],
    [-0.040_575_745_214_800_8, 1.112_286_803_280_317, -0.071_676_746_109_604_8],
    [-0.076_372_936_674_660_1, -0.421_493_332_402_243_2, 1.586_924_019_836_781_6],
];
/// The white of D50 (for `lab()` and `lch()`).
const D50: [f64; 3] = [0.3457 / 0.3585, 1.0, (1.0 - 0.3457 - 0.3585) / 0.3585];

/// The sRGB (and Display P3) curve, from encoded to linear. Negative values
/// mirror.
fn srgb_lin(v: f64) -> f64 {
    let a = v.abs();
    if a <= 0.04045 { v / 12.92 } else { v.signum() * ((a + 0.055) / 1.055).powf(2.4) }
}
fn srgb_gamma(v: f64) -> f64 {
    let a = v.abs();
    if a > 0.003_130_8 { v.signum() * (1.055 * a.powf(1.0 / 2.4) - 0.055) } else { v * 12.92 }
}
fn a98_lin(v: f64) -> f64 {
    v.signum() * v.abs().powf(563.0 / 256.0)
}
fn a98_gamma(v: f64) -> f64 {
    v.signum() * v.abs().powf(256.0 / 563.0)
}
fn prophoto_lin(v: f64) -> f64 {
    if v.abs() <= 16.0 / 512.0 { v / 16.0 } else { v.signum() * v.abs().powf(1.8) }
}
fn prophoto_gamma(v: f64) -> f64 {
    if v.abs() >= 1.0 / 512.0 { v.signum() * v.abs().powf(1.0 / 1.8) } else { 16.0 * v }
}
const REC_A: f64 = 1.099_296_826_809_44;
const REC_B: f64 = 0.018_053_968_510_807;
fn rec2020_lin(v: f64) -> f64 {
    if v.abs() < REC_B * 4.5 { v / 4.5 } else { v.signum() * ((v.abs() + REC_A - 1.0) / REC_A).powf(1.0 / 0.45) }
}
fn rec2020_gamma(v: f64) -> f64 {
    if v.abs() > REC_B { v.signum() * (REC_A * v.abs().powf(0.45) - (REC_A - 1.0)) } else { 4.5 * v }
}

const KAPPA: f64 = 24389.0 / 27.0;
const EPSILON: f64 = 216.0 / 24389.0;

fn lab_to_xyz50([l, a, b]: [f64; 3]) -> [f64; 3] {
    let f1 = (l + 16.0) / 116.0;
    let (f0, f2) = (a / 500.0 + f1, f1 - b / 200.0);
    let x = if f0.powi(3) > EPSILON { f0.powi(3) } else { (116.0 * f0 - 16.0) / KAPPA };
    let y = if l > KAPPA * EPSILON { f1.powi(3) } else { l / KAPPA };
    let z = if f2.powi(3) > EPSILON { f2.powi(3) } else { (116.0 * f2 - 16.0) / KAPPA };
    [x * D50[0], y * D50[1], z * D50[2]]
}
fn xyz50_to_lab(xyz: [f64; 3]) -> [f64; 3] {
    let f = [0, 1, 2].map(|i| {
        let v = xyz[i] / D50[i];
        if v > EPSILON { v.cbrt() } else { (KAPPA * v + 16.0) / 116.0 }
    });
    [116.0 * f[1] - 16.0, 500.0 * (f[0] - f[1]), 200.0 * (f[1] - f[2])]
}

/// [l, chroma, hue] to [l, a, b]. A missing hue counts as 0.
fn from_polar([l, c, h]: [f64; 3]) -> [f64; 3] {
    let h = if h.is_nan() { 0.0 } else { h.to_radians() };
    [l, c * h.cos(), c * h.sin()]
}
/// [l, a, b] to [l, chroma, hue]; the hue is NaN (it means nothing) when
/// the chroma is below `gray`.
fn to_polar([l, a, b]: [f64; 3], gray: f64) -> [f64; 3] {
    let c = (a * a + b * b).sqrt();
    [l, c, if c < gray { f64::NAN } else { b.atan2(a).to_degrees().rem_euclid(360.0) }]
}

/// The pure color of hue `h` (degrees): red, green, blue in 0..1.
fn hue_rgb(h: f64) -> [f64; 3] {
    let h = if h.is_nan() { 0.0 } else { h.rem_euclid(360.0) };
    let f = |n: f64| {
        let k = (n + h / 60.0) % 6.0;
        1.0 - k.min(4.0 - k).clamp(0.0, 1.0)
    };
    [f(5.0), f(3.0), f(1.0)]
}

impl Space {
    /// The place of the hue among the channels, for the spaces with one.
    fn hue(self) -> Option<usize> {
        match self {
            Space::Lch | Space::Oklch => Some(2),
            Space::Hsl | Space::Hwb => Some(0),
            _ => None,
        }
    }

    /// The name in `color()` and in `color-mix(in ...)`.
    fn named(name: &str) -> Option<Space> {
        Some(match name {
            "srgb" => Space::Srgb,
            "srgb-linear" => Space::SrgbLinear,
            "display-p3" => Space::DisplayP3,
            "a98-rgb" => Space::A98,
            "prophoto-rgb" => Space::ProPhoto,
            "rec2020" => Space::Rec2020,
            "xyz" | "xyz-d65" => Space::XyzD65,
            "xyz-d50" => Space::XyzD50,
            "lab" => Space::Lab,
            "lch" => Space::Lch,
            "oklab" => Space::Oklab,
            "oklch" => Space::Oklch,
            "hsl" => Space::Hsl,
            "hwb" => Space::Hwb,
            _ => return None,
        })
    }

    /// The channels in XYZ (D65). A missing channel counts as 0.
    fn to_xyz(self, c: [f64; 3]) -> [f64; 3] {
        let c = c.map(|v| if v.is_nan() { 0.0 } else { v });
        match self {
            Space::Srgb => mul(&SRGB_TO_XYZ, c.map(srgb_lin)),
            Space::SrgbLinear => mul(&SRGB_TO_XYZ, c),
            Space::DisplayP3 => mul(&P3_TO_XYZ, c.map(srgb_lin)),
            Space::A98 => mul(&A98_TO_XYZ, c.map(a98_lin)),
            Space::ProPhoto => mul(&D50_TO_D65, mul(&PROPHOTO_TO_XYZ50, c.map(prophoto_lin))),
            Space::Rec2020 => mul(&REC2020_TO_XYZ, c.map(rec2020_lin)),
            Space::XyzD65 => c,
            Space::XyzD50 => mul(&D50_TO_D65, c),
            Space::Lab => mul(&D50_TO_D65, lab_to_xyz50(c)),
            Space::Lch => Space::Lab.to_xyz(from_polar(c)),
            Space::Oklab => mul(&LMS_TO_XYZ, mul(&OKLAB_TO_LMS, c).map(|v| v * v * v)),
            Space::Oklch => Space::Oklab.to_xyz(from_polar(c)),
            Space::Hsl | Space::Hwb => Space::Srgb.to_xyz(self.to_srgb(c)),
        }
    }

    /// `hsl` and `hwb` channels to sRGB (encoded). The other spaces go
    /// through XYZ.
    fn to_srgb(self, c: [f64; 3]) -> [f64; 3] {
        match self {
            Space::Srgb => c.map(|v| if v.is_nan() { 0.0 } else { v }),
            Space::Hsl => {
                let [h, sat, l] = c.map(|v| if v.is_nan() { 0.0 } else { v });
                let (sat, l) = (sat.clamp(0.0, 1.0), l.clamp(0.0, 1.0));
                // from the pure hue towards gray, then to the lightness
                let k = (1.0 - (2.0 * l - 1.0).abs()) * sat;
                hue_rgb(h).map(|v| (v - 0.5) * k + l)
            }
            Space::Hwb => {
                let [h, w, k] = c.map(|v| if v.is_nan() { 0.0 } else { v });
                let (mut w, mut k) = (w.clamp(0.0, 1.0), k.clamp(0.0, 1.0));
                if w + k > 1.0 {
                    (w, k) = (w / (w + k), k / (w + k));
                }
                hue_rgb(h).map(|v| v * (1.0 - w - k) + w)
            }
            _ => Space::Srgb.of_xyz(self.to_xyz(c)),
        }
    }

    /// sRGB channels (encoded) in this space; `hsl` and `hwb` without the
    /// way through XYZ.
    fn of_srgb(self, [r, g, b]: [f64; 3]) -> [f64; 3] {
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let hue = if d <= 1e-6 {
            f64::NAN
        } else if max == r {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        match self {
            Space::Srgb => [r, g, b],
            Space::Hsl => {
                let l = (max + min) / 2.0;
                let sat = if d <= 1e-6 || l <= 0.0 || l >= 1.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
                [hue, sat, l]
            }
            Space::Hwb => [if min + (1.0 - max) >= 1.0 - 1e-6 { f64::NAN } else { hue }, min, 1.0 - max],
            _ => self.of_xyz(Space::Srgb.to_xyz([r, g, b])),
        }
    }

    /// XYZ (D65) in this space. A hue that means nothing (a gray) is NaN.
    fn of_xyz(self, xyz: [f64; 3]) -> [f64; 3] {
        match self {
            Space::Srgb => mul(&XYZ_TO_SRGB, xyz).map(srgb_gamma),
            Space::SrgbLinear => mul(&XYZ_TO_SRGB, xyz),
            Space::DisplayP3 => mul(&XYZ_TO_P3, xyz).map(srgb_gamma),
            Space::A98 => mul(&XYZ_TO_A98, xyz).map(a98_gamma),
            Space::ProPhoto => mul(&XYZ50_TO_PROPHOTO, mul(&D65_TO_D50, xyz)).map(prophoto_gamma),
            Space::Rec2020 => mul(&XYZ_TO_REC2020, xyz).map(rec2020_gamma),
            Space::XyzD65 => xyz,
            Space::XyzD50 => mul(&D65_TO_D50, xyz),
            Space::Lab => xyz50_to_lab(mul(&D65_TO_D50, xyz)),
            Space::Lch => to_polar(Space::Lab.of_xyz(xyz), 0.01),
            Space::Oklab => mul(&LMS_TO_OKLAB, mul(&XYZ_TO_LMS, xyz).map(f64::cbrt)),
            Space::Oklch => to_polar(Space::Oklab.of_xyz(xyz), 2e-4),
            Space::Hsl | Space::Hwb => self.of_srgb(Space::Srgb.of_xyz(xyz)),
        }
    }
}

impl Col {
    fn srgb(c: u32) -> Col {
        let ch = |shift: u32| ((c >> shift) & 0xFF) as f64 / 255.0;
        Col { space: Space::Srgb, c: [ch(16), ch(8), ch(0)], alpha: ch(24) }
    }

    /// The channels in `space`. Missing channels stay missing only in the
    /// same space.
    fn channels_in(&self, space: Space) -> [f64; 3] {
        let srgb_like = |s: Space| matches!(s, Space::Srgb | Space::Hsl | Space::Hwb);
        if self.space == space {
            self.c
        } else if srgb_like(self.space) && srgb_like(space) {
            space.of_srgb(self.space.to_srgb(self.c))
        } else {
            space.of_xyz(self.space.to_xyz(self.c))
        }
    }

    /// Straight alpha 0xAARRGGBB, mapped into sRGB as CSS Color 4 says.
    fn pack(&self) -> u32 {
        let [r, g, b] = gamut_map(self.space, self.c);
        let a = if self.alpha.is_nan() { 0.0 } else { self.alpha };
        let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
        (c(a) << 24) | (c(r) << 16) | (c(g) << 8) | c(b)
    }
}

/// sRGB channels (encoded, 0 to 1) of a color. A color outside sRGB is
/// brought in with the gamut mapping of CSS Color 4: in OkLCh, the chroma
/// goes down until the cut color is near enough (deltaE OK below 0.02).
fn gamut_map(space: Space, c: [f64; 3]) -> [f64; 3] {
    let inside = |rgb: &[f64; 3]| rgb.iter().all(|v| (-1e-5..=1.0 + 1e-5).contains(v));
    let rgb = space.to_srgb(c);
    if inside(&rgb) || rgb.iter().any(|v| !v.is_finite()) {
        return rgb;
    }
    let [l, chroma, h] = Space::Oklch.of_xyz(space.to_xyz(c));
    if l >= 1.0 {
        return [1.0; 3];
    }
    if l <= 0.0 {
        return [0.0; 3];
    }
    let clip = |rgb: [f64; 3]| rgb.map(|v| v.clamp(0.0, 1.0));
    let oklab = |rgb: [f64; 3]| Space::Oklab.of_xyz(Space::Srgb.to_xyz(rgb));
    // (deltaE OK: the distance in Oklab)
    let delta = |a: [f64; 3], b: [f64; 3]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
    const JND: f64 = 0.02;
    let at = |chroma: f64| Space::Srgb.of_xyz(Space::Oklch.to_xyz([l, chroma, h]));
    let mut clipped = clip(rgb);
    if delta(oklab(clipped), from_polar([l, chroma, h])) < JND {
        return clipped;
    }
    let (mut min, mut max, mut min_inside) = (0.0, chroma, true);
    while max - min > 1e-4 {
        let mid = (min + max) / 2.0;
        let now = at(mid);
        if min_inside && inside(&now) {
            min = mid;
            continue;
        }
        clipped = clip(now);
        let e = delta(oklab(clipped), from_polar([l, mid, h]));
        if e < JND {
            if JND - e < 1e-4 {
                return clipped;
            }
            min_inside = false;
            min = mid;
        } else {
            max = mid;
        }
    }
    clipped
}

// ---------------------------------------------------------------------------
// Channel values: numbers, percentages, angles, `none`, keywords and calc()

/// What the channels of a color function mean.
struct Form {
    space: Space,
    /// The keywords of relative colors (`r g b`, `l c h` ...).
    keys: [&'static str; 3],
    /// What 100% is, per channel, in the function's own numbers.
    full: [f64; 3],
    /// The function's numbers times this give the channels of [`Col`].
    scale: [f64; 3],
    /// Bounds of each channel (lightness, chroma, the channels of `rgb()`).
    clamp: [(f64, f64); 3],
}

const ANY: (f64, f64) = (f64::NEG_INFINITY, f64::INFINITY);

fn form(name: &str) -> Option<Form> {
    let rgb = Form { space: Space::Srgb, keys: ["r", "g", "b"], full: [255.0; 3], scale: [1.0 / 255.0; 3], clamp: [(0.0, 255.0); 3] };
    let hsl = |space, keys| Form { space, keys, full: [0.0, 100.0, 100.0], scale: [1.0, 0.01, 0.01], clamp: [ANY, (0.0, 100.0), (0.0, 100.0)] };
    Some(match name {
        "rgb" | "rgba" => rgb,
        "hsl" | "hsla" => hsl(Space::Hsl, ["h", "s", "l"]),
        "hwb" => hsl(Space::Hwb, ["h", "w", "b"]),
        "lab" => Form { space: Space::Lab, keys: ["l", "a", "b"], full: [100.0, 125.0, 125.0], scale: [1.0; 3], clamp: [(0.0, 100.0), ANY, ANY] },
        "lch" => Form { space: Space::Lch, keys: ["l", "c", "h"], full: [100.0, 150.0, 0.0], scale: [1.0; 3], clamp: [(0.0, 100.0), (0.0, f64::INFINITY), ANY] },
        "oklab" => Form { space: Space::Oklab, keys: ["l", "a", "b"], full: [1.0, 0.4, 0.4], scale: [1.0; 3], clamp: [(0.0, 1.0), ANY, ANY] },
        "oklch" => Form { space: Space::Oklch, keys: ["l", "c", "h"], full: [1.0, 0.4, 0.0], scale: [1.0; 3], clamp: [(0.0, 1.0), (0.0, f64::INFINITY), ANY] },
        _ => return None,
    })
}

/// The form of `color(<space> ...)`: 100% is 1 in every channel.
fn color_form(space: Space) -> Option<Form> {
    let keys = match space {
        Space::XyzD50 | Space::XyzD65 => ["x", "y", "z"],
        Space::Srgb | Space::SrgbLinear | Space::DisplayP3 | Space::A98 | Space::ProPhoto | Space::Rec2020 => ["r", "g", "b"],
        _ => return None,
    };
    Some(Form { space, keys, full: [1.0; 3], scale: [1.0; 3], clamp: [ANY; 3] })
}

/// One channel: `none` (NaN), a number, a percentage of `full`, an angle in
/// degrees when `hue`, a keyword of `keys`, or math of these (`calc()`,
/// `min()`, `max()`, `clamp()`, `round()`, `mod()`, `rem()`, `abs()`,
/// `sign()`, `pow()`, `sqrt()`, `hypot()`, `log()`, `exp()` and the
/// trigonometric functions).
fn channel(word: &str, keys: &[(&str, f64)], full: f64, hue: bool) -> Option<f64> {
    if word == "none" {
        return Some(f64::NAN);
    }
    let mut calc = Calc { s: word.as_bytes(), i: 0, keys, full, hue };
    let v = calc.sum()?;
    calc.space();
    (calc.i == calc.s.len() && v.is_finite()).then_some(v)
}

/// `round(how, v, step)` of CSS: `nearest` (halves go up), `up`, `down`
/// or `to-zero`, to a multiple of `step`.
fn round(how: &str, v: f64, step: f64) -> f64 {
    if step == 0.0 {
        return f64::NAN;
    }
    let n = v / step;
    let n = match how {
        "up" => n.ceil(),
        "down" => n.floor(),
        "to-zero" => n.trunc(),
        _ => (n + 0.5).floor(),
    };
    n * step
}

/// A small reader of channel math.
struct Calc<'a> {
    s: &'a [u8],
    i: usize,
    keys: &'a [(&'a str, f64)],
    full: f64,
    hue: bool,
}

impl Calc<'_> {
    fn space(&mut self) {
        while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) {
            self.i += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.space();
        self.s.get(self.i).copied()
    }

    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            match self.peek() {
                Some(b'+') => {
                    self.i += 1;
                    v += self.product()?;
                }
                Some(b'-') => {
                    self.i += 1;
                    v -= self.product()?;
                }
                _ => return Some(v),
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut v = self.unit()?;
        loop {
            match self.peek() {
                Some(b'*') => {
                    self.i += 1;
                    v *= self.unit()?;
                }
                Some(b'/') => {
                    self.i += 1;
                    v /= self.unit()?;
                }
                _ => return Some(v),
            }
        }
    }

    fn unit(&mut self) -> Option<f64> {
        match self.peek()? {
            b'(' => {
                self.i += 1;
                let v = self.sum()?;
                (self.peek()? == b')').then(|| self.i += 1)?;
                Some(v)
            }
            b'0'..=b'9' | b'.' | b'+' | b'-' => self.number(),
            c if c.is_ascii_alphabetic() => {
                let start = self.i;
                while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'-') {
                    self.i += 1;
                }
                let name = std::str::from_utf8(&self.s[start..self.i]).ok()?;
                if self.s.get(self.i) == Some(&b'(') {
                    self.i += 1;
                    // (`round()` may start with how it rounds)
                    let mut how = "nearest";
                    if name == "round" {
                        self.space();
                        for word in ["nearest", "up", "down", "to-zero"] {
                            if self.s[self.i..].starts_with(word.as_bytes()) && self.s[self.i + word.len()..].iter().find(|c| !c.is_ascii_whitespace()) == Some(&b',') {
                                how = word;
                                self.i += word.len();
                                self.peek();
                                self.i += 1;
                            }
                        }
                    }
                    let mut args = vec![self.sum()?];
                    while self.peek()? == b',' {
                        self.i += 1;
                        args.push(self.sum()?);
                    }
                    (self.peek()? == b')').then(|| self.i += 1)?;
                    return match (name, &args[..]) {
                        ("calc", [v]) => Some(*v),
                        ("min", _) => args.iter().copied().reduce(f64::min),
                        ("max", _) => args.iter().copied().reduce(f64::max),
                        ("clamp", [lo, v, hi]) => Some(v.min(*hi).max(*lo)),
                        ("round", [v]) => Some(round(how, *v, 1.0)),
                        ("round", [v, step]) => Some(round(how, *v, *step)),
                        ("mod", [a, b]) => Some(a - b * (a / b).floor()),
                        ("rem", [a, b]) => Some(a % b),
                        ("abs", [v]) => Some(v.abs()),
                        ("sign", [v]) => Some(if *v == 0.0 { 0.0 } else { v.signum() }),
                        ("pow", [a, b]) => Some(a.powf(*b)),
                        ("sqrt", [v]) => Some(v.sqrt()),
                        ("hypot", _) => Some(args.iter().map(|v| v * v).sum::<f64>().sqrt()),
                        ("log", [v]) => Some(v.ln()),
                        ("log", [v, base]) => Some(v.ln() / base.ln()),
                        ("exp", [v]) => Some(v.exp()),
                        // (in a hue an angle is in degrees; elsewhere a
                        // plain number is in radians, as in CSS)
                        ("sin" | "cos" | "tan", [v]) => {
                            let r = if self.hue { v.to_radians() } else { *v };
                            Some(match name {
                                "sin" => r.sin(),
                                "cos" => r.cos(),
                                _ => r.tan(),
                            })
                        }
                        ("asin" | "acos" | "atan" | "atan2", _) => {
                            let r = match (name, &args[..]) {
                                ("asin", [v]) => v.asin(),
                                ("acos", [v]) => v.acos(),
                                ("atan", [v]) => v.atan(),
                                ("atan2", [y, x]) => y.atan2(*x),
                                _ => return None,
                            };
                            Some(if self.hue { r.to_degrees() } else { r })
                        }
                        _ => None,
                    };
                }
                match name {
                    "pi" => Some(std::f64::consts::PI),
                    "e" => Some(std::f64::consts::E),
                    _ => self.keys.iter().find(|(k, _)| *k == name).map(|(_, v)| *v),
                }
            }
            _ => None,
        }
    }

    /// A number with its unit: `%` is a share of `full`, an angle is in
    /// degrees (only for a hue).
    fn number(&mut self) -> Option<f64> {
        let start = self.i;
        let at = |i: usize| self.s.get(i).copied();
        let mut i = self.i;
        if matches!(at(i), Some(b'+' | b'-')) {
            i += 1;
        }
        while at(i).is_some_and(|c| c.is_ascii_digit() || c == b'.') {
            i += 1;
        }
        if matches!(at(i), Some(b'e' | b'E')) && (at(i + 1).is_some_and(|c| c.is_ascii_digit()) || matches!(at(i + 1), Some(b'+' | b'-')) && at(i + 2).is_some_and(|c| c.is_ascii_digit())) {
            i += 2;
            while at(i).is_some_and(|c| c.is_ascii_digit()) {
                i += 1;
            }
        }
        let v: f64 = std::str::from_utf8(&self.s[start..i]).ok()?.parse().ok()?;
        let unit_start = i;
        while at(i).is_some_and(|c| c.is_ascii_alphabetic() || c == b'%') {
            i += 1;
        }
        self.i = i;
        match &self.s[unit_start..i] {
            b"" => Some(v),
            b"%" if !self.hue => Some(v / 100.0 * self.full),
            b"deg" if self.hue => Some(v),
            b"grad" if self.hue => Some(v * 0.9),
            b"rad" if self.hue => Some(v.to_degrees()),
            b"turn" if self.hue => Some(v * 360.0),
            _ => None,
        }
    }
}

/// The words inside a color function: split on spaces and commas outside
/// parentheses; a `/` outside them is a word of its own.
fn words(s: &str) -> Vec<&str> {
    let (mut depth, mut start, mut out) = (0i32, 0, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ' ' | ',' | '\t' | '\n' | '/' if depth == 0 => {
                if start < i {
                    out.push(&s[start..i]);
                }
                if c == '/' {
                    out.push("/");
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

// ---------------------------------------------------------------------------
// The color functions

/// A color inside a color function (the origin of a relative color, a
/// color of `color-mix()` or `light-dark()`): `currentColor` too.
fn operand(s: &str) -> Option<Col> {
    let s = s.trim();
    if s == "currentcolor" {
        return Some(Col::srgb(context(READ_CURRENT).current));
    }
    if s.ends_with(')')
        && let Some(col) = parse(s)
    {
        return Some(col);
    }
    parse_color(s).map(Col::srgb)
}

/// `hsl()`, `hwb()`, `lab()`, `lch()`, `oklab()`, `oklch()`, `color()`,
/// `color-mix()`, `light-dark()`, `-rf-accent()` and the relative forms
/// (`rgb(from ...)`).
/// `s` is lowercase. Gives straight alpha 0xAARRGGBB.
pub(crate) fn function(s: &str) -> Option<u32> {
    parse(s).map(|c| c.pack())
}

fn parse(s: &str) -> Option<Col> {
    let (name, inner) = s.split_once('(')?;
    let inner = inner.strip_suffix(')')?;
    match name.trim_end() {
        "color-mix" => color_mix(inner),
        // renderfi's: the accent color of the node, else the color given,
        // else (a theme variable that is no color: invalid at computed-value
        // time) the default accent, so a skin's control keeps its look
        "-rf-accent" => match context(READ_ACCENT).accent {
            Some(a) => Some(Col::srgb(a)),
            None => Some(operand(inner).unwrap_or(Col::srgb(DEFAULT_ACCENT))),
        },
        // `contrast-color(c)` (CSS Color 5): white or black, the one with
        // more contrast to `c` (WCAG 2), white when they are even
        "contrast-color" => {
            let c = operand(inner)?.pack();
            let lin = |s: u32| {
                let v = ((c >> s) & 0xff) as f64 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            let l = 0.2126 * lin(16) + 0.7152 * lin(8) + 0.0722 * lin(0);
            let (white, black) = (1.05 / (l + 0.05), (l + 0.05) / 0.05);
            Some(Col::srgb(if white >= black { 0xffff_ffff } else { 0xff00_0000 }))
        }
        "light-dark" => {
            let parts = split_commas(inner);
            let [light, dark] = parts[..] else { return None };
            let (light, dark) = (operand(light)?, operand(dark)?);
            Some(if context(READ_SCHEME).dark { dark } else { light })
        }
        "color" => {
            let w = words(inner);
            let (origin, rest) = relative(&w)?;
            let space = Space::named(rest.first()?)?;
            channels(&color_form(space)?, origin, &rest[1..])
        }
        name => {
            let form = form(name)?;
            let w = words(inner);
            let (origin, rest) = relative(&w)?;
            channels(&form, origin, rest)
        }
    }
}

/// `from <color>` at the start: the origin color and the other words.
fn relative<'a, 'b>(w: &'b [&'a str]) -> Option<(Option<Col>, &'b [&'a str])> {
    match w {
        ["from", origin, rest @ ..] => Some((Some(operand(origin)?), rest)),
        _ => Some((None, w)),
    }
}

/// The channels and the alpha of a color function: `a b c`, `a b c / alpha`,
/// or `a, b, c, alpha` (the old form with commas).
fn channels(form: &Form, origin: Option<Col>, w: &[&str]) -> Option<Col> {
    let (chan, alpha) = match w {
        [a, b, c] => ([*a, *b, *c], None),
        [a, b, c, "/", alpha] => ([*a, *b, *c], Some(*alpha)),
        [a, b, c, alpha] if origin.is_none() && *alpha != "/" => ([*a, *b, *c], Some(*alpha)),
        _ => return None,
    };
    let hue = form.space.hue();
    // the keywords of a relative color: the origin's channels in this form
    let keys: Vec<(&str, f64)> = match origin {
        Some(o) => {
            let c = o.channels_in(form.space);
            let mut keys: Vec<(&str, f64)> = (0..3).map(|i| (form.keys[i], if c[i].is_nan() { 0.0 } else { c[i] / form.scale[i] })).collect();
            keys.push(("alpha", if o.alpha.is_nan() { 0.0 } else { o.alpha }));
            keys
        }
        None => Vec::new(),
    };
    let mut c = [0.0; 3];
    for i in 0..3 {
        let v = channel(chan[i], &keys, form.full[i], hue == Some(i))?;
        let (lo, hi) = form.clamp[i];
        c[i] = if hue == Some(i) { v.rem_euclid(360.0) } else { v.clamp(lo, hi) * form.scale[i] };
    }
    let alpha = match alpha {
        Some(a) => channel(a, &keys, 1.0, false)?,
        None => origin.map_or(1.0, |o| o.alpha),
    };
    Some(Col { space: form.space, c, alpha: if alpha.is_nan() { alpha } else { alpha.clamp(0.0, 1.0) } })
}

/// How a hue goes from one color to the other (CSS Color 4).
#[derive(Clone, Copy)]
enum HueWay {
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

/// The start of `color-mix()`: `in <space> [<way> hue]`.
fn mix_method(s: &str) -> Option<(Space, HueWay)> {
    let words: Vec<&str> = s.strip_prefix("in ")?.split_ascii_whitespace().collect();
    let space = Space::named(words.first()?)?;
    let way = match words[1..] {
        [] => HueWay::Shorter,
        [way, "hue"] if space.hue().is_some() => match way {
            "shorter" => HueWay::Shorter,
            "longer" => HueWay::Longer,
            "increasing" => HueWay::Increasing,
            "decreasing" => HueWay::Decreasing,
            _ => return None,
        },
        _ => return None,
    };
    Some((space, way))
}

/// `color-mix([in <space> [<way> hue],] a [p%], b [p%])` (CSS Color 5),
/// mixed with premultiplied alpha. Without `in`, the colors mix in Oklab.
/// Shares that add up to more than 100% are scaled down; less than 100%
/// makes the result more transparent. A channel that is `none` in one
/// color (in the same space) takes the other color's value.
fn color_mix(inner: &str) -> Option<Col> {
    let parts = split_commas(inner);
    let first = parts.first()?.trim();
    let (space, way, colors) = if first.starts_with("in ") {
        let (space, way) = mix_method(first)?;
        (space, way, &parts[1..])
    } else {
        (Space::Oklab, HueWay::Shorter, &parts[..])
    };
    let [one, two] = colors else { return None };
    let item = |part: &str| -> Option<(Col, Option<f64>)> {
        let part = part.trim();
        // the percentage is before or after the color
        let (color, share) = match part.rsplit_once(' ') {
            Some((c, p)) if p.ends_with('%') && !p.contains('(') => (c, Some(p)),
            _ => match part.split_once(' ') {
                Some((p, c)) if p.ends_with('%') && !p.contains('(') => (c, Some(p)),
                _ => (part, None),
            },
        };
        let share = match share {
            Some(p) => Some(p.strip_suffix('%')?.parse::<f64>().ok().filter(|v| (0.0..=100.0).contains(v))? / 100.0),
            None => None,
        };
        Some((operand(color)?, share))
    };
    let ((c1, p1), (c2, p2)) = (item(one)?, item(two)?);
    let (p1, p2) = match (p1, p2) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => (a, 1.0 - a),
        (None, Some(b)) => (1.0 - b, b),
        (None, None) => (0.5, 0.5),
    };
    let total = p1 + p2;
    if total <= 0.0 {
        return None;
    }
    // (the weight of the second color)
    let t = p2 / total;
    let alpha_of = |c: &Col| if c.alpha.is_nan() { 0.0 } else { c.alpha };
    let (a1, a2) = (alpha_of(&c1), alpha_of(&c2));
    let alpha = a1 + (a2 - a1) * t;
    if alpha <= 0.0 {
        return Some(Col { space: Space::Srgb, c: [0.0; 3], alpha: 0.0 });
    }
    let (x, y) = (c1.channels_in(space), c2.channels_in(space));
    let mut out = [0.0; 3];
    for i in 0..3 {
        // a channel that is missing (or a hue that means nothing) takes the other one
        let (v1, v2) = match (x[i].is_nan(), y[i].is_nan()) {
            (true, true) => (f64::NAN, f64::NAN),
            (true, false) => (y[i], y[i]),
            (false, true) => (x[i], x[i]),
            _ => (x[i], y[i]),
        };
        if v1.is_nan() {
            out[i] = f64::NAN;
        } else if space.hue() == Some(i) {
            let d = v2 - v1;
            let d = match way {
                HueWay::Shorter if d > 180.0 => d - 360.0,
                HueWay::Shorter if d < -180.0 => d + 360.0,
                HueWay::Longer if (0.0..180.0).contains(&d) && d != 0.0 => d - 360.0,
                HueWay::Longer if (-180.0..0.0).contains(&d) => d + 360.0,
                HueWay::Increasing if d < 0.0 => d + 360.0,
                HueWay::Decreasing if d > 0.0 => d - 360.0,
                _ => d,
            };
            out[i] = (v1 + d * t).rem_euclid(360.0);
        } else {
            // premultiplied: each color counts by its alpha
            out[i] = (v1 * a1 + (v2 * a2 - v1 * a1) * t) / alpha;
        }
    }
    Some(Col { space, c: out, alpha: alpha * total.min(1.0) })
}

/// Split on commas that are not inside parentheses.
fn split_commas(s: &str) -> Vec<&str> {
    let (mut depth, mut start, mut out) = (0, 0, Vec::new());
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_sorted_and_found() {
        assert!(NAMED.windows(2).all(|w| w[0].0 < w[1].0), "the list must stay sorted");
        assert_eq!(NAMED.len(), 148);
        assert_eq!(parse_color("navy"), Some(0xFF00_0080));
        assert_eq!(parse_color("RebeccaPurple"), Some(0xFF66_3399));
        assert_eq!(parse_color("transparent"), Some(0));
        assert_eq!(parse_color("nocolor"), None);
    }

    #[test]
    fn hsl_and_hwb() {
        assert_eq!(parse_color("hsl(0, 100%, 50%)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("hsl(120 100% 50%)"), Some(0xFF00_FF00));
        assert_eq!(parse_color("hsl(240deg 100% 50% / 50%)"), Some(0x8000_00FF));
        assert_eq!(parse_color("hsla(0, 0%, 50%, 0.5)"), Some(0x8080_8080));
        assert_eq!(parse_color("hsl(0.5turn 100% 25%)"), Some(0xFF00_8080));
        assert_eq!(parse_color("hsl(210, 50%, 40%)"), Some(0xFF33_6699));
        assert_eq!(parse_color("hwb(0 0% 0%)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("hwb(120 20% 40%)"), Some(0xFF33_9933));
        assert_eq!(parse_color("hwb(0 80% 80% / 0.5)"), Some(0x8080_8080));
        assert_eq!(parse_color("hsl(0, 100%)"), None);
    }

    #[test]
    fn ok_spaces() {
        // lightness from 0 to 1 or as a percentage, chroma, hue
        assert_eq!(parse_color("oklch(0.628 0.2577 29.23)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("oklch(62.8% 0.2577 29.23deg / 50%)"), Some(0x80FF_0000));
        assert_eq!(parse_color("oklch(1 0 0)"), Some(0xFFFF_FFFF));
        assert_eq!(parse_color("oklch(0 0 0)"), Some(0xFF00_0000));
        assert_eq!(parse_color("oklch(0.452 0.3132 264.05)"), Some(0xFF00_00FF));
        assert_eq!(parse_color("oklch(50% 0 none)"), parse_color("oklab(0.5 0 0)"));
        assert_eq!(parse_color("oklab(0.628 0.2249 0.1258)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("oklab(100% 0 0 / 0.5)"), Some(0x80FF_FFFF));
        // a color outside sRGB is cut to it
        assert_eq!(parse_color("oklch(0.7 0.4 150)").map(|c| c >> 24), Some(0xFF));
        assert_eq!(parse_color("oklch(0.5 0.1)"), None);
        assert_eq!(parse_color("oklch(2 5 NaN)"), None);
    }

    #[test]
    fn mixes() {
        assert_eq!(parse_color("color-mix(in srgb, red, blue)"), Some(0xFF80_0080));
        assert_eq!(parse_color("color-mix(in srgb, white 25%, black)"), Some(0xFF40_4040));
        assert_eq!(parse_color("color-mix(in srgb, black, 25% white)"), Some(0xFF40_4040));
        assert_eq!(parse_color("color-mix(in srgb, red, transparent)"), Some(0x80FF_0000));
        assert_eq!(parse_color("color-mix(in srgb, rgb(0, 0, 0) 50%, #fff 50%)"), Some(0xFF80_8080));
        assert_eq!(parse_color("color-mix(in cmyk, red, blue)"), None, "not a space it knows");
        assert_eq!(parse_color("color-mix(in srgb longer hue, red, blue)"), None, "srgb has no hue");
        assert_eq!(parse_color("color-mix(in srgb, red 0%, blue 0%)"), None);
        // shares over 100% are scaled down, under 100% make it transparent
        assert_eq!(parse_color("color-mix(in srgb, red 80%, blue 80%)"), Some(0xFF80_0080));
        assert_eq!(parse_color("color-mix(in srgb, red 20%, blue 20%)"), Some(0x6680_0080));
    }

    #[test]
    fn mixes_in_other_spaces() {
        let mix = |s: &str| parse_color(&format!("color-mix({s})")).map(|c| format!("{c:08x}"));
        // the ends are the colors themselves
        for space in ["srgb-linear", "oklab", "oklch", "hsl", "hwb"] {
            assert_eq!(mix(&format!("in {space}, #336699 100%, red")).as_deref(), Some("ff336699"), "{space}");
            assert_eq!(mix(&format!("in {space}, #336699, red 100%")).as_deref(), Some("ffff0000"), "{space}");
        }
        assert_eq!(mix("in srgb-linear, black, white").as_deref(), Some("ffbcbcbc"));
        assert_eq!(mix("in oklab, black, white").as_deref(), Some("ff636363"));
        assert_eq!(mix("in oklch, black, white").as_deref(), Some("ff636363"), "two grays: no hue");
        // red (0) and blue (240): the shorter way goes through 300 (magenta)
        assert_eq!(mix("in hsl, red, blue").as_deref(), Some("ffff00ff"));
        assert_eq!(mix("in hsl longer hue, red, blue").as_deref(), Some("ff00ff00"));
        assert_eq!(mix("in hsl increasing hue, red, blue").as_deref(), Some("ff00ff00"));
        assert_eq!(mix("in hsl decreasing hue, red, blue").as_deref(), Some("ffff00ff"));
        assert_eq!(mix("in hwb, red, blue").as_deref(), Some("ffff00ff"));
        // a gray has no hue: the other color gives it
        assert_eq!(mix("in hsl, white, red").as_deref(), Some("ffdf9f9f"), "hsl(0 50% 75%)");
        let (polar, flat) = (mix("in oklch, red, blue").unwrap(), mix("in oklab, red, blue").unwrap());
        assert!(polar != flat && polar.starts_with("ff"), "{polar} {flat}: the hue keeps the color bright");
        // premultiplied: a transparent color adds no hue of its own
        assert_eq!(mix("in oklab, red, transparent").as_deref(), Some("80ff0000"));
        assert_eq!(mix("in hsl, red, transparent").as_deref(), Some("80ff0000"));
    }

    /// The channels of `a` and `b` differ by at most `by` (of 255).
    fn near(a: Option<u32>, b: u32, by: i32) -> bool {
        let Some(a) = a else { return false };
        (0..4).all(|i| (((a >> (i * 8)) & 0xFF) as i32 - ((b >> (i * 8)) & 0xFF) as i32).abs() <= by)
    }

    #[test]
    fn lab_and_lch() {
        // the sample values of CSS Color 4: sRGB red, white, black
        assert!(near(parse_color("lab(54.29 80.82 69.88)"), 0xFFFF_0000, 1));
        assert!(near(parse_color("lab(54.29% 64.66% 55.9%)"), 0xFFFF_0000, 1), "100% is 100 for L and 125 for a and b");
        assert!(near(parse_color("lch(54.29 106.84 40.85)"), 0xFFFF_0000, 1));
        assert!(near(parse_color("lch(54.29 106.84 40.85deg / 0.5)"), 0x80FF_0000, 1));
        assert_eq!(parse_color("lab(100 0 0)"), Some(0xFFFF_FFFF));
        assert_eq!(parse_color("lab(0 0 0)"), Some(0xFF00_0000));
        assert_eq!(parse_color("lch(50% 0 none)"), parse_color("lab(50 0 0)"));
        // a mid gray of Lab: L 50 is sRGB 119
        assert_eq!(parse_color("lab(50 0 0)"), Some(0xFF77_7777));
        // L is cut to 0 to 100, a negative chroma to 0
        assert_eq!(parse_color("lab(150 0 0)"), Some(0xFFFF_FFFF));
        assert_eq!(parse_color("lch(50 -10 0)"), parse_color("lab(50 0 0)"));
        assert_eq!(parse_color("lab(50 20)"), None);
        assert_eq!(parse_color("lab(50 20 20 20 20)"), None);
        // lab(50 20 20) is rgb(158 105 86)
        assert!(near(parse_color("lab(50 20 20)"), 0xFF9E_6956, 1));
    }

    #[test]
    fn the_color_function() {
        assert_eq!(parse_color("color(srgb 1 0 0)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("color(srgb 100% 0% 50% / 50%)"), Some(0x80FF_0080));
        assert_eq!(parse_color("color(srgb-linear 0.5 0.5 0.5)"), Some(0xFFBC_BCBC));
        // sRGB red in the other spaces (CSS Color 4 sample values)
        assert!(near(parse_color("color(display-p3 0.9175 0.2003 0.1386)"), 0xFFFF_0000, 1));
        assert!(near(parse_color("color(rec2020 0.7919 0.231 0.0739)"), 0xFFFF_0000, 1));
        assert!(near(parse_color("color(prophoto-rgb 0.7022 0.2757 0.1036)"), 0xFFFF_0000, 1));
        assert!(near(parse_color("color(xyz-d65 0.4124 0.2126 0.0193)"), 0xFFFF_0000, 1));
        assert!(near(parse_color("color(xyz 0.4124 0.2126 0.0193)"), 0xFFFF_0000, 1));
        assert!(near(parse_color("color(xyz-d50 0.4360 0.2225 0.0139)"), 0xFFFF_0000, 1));
        // Adobe RGB has the red and blue of sRGB
        assert!(near(parse_color("color(a98-rgb 0.8584 0 0)"), 0xFFFF_0000, 1));
        assert_eq!(parse_color("color(xyz-d65 0.9505 1 1.089)"), Some(0xFFFF_FFFF));
        assert_eq!(parse_color("color(cmyk 1 0 0)"), None);
        assert_eq!(parse_color("color(srgb 1 0)"), None);
    }

    #[test]
    fn colors_outside_srgb_are_mapped_in() {
        // P3 red: the chroma goes down until it fits; the hue stays red
        let red = parse_color("color(display-p3 1 0 0)").unwrap();
        assert_eq!(red >> 24, 0xFF);
        assert!((red >> 16) & 0xFF >= 0xF0 && red & 0xFFFF < 0x2020, "{red:08x}");
        let green = parse_color("color(display-p3 0 1 0)").unwrap();
        assert!((green >> 8) & 0xFF >= 0xE0 && (green >> 16) & 0xFF < 0x40, "{green:08x}");
        // too light, too dark
        assert_eq!(parse_color("oklch(1.2 0.4 150)"), Some(0xFFFF_FFFF));
        assert_eq!(parse_color("lab(0 100 100)").map(|c| c & 0xFFFFFF), Some(0));
        // every channel is a real color
        for s in ["lab(50 200 -200)", "lch(70 250 300)", "color(rec2020 2 -1 0.5)", "oklch(0.5 1 30)", "color(xyz 5 5 5)"] {
            assert!(parse_color(s).is_some_and(|c| c >> 24 == 0xFF), "{s}");
        }
    }

    #[test]
    fn relative_colors() {
        assert_eq!(parse_color("rgb(from red r g b)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("rgb(from #336699 calc(r * 2) g b / 50%)"), Some(0x8066_6699));
        assert_eq!(parse_color("rgb(from rgb(10 20 30 / 0.5) b g r)"), Some(0x801E_140A), "the alpha of the origin stays");
        assert_eq!(parse_color("rgb(from red r g b / calc(alpha / 2))"), Some(0x80FF_0000));
        assert_eq!(parse_color("hsl(from red calc(h + 120) s l)"), Some(0xFF00_FF00));
        assert_eq!(parse_color("hsl(from red h s calc(l / 2))"), Some(0xFF80_0000));
        assert_eq!(parse_color("rgb(round(up, 254.2) abs(-0) calc(255 * sign(-1) + 255))"), Some(0xFFFF_0000));
        assert_eq!(parse_color("rgb(from red r mod(260, 255) calc(pow(2, 8) - hypot(0, 1)))"), Some(0xFFFF_05FF));
        assert_eq!(parse_color("hsl(from red calc(atan2(1, 0) * 0 + 120) s l)"), Some(0xFF00_FF00));
        assert_eq!(parse_color("hsl(calc(asin(1) + 30) 100% 50%)"), Some(0xFF00_FF00), "asin(1) is 90 degrees in a hue");
        assert_eq!(parse_color("hwb(from red h 0 50)"), Some(0xFF80_0000));
        assert!(near(parse_color("lab(from red l a b)"), 0xFFFF_0000, 1));
        assert!(near(parse_color("lch(from red l c h)"), 0xFFFF_0000, 1));
        assert!(near(parse_color("oklab(from red l a b)"), 0xFFFF_0000, 1));
        assert!(near(parse_color("oklch(from red l c h)"), 0xFFFF_0000, 1));
        assert_eq!(parse_color("oklch(from red l 0 h)"), parse_color("oklch(from red l 0 none)"));
        assert_eq!(parse_color("oklch(from white calc(l - 1) c h)"), Some(0xFF00_0000));
        assert_eq!(parse_color("oklch(from oklch(0.5 0.1 120) calc(l + 0.1) c calc(h + 30deg))"), parse_color("oklch(0.6 0.1 150)"));
        assert_eq!(parse_color("oklch(from oklch(0.5 0.1 120) max(l, 0.7) min(c, 0.05) clamp(0, h, 90))"), parse_color("oklch(0.7 0.05 90)"));
        for space in ["srgb", "srgb-linear", "display-p3", "a98-rgb", "prophoto-rgb", "rec2020"] {
            assert!(near(parse_color(&format!("color(from #336699 {space} r g b)")), 0xFF33_6699, 1), "{space}");
        }
        for space in ["xyz", "xyz-d50", "xyz-d65"] {
            assert!(near(parse_color(&format!("color(from #336699 {space} x y z)")), 0xFF33_6699, 1), "{space}");
        }
        assert_eq!(parse_color("color(from red srgb calc(r / 2) g b)"), Some(0xFF80_0000));
        assert_eq!(parse_color("rgb(from red x g b)"), None, "x is no channel of rgb");
        assert_eq!(parse_color("rgb(from nocolor r g b)"), None);
        assert_eq!(parse_color("rgb(from red r g)"), None);
    }

    #[test]
    fn current_color_and_light_dark_read_the_context() {
        let cx = |current: u32, dark: bool| ColorContext { current, dark, accent: None };
        let (c, read) = with_context(cx(0xFF00_00FF, false), || parse_color("rgb(from currentColor r g b / 50%)"));
        assert_eq!((c, read), (Some(0x8000_00FF), READ_CURRENT));
        let (c, _) = with_context(cx(0xFF00_00FF, false), || parse_color("color-mix(in srgb, currentcolor, red)"));
        assert_eq!(c, Some(0xFF80_0080));
        let (light, read) = with_context(cx(0, false), || parse_color("light-dark(black, white)"));
        assert_eq!((light, read), (Some(0xFF00_0000), READ_SCHEME));
        let (dark, _) = with_context(cx(0, true), || parse_color("light-dark(black, white)"));
        assert_eq!(dark, Some(0xFFFF_FFFF));
        let (nested, _) = with_context(cx(0, true), || parse_color("color-mix(in srgb, light-dark(red, blue), white 0%)"));
        assert_eq!(nested, Some(0xFF00_00FF));
        assert_eq!(parse_color("light-dark(black)"), None);
        assert_eq!(parse_color("light-dark(black, nocolor)"), None, "both sides must be colors");
        // a plain color reads nothing
        assert_eq!(with_context(cx(0, true), || parse_color("red")).1, 0);
        // outside a context: currentColor is black, the side is light
        assert_eq!(parse_color("light-dark(red, blue)"), Some(0xFFFF_0000));
        assert_eq!(parse_color("rgb(from currentcolor r g b)"), Some(0xFF00_0000));
        // the accent color, else the color given
        assert_eq!(parse_color("-rf-accent(#4a8cff)"), Some(0xFF4A_8CFF));
        let accent = ColorContext { accent: Some(0xFFFF_0000), ..ColorContext::default() };
        assert_eq!(with_context(accent, || parse_color("-rf-accent(#4a8cff)")), (Some(0xFFFF_0000), READ_ACCENT));
        assert_eq!(with_context(accent, || with_current(0xFF00_FF00, || parse_color("color-mix(in srgb, -rf-accent(blue), currentcolor)"))).0, Some(0xFF80_8000));
        // what var() put in is no color (a page's `--rf-accent: 0 156 171`):
        // the accent color, else the default accent
        assert_eq!(parse_color("-rf-accent(0 156 171)"), Some(DEFAULT_ACCENT));
        assert_eq!(with_context(accent, || parse_color("-rf-accent(0 156 171)")).0, Some(0xFFFF_0000));
    }

    #[test]
    fn mixes_in_the_new_spaces() {
        let mix = |s: &str| parse_color(&format!("color-mix({s})"));
        for space in ["lab", "lch", "display-p3", "a98-rgb", "prophoto-rgb", "rec2020", "xyz", "xyz-d50", "xyz-d65"] {
            assert!(near(mix(&format!("in {space}, #336699 100%, red")), 0xFF33_6699, 1), "{space}");
            assert!(near(mix(&format!("in {space}, #336699, red 100%")), 0xFFFF_0000, 1), "{space}");
        }
        // XYZ is linear light: the same mix as linear sRGB
        assert_eq!(mix("in xyz, red, blue"), mix("in srgb-linear, red, blue"));
        assert_eq!(mix("in xyz-d50, red, blue"), mix("in srgb-linear, red, blue"));
        // without a space: Oklab
        assert_eq!(mix("red, blue"), mix("in oklab, red, blue"));
        assert_eq!(mix("in lch longer hue, red, blue").map(|c| c >> 24), Some(0xFF));
        // a missing channel takes the other color's
        assert_eq!(mix("in srgb, color(srgb none 0 0), color(srgb 1 0 0)"), Some(0xFFFF_0000));
        assert_eq!(mix("in oklch, oklch(0.6 0.2 none), oklch(0.6 0.2 30)"), parse_color("oklch(0.6 0.2 30)"));
        // the share may come before a color with spaces in it
        assert_eq!(mix("in srgb, 25% rgb(255 255 255), black"), Some(0xFF40_4040));
    }
}
