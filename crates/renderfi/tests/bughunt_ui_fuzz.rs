//! Bug hunt 2026-11-28: a random UI built through the public API, with
//! hard values in every CSS property. Each case builds a tree, updates at
//! odd window sizes, draws on the CPU, sends input, changes the tree and
//! moves the clock. Nothing may panic.
//!
//! A case prints its number when it fails. Run one case again with
//! `RF_ONLY=<case>`. A longer run:
//! `RF_SEED=7 RF_CASES=20000 cargo test -p renderfi --test bughunt_ui_fuzz -- --nocapture`

use renderfi::{Input, Key, Modifiers, NodeId, PointerButton, PointerEvent, PointerKind, PointerPhase, ScrollPhase, ScrollSource, Ui};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// The CPU time this thread has used, in seconds: the work of a case (it
/// runs on one thread, `Ui::with_threads(1)`), not the time it waited for
/// a CPU while the machine runs other tests. `None` where it is not known.
fn thread_seconds() -> Option<f64> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        #[repr(C)]
        struct Timespec {
            sec: i64,
            nsec: i64,
        }
        unsafe extern "C" {
            fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
        }
        // CLOCK_THREAD_CPUTIME_ID
        let clock = if cfg!(target_os = "linux") { 3 } else { 16 };
        let mut t = Timespec { sec: 0, nsec: 0 };
        // SAFETY: `t` is a valid timespec the call writes.
        if unsafe { clock_gettime(clock, &mut t) } == 0 {
            return Some(t.sec as f64 + t.nsec as f64 * 1e-9);
        }
    }
    None
}

/// The seconds a case may work. A case that takes longer has a value that
/// makes work without end (a blur of 1e30 px). It is CPU time where the
/// system tells it (`thread_seconds`), so a loaded machine does not make
/// a case fail; wall time elsewhere.
const CASE_SECONDS: f64 = 20.0;

/// The limit of a case counts work: time spent waiting (here asleep, on
/// a busy machine waiting for a CPU) does not count.
#[test]
fn the_time_limit_of_a_case_counts_work_not_waiting() {
    let Some(a) = thread_seconds() else { return };
    std::thread::sleep(std::time::Duration::from_millis(300));
    let b = thread_seconds().unwrap();
    assert!(b - a < 0.1, "asleep: {} s of CPU time", b - a);
    // work counts (the wall time is only a way out, however busy the machine)
    let spin = rf_util::time::Instant::now();
    while thread_seconds().unwrap() - b < 0.1 && spin.elapsed().as_secs_f64() < 30.0 {
        std::hint::black_box(0u64);
    }
    let c = thread_seconds().unwrap();
    assert!(c - b >= 0.1, "working: {} s of CPU time", c - b);
}

/// Values that fit no property in particular: every property gets them.
const HARD: &[&str] = &[
    "0", "-0", "1", "-1", "0.0001", "-0.0001", "1e-30", "1e30", "-1e30", "3.4e38", "1e39", "99999999", "-99999999", "16777216", "NaN", "inf", "-inf", "infinity", "50%", "-50%", "1000000%", "0%", "auto", "none", "normal", "inherit", "initial", "unset", "0px",
    "1px", "-1px", "0.5px", "1e30px", "1e-30px", "100vw", "100vh", "-100vw", "1e9em", "0em", "1rem", "calc(100% - 1e30px)", "calc(1px / 0)", "calc(0 / 0)", "calc(1e30px * 1e30)", "calc(100% + 100%)", "min(1px, 100%)", "max(-1e30px, 100%)",
    "clamp(100px, 50%, 1px)", "clamp(1px, 1e30px, 2px)", "NaN%", "inf%", "-inf%", "1e39%", "NaNem", "infvw", "calc(NaN% + 1px)", "calc(inf * 1px)", "calc(infinity * 1px)", "round(50%, 7px)", "round(1px, 0px)", "mod(100%, 0px)",
    "calc(sin(1e30deg) * 1px)", "hypot(1e30px, 1e30px)", "calc(1px / 0px * 1px)", "calc(pow(10, 40) * 1px)", "calc(exp(1000) * 1px)", "calc(log(0) * 1px)", "calc(sign(50% - 1px) * 1e30px)",
    "env(safe-area-inset-top)", "env(nope, 3px)", "env(titlebar-area-width, 100%)", "10dvh", "-5svw", "2lh", "1e9rlh", "3cap", "min-content", "max-content", "fit-content", "var(--v)", "var(--w, 5px)", "", " ",
];

