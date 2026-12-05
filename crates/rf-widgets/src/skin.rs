//! Skins for the widgets.
//!
//! A skin is a stylesheet that goes on top of the default look
//! ([`crate::STYLE`]): it sets the theme variables, restyles the parts of
//! the widgets, replaces their icons (the CSS `icon` property) and sets
//! their metrics. Skins are plain CSS files; the ones in `skins/` are built
//! in:
//!
//! - [`HARBOR`]: looks like macOS (the metrics of AppKit's regular
//!   controls, the accent color, glass menus); the platform skin there.
//! - [`MONO`]: flat, square, outlines only, monospace.
//! - [`SLATE`]: looks like Windows 11 (the Fluent controls, acrylic
//!   menus); the platform skin there.
//! - [`TOKYO`]: the colors of the Tokyo Night theme (deep navy, soft
//!   blue, purple and cyan, a gentle glow); Tokyo Night Day on the light side.
//! - [`LIQUID_GLASS`]: the look of macOS 26. It builds on Harbor: menus,
//!   sheets, toasts and bars are renderfi's glass material.
//!
//! A skin is a list of sheets ([`Skin::sheets`]): most skins have one;
//! Liquid Glass has Harbor's sheet and its own on top.
//!
//! ```no_run
//! use renderfi::Ui;
//! use rf_widgets::skin::{self, Scheme, Skin};
//! let mut ui = Ui::new();
//! rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
//! skin::set(&mut ui, Skin::Harbor).unwrap();      // the default look and the skin
//! skin::set_scheme(&mut ui, Scheme::Dark);        // every skin has a light and a dark side
//! // a skin of your own, from a file that reloads when it changes:
//! // skin::set_file(&mut ui, "skins/mine.css").unwrap();
//! ```
//!
//! The built-in skins and the functions that load them need the
//! `skins` feature (on by default); [`set_scheme`] and the parts for
//! native widgets are always there.
//!
//! Call [`set`] before the app adds its own stylesheets, so the app's rules
//! win over the skin. A later call keeps the place.
//!
//! The second half of this module is for native widgets (the data grid, the
//! code editor): they paint in code, so a skin reaches them
//! through CSS variables. [`Kept`] keeps the parsed values and reads them
//! again only when the variables at the node changed, not at every paint.

use renderfi::native::WidgetCx;
use renderfi::{Diagnostic, Ui, VarsStamp};
use std::sync::Arc;

#[cfg(feature = "skins")]
/// The skin that looks like macOS.
pub const HARBOR: &str = include_str!("../skins/harbor.css");
#[cfg(feature = "skins")]
/// The flat monospace skin: square corners, outlines only.
pub const MONO: &str = include_str!("../skins/mono.css");
#[cfg(feature = "skins")]
/// The skin that looks like Windows 11.
pub const SLATE: &str = include_str!("../skins/slate.css");
#[cfg(feature = "skins")]
/// The skin with the colors of Tokyo Night.
pub const TOKYO: &str = include_str!("../skins/tokyo.css");

#[cfg(feature = "skins")]
/// The rules Liquid Glass adds to Harbor (see [`Skin::LiquidGlass`]).
pub const LIQUID_GLASS: &str = include_str!("../skins/liquid-glass.css");

/// The name of the default look's stylesheet ([`crate::STYLE`]).
pub const STYLE_SHEET: &str = "widgets";
/// The file of the default look ([`crate::STYLE`], `src/widgets/widgets.css`),
/// as tools show it: the inspector says `widgets.css:24` for its rules.
pub const STYLE_FILE: &str = "widgets.css";
/// The name of the stylesheet with the code editor's colors for the dark
/// and the light side (the themes of `rf_syntax`). It comes before the
/// skin, so a skin can set any `--rf-code-*` variable itself.
pub const CODE_SHEET: &str = "widgets-code";
/// The name of the skin's stylesheet. It comes after the two above.
pub const SKIN_SHEET: &str = "widgets-skin";
/// The name of the stylesheet with what a skin adds to the skin it builds
/// on (Liquid Glass on Harbor: [`Skin::sheets`]). It comes right after
/// [`SKIN_SHEET`] and is empty for a skin of one sheet.
pub const SKIN_MORE_SHEET: &str = "widgets-skin-more";

#[cfg(feature = "skins")]
/// The built-in skins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Skin {
    /// The default look alone.
    #[default]
    Default,
    /// Looks like macOS.
    Harbor,
    /// Flat, square, monospace.
    Mono,
    /// Looks like Windows 11.
    Slate,
    /// The colors of Tokyo Night.
    Tokyo,
    /// The look of macOS 26: Harbor with menus, sheets, toasts and bars of
    /// glass (renderfi's glass material, `material: liquid-glass`).
    LiquidGlass,
}