/// Values per property that the property can read, with hard numbers inside.
const PROPS: &[(&str, &[&str])] = &[
    ("display", &["flex", "block", "grid", "none", "contents", "inline-block", "inline-flex", "inline"]),
    ("position", &["relative", "absolute", "fixed", "sticky", "static"]),
    ("left", &[]),
    ("top", &[]),
    ("right", &[]),
    ("bottom", &[]),
    ("width", &[]),
    ("height", &[]),
    ("min-width", &[]),
    ("min-height", &[]),
    ("max-width", &[]),
    ("max-height", &[]),
    ("box-sizing", &["border-box", "content-box"]),
    ("aspect-ratio", &["0", "1e30", "1e-30", "-1", "NaN", "inf", "1 / 0", "0 / 1", "0 / 0", "16 / 9", "auto"]),
    ("margin", &["-1e30", "1e30", "auto", "5 auto", "1 2 3 4", "50%", "-50%", "NaN"]),
    ("padding", &["-5", "1e30", "50%", "1000%", "1 2 3 4", "NaN", "inf"]),
    ("margin-left", &[]),
    ("margin-top", &[]),
    ("padding-left", &[]),
    ("padding-top", &[]),
    ("flex-direction", &["row", "column", "row-reverse", "column-reverse"]),
    ("flex-wrap", &["nowrap", "wrap", "wrap-reverse"]),
    ("justify-content", &["flex-start", "flex-end", "center", "space-between", "space-around", "space-evenly"]),
    ("align-items", &["stretch", "flex-start", "flex-end", "center", "baseline"]),
    ("align-self", &["auto", "stretch", "flex-start", "flex-end", "center", "baseline"]),
    ("align-content", &["stretch", "flex-start", "flex-end", "center", "space-between", "space-around"]),
    ("flex-grow", &["0", "1", "1e30", "-1", "NaN", "inf", "1e-30"]),
    ("flex-shrink", &["0", "1", "1e30", "-1", "NaN", "inf", "1e-30"]),
    ("flex-basis", &[]),
    ("flex", &["1", "none", "auto", "0 0 0", "1e30 1e30 1e30px", "1 1 0%", "NaN"]),
    ("gap", &["0", "5", "-5", "1e30", "NaN", "inf", "50%", "1 1e30"]),
    ("row-gap", &["1e30", "-1", "NaN"]),
    ("column-gap", &["1e30", "-1", "NaN"]),
    ("order", &["0", "1", "-1", "2147483647", "-2147483648", "99999999999999999999", "NaN", "1.5"]),
    ("column-count", &["0", "1", "2", "-1", "1000000", "2147483647", "auto"]),
    ("column-width", &["0", "1e-30px", "1e30px", "-5px", "auto", "50px"]),
    ("column-fill", &["balance", "auto", "balance-all"]),
    ("column-span", &["none", "all"]),
    ("column-rule-width", &["0", "1e30", "-1", "NaN"]),
    ("column-rule-style", &["solid", "dotted", "double", "none"]),
    ("columns", &["0", "2", "1e30px 1000000", "auto auto", "0px 0"]),
    ("container-type", &["normal", "inline-size", "size"]),
    ("break-inside", &["auto", "avoid"]),
    (
        "grid-template-columns",
        &[
            "1fr", "0fr", "1e30fr", "-1fr", "NaNfr", "repeat(0, 1fr)", "repeat(1000000, 1px)", "repeat(4294967296, 1fr)", "repeat(auto-fill, 0px)", "repeat(auto-fill, minmax(0, 1fr))", "repeat(auto-fit, 1e-30px)", "repeat(auto-fill, 1e30px)",
            "minmax(1e30px, 1px)", "minmax(auto, 0fr)", "1fr 2fr 60px", "[a] 1fr [b a] auto [c]", "fit-content(1e30px)", "fit-content(-5px)", "subgrid", "none", "repeat(2, repeat(2, 1fr))", "min-content max-content auto", "100% 100%",
            "repeat(auto-fill, 50%)", "repeat(-1, 1fr)", "repeat(2.5, 1fr)",
        ],
    ),
    ("grid-template-rows", &["1fr", "0fr", "repeat(1000000, 1px)", "repeat(auto-fill, 0px)", "minmax(1e30px, 1px)", "auto 1fr", "repeat(auto-fill, 10px)", "none", "1e30px", "50% 50% 50%"]),
    ("grid-template-areas", &["'a b' 'c d'", "'a a' 'a b'", "'a'", "'. .' 'a .'", "''", "'a b' 'c'", "'a b a'", "none", "'a b' 'b a'"]),
    ("grid-auto-columns", &["auto", "0", "1e30px", "1fr", "minmax(0, 1fr)", "-5px"]),
    ("grid-auto-rows", &["auto", "0", "1e30px", "1fr", "minmax(0, 1fr)", "-5px"]),
    ("grid-auto-flow", &["row", "column", "row-dense", "column-dense"]),
    ("grid-column", &["1", "0", "-1", "1 / -1", "1 / 1", "5 / 2", "span 0", "span 1000000", "span 4294967295", "1000000", "-1000000", "a", "a / b", "span a", "auto / span 3", "2147483647 / span 2147483647", "-2147483648", "1 / span -1"]),
    ("grid-row", &["1", "0", "-1", "1 / -1", "5 / 2", "span 0", "span 1000000", "1000000", "-1000000", "a / c", "2147483647 / span 2147483647"]),
    ("grid-row-start", &["1", "-1", "0", "span 2", "32768", "65536", "a"]),
    ("grid-column-end", &["1", "-1", "0", "span 2", "32768", "65536", "b"]),
    ("grid-area", &["a", "1 / 1 / 2 / 2", "1 / 1 / 1000000 / 1000000", "x", "-1 / -1 / -1 / -1"]),
    ("justify-items", &["stretch", "flex-start", "flex-end", "center"]),
    ("justify-self", &["auto", "stretch", "flex-start", "flex-end", "center"]),
    ("overflow", &["visible", "hidden", "scroll", "auto", "clip", "hidden scroll"]),
    ("overflow-x", &["visible", "hidden", "scroll", "auto", "clip"]),
    ("overflow-y", &["visible", "hidden", "scroll", "auto", "clip"]),
    ("background-color", &["#ff0000", "#00ff0080", "transparent", "currentcolor", "rgb(300 -5 1e30)", "hsl(1e30 200% -5%)", "color-mix(in srgb, red 1e30%, blue)", "oklch(2 5 NaN)", "rgb(NaN NaN NaN / NaN)", "#12", "red"]),
    (
        "background-image",
        &[
            "linear-gradient(red, blue)", "linear-gradient(1e30deg, red 1e30%, blue -1e30%)", "linear-gradient(NaNdeg, red, blue)", "linear-gradient(red 50%, blue 50%)", "linear-gradient(red)", "linear-gradient(to right, red 0px, blue 0px, green 0px)",
            "radial-gradient(circle 0px at 1e30px 1e30px, red, blue)", "radial-gradient(ellipse 0 0, red, blue)", "radial-gradient(closest-side, red 1e30px, blue)", "conic-gradient(from 1e30deg at 50% 50%, red, blue)", "conic-gradient(red 0deg, blue 0deg)",
            "repeating-linear-gradient(red 0, blue 0)", "repeating-linear-gradient(red 0, blue 1e-30px)", "repeating-radial-gradient(red, blue 0.0001px)", "repeating-conic-gradient(red 0deg, blue 0.00001deg)", "url(nothing.png)", "none",
            "linear-gradient(red, blue), radial-gradient(red, blue), conic-gradient(red, blue)",
        ],
    ),
    ("background-size", &["auto", "cover", "contain", "0 0", "0", "1e30px 1e30px", "-5px", "1e-30px 1e-30px", "100% 0", "NaN"]),
    ("background-position", &["center", "1e30px 1e30px", "-1e30% 50%", "right 1e30px bottom", "NaN NaN"]),
    ("background-repeat", &["repeat", "no-repeat", "repeat-x", "space", "round", "space round"]),
    ("background-clip", &["border-box", "padding-box", "content-box", "text"]),
    ("background-origin", &["border-box", "padding-box", "content-box"]),
    ("border-width", &["0", "1", "1e30", "-1", "NaN", "inf", "0.0001", "500"]),
    ("border-color", &["#ff0000", "currentcolor", "transparent"]),
    ("border-style", &["solid", "dashed", "dotted", "none", "double", "groove", "ridge", "inset", "outset", "hidden"]),
    ("border-top-width", &["0", "1px", "1e30px", "-1px", "thick", "50%"]),
    ("border-left-width", &["0", "1px", "1e30px", "-1px", "thin"]),
    ("border-left-style", &["dashed", "dotted", "double", "groove"]),
    ("border-top-color", &["red", "#00f8", "currentcolor"]),
    ("border", &["1px solid red", "1e30px dashed", "0 none", "thick double #000", "0.0001px dotted red", "500px dotted red"]),
    ("border-radius", &["0", "5", "1e30", "-5", "NaN", "inf", "50%", "1e30px / 1e-30px", "1px 2px 3px 4px / 5px 6px", "100% 0"]),
    ("border-top-left-radius", &["0", "1e30px", "50% 1e30px", "-5px", "NaN"]),
    ("outline-width", &["0", "2", "1e30", "-1", "NaN"]),
    ("outline-style", &["solid", "dashed", "dotted", "double", "auto", "none"]),
    ("outline-offset", &["0", "1e30", "-1e30", "-50", "NaN"]),
    ("outline", &["1px solid red", "1e30px dotted", "auto"]),
    ("box-shadow", &["0 0 5px #000", "0 0 1e30px #000", "1e30px 1e30px 0 1e30px red", "inset 0 0 1e30px red", "0 0 -5px red", "0 0 0 -1e30px red", "NaN NaN NaN NaN red", "0 0 0.001px red, 0 0 5000px blue, inset 1px 1px red", "none", "inset 0 0 0 1e30px red"]),
    ("opacity", &["0", "1", "0.5", "-1", "2", "NaN", "inf", "1e-30", "50%"]),
    ("visibility", &["visible", "hidden", "collapse"]),
    ("z-index", &["auto", "0", "1", "-1", "2147483647", "-2147483648", "99999999999", "1.5", "NaN"]),
    (
        "transform",
        &[
            "none", "scale(0)", "scale(0, 1)", "scale(1e30)", "scale(1e-30)", "scale(-1, -1)", "scale(NaN)", "rotate(1e30deg)", "rotate(NaNdeg)", "rotate(45deg)", "translate(1e30px, -1e30px)", "translate(1000000%, 50%)", "skew(90deg)", "skew(89.9999deg, 89.9999deg)",
            "matrix(0, 0, 0, 0, 0, 0)", "matrix(1e30, 1e30, 1e30, 1e30, 1e30, 1e30)", "matrix(NaN, 0, 0, NaN, 0, 0)", "perspective(0)", "perspective(1e-30px) rotateX(90deg)", "perspective(100px) translateZ(100px)", "perspective(100px) translateZ(99.9999px)",
            "rotateX(90deg)", "rotateY(90deg)", "rotate3d(0, 0, 0, 45deg)", "rotate3d(1e30, 1e30, 1e30, 1e30deg)", "scale3d(0, 0, 0)", "translate3d(0, 0, 1e30px)", "matrix3d(0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0)", "matrix3d(1,0,0,0,0,1,0,0,0,0,1,1,0,0,0,0)",
            "translate(1e30px, 0) scale(1e30) rotate(1e30deg) skew(1e30deg)", "scale(0.0000001) translate(1e30px)",
        ],
    ),
    ("transform-origin", &["center", "0 0", "1e30px 1e30px", "-1000000% 50%", "NaN NaN", "left top 1e30px"]),
    ("translate", &["none", "1e30px", "NaN", "10px 20% 1e30px", "1px 2px 3px 4px", "no"]),
    ("rotate", &["none", "1e30deg", "x 30deg", "0 0 0 90deg", "NaN NaN NaN 1deg", "z 1turn"]),
    ("scale", &["none", "0", "1e30", "-1 1", "NaN", "1 2 0"]),
    ("isolation", &["auto", "isolate"]),
    ("perspective", &["none", "0", "0px", "1e-30px", "1e30px", "-100px", "NaN", "100px"]),
    ("perspective-origin", &["center", "1e30px 1e30px", "NaN"]),
    ("transform-style", &["flat", "preserve-3d"]),
    ("backface-visibility", &["visible", "hidden"]),
    (
        "filter",
        &[
            "none", "blur(0)", "blur(1e30px)", "blur(-5px)", "blur(0.0001px)", "blur(NaNpx)", "blur(500px)", "brightness(1e30)", "brightness(-1)", "contrast(NaN)", "drop-shadow(0 0 1e30px red)", "drop-shadow(1e30px 1e30px 0 red)", "grayscale(5) sepia(-5) invert(1e30)",
            "hue-rotate(1e30deg)", "saturate(1e30)", "opacity(-1)", "blur(3px) blur(3px) blur(3px) blur(3px) blur(3px) blur(3px) blur(3px) blur(3px)", "drop-shadow(0 0 0 red) drop-shadow(0 0 2000px blue)",
        ],
    ),
    ("backdrop-filter", &["none", "blur(1e30px)", "blur(0)", "blur(5px) brightness(1e30)", "blur(500px)"]),
    ("mix-blend-mode", &["normal", "multiply", "screen", "overlay", "difference", "color-dodge", "color-burn", "soft-light"]),
    ("mask-image", &["none", "linear-gradient(red, transparent)", "radial-gradient(circle 0 at 0 0, red, blue)", "url(nothing.png)", "linear-gradient(1e30deg, #000 1e30%, #0000 -1e30%)"]),
    ("mask-size", &["auto", "0 0", "1e30px", "cover", "1e-30px"]),
    ("mask-position", &["center", "1e30px 1e30px"]),
    ("mask-repeat", &["repeat", "no-repeat", "space", "round"]),
    (
        "clip-path",
        &[
            "none", "circle(0)", "circle(1e30px at 1e30px 1e30px)", "circle(-5px)", "circle(NaNpx)", "ellipse(0 0)", "ellipse(1e30px 1e-30px at 50% 50%)", "inset(0)", "inset(1e30px)", "inset(-1e30px round 1e30px)", "inset(50% round 1e30px)", "inset(60%)",
            "polygon(0 0)", "polygon(0 0, 100% 0)", "polygon(0 0, 1e30px 1e30px, -1e30px NaN)", "polygon(50% 0, 100% 100%, 0 100%)", "polygon(nonzero, 0 0, 0 0, 0 0)", "path('M0 0L10 10')", "polygon()",
        ],
    ),
    ("will-change", &["auto", "transform", "opacity", "transform, opacity", "contents"]),
    ("color", &["#ffffff", "#00000000", "currentcolor", "rgb(1e30 0 0)", "red", "lab(1e30 -1e30 NaN)", "light-dark(red, blue)", "rgb(from currentcolor r g b / 50%)", "color(display-p3 1e30 0 -1e30)", "oklch(from red calc(l / 0) c h)", "lch(50 1e30 1e30)"]),
    ("color-scheme", &["normal", "light", "dark", "light dark", "only dark", "nonsense"]),
    ("accent-color", &["auto", "red", "light-dark(red, blue)", "currentcolor", "nocolor"]),
    ("appearance", &["auto", "none", "textfield"]),
    ("font-size", &["0", "1", "13", "0.0001", "1e-30", "500", "5000", "1e30", "-5", "NaN", "inf", "1e9em", "0em", "1000000%", "200%", "calc(1em * 1e30)", "smaller", "xx-large"]),
    ("font-weight", &["normal", "bold", "100", "900", "0", "1000", "1001", "1e30", "bolder"]),
    ("font-family", &["sans", "mono", "serif", "no-such-font", "\"\"", ",", "sans, , mono", "emoji"]),
    ("font-style", &["normal", "italic", "oblique"]),
    ("font", &["italic 600 15px/1.4 mono", "0px sans", "1e30px/0 sans", "bold 1e-30px/1e30 x", "12px", "sans"]),
    ("line-height", &["0", "1", "1.25", "1e30", "-1", "NaN", "inf", "1e-30", "0.0001", "500", "1e30px", "0px", "normal", "1000000%"]),
    ("letter-spacing", &["0", "1", "-1", "1e30", "-1e30", "NaN", "inf", "-500", "500", "1e9em", "-0.99em", "-13"]),
    ("word-spacing", &["0", "1e30px", "-1e30px", "-500px", "NaN", "50%"]),
    ("text-shadow", &["none", "0 0 1e30px red", "1e30px 1e30px red", "0 0 -5px red", "NaN NaN NaN red", "1px 1px red, 0 0 5000px blue"]),
    ("text-align", &["start", "center", "end", "left", "right", "justify"]),
    ("line-clamp", &["none", "0", "1", "2", "-1", "1000000", "4294967296", "NaN", "1.5"]),
    ("hyphens", &["manual", "none", "auto"]),
    ("text-wrap", &["wrap", "nowrap", "balance", "pretty", "stable"]),
    ("direction", &["ltr", "rtl"]),
    ("unicode-bidi", &["normal", "embed", "isolate", "bidi-override", "plaintext"]),
    ("white-space", &["normal", "nowrap", "pre", "pre-wrap", "pre-line", "break-spaces"]),
    ("text-decoration", &["none", "underline", "line-through overline double", "underline wavy red 1e30px", "underline wavy 0px", "underline wavy 0.0001px", "underline dotted -5px", "underline dashed NaNpx", "underline wavy 1e-30px", "overline wavy 500px"]),
    ("text-decoration-thickness", &["auto", "0", "1e30px", "-1px", "1e-30px", "50%", "from-font"]),
    ("text-decoration-style", &["solid", "double", "dotted", "dashed", "wavy"]),
    ("text-overflow", &["clip", "ellipsis"]),
    ("text-transform", &["none", "uppercase", "lowercase", "capitalize"]),
    ("word-break", &["normal", "break-all", "keep-all", "break-word"]),
    ("overflow-wrap", &["normal", "break-word", "anywhere"]),
    ("text-indent", &["0", "1e30px", "-1e30px", "1000000%", "-500px", "NaN", "50%"]),
    ("font-variant-ligatures", &["normal", "none", "no-common-ligatures"]),
    ("font-variant-numeric", &["normal", "tabular-nums", "slashed-zero"]),
    ("text-underline-offset", &["auto", "from-font", "0", "1e30px", "-1e30px", "NaN", "1e-30px", "-50%", "1000000%"]),
    ("text-underline-position", &["auto", "under", "left", "under right", "from-font"]),
    ("text-decoration-skip-ink", &["auto", "none", "all", "bad"]),
    ("stroke", &["red", "none", "currentColor", "bad", ""]),
    ("stroke-width", &["0", "3", "-1", "bad"]),
    ("fill-opacity", &["0", "50%", "2", "bad"]),
    ("transform-box", &["content-box", "border-box", "bad"]),
    ("tab-size", &["8", "0", "1e30", "-1", "NaN", "1e30px", "1e-30px", "3em", "x"]),
    ("font-variant-caps", &["normal", "small-caps", "all-small-caps", "petite-caps", "all-petite-caps", "unicase", "titling-caps"]),
    ("font-kerning", &["auto", "normal", "none"]),
    ("font-stretch", &["normal", "ultra-condensed", "ultra-expanded", "0%", "1e30%", "-5%", "NaN%", "wide"]),
    ("font-variant", &["normal", "small-caps", "none", "all-small-caps tabular-nums", "bad"]),
    ("font-variation-settings", &["normal", "'wght' 1e30", "'wght' -1e30", "'wght' NaN", "'xxxx' 1", "'wg' 1", "'wght' 400, 'wdth' 1e30"]),
    ("font-feature-settings", &["normal", "'liga' 0", "'liga' 4294967296", "'xxxx' -1", "'kern'"]),
    ("vertical-align", &["baseline", "middle", "top", "bottom", "sub", "super", "text-top", "text-bottom", "1e30px", "-1e30px", "1000000%", "NaN"]),
    ("dir", &["auto", "ltr", "rtl"]),
    ("lang", &["en", "ar", "ja", "", "xx-YY-zz"]),
    ("cursor", &["default", "pointer", "text"]),
    ("pointer-events", &["auto", "none"]),
    ("user-select", &["auto", "text", "none", "all", "contain"]),
    ("disabled", &["true", "false"]),
    ("checked", &["true", "false"]),
    ("indeterminate", &["true", "false"]),
    ("inert", &["true", "false"]),
    ("modal", &["true", "false"]),
    ("focusable", &["true", "false"]),
    (
        "animation",
        &[
            "none", "spin 1s", "spin 0s", "spin 0.0001s infinite", "spin 1e-30s infinite", "spin 1e30s", "spin NaNs", "spin infs", "spin 1s NaNs", "spin 1s infs", "spin 1s -infs", "spin 1s -1e30s", "spin 1s linear 0s 1e30", "spin 1s linear 0s 0", "spin 1s linear 0s 0.0001",
            "spin 1s steps(0)", "spin 1s steps(1000000000, jump-none)", "spin 1s steps(1, jump-none)", "spin 1s cubic-bezier(1e30, 1e30, -1e30, NaN)", "spin 1s cubic-bezier(0, 0, 0, 0)", "spin 1s cubic-bezier(1, 0, 0, 1)", "grow 0.3s alternate infinite",
            "spin 1s, grow 2s, hue 0.1s infinite, nothing 1s", "spin 1s reverse both paused", "shape 0.5s infinite alternate", "empty 1s infinite", "same 1s infinite", "spin 1s linear(0, 1e30, NaN, 1)", "spin 1s linear(0 0%, 1 0%)", "vars 1s infinite",
        ],
    ),
    ("animation-duration", &["0s", "1s", "NaNs", "infs", "1e-30s", "-1s"]),
    ("animation-delay", &["0s", "NaNs", "infs", "-infs", "-1e30s", "-0.5s"]),
    ("animation-iteration-count", &["1", "0", "infinite", "1e30", "NaN", "0.5", "-1"]),
    ("animation-direction", &["normal", "reverse", "alternate", "alternate-reverse"]),
    ("animation-fill-mode", &["none", "forwards", "backwards", "both"]),
    ("animation-play-state", &["running", "paused"]),
    ("animation-timing-function", &["ease", "linear", "steps(0)", "steps(4, jump-none)", "cubic-bezier(1e30, 0, 1e30, 1)"]),
    (
        "transition",
        &[
            "none", "all 0.1s", "all 0s", "width 1e30s", "all 1e-30s", "all NaNs", "all infs", "all 1s NaNs", "all 1s infs", "all 1s -1e30s", "width 0.2s, height 0.3s 0.1s, color 1s", "all 0.2s steps(0)", "all 0.2s steps(1, jump-none)",
            "all 0.2s cubic-bezier(1e30, 1e30, -1e30, NaN)", "layout 0.2s", "transform 0.2s, opacity 0.2s", "--v 0.3s", "all 0.2s allow-discrete", "all 0.2s linear(0, 1e30, 1)",
        ],
    ),
    ("transition-duration", &["0s", "0.2s", "NaNs", "infs", "1e-30s"]),
    ("transition-delay", &["0s", "NaNs", "infs", "-infs"]),
    ("transition-behavior", &["normal", "allow-discrete"]),
    ("scroll-behavior", &["auto", "smooth"]),
    ("overscroll-behavior", &["auto", "contain", "none", "auto contain", "contain contain contain"]),
    ("scroll-snap-type", &["none", "x mandatory", "y proximity", "both mandatory", "y mandatory"]),
    ("scroll-snap-align", &["none", "start", "center", "end", "start end"]),
    ("scroll-padding", &["0", "1e30", "-1e30", "NaN", "50%"]),
    ("scroll-padding-inline-start", &["auto", "0", "1e30", "-1e30", "NaN", "50%"]),
    ("scroll-padding-block", &["0", "1e30 -1e30", "NaN"]),
    ("scroll-margin", &["0", "1e30", "-1e30", "NaN", "50%", "1px 2px 3px 4px"]),
    ("scroll-margin-inline-end", &["auto", "1e30", "-1e30", "NaN"]),
    ("scroll-snap-stop", &["normal", "always", "sometimes"]),
    ("overscroll-behavior-x", &["auto", "contain", "none", "auto contain"]),
    ("scrollbar-width", &["auto", "thin", "none", "wide"]),
    ("scrollbar-color", &["auto", "red blue", "red", "NaN NaN", "light-dark(red, blue) currentcolor", "transparent transparent", "red blue green"]),
    ("scroll-drag", &["none", "mouse"]),
    ("--v", &["5px", "1e30px", "red", "var(--v)", "var(--w)", "var(--v, var(--v))", "NaN", "", "calc(1px / 0)", "50%", "45deg"]),
    ("--w", &["var(--v)", "1e30", "blue", "var(--w)"]),
    ("--n", &["0", "1e30", "-1e30", "NaN", "1"]),
    ("content", &["'x'", "attr(id)", "none", "''", "counter(a)", "'a' attr(class) 'b'"]),
    ("list-style", &["none", "disc", "decimal inside", "square outside"]),
    ("inset", &["0", "1e30px", "-1e30px", "50%", "auto", "1px 2px 3px 4px"]),
    ("place-items", &["center", "start end", "stretch"]),
    ("place-content", &["center", "space-between", "stretch"]),
    ("place-self", &["center", "end", "stretch"]),
    ("flex-flow", &["row wrap", "column-reverse wrap-reverse"]),
    ("margin-inline", &["auto", "1e30px", "-5px 5px"]),
    ("padding-block", &["1e30px", "5px 50%"]),
    ("inset-inline-start", &[]),
    ("margin-inline-start", &[]),
    ("resize", &["both", "none"]),
    ("float", &["left", "right"]),
    ("text", &["", "x", "many words that wrap over the lines of a small box", "\u{202e}rtl \u{5d0}\u{5d1}\u{5d2} ltr", "e\u{301}\u{301}\u{301}", "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}", "a\nb\n\nc\n", "\t\t", "\u{0}", "a\u{2028}b", "\r\n", "@@long@@"]),
    ("placeholder", &["", "type here", "\u{5d0}\u{5d1}"]),
    ("max-length", &["0", "1", "-1", "1e30", "NaN"]),
    ("password", &["true", "false"]),
    ("read-only", &["true", "false"]),
    ("tab-inserts", &["true", "false"]),
    ("src", &["", "nothing.png", "data:image/png;base64,AAAA", "data:image/svg+xml,<svg/>", "data:,", "#x", "target:nothing"]),
    ("object-fit", &["fill", "contain", "cover", "none", "scale-down"]),
    ("object-position", &["center", "1e30px 1e30px", "-1000000% 0"]),
    ("image-rendering", &["auto", "pixelated"]),
    ("role", &["button", "slider", "grid", "none"]),
    ("level", &["0", "-1", "2147483647"]),
    ("row-count", &["-1", "0", "2147483647"]),
    ("caret-offset", &["-1", "0", "1000000"]),
    ("on-click", &["a", ""]),
    ("on-key", &["k"]),
    ("on-hover", &["h"]),
    ("on-drag", &["d"]),
    ("on-drop", &["p"]),
    ("drop-accept", &["text/plain", "*/*", "", "image/*, text/uri-list"]),
    ("class", &["a", "b", "a b", "c", "g", "k", "a k", ""]),
    ("id", &["x", "y", ""]),
    ("all", &["unset", "initial", "inherit", "revert", "revert-layer"]),
    ("color", &["inherit", "red !important", "revert-layer"]),
    ("counter-reset", &["none", "n", "n 1e30", "n 99999999999999999999", "reversed(n)", "n -9223372036854775808"]),
    ("counter-increment", &["none", "n", "n 9223372036854775807", "n -1"]),
    ("counter-set", &["none", "n 2147483647"]),
];