#[cfg(feature = "skins")]
impl Skin {
    pub const ALL: [Skin; 6] = [Skin::Default, Skin::Harbor, Skin::Mono, Skin::Slate, Skin::Tokyo, Skin::LiquidGlass];

    /// The sheets of the skin, in the order of the cascade: the file of
    /// each (as [`Skin::file`]) and its CSS text. One sheet for most
    /// skins. A skin that builds on another has that skin's sheet first:
    /// Liquid Glass is `harbor.css`, then `liquid-glass.css`.
    pub fn sheets(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Skin::Default => &[("default.css", include_str!("../skins/default.css"))],
            Skin::Harbor => &[("harbor.css", HARBOR)],
            Skin::Mono => &[("mono.css", MONO)],
            Skin::Slate => &[("slate.css", SLATE)],
            Skin::Tokyo => &[("tokyo.css", TOKYO)],
            Skin::LiquidGlass => &[("harbor.css", HARBOR), ("liquid-glass.css", LIQUID_GLASS)],
        }
    }

    /// The skin's stylesheet: all its sheets as one text
    /// ([`Skin::sheets`]). The default look has none of its own: its
    /// sheet only gives the light scheme its colors.
    pub fn css(self) -> &'static str {
        match self {
            Skin::LiquidGlass => concat!(include_str!("../skins/harbor.css"), "\n", include_str!("../skins/liquid-glass.css")),
            Skin::Default => include_str!("../skins/default.css"),
            Skin::Harbor => HARBOR,
            Skin::Mono => MONO,
            Skin::Slate => SLATE,
            Skin::Tokyo => TOKYO,
        }
    }

    /// The file of the skin's own stylesheet in `skins/` (the last of
    /// [`Skin::sheets`]), as tools show it: the inspector says
    /// `harbor.css:133` for its rules.
    pub fn file(self) -> &'static str {
        match self {
            Skin::LiquidGlass => "liquid-glass.css",
            Skin::Default => "default.css",
            Skin::Harbor => "harbor.css",
            Skin::Mono => "mono.css",
            Skin::Slate => "slate.css",
            Skin::Tokyo => "tokyo.css",
        }
    }

    /// A short name: `default`, `harbor`, `mono`, `slate`, `tokyo`,
    /// `liquid-glass`.
    pub fn name(self) -> &'static str {
        match self {
            Skin::LiquidGlass => "liquid-glass",
            Skin::Default => "default",
            Skin::Harbor => "harbor",
            Skin::Mono => "mono",
            Skin::Slate => "slate",
            Skin::Tokyo => "tokyo",
        }
    }

    /// The skin made to look at home on the running system: [`Skin::Harbor`]
    /// on macOS and iOS, [`Skin::Slate`] on Windows, else the default look.
    pub fn platform() -> Skin {
        if cfg!(any(target_os = "macos", target_os = "ios")) {
            Skin::Harbor
        } else if cfg!(target_os = "windows") {
            Skin::Slate
        } else {
            Skin::Default
        }
    }
}

/// The light or the dark side of a skin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scheme {
    #[default]
    Dark,
    Light,
}

impl Scheme {
    /// The class the skins look for: `dark` or `light`.
    pub fn class(self) -> &'static str {
        match self {
            Scheme::Dark => "dark",
            Scheme::Light => "light",
        }
    }
}

/// A setting of a skin: a number that the skin's CSS reads from a
/// variable on the root. A skin that does not have the setting ignores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// How clear the glass of [`Skin::LiquidGlass`] is, from 0 (tinted:
    /// thick fills and frost, best for reading) to 1 (clear: thin fills,
    /// less blur, more refraction). The default, 0.7, is the "Clear" look
    /// of macOS 26. The variable `--rf-glass-clarity`.
    GlassClarity,
    /// The variant of the glass of [`Skin::LiquidGlass`], for the whole
    /// UI: 0 is Regular (the default: it adapts to what is behind it, and
    /// small parts turn light or dark with it), 1 is Clear (more
    /// transparent, no adaptive look, a dimming layer under white
    /// content; for glass over photos and video). Apple: the two should
    /// never be mixed, so the skin reads it on the root only. The variable
    /// `--rf-glass-variant` (`regular` or `clear`).
    GlassVariant,
}

impl Setting {
    /// The CSS variable that holds the setting.
    pub fn variable(self) -> &'static str {
        match self {
            Setting::GlassClarity => "--rf-glass-clarity",
            Setting::GlassVariant => "--rf-glass-variant",
        }
    }

    /// The text of the variable for `value` (already in the range).
    fn text(self, value: f32) -> String {
        match self {
            Setting::GlassClarity => value.to_string(),
            Setting::GlassVariant => if value >= 0.5 { "clear" } else { "regular" }.to_string(),
        }
    }

    /// The value the skin uses when the app sets nothing.
    pub fn default_value(self) -> f32 {
        match self {
            Setting::GlassClarity => 0.7,
            Setting::GlassVariant => 0.0,
        }
    }

    /// The smallest and the largest value.
    pub fn range(self) -> (f32, f32) {
        match self {
            Setting::GlassClarity | Setting::GlassVariant => (0.0, 1.0),
        }
    }
}

/// Change a setting of the skin for the whole app: sets its variable on
/// the root node, so every rule that reads it follows (a change of
/// `GlassClarity` moves in a short transition). The value is kept in the
/// setting's range; a setting with names (`GlassVariant`) takes the
/// nearest one. Call it again after `Ui::set_root`. False when there is
/// no root yet.
pub fn set_setting(ui: &mut Ui, setting: Setting, value: f32) -> bool {
    let Some(root) = ui.context().root() else { return false };
    let (lo, hi) = setting.range();
    let value = if value.is_finite() { value.clamp(lo, hi) } else { setting.default_value() };
    ui.set_css_var(root, setting.variable(), Some(&setting.text(value))).is_ok()
}

/// The widgets' sheets name node types, not HTML elements: their `input`
/// is the text field, not the `date-picker` that the HTML preset makes of
/// an `<input type="date">` (see `Ui::set_types_only_stylesheet`).
pub(crate) fn types_only(ui: &mut Ui) {
    for name in [STYLE_SHEET, CODE_SHEET, SKIN_SHEET, SKIN_MORE_SHEET] {
        ui.set_types_only_stylesheet(name);
    }
}

#[cfg(feature = "skins")]
/// Use a built-in skin: loads the default look (if it is not loaded yet)
/// and the skin on top of it.
pub fn set(ui: &mut Ui, skin: Skin) -> Result<(), Vec<Diagnostic>> {
    base_sheets(ui)?;
    let sheets = skin.sheets();
    ui.set_stylesheet_from(SKIN_SHEET, Some(sheets[0].0), sheets[0].1)?;
    // (the second sheet is always there, so it keeps its place right
    // after the first one when the skin changes later)
    match sheets.get(1) {
        Some((file, css)) => ui.set_stylesheet_from(SKIN_MORE_SHEET, Some(file), css),
        None => ui.set_stylesheet(SKIN_MORE_SHEET, ""),
    }
}

#[cfg(feature = "skins")]
/// A skin of one sheet takes the place of a built-in skin: what the last
/// skin added on top (`SKIN_MORE_SHEET`) goes.
fn one_sheet(ui: &mut Ui) {
    if ui.stylesheet_names().any(|n| n == SKIN_MORE_SHEET) {
        let _ = ui.set_stylesheet(SKIN_MORE_SHEET, "");
    }
}

#[cfg(feature = "skins")]
/// Use a skin given as CSS text (see the guide page "Skinning widgets").
/// A bad sheet changes nothing and returns the problems.
pub fn set_css(ui: &mut Ui, css: &str) -> Result<(), Vec<Diagnostic>> {
    base_sheets(ui)?;
    ui.set_stylesheet(SKIN_SHEET, css)?;
    one_sheet(ui);
    Ok(())
}

#[cfg(feature = "skins")]
/// The sheets under every skin, added once: the default look, and the code
/// editor's colors for both sides.
fn base_sheets(ui: &mut Ui) -> Result<(), Vec<Diagnostic>> {
    types_only(ui);
    let has = |ui: &Ui, name: &str| ui.stylesheet_names().any(|n| n == name);
    if !has(ui, STYLE_SHEET) {
        ui.set_stylesheet_from(STYLE_SHEET, Some(STYLE_FILE), crate::STYLE)?;
    }
    #[cfg(feature = "code-editor")]
    if !has(ui, CODE_SHEET) {
        use rf_syntax::theme::{DARK, LIGHT};
        ui.set_stylesheet(CODE_SHEET, &format!("{}{}", DARK.css(":root, .dark"), LIGHT.css(".light")))?;
    }
    Ok(())
}