const CSS: &str = "
    @keyframes spin { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
    @keyframes grow { 0% { width: 0; height: auto; padding: 0 } 50% { width: 1e30px; font-size: 0 } 100% { width: 50%; height: 1e-30px; padding: 1e30px } }
    @keyframes hue { from { background-color: red; opacity: -1; filter: blur(0) } 50% { filter: blur(1e30px) } to { background-color: #0000; opacity: 2; filter: hue-rotate(1e30deg) } }
    @keyframes shape { from { clip-path: circle(0); border-radius: 0; box-shadow: 0 0 0 red } to { clip-path: circle(1e30px); border-radius: 1e30px; box-shadow: 1e30px 0 1e30px 1e30px blue; transform: scale(0) } }
    @keyframes empty { }
    @keyframes same { 50% { width: 10px } 50% { width: 1e30px } 50% { left: NaN } }
    @keyframes vars { from { --n: 0; --v: 0px } to { --n: 1e30; --v: 1e30px } }
    @property --n { syntax: '<number>'; inherits: true; initial-value: 0 }
    @property --v { syntax: '<length>'; inherits: false; initial-value: 0px }
    .a { width: var(--v); opacity: var(--n); transition: all 0.2s }
    .a:hover { width: 1e30px; transform: scale(0); --n: 1e30 }
    .b { display: grid; grid-template-columns: repeat(auto-fill, minmax(0, 1fr)); container-type: size }
    .b > * { grid-column: span 1000 }
    .c { position: sticky; top: 1e30px; z-index: 2147483647; overflow: auto }
    .c::before { content: 'b'; position: absolute; width: 1e30px } .c::after { content: attr(id) }
    .g { display: block; columns: 3; column-rule: 1e30px solid red }
    @container (min-width: 0px) { .a { padding: 1e30px } }
    @container (max-width: 1e30px) { box { margin: -1e30px } }
    @media (min-width: 100px) { .a { height: 1e30px } }
    box:hover > text { font-size: 0 } :focus { outline: 1e30px solid red } :active { transform: scale(1e30) }
    @layer l1 { .k { width: 1e30px; all: initial } } .k { width: revert-layer; padding: 1e30px !important }
    .k::before { counter-increment: n 9223372036854775807; content: counters(n, '.', upper-roman) counter(n, lower-greek) }
    .g::first-line { font-size: 1e30px; letter-spacing: -1e30px; text-transform: uppercase } box:hover::first-letter { font-size: 0; background-color: red }
    text::first-line { color: var(--n); word-spacing: 1e30px; vertical-align: 1e30px } .a:first-letter { font-size: 300%; text-decoration: underline wavy }
";

const KINDS: &[&str] = &["box", "box", "box", "text", "text", "span", "b", "i", "code", "input", "textarea", "image", "svg", "canvas", "splitter"];

/// Bugs this test found already (see the bug hunt document): their
/// values are left out, so that a run can find the next bug. `RF_KNOWN=1`
/// puts them back.
fn known_bugs() -> bool {
    rf_util::env::on("RF_KNOWN")
}

/// - `column-rule`: one line per column up to a child far away (no end).
/// - a blur of 1e30 px (filter, box-shadow, text-shadow): overflow in the
///   CPU effect code.
fn is_known_bad(name: &str, value: &str) -> bool {
    name.starts_with("column-rule") || ((value.contains("blur(") || name.contains("shadow") || value.contains("shadow")) && value.contains("1e30"))
}

fn value(r: &mut Rng, own: &[&'static str]) -> String {
    let v = if own.is_empty() || r.chance(25) { r.pick(HARD) } else { r.pick(own) };
    if v == "@@long@@" { "x".repeat(30_000) } else { v.to_string() }
}

fn live(ui: &Ui, root: NodeId) -> Vec<NodeId> {
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        if let Some(n) = ui.context().node(out[i]) {
            out.extend(n.children.iter().copied());
        }
        i += 1;
    }
    out
}

fn one_input(r: &mut Rng, size: (f32, f32)) -> Input {
    let coord = |r: &mut Rng, max: f32| match r.below(12) {
        0 => -1.0,
        1 => max + 1.0,
        2 => 1e30,
        3 => -1e30,
        4 => f32::NAN,
        5 => f32::INFINITY,
        _ => r.below(max.max(1.0) as usize + 1) as f32,
    };
    let delta = |r: &mut Rng| [0.0f32, 1.0, -1.0, 40.0, -40.0, 1e30, -1e30, f32::NAN, f32::INFINITY, 0.0001][r.below(10)];
    let mods = Modifiers { shift: r.chance(25), ctrl: r.chance(25), alt: r.chance(10), logo: r.chance(5) };
    let (x, y) = (coord(r, size.0), coord(r, size.1));
    let button = [PointerButton::Primary, PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle, PointerButton::Other(9)][r.below(5)];
    match r.below(26) {
        0..=3 => Input::PointerMove { x, y },
        4 | 5 => Input::PointerDown { x, y, button, mods },
        6 | 7 => Input::PointerUp { x, y, button },
        8 => Input::PointerLeave,
        9 => Input::PointerCancel,
        10 => Input::Wheel { dx: delta(r), dy: delta(r) },
        11 => Input::Scroll { dx: delta(r), dy: delta(r), source: [ScrollSource::Unknown, ScrollSource::Wheel, ScrollSource::Touchpad, ScrollSource::Touch][r.below(4)] },
        12 => Input::ScrollPhase([ScrollPhase::Began, ScrollPhase::Ended, ScrollPhase::Cancelled][r.below(3)]),
        13..=16 => {
            let key = [
                Key::Tab, Key::Enter, Key::Backspace, Key::Delete, Key::Escape, Key::Left, Key::Right, Key::Up, Key::Down, Key::Home, Key::End, Key::PageUp, Key::PageDown, Key::Char('a'), Key::Char('z'), Key::Char('c'), Key::Char('v'), Key::Char('x'),
                Key::Char(' '), Key::Char('\u{0}'), Key::Char('\u{1F600}'), Key::F(1), Key::Other(0), Key::Insert,
            ][r.below(24)]
            .clone();
            Input::Key { key, pressed: r.chance(85), mods }
        }
        17 | 18 => Input::Text(r.pick(&["a", "", "\u{301}", "\u{1F468}\u{200D}\u{1F469}", "\n", "\u{0}", "\u{5d0}", "many words", "\u{202e}"]).to_string()),
        19 => Input::ImePreedit(r.pick(&["", "ka", "\u{304b}\u{306a}", "\u{301}\u{301}", "\n"]).to_string()),
        20 => Input::DropEnter { x, y, mimes: vec!["text/plain;charset=utf-8".into(), "text/uri-list".into()] },
        21 => Input::Drop { x, y, mime: r.pick(&["text/plain;charset=utf-8", "text/uri-list", "image/png", ""]).to_string(), data: r.pick(&["hello", "file:///x\r\nfile:///y", "", "\u{0}"]).as_bytes().to_vec() },
        // fingers and pens (two fingers often), as the touch model gets them
        _ => {
            let phase = [PointerPhase::Down, PointerPhase::Move, PointerPhase::Move, PointerPhase::Up, PointerPhase::Cancel, PointerPhase::Leave][r.below(6)];
            let kind = [PointerKind::Touch, PointerKind::Touch, PointerKind::Pen, PointerKind::Mouse][r.below(4)];
            Input::Pointer(PointerEvent { phase, x, y, button, mods, kind, id: r.below(3) as u32 })
        }
    }
}

fn run_case(seed: u64, case: u64) {
    let mut r = Rng((seed ^ case.wrapping_mul(0x9E37_79B9_7F4A_7C15)) | 1);
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    let known = known_bugs();
    let css = if known { CSS.to_string() } else { CSS.replace("column-rule: 1e30px solid red", "").replace("blur(1e30px)", "blur(300px)").replace("1e30px 0 1e30px 1e30px blue", "3px 0 30px 3px blue") };
    let _ = ui.set_stylesheet("main", &css);
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    let mut now = 0.0f64;
    let sizes: &[(f32, f32)] = &[(320.0, 240.0), (320.0, 240.0), (64.0, 48.0), (1.0, 1.0), (0.0, 0.0), (0.5, 0.25), (3000.0, 2.0), (2.0, 3000.0), (-10.0, -10.0), (1e7, 1e7), (16777217.0, 1.0)];
    let mut size = (320.0, 240.0);
    for _round in 0..6 + r.below(10) {
        // changes
        for _ in 0..1 + r.below(8) {
            let nodes = live(&ui, root);
            let n = nodes[r.below(nodes.len())];
            match r.below(16) {
                0..=4 if nodes.len() < 60 => {
                    let kind = r.pick(KINDS);
                    if let Ok(c) = ui.add(Some(n), kind, "") {
                        for _ in 0..r.below(5) {
                            let (name, own) = PROPS[r.below(PROPS.len())];
                            let v = value(&mut r, own);
                            if known || !is_known_bad(name, &v) {
                                let _ = ui.set_declaration(c, name, &v);
                            }
                        }
                    }
                }
                5..=9 => {
                    let (name, own) = PROPS[r.below(PROPS.len())];
                    let v = value(&mut r, own);
                    if !known && is_known_bad(name, &v) {
                        continue;
                    }
                    if r.chance(50) {
                        let _ = ui.set_declaration(n, name, &v);
                    } else {
                        let _ = ui.set_style(n, &format!("{name}: {v}"));
                    }
                }
                10 if n != root => {
                    let _ = ui.destroy(n);
                }
                11 => {
                    let to = nodes[r.below(nodes.len())];
                    if n != root && n != to && !ui.context().tree().is_ancestor(n, to) {
                        let _ = ui.insert_child(to, r.below(5), n);
                    }
                }
                12 => ui.focus(if r.chance(20) { None } else { Some(n) }),
                13 => ui.set_scroll_offset(n, [0.0, 5.0, 1e30, -1e30, 37.5][r.below(5)], [0.0, 5.0, 1e30, -5.0, 0.25][r.below(5)]),
                14 => {
                    let _ = ui.toggle_class(n, r.pick(&["a", "b", "c", "g"]));
                }
                _ => {
                    let _ = ui.set(n, "text", value(&mut r, &["x", "two words", "\u{5d0}\u{5d1} abc", "a\nb"]).as_str());
                }
            }
        }
        if r.chance(20) {
            size = sizes[r.below(sizes.len())];
        }
        if r.chance(60) {
            now += [0.0, 0.001, 0.016, 0.1, 0.25, 1.0, 1e6][r.below(7)];
            ui.set_time(now);
        }
        ui.update(size.0, size.1);
        // input between the updates
        for _ in 0..r.below(6) {
            let e = one_input(&mut r, size);
            let _ = ui.input(e);
            if r.chance(30) {
                ui.update(size.0, size.1);
            }
        }
        // a picture: small, so that the run stays fast
        if r.chance(50) {
            let scale = [1.0, 1.0, 2.0, 1.25, 0.5, 3.7][r.below(6)];
            let (w, h) = [(64, 48), (160, 120), (1, 1), (7, 301)][r.below(4)];
            let _ = ui.render(w, h, scale);
        } else {
            let _ = ui.display_list();
        }
        // reads an app or a tool makes
        let nodes = live(&ui, root);
        let n = nodes[r.below(nodes.len())];
        let _ = ui.hit_test(r.below(400) as f32 - 40.0, r.below(300) as f32 - 30.0);
        let _ = ui.screen_rect(n);
        let _ = ui.dump_tree();
        let _ = ui.is_animating();
    }
}

/// With the default seed, 600 cases find these (each has its own test in
/// `bughunt_core.rs`): the blur overflow (also through keyframes), the
/// endless column rules, and blurs that take more than 15 s (case 367).
#[test]
fn a_random_ui_with_hard_values_never_panics() {
    let seed = env_number("RF_SEED", 0xB06_0001);
    let cases = env_number("RF_CASES", 400);
    let only = rf_util::env::number::<u64>("RF_ONLY");
    if let Some(case) = only {
        run_case(seed, case);
        return;
    }
    let hook = std::panic::take_hook();
    let messages = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let m = messages.clone();
    std::panic::set_hook(Box::new(move |info| {
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let msg = info.payload().downcast_ref::<String>().cloned().or_else(|| info.payload().downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        m.lock().unwrap().push(format!("{at}: {msg}"));
    }));
    let mut failures: Vec<String> = Vec::new();
    let mut places = std::collections::BTreeMap::<String, (u64, usize)>::new();
    let start = rf_util::time::Instant::now();
    for case in 0..cases {
        let (t, cpu) = (rf_util::time::Instant::now(), thread_seconds());
        let failed = std::panic::catch_unwind(|| run_case(seed, case)).is_err();
        if failed {
            let msg = messages.lock().unwrap().drain(..).next().unwrap_or_default();
            let e = places.entry(msg.clone()).or_insert((case, 0));
            e.1 += 1;
            if e.1 == 1 {
                failures.push(format!("case {case}: {msg}"));
            }
        }
        let (secs, what) = match (cpu, thread_seconds()) {
            (Some(a), Some(b)) => (b - a, " of CPU time"),
            _ => (t.elapsed().as_secs_f64(), ""),
        };
        if secs > CASE_SECONDS {
            failures.push(format!("case {case}: took {secs:.1} s{what}"));
        }
        // (a time limit for the whole run, so that a default run ends)
        if start.elapsed().as_secs() > env_number("RF_SECONDS", 900) {
            eprintln!("stopped after {case} cases (time)");
            break;
        }
    }
    std::panic::set_hook(hook);
    for (place, (first, count)) in &places {
        eprintln!("{count:5} x (first: case {first}) {place}");
    }
    assert!(failures.is_empty(), "seed {seed:#x}: {} different failures:\n{}", failures.len(), failures.join("\n"));
}