#[cfg(feature = "skins")]
/// Use a skin from an asset file. With an asset directory the file reloads
/// when it changes, so a skin can be edited while the app runs.
pub fn set_file(ui: &mut Ui, path: &str) -> Result<(), String> {
    base_sheets(ui).map_err(|_| "the default widget style does not parse".to_string())?;
    ui.set_stylesheet_file(SKIN_SHEET, path)?;
    one_sheet(ui);
    Ok(())
}

/// Show the light or the dark side of the skin: sets the class `light` or
/// `dark` on the root node (call it again after `Ui::set_root`). The class
/// also works on any other node: the nodes below it get that side.
pub fn set_scheme(ui: &mut Ui, scheme: Scheme) {
    let Some(root) = ui.context().root() else { return };
    for s in [Scheme::Dark, Scheme::Light] {
        let _ = if s == scheme { ui.add_class(root, s.class()) } else { ui.remove_class(root, s.class()) };
    }
}

// ---- native widgets ------------------------------------------------------------

/// Values a native widget made from CSS variables, kept until the
/// variables at its node change.
pub struct Kept<T> {
    stamp: VarsStamp,
    value: Option<T>,
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Kept { stamp: VarsStamp::default(), value: None }
    }
}

impl<T> Kept<T> {
    /// Make the values new with `read` when the variables changed since
    /// the last call (or nothing is kept). True: they are new.
    pub fn refresh(&mut self, cx: &WidgetCx, read: impl FnOnce(&WidgetCx) -> T) -> bool {
        let changed = cx.vars_changed(&mut self.stamp);
        if changed || self.value.is_none() {
            self.value = Some(read(cx));
            return true;
        }
        false
    }

    /// The kept values. None before the first [`Kept::refresh`].
    pub fn get(&self) -> Option<&T> {
        self.value.as_ref()
    }

    /// Take the values out (to use them while the widget itself is
    /// borrowed); give them back with [`Kept::put`].
    pub fn take(&mut self) -> Option<T> {
        self.value.take()
    }

    pub fn put(&mut self, value: T) {
        self.value = Some(value);
    }
}

/// The first of the variables `names` that is set and is a color.
pub fn color(cx: &WidgetCx, names: &[&str]) -> Option<u32> {
    names.iter().find_map(|n| cx.var(n).and_then(|v| renderfi::parse_color(v.trim())))
}

/// Like [`color`], or `fallback`.
pub fn color_or(cx: &WidgetCx, names: &[&str], fallback: u32) -> u32 {
    color(cx, names).unwrap_or(fallback)
}

/// A variable as a number of pixels (`12`, `12px`).
pub fn px(cx: &WidgetCx, name: &str) -> Option<f32> {
    cx.var(name).and_then(crate::tree::parse_number).map(|v| v as f32)
}

/// Like [`px`], or `fallback`.
pub fn px_or(cx: &WidgetCx, name: &str, fallback: f32) -> f32 {
    px(cx, name).unwrap_or(fallback)
}

/// A variable that names an icon: a name registered with `Ui::add_svg`,
/// or inline SVG in quotes. `none` and a missing variable are None: the
/// widget then draws its built-in shape.
pub fn icon(cx: &WidgetCx, name: &str) -> Option<Arc<str>> {
    let v = cx.var(name)?.trim();
    let v = v.strip_prefix(['"', '\'']).and_then(|u| u.strip_suffix(['"', '\''])).unwrap_or(v);
    (!v.is_empty() && v != "none").then(|| Arc::from(v))
}

/// A variable that is `bold` or `normal` (`--rf-grid-header-font-weight`).
pub fn bold(cx: &WidgetCx, name: &str, fallback: bool) -> bool {
    match cx.var(name).map(str::trim) {
        Some("bold") => true,
        Some("normal") => false,
        _ => fallback,
    }
}

/// `c` with its alpha replaced.
pub fn alpha(c: u32, a: u8) -> u32 {
    (c & 0x00FF_FFFF) | ((a as u32) << 24)
}

#[cfg(feature = "skins")]
impl crate::Widgets {
    /// Use a built-in skin (see [`set`]).
    pub fn set_skin(&mut self, ui: &mut Ui, skin: Skin) -> Result<(), Vec<Diagnostic>> {
        set(ui, skin)
    }

    /// Use the skin made for the running system ([`Skin::platform`]):
    /// macOS-inspired on macOS, Windows-11-inspired on Windows, else the
    /// default look. Apps opt in with this call. Returns the skin.
    pub fn use_platform_skin(&mut self, ui: &mut Ui) -> Skin {
        let skin = Skin::platform();
        let r = set(ui, skin);
        debug_assert!(r.is_ok(), "the built-in skin {} does not parse: {r:?}", skin.name());
        skin
    }
}
