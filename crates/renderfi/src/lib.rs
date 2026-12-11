//! renderfi: a retained, reflected, thread-safe UI engine.
//!
//! Build a tree from code (any thread, through [`Remote`]) or from markup,
//! style it with CSS, lay it out with flexbox, feed it input, and render it.
//!
//! ```no_run
//! use renderfi::Ui;
//! let mut ui = Ui::new();
//! let root = ui.load_markup(r#"
//!   <box style="flex-direction: column; padding: 16">
//!     <style> :root { --rf-fg: #e6e6e6 } text { color: var(--rf-fg) } </style>
//!     <text text-key="hello">Hello</text>
//!   </box>"#).unwrap();
//! ui.set_root(root).unwrap();
//! ui.render_to_image("hello.png", &renderfi::ImageOptions::new(640, 360)).unwrap();
//! ```

mod access;
mod causes;
pub mod access_request;
mod assets;
mod pool;
mod scope;
mod timeline;
pub mod canvas;
mod anchor;
mod animate;
mod autofill;
mod builder;
// The CPU renderer (fatmap, the feature `cpu-renderer`). The web build
// draws with WebGPU only.
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
mod cpu_render;
mod component;
mod custom;
mod data;
pub mod expr;
mod signals;
mod declarations;
mod clipboard;
mod border_image;
mod deco;
mod edit;
mod fontface;
mod textfield;
mod richtext;
#[cfg(feature = "contenteditable")]
pub mod rich;
#[cfg(not(feature = "contenteditable"))]
mod rich_off;
#[cfg(not(feature = "contenteditable"))]
use rich_off as rich;
mod sandbox;
pub mod script;
mod script_build;
mod select;
mod skip;
mod sheet_cache;
mod frame;
mod glass;
mod kept;
mod match_memo;
mod generated;
mod first_line;
mod placeholder;
mod skip_ink;
mod counters;
mod markers;
mod html;
mod hook;
mod html_elements;
mod html_forms;
mod html_validity;
pub use html_forms::{RESET as FORM_RESET, SUBMIT as FORM_SUBMIT, encode_form_data};
mod input;
pub mod gesture;
mod touch;
mod dnd;
pub use dnd::{AUTO_SCROLL_EDGE, AUTO_SCROLL_SPEED};
pub mod motion;
mod motion_events;
mod observe;
pub use observe::{ObserverEntry, ObserverId, ObserverInfo, ObserverKind, ObserverStats, ResizeBox};
mod layers;
mod svg_filters;
mod placing;
mod space3d;
mod inspect;
mod lang;
mod image_cache;
mod images;
pub mod locale;
pub use rf_util::pattern;
pub mod validity;
mod locales;
pub use locales::{LocaleChoice, LocaleInfo, negotiate_language, plural_form};
mod markup;
mod measure;
mod media;
mod keyboard;
mod tilt;
mod material;
pub mod links;
pub mod native;
pub mod regions;
mod query;
pub mod scroll;
pub mod scrollbar;
pub mod schema;
pub mod viewport;
mod targets;
mod vectors;
pub mod virtual_list;
mod memory;
mod page;
mod part_report;
pub use part_report::PartReach;

pub use access::{AccessNode, AccessRange, Relation, TableInfo};
pub use access_request::{AccessId, AccessRequest};
pub use anchor::Anchor3d;
pub use animate::{AnimationClock, AnimationInfo, AnimationKind, Easing, TransitionTiming};
pub use assets::{AssetEvent, AssetSink, AssetSource, BundleAssets, ChainAssets, DirAssets, FetchCheck, FetchStep, HttpAssets, assets_from_env, is_url, normalize_path};
pub use image_cache::{ImageState, ImageStats};
pub use targets::MAX_TARGET_SIDE;
pub use sandbox::{ActionRule, BlockedAction, DocumentLimits, DocumentPolicy, DocumentSource, OriginPolicy, PayloadKind};
pub use builder::{Builder, NodeRef};
pub use hook::UiHook;
pub use script::{
    ScriptArtifact, ScriptCall, ScriptCompiler, ScriptCompletions, ScriptDiagnostic, ScriptHost, ScriptHover, ScriptId, ScriptItem, ScriptItemKind, ScriptJob, ScriptQuery, ScriptSection, ScriptSeverity, ScriptSignature, ScriptTarget,
    ScriptTiming,
};
pub use script_build::{SCRIPT_CACHE_FOLDER, ScriptCacheStats};
pub use data::Row;
pub use page::PageState;
pub use measure::{MeasureTextInfo, TextMeasure, WhiteSpace};
pub use media::MediaQueryList;
pub use virtual_list::{ScrollToIndex, VirtualRange, Virtualizer};
pub use signals::{BindingInfo, BindingKind, ENV_SIGNALS, Signal, SignalChange, SignalInfo, SignalKind, SignalLogState, SignalOp, SignalReader, SignalSender, SignalStats, SignalValue, SignalWrite, Watch, WatchId, WriteSource};
pub use declarations::{DeclError, DeclTarget, plan_declaration, plan_style};
pub use lang::{LanguageInfo, LanguageLayer, language_fallbacks, parse_language, placeholders};
pub use causes::{CauseKind, FrameRecord, UpdateCause};
pub use frame::{BoxModel, FrameStats, FrameWork, Highlight, Mark, NodeLayout, TextStats};
pub use inspect::{STYLE_CATEGORIES, TOOL_SHEET, DeclState, EditChange, MatchedStyles, NodeSource, StyleDecl, StyleEdit, StyleRule, StyleTarget};
pub use rf_core::Mode;
pub use rf_util::cancel::{CancelReason, CancelToken};
pub use rf_util::promise::Promise;
pub use rf_util::{Capitalize, EnterKey, Keyboard, TextInputHints};
pub use rf_markup::{ColorScheme, Contrast, Pointer, PointerDevices};
pub use rf_markup::{AttrSpan, DeclSpan, NodeSpan, Pos, RuleSpan, Span};
pub use clipboard::{ClipboardRequest, EditCommand, EditKeys};
pub use input::{Action, ContextMenuRequest, Input, Key, Modifiers, PointerButton, PointerEvent, PointerKind, PointerPhase, TOUCH_SLOP};
pub use gesture::{Axis, Pan, PanStep, PinchPhase};
pub use motion::{MotionChannel, MotionInfo, MotionKind};
pub use scroll::{ScrollAlign, ScrollBehavior, ScrollConfig, ScrollIntoView, ScrollOptions, ScrollPhase, ScrollSource};
pub use keyboard::KEYBOARD_MARGIN;
pub use tilt::{TILT_MAX, TILT_RATE, TILT_SMOOTH, TILT_STEP};
pub use rf_core::{
    Atom, Color, Context, CssEnv, Error, KeyboardSlide, EventDesc, EventInfo, IntoAtom, Kind, Length, LengthUnit, Node, NodeId, Op, OpError, PropDesc, PropertyInfo, Registry, Remote,
    Transaction, TypeDesc, TypeId, TypeInfo, Value, atoms, flags, style,
};
pub use rf_markup::Diagnostic;
/// What [`Ui::paint_state`] gives: equal values, the same picture.
pub type PaintState = (u64, u64, u64, u32, u32);
/// What changed in a node (`Context::take_changes`).
pub use rf_core::tree::dirty;
/// A CSS color (`#rgb`, `#rrggbbaa`, `rgb()`, `rgba()`, a name) as straight alpha 0xAARRGGBB.
pub use rf_core::value::{named_colors, parse_color};
pub use native::{NativeWidget, Selectable, VarsStamp, WidgetCx};
pub use material::Material;
pub use regions::{InspectBuilder, Region, RegionEdit, RegionPath, RegionProp, RegionSelector, RegionSet, RegionState, Picked};
/// The clock: `Instant` that also works in a browser.
pub use rf_util::time;
/// Memory accounting: counters, usage, snapshots and diffs (see `Ui::memory_usage`).
pub use rf_util::mem;
/// The log hook: tools listen, the app and the library write lines (`log_info!` ...).
pub use rf_util::{log, log_debug, log_error, log_info, log_warn};
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
pub use rf_render::FatmapRenderer;
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
pub use cpu_render::{ImageOptions, ImageTarget};
pub use rf_image::ImageFormat;
pub use rf_render::{Cmd, DisplayList, Fill, FillRule, Image, Paint, Path, PathVerb, PixelRect, Rect, SubpixelOrder, Surface, Transform, map_point, map_rect};
pub use richtext::{Clip, FieldStyle};
#[cfg(feature = "contenteditable")]
pub use rich::{Align, BeforeInput, BeforeInputFn, Block, BlockKind, EditInputType, EditableSelection, MixedStyles, Pos as EditPos, Sel as EditSel, TextCommand, TextEditInfo, TextFormat, TextPoint};
pub use rf_text::{Attrs, Font, FontCollection, FontId, RichText, TextBlock, TextBuffer};
pub use rf_render::gpu::TargetJob;
/// Image decoders: implement [`rf_image::DecoderProvider`] to add formats.
pub use rf_image;
/// Fonts and text: the index of installed fonts ([`rf_text::system`]),
/// grapheme clusters ([`rf_text::grapheme`]), text layout.
pub use rf_text;
pub use vectors::VectorImage;

use std::collections::HashMap;
use std::sync::Arc;

/// The Cargo features of renderfi and whether this build has them (see
/// docs/guide/slim-builds.md). Image decoders are in [`rf_image::Registry`].
pub const FEATURES: &[(&str, bool)] = &[
    ("cpu-renderer", rf_render::CPU_RENDERER),
    ("default-fonts", cfg!(feature = "default-fonts")),
    ("font-sans", cfg!(feature = "font-sans")),
    ("font-sans-bold", cfg!(feature = "font-sans-bold")),
    ("font-mono", cfg!(feature = "font-mono")),
    ("bidi", cfg!(feature = "bidi")),
    ("color-emoji", cfg!(feature = "color-emoji")),
    ("system-fonts", cfg!(feature = "system-fonts")),
    ("components", cfg!(feature = "components")),
    ("sandbox", cfg!(feature = "sandbox")),
    ("html-preset", cfg!(feature = "html-preset")),
    ("contenteditable", cfg!(feature = "contenteditable")),
    ("observers", cfg!(feature = "observers")),
    ("virtual-lists", cfg!(feature = "virtual-lists")),
    ("inspect", cfg!(feature = "inspect")),
    ("accessibility", cfg!(feature = "accessibility")),
    ("animations", cfg!(feature = "animations")),
    ("motion-path", cfg!(feature = "motion-path")),
    ("svg-filters", cfg!(feature = "svg-filters")),
    ("liquid-glass", cfg!(feature = "liquid-glass")),
    ("intl", cfg!(feature = "intl")),
    ("intl-locales", cfg!(feature = "intl-locales")),
];

/// True when this build of renderfi has the Cargo feature `name`.
pub fn has_feature(name: &str) -> bool {
    FEATURES.iter().any(|&(n, on)| n == name && on)
}

/// The settings `@media` reads that are not about the viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    system_scheme: ColorScheme,
    forced_scheme: Option<ColorScheme>,
    contrast: Contrast,
    pointer: PointerDevices,
    /// The screen and the app show a high dynamic range.
    high_range: bool,
    /// The user asked for less transparency.
    reduced_transparency: bool,
    /// The window does not have the focus (`Ui::set_page_state`).
    window_inactive: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look { system_scheme: ColorScheme::Light, forced_scheme: None, contrast: Contrast::NoPreference, pointer: PointerDevices::MOUSE, high_range: false, reduced_transparency: false, window_inactive: false }
    }
}

/// Fonts used for the `font-family`, `font-weight` and `font-style`
/// properties. Make the mono faces the same as `mono` when there are none
/// ([`FontSet::new`] does); sans text has no italic face.
#[derive(Clone, Copy, Debug)]
pub struct FontSet {
    pub sans: FontId,
    pub sans_bold: FontId,
    pub mono: FontId,
    pub mono_bold: FontId,
    pub mono_italic: FontId,
    pub mono_bold_italic: FontId,
}

impl FontSet {
    /// A set whose mono bold and italic faces are the regular mono face.
    pub fn new(sans: FontId, sans_bold: FontId, mono: FontId) -> FontSet {
        FontSet { sans, sans_bold, mono, mono_bold: mono, mono_italic: mono, mono_bold_italic: mono }
    }
}

/// The state of a `Ui` after an update (see `Ui::same_frame`).
struct Updated {
    /// Width and height, as bits.
    size: (u32, u32),
    /// `FrameState::paint_state`.
    state: (u64, u64, u64, u32, u32),
    /// `Context::structure_version`.
    structure: u64,
    /// The fixed clock (`Ui::set_time`), as bits.
    fixed_time: Option<u64>,
    at: rf_util::time::Instant,
}

/// A UI: the tree and reflection ([`Context`]), fonts, stylesheets, language
/// tables, input state, layout results and a renderer.
pub struct Ui {
    ctx: Context,
    fonts: FontCollection,
    font_set: Option<FontSet>,
    frame: frame::FrameState,
    #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
    renderer: Option<FatmapRenderer>,
    threads: u32,
    /// Named stylesheets in cascade order (later wins). A theme is one slot.
    /// A sheet is shared: with the other `Ui`s of the process that parsed
    /// the same text (sheet_cache.rs), and with the style index, which
    /// reads it in place.
    sheets: Vec<(String, Arc<rf_markup::Stylesheet>)>,
    /// The file a sheet given as text was read from ([`Ui::set_stylesheet_from`]):
    /// sheet name, file. For tools only (the inspector says `harbor.css:133`).
    sheet_files: Vec<(String, Arc<str>)>,
    /// The sheets whose type selectors name node types only
    /// ([`Ui::set_types_only_stylesheet`]).
    type_sheets: Vec<String>,
    /// A sheet changed after the style index was made: `sync_styles`
    /// makes the index again, once, before the next update styles.
    styles_stale: bool,
    /// The media lists of `@import`s that gate at-rules (`@keyframes`,
    /// `@font-face`, ...), with their answers when the index was made, and
    /// the viewport and settings they were last asked for. A change of an
    /// answer makes a new index. Empty for most apps: no work then.
    gates: Vec<(Arc<rf_markup::Gate>, bool)>,
    gates_seen: Option<((f32, f32), rf_markup::MediaEnv)>,
    /// The viewport the gates are asked for (the one of this update).
    gate_viewport: (f32, f32),
    /// The keyboard on the screen: its slide and the field it keeps in
    /// view (keyboard.rs).
    keyboard: keyboard::Keyboard,
    /// `env(device-tilt-*)` (tilt.rs).
    tilt: tilt::Tilt,
    /// The `@font-face` rules of the sheets and their loads (fontface.rs).
    font_faces: fontface::FontFaces,
    style_index: Option<rf_markup::StyleIndex>,
    /// The material the window shows, the last wish of the root that the
    /// app's loop took, and the color frames start from (material.rs).
    window_material: rf_util::Material,
    /// What `@media` asks of the user and the device (see `media_env`).
    look: Look,
    material_wish: rf_util::Material,
    clear_color: u32,
    /// `@keyframes` of all stylesheets by name (a later sheet wins).
    keyframes: HashMap<String, rf_markup::Keyframes>,
    /// `@position-try` rules of all stylesheets by name (a later one wins).
    position_tries: HashMap<String, Arc<rf_markup::PositionTry>>,
    /// Nodes removed with `Ui::remove` that show their exit motion (exit.rs).
    exits: exit::Exits,
    /// View transitions (view_transition.rs).
    vt: view_transition::ViewTransitions,
    /// `@property` rules of all stylesheets.
    registered: frame::Registered,
    /// Language tables and the active one (lang.rs).
    languages: lang::Languages,
    input: input::InputState,
    vectors: vectors::VectorStore,
    /// App images by name (set_image).
    images: HashMap<String, std::sync::Arc<rf_render::Image>>,
    /// Display lists waiting to be drawn into render targets (targets.rs).
    target_jobs: Vec<TargetJob>,
    /// Image decoders and async loads (load_image).
    loader: images::Loader,
    /// Canvas drawings by name (set_drawing).
    drawings: HashMap<String, canvas::Prepared>,
    data: data::DataStore,
    /// The signals: the state by name, and who reads it (signals.rs).
    signals: signals::Signals,
    /// Updates run again in one frame because signals were written in it.
    signal_reruns: u8,
    built: builder::Built,
    viewport: (f32, f32),
    /// The media signals (`Ui::set_media_signal`, media.rs).
    media: media::MediaSignals,
    /// The window's life as the env signals show it (`Ui::set_page_state`).
    page: page::PageState,
    /// Fixed time set by `set_time` (tests, recording); None = real time.
    fixed_time: Option<f64>,
    started: rf_util::time::Instant,
    /// The time of the frame being made, on the UI clock (`set_present_time`).
    present_time: f64,
    /// The animation clock once a tool slowed it down, paused or moved it
    /// (animate.rs); `None`: animations run on the UI clock.
    anim_clock: Option<animate::TimeScale>,
    /// `view_key` when `view_changed` last looked.
    seen_view: u64,
    /// What the scroll-driven animations last saw: the view key and the
    /// version of the timelines (see timeline.rs).
    timeline_key: (u64, u64),
    /// Updates in a row that the timelines asked for (a loop guard).
    timeline_reruns: u8,
    /// `paint_state` of the last rendered frame.
    rendered: Option<(u64, u64, u64, u32, u32)>,
    /// What the UI was right after the update of `needs_render`: while it
    /// is still that, `prepare_frame` does not update again.
    updated: Option<Updated>,
    /// Native widget types and instances (native.rs).
    native: std::cell::RefCell<native::NativeStore>,
    /// Property schemas by name (schema.rs).
    schemas: schema::Schemas,
    /// Asset files: sources, requests, hot reload (assets/).
    assets: assets::Assets,
    /// What tools keep: source positions, live style edits (inspect.rs).
    tools: inspect::ToolState,
    /// Markup components: definitions and instances (component.rs).
    components: component::Components,
    /// Documents that are not trusted and their policies (sandbox.rs).
    sandbox: sandbox::Sandbox,
    /// The HTML preset, when it is on (html.rs).
    html: Option<Box<html::Html>>,
    /// Editable nodes (contenteditable, rich/).
    #[cfg_attr(not(feature = "contenteditable"), allow(dead_code))]
    rich: rich::RichStore,
    /// The nodes `::before` and `::after` rules made (generated.rs).
    generated: generated::GeneratedNodes,
    /// CSS counters (counters.rs).
    counters: counters::Counters,
    /// List items and their markers (markers.rs).
    markers: markers::Markers,
    /// Why some element types are not there, by tag (markup.rs).
    missing_elements: HashMap<Box<str>, Box<str>>,
    /// Code that runs for new nodes of some types (`set_type_hook`).
    type_hooks: HashMap<TypeId, TypeHook>,
    /// `RF_MEMORY_LOG`: a memory summary now and then (memory.rs).
    memory_log: Option<Box<memory::MemoryLog>>,
    /// The part report, when it is on (part_report.rs): page rules that
    /// reach the inner parts of built-in widgets.
    part_report: Option<Box<part_report::PartReport>>,
    /// The report was turned on: check the parts at the next update even
    /// when it styles nothing.
    part_report_due: bool,
    /// Parts the report checked ([`Ui::part_report_checks`]).
    part_report_checks: u64,
    /// The host's add-ins (hook.rs).
    hooks: hook::Hooks,
    /// Script sections and their hosts (script.rs).
    scripts: script::Scripts,
    /// Motion values (motion.rs).
    motions: motion::Motions,
    /// Cancel tokens of nodes (`Ui::scope`, scope.rs).
    scopes: scope::Scopes,
    /// Resize and intersection observers (observe.rs).
    observers: observe::Observers,
    /// The nodes with handlers of animation and transition events (motion_events.rs).
    motion_listeners: motion_events::MotionListeners,
}

/// Code that runs for each new node of a type, at the start of the next
/// update (see [`Ui::set_type_hook`]).
pub type TypeHook = std::sync::Arc<dyn Fn(&mut Ui, NodeId) + Send + Sync>;

impl Ui {
    /// A UI with the bundled fonts (see [`Ui::load_default_fonts`]) and one
    /// render thread per core.
    pub fn new() -> Ui {
        Self::with_threads(0)
    }

    /// `threads`: render workers. 0 = one per core, 1 = render on the calling thread.
    pub fn with_threads(threads: u32) -> Ui {
        let mut ui = Ui {
            ctx: Context::new(),
            fonts: FontCollection::new(),
            font_set: None,
            frame: frame::FrameState::new(),
            #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
            renderer: None,
            threads,
            sheets: Vec::new(),
            type_sheets: Vec::new(),
            sheet_files: Vec::new(),
            styles_stale: false,
            gates: Vec::new(),
            gates_seen: None,
            gate_viewport: (0.0, 0.0),
            keyboard: keyboard::Keyboard::default(),
            tilt: tilt::Tilt::default(),
            font_faces: Default::default(),
            style_index: None,
            window_material: rf_util::Material::None,
            look: Look::default(),
            material_wish: rf_util::Material::None,
            clear_color: 0xFF00_0000,
            keyframes: HashMap::new(),
            position_tries: HashMap::new(),
            exits: exit::Exits::default(),
            vt: view_transition::ViewTransitions::default(),
            registered: frame::Registered::default(),
            languages: lang::Languages::default(),
            input: input::InputState::default(),
            vectors: vectors::VectorStore::default(),
            images: HashMap::new(),
            target_jobs: Vec::new(),
            loader: images::Loader::default(),
            drawings: HashMap::new(),
            data: data::DataStore::default(),
            signals: signals::Signals::default(),
            signal_reruns: 0,
            built: builder::Built::default(),
            viewport: (0.0, 0.0),
            media: media::MediaSignals::default(),
            page: page::PageState::default(),
            fixed_time: None,
            started: rf_util::time::Instant::now(),
            present_time: 0.0,
            anim_clock: None,
            seen_view: 0,
            timeline_key: (0, 0),
            timeline_reruns: 0,
            rendered: None,
            updated: None,
            native: Default::default(),
            schemas: Default::default(),
            assets: Default::default(),
            tools: Default::default(),
            components: Default::default(),
            sandbox: Default::default(),
            html: None,
            rich: Default::default(),
            generated: Default::default(),
            counters: Default::default(),
            markers: Default::default(),
            missing_elements: HashMap::new(),
            type_hooks: HashMap::new(),
            memory_log: memory::MemoryLog::from_env(),
            part_report: (cfg!(feature = "inspect") && rf_util::env::on("RF_PART_REPORT")).then(Box::default),
            part_report_due: true,
            part_report_checks: 0,
            hooks: hook::Hooks::default(),
            scripts: Default::default(),
            motions: Default::default(),
            scopes: Default::default(),
            observers: Default::default(),
            motion_listeners: Default::default(),
        };
        // `:state(name)` reads the words of `states` (see `set_custom_state`)
        ui.ctx.allow_free_attribute("states");
        // what the keyboard on the screen should be like for a field (the
        // HTML attributes; `Ui::text_input_hints` reads them), on every
        // node in plain RFML too
        for name in edit::KEYBOARD_ATTRIBUTES {
            ui.ctx.allow_free_attribute(name);
        }
        // a group of fields the system fills in together (autofill.rs)
        ui.ctx.allow_free_attribute(autofill::GROUP_ATTRIBUTE);
        ui.load_default_fonts();
        ui
    }

    /// Load the fonts that are part of the program and make them the font
    /// set. Each bundled font is a Cargo feature (`default-fonts` has all
    /// three, about 1.8 MB):
    ///
    /// - `font-sans`: Noto Sans Regular, for all sans text;
    /// - `font-sans-bold`: Noto Sans Bold; without it bold text is the
    ///   regular face made bold by drawing (as browsers do);
    /// - `font-mono`: Noto Sans Mono; without it mono text uses the sans face.
    ///
    /// With no bundled font and the feature `system-fonts`, the installed
    /// fonts are turned on and their `sans-serif` and `monospace` faces make
    /// the set. Else there is no font set until the app adds fonts and
    /// calls [`Ui::set_font_set`] (text is not drawn before that).
    /// [`Ui::new`] calls this.
    // (a build without some fonts has `None` for them: unwrapping that is right)
    #[allow(clippy::unnecessary_literal_unwrap)]
    pub fn load_default_fonts(&mut self) {
        let _start = rf_trace::startup::span("fonts (the bundled ones)");
        // The bytes are part of the program: nothing is copied, and only
        // the pages of the tables and glyphs that are read get loaded.
        #[allow(unused_variables, unused_mut)]
        let mut load = |b: &'static [u8]| Some(self.fonts.add(Font::from_font_bytes(rf_text::FontBytes::from_static(b), 0).expect("bundled font parses")));
        #[cfg(feature = "font-sans")]
        let sans = load(include_bytes!("../../../assets/fonts/NotoSans-Regular.ttf"));
        #[cfg(not(feature = "font-sans"))]
        let sans: Option<FontId> = None;
        #[cfg(feature = "font-sans-bold")]
        let sans_bold = load(include_bytes!("../../../assets/fonts/NotoSans-Bold.ttf"));
        #[cfg(not(feature = "font-sans-bold"))]
        let sans_bold: Option<FontId> = None;
        #[cfg(feature = "font-mono")]
        let mono = load(include_bytes!("../../../assets/fonts/NotoSansMono-Regular.ttf"));
        #[cfg(not(feature = "font-mono"))]
        let mono: Option<FontId> = None;
        let Some(regular) = sans.or(mono).or(sans_bold) else {
            return self.load_system_font_set();
        };
        let sans = sans.unwrap_or(regular);
        let mono = mono.unwrap_or(sans);
        self.fonts.set_fallbacks(if mono == sans { vec![sans] } else { vec![sans, mono] });
        let sans_bold = sans_bold.unwrap_or_else(|| self.fonts.styled(sans, true, false));
        self.set_font_set(FontSet::new(sans, sans_bold, mono));
    }

    /// No bundled font: the installed `sans-serif` and `monospace` faces,
    /// when the build has `system-fonts` and the system has them.
    fn load_system_font_set(&mut self) {
        if !cfg!(feature = "system-fonts") {
            return;
        }
        self.fonts.enable_system_fonts();
        let face = |family: &str, weight: u16| self.fonts.match_family(family, weight, false);
        let Some(sans) = face("sans-serif", 400) else {
            rf_util::log_warn!("fonts", "no bundled font and no installed sans-serif font: text is not drawn until the app adds a font");
            return;
        };
        let sans_bold = face("sans-serif", 700).unwrap_or_else(|| self.fonts.styled(sans, true, false));
        let mono = face("monospace", 400).unwrap_or(sans);
        self.set_font_set(FontSet::new(sans, sans_bold, mono));
    }

    pub fn fonts(&self) -> &FontCollection {
        &self.fonts
    }

    pub fn fonts_mut(&mut self) -> &mut FontCollection {
        self.frame.invalidate();
        &mut self.fonts
    }

    /// Use the fonts installed on this system, next to the app's own:
    /// characters the app's fonts lack (other scripts, emoji in colour) come
    /// from the best installed font, `font-family` can name any installed
    /// family, and bold and italic text use real faces when the system has
    /// them. Off by default, so that a UI looks the same on every machine.
    ///
    /// Cheap to turn on: the list of installed fonts is read (from a cache
    /// file) the first time it is needed, and a font file is opened the
    /// first time one of its glyphs is used.
    pub fn enable_system_fonts(&mut self) {
        self.fonts_mut().enable_system_fonts();
    }

    /// The fonts in use for families and weights (set by `load_default_fonts`).
    pub fn font_set(&self) -> Option<FontSet> {
        self.font_set
    }

    pub fn set_font_set(&mut self, set: FontSet) {
        self.font_set = Some(set);
        self.frame.invalidate();
    }

    /// The tree, reflection and transactions.
    pub fn context(&self) -> &Context {
        &self.ctx
    }

    pub fn context_mut(&mut self) -> &mut Context {
        &mut self.ctx
    }

    /// For other threads: build transactions that apply at the next frame.
    pub fn remote(&self) -> Remote {
        self.ctx.remote()
    }

    // ---- building ---------------------------------------------------------

    /// Create a node of type `ty`, apply CSS declarations, append it to
    /// `parent`. A component type gets its template at once.
    pub fn add(&mut self, parent: Option<NodeId>, ty: &str, style: &str) -> Result<NodeId, Error> {
        let n = self.ctx.create(ty)?;
        self.set_style(n, style)?;
        if let Some(p) = parent {
            self.append_child(p, n)?;
        }
        if self.ctx.node(n).is_some_and(|x| self.components.is_defined(x.ty)) {
            self.component_attach(n);
        }
        Ok(n)
    }

    /// Create a text node with content.
    pub fn add_text(&mut self, parent: NodeId, text: &str, style: &str) -> Result<NodeId, Error> {
        let n = self.add(Some(parent), "text", style)?;
        self.ctx.set(n, atoms::TEXT, text)?;
        Ok(n)
    }

    /// Set a property. On a component instance, the nodes bound to the
    /// prop show the new value at once. With the HTML preset, the `type`
    /// of an `<input>` takes effect (`password` dots, the type's pattern).
    pub fn set(&mut self, node: NodeId, prop: impl IntoAtom, value: impl Into<Value>) -> Result<(), Error> {
        let prop = self.ctx.atom_of(prop);
        self.ctx.set(node, prop, value)?;
        self.signal_set_hooks(node, prop);
        Ok(())
    }

    /// A property's value as a tool may show it: the `text` of a password
    /// field is dots (one per character), every other value is as it is.
    /// The inspector, the tree dump and rf-testkit's reports use it.
    pub fn shown_value<'a>(&self, node: NodeId, prop: Atom, value: &'a Value) -> std::borrow::Cow<'a, Value> {
        if prop == atoms::TEXT && self.is_password(node) {
            std::borrow::Cow::Owned(crate::signals::masked(value))
        } else {
            std::borrow::Cow::Borrowed(value)
        }
    }

    /// A property's value. The `text` of a field is its current text even
    /// while a long text is not yet written to the property (see
    /// [`Ui::sync_field_text`]).
    pub fn get(&self, node: NodeId, prop: impl IntoAtom) -> Result<Value, Error> {
        let prop = self.ctx.atom_of(prop);
        if prop == atoms::TEXT
            && let Some(t) = self.frame.fields.newer_text(&self.ctx, node)
        {
            return Ok(Value::String(t));
        }
        if prop == atoms::MARKUP
            && let Some(m) = self.rich_newer_markup(node)
        {
            return Ok(Value::String(m));
        }
        self.ctx.get(node, prop)
    }

    /// Apply CSS declarations: `"width: 200; flex-direction: column"`.
    /// These are set on the node itself, so they beat stylesheet rules
    /// (like an inline `style` attribute).
    /// A custom property (`--gap: 8px`) is the node's own too: its subtree
    /// inherits it and `var()` reads it ([`Ui::set_css_var`]).
    ///
    /// Like the web's `style` attribute, a declaration with `!important`
    /// wins over `!important` rules, and `inherit` and `revert-layer`
    /// work. Those go through the cascade with the custom properties, and
    /// so does a value with `var()` (`padding: 2px var(--gutter)`,
    /// `color: rgb(var(--ink))`): it is worked out when the node is styled,
    /// as in a sheet.
    pub fn set_style(&mut self, node: NodeId, decls: &str) -> Result<(), Error> {
        self.apply_style(node, decls, None)
    }

    /// [`Ui::set_style`]. With `html_tag` (the `style` attribute of an
    /// element of an HTML page): a declaration that cannot be read is left
    /// out with a warning that names the element, as a browser does,
    /// instead of an error.
    pub(crate) fn apply_style(&mut self, node: NodeId, decls: &str, html_tag: Option<&str>) -> Result<(), Error> {
        // (the common case: plain values, set on the node)
        let wide = html_tag.is_some() && has_wide_keyword(decls);
        let ordered = physical_after_logical(decls);
        let kept = drop_reset_longhands(decls);
        let decls: &str = &kept;
        if !decls.contains("--") && !decls.contains('!') && !has_cascade_keyword(decls) && !has_node_function(decls) && !wide && !ordered {
            match plan_style(&NodeDecls { ctx: &self.ctx, node }, decls) {
                Ok(plan) => return self.drop_own_decls(node, plan),
                Err(e) if html_tag.is_none() => return Err(e.error),
                Err(_) => {} // (each declaration on its own, below)
            }
        }
        // custom properties, `!important` and the keywords that need the
        // cascade go to it; the others are properties
        let (mut own, mut rest) = (Vec::new(), String::new());
        // (split where no parenthesis is open: `if(a: 1px; else: 2px)` is one value)
        for decl in rf_core::effects::split_top(decls, ';') {
            // (an empty declaration is nothing, as in CSS: `; color: red`,
            // `color: red;;`, a `;` alone)
            if decl.trim().is_empty() {
                continue;
            }
            let Some((k, v)) = decl.split_once(':') else {
                if let Some(tag) = html_tag {
                    if !decl.trim().is_empty() {
                        self.frame.warn(format!("<{tag}> style=\"...\": '{}' is no `name: value` declaration; it is left out", decl.trim()));
                    }
                    continue;
                }
                rest.push_str(decl);
                rest.push(';');
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            // (the old `-webkit-box` has no property of its own here: `display: -webkit-box` is a block)
            if k.eq_ignore_ascii_case("-webkit-box-orient") {
                continue;
            }
            let (v, important) = match v.rsplit_once('!') {
                Some((v, imp)) if imp.trim().eq_ignore_ascii_case("important") => (v.trim(), true),
                _ => (v, false),
            };
            let keyword = matches!(rf_markup::css_wide(v), Some(rf_markup::CssWide::Inherit | rf_markup::CssWide::RevertLayer)) && frame::is_css_property(&self.ctx, k);
            // (in an HTML page `initial` beats the sheets, as on the web)
            let keyword = keyword || (wide && frame::is_css_property(&self.ctx, k) && rf_markup::css_wide(v).is_some());
            // (attr(), sibling-index(), if() and var() are worked out for
            // the node when it is styled, as in a sheet)
            let later = (has_node_function(v) || rf_markup::has_var(v)) && (frame::is_css_property(&self.ctx, k) || is_shorthand(k, v));
            // (a physical value after a logical one: the box's values keep
            // their order in the cascade, see `physical_after_logical`)
            let ordered = ordered && rf_markup::is_box(&k.to_ascii_lowercase());
            if k.starts_with("--") || important || keyword || later || ordered {
                // (the names of custom properties keep their case)
                let k = if k.starts_with("--") { k.to_string() } else { k.to_ascii_lowercase() };
                own.push((k, v.to_string(), important));
            } else if let Some(tag) = html_tag
                && let Err(e) = plan_declaration(&NodeDecls { ctx: &self.ctx, node }, k, v, &mut Vec::new())
            {
                let why = match e {
                    Error::UnknownProperty { .. } => "the engine does not know the property".to_string(),
                    e => e.to_string(),
                };
                self.frame.warn(format!("<{tag}> style=\"...\": '{k}: {v}': {why}; this declaration is left out"));
            } else {
                rest.push_str(decl);
                rest.push(';');
            }
        }
        let plan = plan_style(&NodeDecls { ctx: &self.ctx, node }, &rest).map_err(|e| e.error)?;
        if self.ctx.node(node).is_none() {
            return Err(Error::InvalidHandle { node });
        }
        // (without a sheet there is no cascade yet: make one)
        if self.style_index.is_none() && own.iter().any(|(k, _, _)| !k.starts_with("--")) {
            self.rebuild_style_index();
        }
        for (k, v, important) in own {
            if k.starts_with("--") {
                self.set_css_var(node, &k, Some(&v))?;
                continue;
            }
            // the longhands of a shorthand, each its own declaration
            let mut parts = Vec::new();
            if rf_markup::expand_shorthand(&k, &v, &mut |name, value| parts.push((name.to_string(), value))) == rf_markup::Expanded::Yes {
                // (a value set on the node for the shorthand would win too)
                if let Some(a) = self.ctx.lookup_atom(&k)
                    && self.ctx.get_set(node, a).is_some()
                {
                    self.ctx.set(node, a, Value::Null)?;
                }
            } else {
                parts = vec![(k, v)];
            }
            for (name, value) in parts {
                // (the node's own value would win over the cascade's)
                if let Some(a) = self.ctx.lookup_atom(&name)
                    && self.ctx.get_set(node, a).is_some()
                {
                    self.ctx.set(node, a, Value::Null)?;
                }
                self.frame.set_own_decl(node, &name, Some(&value), important);
            }
        }
        self.drop_own_decls(node, plan)
    }

    /// Apply `plan` (values set on the node); a declaration of the node's
    /// own style for the same property (`!important`, `inherit`) goes.
    fn drop_own_decls(&mut self, node: NodeId, plan: Vec<(Atom, Value)>) -> Result<(), Error> {
        if self.frame.has_own_decls(node) {
            for (a, _) in &plan {
                if let Some(name) = self.ctx.atom_name(*a) {
                    self.frame.set_own_decl(node, &name, None, false);
                }
            }
        }
        self.apply_plan(node, plan)
    }

    /// A bound `style` (`style={off ? "display: none" : ""}`) got the new
    /// text `new`; `old` is the text it set before. As in React, the new
    /// text replaces the old one: a declaration of `old` that `new` does
    /// not have goes (an empty text clears them all), then `new` is set.
    pub(crate) fn replace_bound_style(&mut self, node: NodeId, old: Option<&str>, new: &str) -> Result<(), Error> {
        if let Some(old) = old.filter(|o| *o != new) {
            // the properties set as values on the node, by their atoms
            let atoms = |ui: &Ui, css: &str| -> Vec<Atom> { rf_core::effects::split_top(css, ';').into_iter().filter_map(|d| plan_style(&NodeDecls { ctx: &ui.ctx, node }, d).ok()).flatten().map(|(a, _)| a).collect() };
            // the declarations of the node's own style (custom properties,
            // `!important`, `var()`), by their names, longhands for shorthands
            let names = |css: &str| -> Vec<String> {
                let mut out = Vec::new();
                for decl in rf_core::effects::split_top(css, ';') {
                    let Some((k, v)) = decl.split_once(':') else { continue };
                    let k = k.trim();
                    let k = if k.starts_with("--") { k.to_string() } else { k.to_ascii_lowercase() };
                    if rf_markup::expand_shorthand(&k, v.trim(), &mut |name, _| out.push(name.to_string())) != rf_markup::Expanded::Yes {
                        out.push(k);
                    }
                }
                out
            };
            let (keep_atoms, keep_names) = (atoms(self, new), names(new));
            for a in atoms(self, old) {
                if !keep_atoms.contains(&a) && self.ctx.get_set(node, a).is_some() {
                    self.ctx.set(node, a, Value::Null)?;
                }
            }
            for name in names(old) {
                if keep_names.contains(&name) {
                    continue;
                }
                if name.starts_with("--") {
                    self.set_css_var(node, &name, None)?;
                } else if self.frame.has_own_decls(node) {
                    self.frame.set_own_decl(node, &name, None, false);
                }
            }
        }
        self.set_style(node, new)
    }

    /// Set a CSS custom property on the node's own style (`--level`,
    /// `"40%"`), or take it away (None). It is what `style="--level: 40%"`
    /// does in markup and `el.style.setProperty` on the web: the node and
    /// its subtree inherit the value, and `var(--level)` in the rules
    /// reads it. Only that subtree is styled again.
    pub fn set_css_var(&mut self, node: NodeId, name: &str, value: Option<&str>) -> Result<(), Error> {
        if !name.starts_with("--") || name.len() < 3 {
            return Err(Error::InvalidArgument("a custom property starts with two dashes, like --level"));
        }
        if self.ctx.node(node).is_none() {
            return Err(Error::InvalidHandle { node });
        }
        self.frame.set_own_var(node, name, value);
        Ok(())
    }

    /// Set one CSS declaration on the node, the way a stylesheet reads it:
    /// a property, or one of the web's shorthands (`flex: 1`, `margin: 0
    /// auto`, `inset: 0`), which sets its longhands.
    pub fn set_declaration(&mut self, node: NodeId, k: &str, v: &str) -> Result<(), Error> {
        // `attr()`, `sibling-index()`, `if()`: worked out for the node when
        // it is styled, so the declaration goes through the cascade (tree_values.rs)
        if crate::tree_values::needs_cascade(v) && !k.starts_with("--") {
            let prop = self.ctx.lookup_atom(k).filter(|a| self.ctx.type_info(node).is_some_and(|t| t.property(*a).is_some()));
            if prop.is_none() {
                return Err(Error::unknown_property("", k, []));
            }
            self.frame.set_own_decl(node, k, Some(v), false);
            if self.style_index.is_none() {
                self.rebuild_style_index();
            }
            return Ok(());
        }
        let mut plan = Vec::new();
        plan_declaration(&NodeDecls { ctx: &self.ctx, node }, k, v, &mut plan)?;
        self.apply_plan(node, plan)
    }

    fn apply_plan(&mut self, node: NodeId, plan: Vec<(Atom, Value)>) -> Result<(), Error> {
        plan.into_iter().try_for_each(|(prop, value)| self.ctx.set(node, prop, value))
    }

    /// Make `child` the last child of `parent`. The child of a component
    /// instance goes to the slot its `slot` property names.
    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> Result<(), Error> {
        self.insert_child(parent, usize::MAX, child)
    }

    /// Move `child` to position `index` among `parent`'s children (a large
    /// index appends). For a component instance the index counts its
    /// light children (see [`Ui::component_children`]).
    pub fn insert_child(&mut self, parent: NodeId, index: usize, child: NodeId) -> Result<(), Error> {
        if self.ctx.node(child).is_some() && self.component_insert(parent, index, child) {
            return Ok(());
        }
        self.ctx.insert_child(parent, index, child)
    }

    pub fn destroy(&mut self, node: NodeId) -> Result<(), Error> {
        rf_trace::zone!("ui.destroy");
        let from = self.ctx.tree().detached().len();
        self.ctx.destroy(node)?;
        if !self.scopes.is_empty() {
            self.end_scopes(); // work that belonged to the removed nodes (scope.rs)
        }
        if self.native.get_mut().active() {
            // native widgets (native.rs) go with their nodes: the ones this
            // destroy removed are at the end of the detached list
            let gone = self.ctx.tree().detached()[from..].to_vec();
            self.native_drop(&gone);
        }
        Ok(())
    }

    pub fn set_root(&mut self, node: NodeId) -> Result<(), Error> {
        self.ctx.set_root(node)
    }

    // ---- classes ------------------------------------------------------------

    pub fn has_class(&self, node: NodeId, class: &str) -> bool {
        self.classes(node).iter().any(|c| c == class)
    }

    /// Add `class` (no change if already there).
    pub fn add_class(&mut self, node: NodeId, class: &str) -> Result<(), Error> {
        self.edit_classes(node, |cs| {
            if !cs.iter().any(|c| c == class) {
                cs.push(class.to_string());
            }
        })
    }

    pub fn remove_class(&mut self, node: NodeId, class: &str) -> Result<(), Error> {
        self.edit_classes(node, |cs| cs.retain(|c| c != class))
    }

    /// Set or clear the custom state `name` of `node`, for CSS
    /// `:state(name)` (on the web: `ElementInternals.states` of a custom
    /// element). The states are the words of the node's `states`
    /// attribute, so markup can set them too: `<box states="checked">`.
    pub fn set_custom_state(&mut self, node: NodeId, name: &str, on: bool) -> Result<(), Error> {
        let atom = self.ctx.intern("states");
        let have = self.ctx.get_set(node, atom).and_then(Value::as_str).unwrap_or("").to_string();
        let mut words: Vec<&str> = have.split_ascii_whitespace().filter(|w| *w != name).collect();
        if on {
            words.push(name);
        }
        let now = words.join(" ");
        if now == have {
            return Ok(());
        }
        self.ctx.set(node, atom, if now.is_empty() { Value::Null } else { Value::from(now) })
    }

    /// True when `node` has the custom state `name` ([`Ui::set_custom_state`]).
    pub fn custom_state(&self, node: NodeId, name: &str) -> bool {
        let Some(atom) = self.ctx.lookup_atom("states") else { return false };
        self.ctx.get_set(node, atom).and_then(Value::as_str).is_some_and(|s| s.split_ascii_whitespace().any(|w| w == name))
    }

    /// Add `class` when `on` is true, else remove it.
    pub fn set_class(&mut self, node: NodeId, class: &str, on: bool) -> Result<(), Error> {
        if on { self.add_class(node, class) } else { self.remove_class(node, class) }
    }

    /// Flip `class`. Returns whether it is now set.
    pub fn toggle_class(&mut self, node: NodeId, class: &str) -> Result<bool, Error> {
        let on = !self.has_class(node, class);
        self.set_class(node, class, on)?;
        Ok(on)
    }

    fn classes(&self, node: NodeId) -> Vec<String> {
        match self.ctx.get_set(node, atoms::CLASS) {
            Some(Value::String(s)) => s.split_whitespace().map(str::to_string).collect(),
            _ => Vec::new(),
        }
    }

    fn edit_classes(&mut self, node: NodeId, f: impl FnOnce(&mut Vec<String>)) -> Result<(), Error> {
        let mut cs = self.classes(node);
        f(&mut cs);
        self.ctx.set(node, atoms::CLASS, cs.join(" "))
    }

    /// All nodes that have `class`, in tree order.
    pub fn find_by_class(&self, class: &str) -> Vec<NodeId> {
        if self.sandbox.active() {
            // not the nodes of sandboxed documents: the app must not take
            // a node that a document named like one of its own
            return self.own_nodes().into_iter().filter(|&n| self.has_class(n, class)).collect();
        }
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self.ctx.root().into_iter().collect();
        while let Some(n) = stack.pop() {
            if self.has_class(n, class) {
                out.push(n);
            }
            if let Some(node) = self.ctx.node(n) {
                stack.extend(node.children.iter().rev());
            }
        }
        out
    }

    /// The node whose `id` property is `id`. Nodes of sandboxed documents
    /// are never found (see `find_in_document`): a document cannot pass
    /// one of its nodes off as a node of the app.
    pub fn find(&self, id: &str) -> Option<NodeId> {
        if self.sandbox.active() {
            return self.own_nodes().into_iter().find(|&n| self.ctx.get_set(n, atoms::ID).and_then(Value::as_str) == Some(id));
        }
        self.ctx.find_by_id(id)
    }

    // ---- stylesheets and themes ------------------------------------------

    /// Add or replace the stylesheet called `name`. Replacing keeps its place
    /// in the cascade, so swapping a theme is `set_stylesheet("theme", css)`.
    /// On parse errors nothing changes ([`Ui::set_stylesheet_with`] can keep
    /// the good rules instead).
    pub fn set_stylesheet(&mut self, name: &str, css: &str) -> Result<(), Vec<Diagnostic>> {
        self.set_stylesheet_from(name, None, css)
    }

    /// Add or replace a stylesheet as `info` says: its name, its text, the
    /// file the text was read from, and what parse errors do
    /// ([`SheetErrors`]). Gives the parse errors: `Err` when the sheet was
    /// refused (nothing changed), `Ok` with the errors of the rules that
    /// were left out when the good rules were kept (as a browser and a
    /// `<link>` do).
    pub fn set_stylesheet_with(&mut self, info: &StylesheetInfo) -> Result<Vec<Diagnostic>, Vec<Diagnostic>> {
        let parse = rf_trace::startup::span("stylesheet: parse");
        // (parsed once per process: a second `Ui` with the same text shares the sheet)
        let (sheet, errors) = sheet_cache::parse_keeping(info.css, self.parse_options(), info.errors == SheetErrors::KeepGoodRules)?;
        drop(parse);
        self.forget_sheet_file(info.name);
        if let Some(file) = info.file {
            self.sheet_files.push((info.name.to_string(), file.into()));
        }
        self.set_sheet(info.name, sheet); // with @import: put together from files (assets/refs.rs)
        Ok(errors)
    }

    /// Like [`Ui::set_stylesheet`], for CSS text that was read from the file
    /// `file` (`include_str!`, a file the app read itself): the rules say
    /// they come from that file, so tools show `harbor.css:133` and not the
    /// sheet's name (`StyleRule::file`). The lines are the file's. The file
    /// is a name to show only: it is not read, watched or written, and it
    /// is not in [`Ui::stylesheet_files`] ([`Ui::set_stylesheet_file`]
    /// reads an asset file). `None` is [`Ui::set_stylesheet`].
    pub fn set_stylesheet_from(&mut self, name: &str, file: Option<&str>, css: &str) -> Result<(), Vec<Diagnostic>> {
        self.set_stylesheet_with(&StylesheetInfo { name, css, file, errors: SheetErrors::Reject }).map(|_| ())
    }

    /// Sheet `name` is not text read from a file (any more).
    pub(crate) fn forget_sheet_file(&mut self, name: &str) {
        self.sheet_files.retain(|(n, _)| n != name);
    }

    /// The file a sheet given as text was read from ([`Ui::set_stylesheet_from`]).
    pub(crate) fn sheet_file(&self, name: &str) -> Option<&str> {
        self.sheet_files.iter().find(|(n, _)| n == name).map(|(_, f)| &**f)
    }

    /// Say that the type selectors of the sheet `name` name node types
    /// only, as a skin's do: there `input` is the text field type. In the
    /// other sheets a type selector also matches an element by the HTML
    /// name it was written with: the HTML preset makes `<input
    /// type="date">` a `date-picker`, and a page's `input` rule styles it,
    /// as in a browser. The skin's `input` rule does not (it is for the
    /// text field; the skin styles the `date-picker`). rf-widgets says so
    /// for its sheets. Holds for the name, also when the sheet is set
    /// again or later.
    ///
    /// Such a sheet is a built-in sheet for the part report
    /// ([`Ui::set_part_reach_report`]): its rules may style the parts of
    /// widgets. The rules of every other sheet are page rules.
    pub fn set_types_only_stylesheet(&mut self, name: &str) {
        if !self.type_sheets.iter().any(|n| n == name) {
            self.type_sheets.push(name.to_string());
            self.rebuild_style_index();
        }
    }

    pub fn remove_stylesheet(&mut self, name: &str) {
        self.forget_sheet_file(name);
        self.assets.sheets.remove(name);
        let before = self.sheets.len();
        self.sheets.retain(|(n, _)| n != name);
        if self.sheets.len() != before {
            self.rebuild_style_index();
        }
    }

    pub fn stylesheet_names(&self) -> impl Iterator<Item = &str> {
        self.sheets.iter().map(|(n, _)| n.as_str())
    }

    /// The stylesheets in cascade order: the name and the parsed sheet.
    /// For tools: code completion reads the custom properties, classes
    /// and parts they name. A sheet that is replaced is another `Arc`.
    pub fn stylesheets(&self) -> impl Iterator<Item = (&str, &Arc<rf_markup::Stylesheet>)> {
        self.sheets.iter().map(|(n, s)| (n.as_str(), s))
    }

    /// The natural size of the SVG `src`: a name registered with
    /// [`Ui::add_svg`], or inline source (`<svg ...>`). The error says
    /// what is wrong (no such image, broken source).
    pub fn svg_size(&self, src: &str) -> Result<(f32, f32), String> {
        self.vectors.get(src).map(|v| (v.width, v.height))
    }

    /// Put the sheet `name` first in the cascade (or replace it there):
    /// the rules of the engine's own parts, which the app's rules win
    /// against (view_transition.rs).
    pub(crate) fn put_first_stylesheet(&mut self, name: &str, sheet: Arc<rf_markup::Stylesheet>) {
        self.sheets.retain(|(n, _)| n != name);
        self.sheets.insert(0, (name.to_string(), sheet));
        self.rebuild_style_index();
    }

    fn put_stylesheet(&mut self, name: &str, sheet: Arc<rf_markup::Stylesheet>) {
        match self.sheets.iter_mut().find(|(n, _)| n == name) {
            // the very sheet that is there: nothing changes
            Some(slot) if Arc::ptr_eq(&slot.1, &sheet) => return,
            Some(slot) => slot.1 = sheet,
            None => self.sheets.push((name.to_string(), sheet)),
        }
        self.rebuild_style_index();
    }

    /// The sheets or what `@media` sees changed: every node is styled
    /// again in the next update, with a new style index. The index is not
    /// made here: an app that sets five sheets in a row gets one index,
    /// not five (`sync_styles`).
    fn rebuild_style_index(&mut self) {
        self.styles_stale = true;
        self.frame.invalidate_style();
    }

    /// Make the style index now when a sheet changed since it was made.
    /// `update` does it before it styles. Until then the index, the
    /// keyframes and the `@font-face` loads are the ones of the sheets
    /// before the change.
    pub(crate) fn sync_styles(&mut self) {
        if !self.gates.is_empty() {
            self.sync_gates();
        }
        if self.styles_stale {
            self.index_styles();
        }
    }

    /// Ask the media lists of the `@import`s that gate at-rules again when
    /// the viewport or a setting changed: a new answer needs a new index.
    fn sync_gates(&mut self) {
        let key = (self.gate_viewport, self.media_env());
        if self.gates_seen == Some(key) {
            return;
        }
        self.gates_seen = Some(key);
        let changed = self.gates.iter().any(|(g, was)| g.media.as_ref().is_some_and(|m| m.matches_env(&key.1, key.0)) != *was);
        if changed {
            self.rebuild_style_index();
        }
    }

    /// `@media` rules about the user's settings and the device
    /// (`prefers-reduced-motion`, `prefers-color-scheme`, ...) are left out
    /// of the index when they do not fit: a new setting needs a new index
    /// (only when a sheet asks about such a setting).
    pub(crate) fn reduced_motion_changed(&mut self) {
        let asks = |m: &rf_markup::Media| m.reads_env();
        if self.sheets.iter().any(|(_, s)| s.rules.iter().any(|r| r.media.as_ref().is_some_and(asks))) {
            self.rebuild_style_index();
        }
    }

    /// What `@media` features that are not about the viewport see.
    pub(crate) fn media_env(&self) -> rf_markup::MediaEnv {
        rf_markup::MediaEnv {
            mode: self.ctx.mode(),
            reduced_motion: self.reduced_motion(),
            reduced_transparency: self.look.reduced_transparency,
            window_inactive: self.look.window_inactive,
            material: self.window_material,
            color_scheme: self.preferred_color_scheme(),
            contrast: self.look.contrast,
            pointer: self.look.pointer,
            // (1 until a renderer or the window sets the scale)
            resolution: if self.frame.pixel_scale > 0.0 { self.frame.pixel_scale } else { 1.0 },
            high_dynamic_range: self.look.high_range,
        }
    }

    /// Change the look and make a new index when a sheet asks about it.
    fn set_look(&mut self, look: Look) {
        if look != self.look {
            let scheme = self.preferred_color_scheme();
            self.look = look;
            self.reduced_motion_changed();
            if scheme != self.preferred_color_scheme() {
                self.frame.scheme_changed();
            }
        }
    }

    /// The system's color scheme: light or dark. `@media
    /// (prefers-color-scheme: dark)` rules hold for dark, unless the app
    /// chose one with [`Ui::set_preferred_color_scheme`]. rf-app's `AppWindow` sets it
    /// from the platform (and when the user changes it); without that it is
    /// light (headless, tests).
    pub fn set_system_color_scheme(&mut self, scheme: ColorScheme) {
        self.set_look(Look { system_scheme: scheme, ..self.look });
    }

    /// The system's accent color (0xAARRGGBB; the alpha is not used), as
    /// CSS variables on the root, in a stylesheet named `system-accent`:
    /// `--rf-system-accent` (the color), `--rf-system-accent-on-dark` (a lighter
    /// shade for dark backgrounds) and `--rf-system-accent-on-light` (a
    /// darker shade for light ones), as Windows shows its accent. The
    /// platform skins of rf-widgets take their `--rf-accent` from them.
    /// `None` takes them away. rf-app's `AppWindow` sets it from the
    /// platform. Each call with a new value styles the UI again.
    pub fn set_system_accent(&mut self, accent: Option<u32>) {
        const SHEET: &str = "system-accent";
        match accent {
            Some(c) => {
                let c = c & 0x00FF_FFFF;
                let css = format!(
                    ":root {{ --rf-system-accent: #{c:06x}; --rf-system-accent-on-dark: color-mix(in oklab, #{c:06x}, #ffffff 40%); --rf-system-accent-on-light: color-mix(in oklab, #{c:06x}, #000000 18%) }}"
                );
                let r = self.set_stylesheet(SHEET, &css);
                debug_assert!(r.is_ok(), "the accent sheet parses: {r:?}");
            }
            None => self.remove_stylesheet(SHEET),
        }
    }

    /// The app's own choice of color scheme for `@media
    /// (prefers-color-scheme)`: `Some(Dark)` or `Some(Light)` whatever the
    /// system says, `None` to follow the system again. (The C API calls
    /// it `rfSetPreferredColorScheme`. The light or dark side of a widget
    /// skin is another thing: `rf_widgets::skin::set_scheme`.) In a window
    /// of rf-app the system's dialogs and menus follow it too (Windows).
    pub fn set_preferred_color_scheme(&mut self, scheme: Option<ColorScheme>) {
        self.set_look(Look { forced_scheme: scheme, ..self.look });
    }

    /// The app's own choice of color scheme
    /// ([`Ui::set_preferred_color_scheme`]): `None` follows the system.
    /// rf-app's `AppWindow` gives it to the platform, so the system's
    /// dialogs and menus (Windows) use the same scheme.
    pub fn chosen_color_scheme(&self) -> Option<ColorScheme> {
        self.look.forced_scheme
    }

    /// The color scheme `@media (prefers-color-scheme)` sees now.
    pub fn preferred_color_scheme(&self) -> ColorScheme {
        self.look.forced_scheme.unwrap_or(self.look.system_scheme)
    }

    /// The user's contrast setting, for `@media (prefers-contrast)`. rf-app
    /// sets `More` when the system's high contrast is on.
    pub fn set_contrast(&mut self, contrast: Contrast) {
        self.set_look(Look { contrast, ..self.look });
    }

    /// The user's setting for less transparency, for `@media
    /// (prefers-reduced-transparency: reduce)`: macOS's and iOS's Reduce
    /// Transparency, Windows' transparency effects turned off, the
    /// browser's setting on the web. rf-app sets what the platform says
    /// (`rf_platform::Appearance::reduced_transparency`). False by default.
    pub fn set_reduced_transparency(&mut self, reduce: bool) {
        self.set_look(Look { reduced_transparency: reduce, ..self.look });
    }

    /// What [`Ui::set_reduced_transparency`] set last.
    pub fn reduced_transparency(&self) -> bool {
        self.look.reduced_transparency
    }

    /// The pointing devices, for `@media (pointer)`, `(hover)` (the main
    /// one) and `(any-pointer)`, `(any-hover)` (all of them). The default
    /// is a mouse ([`PointerDevices::MOUSE`]); a phone is
    /// [`PointerDevices::TOUCH`]. rf-app sets what the platform says
    /// (`rf_platform::Appearance::pointer`).
    pub fn set_pointer_devices(&mut self, devices: PointerDevices) {
        self.set_look(Look { pointer: devices, ..self.look });
    }

    /// The screen shows a high dynamic range (HDR) and the app draws
    /// colors past sRGB white on it: `@media (dynamic-range: high)` and
    /// `(video-dynamic-range: high)` hold. False by default; the renderers
    /// of renderfi draw in sRGB, and no platform layer sets it yet.
    pub fn set_high_dynamic_range(&mut self, on: bool) {
        self.set_look(Look { high_range: on, ..self.look });
    }

    /// The pointing devices `@media` sees ([`Ui::set_pointer_devices`]).
    pub fn pointer_devices(&self) -> PointerDevices {
        self.look.pointer
    }

    /// Make the style index from the sheets (with the live style edits of
    /// tools applied, inspect.rs). The caller says which nodes to restyle.
    fn index_styles(&mut self) {
        let _start = rf_trace::startup::span("stylesheet: index");
        self.styles_stale = false;
        // The sheets are read in place. Only the live style edits of a
        // tool need copies: they change rules.
        let shared: Vec<Arc<rf_markup::Stylesheet>> = self.sheets.iter().map(|(_, s)| s.clone()).collect();
        let mut edited: Vec<rf_markup::Stylesheet> = Vec::new();
        if self.has_rule_edits() {
            edited = shared.iter().map(|s| (**s).clone()).collect();
            self.apply_style_edits(&mut edited);
        }
        let sheets: Vec<&rf_markup::Stylesheet> = if edited.is_empty() { shared.iter().map(|s| &**s).collect() } else { edited.iter().collect() };
        self.tools.style_version += 1;
        // (keyframes of sandboxed documents first: a name the app uses stays the app's)
        let is_doc = |s: &&&rf_markup::Stylesheet| s.scope >= sandbox::DOC_SCOPE_BASE;
        let by_trust = sheets.iter().filter(is_doc).chain(sheets.iter().filter(|s| !is_doc(s)));
        // properties the selectors read: a change of one restyles the subtree
        // (also the ones inside :not(), :is(), :has() ...)
        let mut props: Vec<Atom> = Vec::new();
        for selector in sheets.iter().flat_map(|s| &s.rules).flat_map(|r| &r.selectors) {
            selector.visit(&mut |c| {
                props.extend(c.attrs.iter().map(|a| self.ctx.intern(a.name())));
                // :dir(), :lang() and :link read attributes too (:dir and :lang those above)
                for p in &c.pseudo {
                    let name = match p {
                        rf_markup::PseudoClass::Dir(_) => "dir",
                        rf_markup::PseudoClass::Lang(_) => "lang",
                        rf_markup::PseudoClass::AnyLink => "href",
                        rf_markup::PseudoClass::State(_) => "states",
                        _ => continue,
                    };
                    props.push(self.ctx.intern(name));
                }
            });
        }
        // `@supports (name: value)`: a property some node type has, with
        // a value it takes; or a shorthand whose longhands all do
        let ctx = &self.ctx;
        let takes = |name: &str, value: &str| {
            let wide = ["inherit", "initial", "unset", "revert"].iter().any(|k| value.eq_ignore_ascii_case(k));
            ((wide || value.contains("var(")) && ctx.lookup_atom(name).is_some()) || ctx.accepts(name, value)
        };
        let supports = |name: &str, value: &str| {
            let (mut any, mut all) = (false, true);
            takes(name, value)
                || (rf_markup::expand_shorthand(name, value, &mut |n, v| {
                    any = true;
                    all &= takes(n, &v);
                }) == rf_markup::Expanded::Yes
                    && any
                    && all)
        };
        // the at-rules of an `@import` whose conditions fail do not count
        let (env, viewport) = (self.media_env(), self.gate_viewport);
        let holds = |when: Option<&Arc<rf_markup::Gate>>| rf_markup::gate_holds(when, &env, viewport, &supports);
        self.keyframes = by_trust.clone().flat_map(|s| s.keyframes.iter()).filter(|k| holds(k.when.as_ref())).map(|k| (k.name.clone(), k.clone())).collect();
        self.position_tries = by_trust.flat_map(|s| s.position_tries.iter()).filter(|t| holds(t.when.as_ref())).map(|t| (t.name.clone(), Arc::new(t.clone()))).collect();
        self.registered = frame::Registered::new(&sheets.iter().flat_map(|s| &s.properties).filter(|p| holds(p.when.as_ref())).collect::<Vec<_>>());
        let faces = sheets.iter().any(|s| !s.font_faces.is_empty());
        let held: Vec<Vec<bool>> = if faces { sheets.iter().map(|s| s.font_faces.iter().map(|f| holds(f.when.as_ref())).collect()).collect() } else { Vec::new() };
        self.gates.clear();
        for g in sheets.iter().flat_map(|s| s.media_gates()) {
            if !self.gates.iter().any(|(o, _)| Arc::ptr_eq(o, g)) {
                self.gates.push((g.clone(), g.media.as_ref().is_some_and(|m| m.matches_env(&env, viewport))));
            }
        }
        self.gates_seen = Some((viewport, env));
        // (no sheet: an empty index while a node has declarations of its own
        // that go through the cascade, `!important` or `attr()`)
        self.generated.forget_early();
        self.style_index = (!sheets.is_empty() || self.frame.any_own_decls()).then(|| {
            let mut index = rf_markup::StyleIndex::with_supports_of(&sheets, env, viewport, &supports);
            let types_only: Vec<usize> = self.sheets.iter().enumerate().filter(|(_, (n, _))| self.type_sheets.contains(n)).map(|(i, _)| i).collect();
            index.set_types_only(&types_only);
            index.check_values(custom::fits);
            index
        });
        if faces {
            self.load_font_faces(&sheets, &held);
        }
        // (what the frame kept by rule number is for the old index)
        self.frame.new_style_index();
        // (a new sheet may be the first that uses :focus-within)
        self.sync_focus_within();
        // :placeholder-shown reads the text of a field
        // (and :empty: an element with text of its own is not empty)
        if self.style_index.as_ref().is_some_and(|i| i.reach().placeholder || i.reach().empty) {
            props.push(atoms::TEXT);
        }
        if self.style_index.as_ref().is_some_and(|i| i.reach().empty) {
            props.push(atoms::TEXT_KEY);
        }
        // the properties the state pseudo-classes read (`:read-only`,
        // `:required`, `:in-range`, `:modal`, ...)
        let bits = self.style_index.as_ref().map_or(0, |i| i.state_bits());
        {
            use rf_markup::state as st;
            if bits & st::READ_WRITE != 0 {
                props.extend([atoms::READONLY, atoms::CONTENTEDITABLE]);
            }
            if bits & (st::REQUIRED | st::OPTIONAL) != 0 {
                props.push(atoms::REQUIRED);
            }
            if bits & st::INDETERMINATE != 0 {
                props.push(atoms::INDETERMINATE);
            }
            if bits & st::DEFAULT != 0 {
                props.push(atoms::DEFAULT);
            }
            if bits & (st::MODAL | st::POPOVER_OPEN) != 0 {
                props.extend([atoms::MODAL, atoms::TOP_LAYER]);
            }
            if bits & st::OPEN != 0 {
                props.extend([self.ctx.intern("open"), atoms::EXPANDED]);
            }
            if bits & st::AUTOFILL != 0 {
                props.push(atoms::AUTOFILLED);
            }
            if bits & st::GLASS_DARK != 0 {
                props.push(atoms::GLASS_DARK);
            }
            if bits & (st::IN_RANGE | st::OUT_OF_RANGE) != 0 {
                props.extend([atoms::MIN, atoms::MAX, atoms::TEXT, self.ctx.intern("value")]);
            }
        }
        // ::before and ::after: the attributes their content reads (generated.rs)
        self.generated_setup(&mut props);
        rf_util::sort::sort(&mut props);
        props.dedup();
        self.ctx.set_selector_props(props);
    }

    // ---- vector images ----------------------------------------------------

    /// Register an SVG under `name`, for `<svg src="name"/>`.
    pub fn add_svg(&mut self, name: &str, source: &str) -> Result<(), rf_svg::Error> {
        self.add_vector(name, VectorImage::parse(source)?);
        // (a `clipPath` in it can be the `clip-path: url()` of a node)
        if source.contains("clipPath") {
            self.frame.add_clip_svg(name, source);
        }
        // (and a `filter` its `filter: url()` or `backdrop-filter: url()`)
        if crate::svg_filters::has_filter(source) {
            self.frame.add_filter_svg(name, source);
        }
        Ok(())
    }

    pub(crate) fn add_vector(&mut self, name: &str, image: VectorImage) {
        // A picture under a name that had none: only the nodes that asked
        // for the name show something else. (An icon file that loads when
        // a drawer opens does not style the page again.) A picture that
        // replaces one: any node may show it.
        let known = self.vectors.has(name);
        self.vectors.add(name, image);
        self.assets.registered += 1;
        match known {
            true => self.frame.invalidate(),
            false => self.frame.picture_arrived(&self.ctx, name),
        }
    }

    // ---- images -----------------------------------------------------------

    /// Set or update the pixels shown by `<image src="name"/>`: premultiplied
    /// 0xAARRGGBB, `width * height` values. Updating keeps the image's id,
    /// so backends upload only what changed (a 3D view can update every frame).
    pub fn set_image(&mut self, name: &str, width: u32, height: u32, pixels: Vec<u32>) {
        self.loader.forget(name);
        self.store_image(name, width, height, pixels);
    }

    /// Put pixels under a name without stopping its animation.
    fn store_image(&mut self, name: &str, width: u32, height: u32, pixels: Vec<u32>) {
        let img = match self.images.get(name) {
            Some(old) => old.next(width, height, pixels),
            None => rf_render::Image::new(width, height, pixels),
        };
        let size_changed = self.images.get(name).is_none_or(|o| o.natural_size() != (width, height));
        // (pixels win over an SVG of the same name: then any node may show another picture)
        let new = self.images.insert(name.to_string(), std::sync::Arc::new(img)).is_none();
        if new {
            self.assets.registered += 1;
        }
        if new && !self.vectors.has(name) {
            // a name that had no picture: only the nodes that asked for it
            // (an image node shows the new picture also when its box keeps
            // its size)
            let image = self.images.get(name).cloned();
            for n in self.nodes_showing(name) {
                self.frame.set_shown_image(n, image.clone());
            }
            self.frame.picture_arrived(&self.ctx, name);
        } else if size_changed {
            // the natural size may change the layout of the nodes that show it
            self.image_changed(name);
        } else {
            self.frame.repaint_outside();
        }
    }

    /// The picture `name` is new, has another size or is gone: the nodes
    /// that show it are laid out again (they may take their size from it),
    /// and a node whose style uses it in a `url()` is styled again. The
    /// rest of the page keeps its styles and boxes.
    fn image_changed(&mut self, name: &str) {
        let image = self.images.get(name).cloned();
        for n in self.nodes_showing(name) {
            // (the node holds the picture it showed: it shows the new one,
            // or none, also when its box keeps its size)
            self.frame.set_shown_image(n, image.clone());
            self.frame.invalidate_layout_of(n);
        }
        if self.frame.css_names.contains(name) {
            self.frame.invalidate_style();
        }
        self.frame.repaint_outside();
    }

    /// Put pixels that stand for a picture of size `natural` under a name
    /// (the image cache: a copy at the size it is shown at, or a preview).
    /// A new picture, or one of a new natural size, lays out only the nodes
    /// that show it and take their size from it; new pixels of the same
    /// picture only repaint. (A node with a width and a height in pixels,
    /// such as a thumbnail, has the same size with any picture: a picture
    /// that arrives while a long list scrolls lays nothing out.)
    pub(crate) fn store_sized(&mut self, name: &str, width: u32, height: u32, pixels: Vec<u32>, natural: (u32, u32)) {
        let old = self.images.get(name);
        let fresh = old.is_none_or(|o| o.natural_size() != natural);
        let img = match old {
            Some(old) => old.next(width, height, pixels),
            None => rf_render::Image::new(width, height, pixels),
        };
        let img = std::sync::Arc::new(img.with_natural_size(natural.0, natural.1));
        // (a picture of the cache: its load ends right after, so this does
        // not count as `assets.registered`)
        self.images.insert(name.to_string(), img.clone());
        if fresh {
            for n in self.nodes_showing(name) {
                let sized = self.frame.layout(n).is_some_and(|l| sized_by_style(&l.style.layout));
                if !(sized && self.frame.show_image(n, img.clone())) {
                    self.frame.invalidate_layout_of(n);
                }
            }
        }
        self.frame.repaint_outside();
    }

    /// The `image` nodes whose `src` is `name` now. (A node that waited
    /// for the first load of `name` and has another `src` since is not one:
    /// a picture that comes late never shows on a node that moved on.)
    pub(crate) fn nodes_showing(&self, name: &str) -> Vec<NodeId> {
        let src = |n: NodeId| self.ctx.get_set(n, atoms::SRC).and_then(Value::as_str) == Some(name);
        if let Some(mut nodes) = self.image_load_nodes(name) {
            nodes.retain(|&n| src(n));
            return nodes;
        }
        self.frame.image_nodes.iter().copied().filter(|&n| src(n)).collect()
    }

    /// Set or replace the drawing shown by `<canvas src="name"/>`. Only a
    /// repaint: no layout. A drawing replaced again and again (a live curve)
    /// is drawn fresh each frame instead of being kept in caches.
    pub fn set_drawing(&mut self, name: &str, drawing: &canvas::Drawing) {
        let volatile = self.drawings.contains_key(name);
        let prepared = canvas::Prepared::replacing(drawing, volatile, self.drawings.get(name));
        // The drawing that is there already (an app that sets its chart in
        // every frame, also when no value changed): the picture is the
        // same, so nothing is painted again and no frame is asked for.
        if self.drawings.get(name).is_some_and(|old| prepared.same_as(old)) {
            return;
        }
        self.drawings.insert(name.to_string(), prepared);
        if volatile {
            // the canvases that show it are known
            self.frame.repaint_drawing(&self.ctx, name);
        } else {
            self.frame.invalidate_paint();
        }
    }

    pub fn remove_drawing(&mut self, name: &str) {
        if self.drawings.remove(name).is_some() {
            self.frame.invalidate_paint();
        }
    }

    /// The size of the image `name` (set, or loaded and applied), if there
    /// is one. An app can wait for an async load with it.
    pub fn image_size(&self, name: &str) -> Option<(u32, u32)> {
        self.images.get(name).map(|i| i.natural_size())
    }

    /// The size of the pixels kept for image `name`. Smaller than
    /// [`Ui::image_size`] when the image cache keeps a copy at the size the
    /// picture is shown at, or only a preview of a dropped picture.
    pub fn image_pixel_size(&self, name: &str) -> Option<(u32, u32)> {
        self.images.get(name).map(|i| (i.width, i.height))
    }

    /// Take the picture `name` away: its pixels, and the image cache's
    /// entry. Only the nodes that show it are laid out again; nothing when
    /// no node shows it. A node that still shows it asks for it again
    /// (from the assets). To free only the decoded pixels and keep the
    /// picture, see [`Ui::drop_decoded_images`].
    pub fn remove_image(&mut self, name: &str) {
        self.loader.forget(name);
        if self.images.remove(name).is_some() {
            self.image_changed(name);
        }
    }

    /// Run `hook` for every new node of type `ty` (and a node moved to
    /// another parent) at the start of the next update, before styles and
    /// layout: a widget crate builds the parts of its widgets there, so
    /// the first layout already has them. None takes the hook away.
    pub fn set_type_hook(&mut self, ty: TypeId, hook: Option<TypeHook>) {
        match hook {
            Some(h) => self.type_hooks.insert(ty, h),
            None => self.type_hooks.remove(&ty),
        };
    }

    /// The hooks of the new nodes (`set_type_hook`). Nothing to do without hooks.
    fn run_type_hooks(&mut self) {
        if self.type_hooks.is_empty() {
            return;
        }
        rf_trace::zone!("ui.type_hooks");
        let tree = self.ctx.tree();
        // (new and moved nodes are the ones whose selectors may match anew)
        let new: Vec<(NodeId, TypeHook)> = tree
            .changed()
            .iter()
            .filter_map(|&id| {
                let n = tree.get(id).filter(|n| n.dirty & rf_core::tree::dirty::SELECTORS != 0)?;
                Some((id, self.type_hooks.get(&n.ty)?.clone()))
            })
            .collect();
        for (id, hook) in new {
            if self.ctx.node(id).is_some() {
                hook(self, id);
            }
        }
    }

    // ---- frames -----------------------------------------------------------

    /// Frame boundary: apply queued changes, cascade, style and lay out.
    pub fn update(&mut self, width: f32, height: f32) -> FrameStats {
        rf_trace::zone!("ui.update");
        self.note_frame_start(); // (when the work of a new frame begins: causes.rs)
        let _start = rf_trace::startup::span("ui update");
        // (the shared style tables keep the values this update makes until
        // the frame pinned the ones its boxes hold)
        let _work = rf_core::intern::Work::begin();
        if self.memory_log.is_some() {
            self.memory_log_tick();
        }
        if self.has_hooks() {
            self.hook_before_update(); // data that arrived since the last frame (a terminal's output)
        }
        self.gate_viewport = (width, height);
        self.sync_styles(); // the style index, when a sheet changed
        rf_trace::zone!(apply = "ui.apply");
        {
            rf_trace::zone!("ui.apply.pending");
            self.ctx.apply_pending();
            self.apply_sent_signals();
            self.sync_env(width, height);
            self.sync_media(width, height); // media signals, when the viewport or a setting changed (media.rs)
            // signals: the readers of what was written follow (signals.rs).
            // With nothing written this is one check.
            self.flush_signals();
        }
        if self.sandbox.active() {
            self.sandbox_before_update(); // documents whose container is gone
        }
        if !self.scripts.is_empty() {
            self.scripts_before_update(); // script sections whose document is gone (script.rs)
        }
        {
            rf_trace::zone!("ui.apply.assets");
            self.assets_before_update(); // files that arrived or changed (assets/)
        }
        {
            rf_trace::zone!("ui.apply.images");
            self.apply_loaded_images();
        }
        { rf_trace::zone!("ui.apply.exits"); self.exits_before_update(); } // removed nodes whose exit motion is over (exit.rs)
        self.view_transition_tick(); // a view transition that is over (view_transition.rs)
        { rf_trace::zone!("ui.apply.prune_sources"); self.prune_sources(); } // of destroyed nodes (inspect.rs)
        if !self.scopes.is_empty() {
            self.end_scopes(); // work that belonged to destroyed nodes (scope.rs)
        }
        { rf_trace::zone!("ui.apply.components"); self.sync_components(); } // markup components (component.rs): new instances, changed props
        { rf_trace::zone!("ui.apply.native"); self.native_sync(); } // native widgets (native.rs): new nodes, changed properties, frames
        { rf_trace::zone!("ui.apply.rich"); self.rich_sync(); } // editable nodes (rich/): new ones, markup set by the app
        { rf_trace::zone!("ui.apply.hooks"); self.run_type_hooks(); } // new nodes of types with a hook: before they are styled
        if self.html_preset() {
            { rf_trace::zone!("ui.apply.html_tables"); self.html_tables(); } // the places of table cells (html.rs)
            { rf_trace::zone!("ui.apply.html_validity"); self.html_validity(); } // :valid and :invalid of the page's fields (html_validity.rs)
        }
        if !self.ctx.tree().detached().is_empty() {
            { rf_trace::zone!("ui.apply.pointer"); self.sync_pointer_states(); } // :hover and :active of nodes that left (input.rs)
        }
        if self.signals.pending() {
            self.flush_signals(); // what widgets and hooks wrote just now
        }
        { rf_trace::zone!("ui.apply.early_generated"); self.early_generated(); } // ::before and ::after of the new nodes, where their content needs no style (generated.rs)
        { rf_trace::zone!("ui.apply.place_generated"); self.place_generated(); } // ::before first, ::after last, also around new children (generated.rs)
        { rf_trace::zone!("ui.apply.adopt"); self.native_adopt(); } // native widgets of nodes the hooks above made
        drop(apply);
        if self.input.gesture.is_some() {
            self.gesture_tick(); // a long press that is due (gesture.rs)
        }
        self.keyboard_tick(); // the keyboard's slide: env(keyboard-inset-*) on its way (keyboard.rs)
        self.tilt_tick(); // env(device-tilt-*): the next smoothed value, when a style reads it (tilt.rs)
        self.scroll_tick(); // glides, flings, bounces and snaps (scroll.rs): offsets only
        self.motions_tick(); // motion values (motion.rs): poses only
        if self.input.drag_out.is_some() {
            self.drag_out_autoscroll(); // a drag near the edge of a scroll container (dnd.rs)
        }
        self.viewport = (width, height);
        self.sync_styles(); // (a sheet from a file that arrived, a component's sheet)
        self.observe_markup(); // nodes with on-resize, on-intersect, in-view ... (observe.rs)
        self.motion_listeners_sync(); // nodes with on-animationend, on-transitionend ... (motion_events.rs)
        self.early_generated_check(); // (generated.rs)
        let inputs = frame::StyleInputs {
            registered: &self.registered,
            index: self.style_index.as_ref(),
            states: &self.input.states,
            language: self.languages.active_table(),
            vectors: &self.vectors,
            images: &self.images,
            standing: &self.loader.cache.standing,
            now: self.animation_time(),
            keyframes: &self.keyframes,
            native: self.native.get_mut().active().then_some(&self.native),
            focused: self.input.focused,
            reduced_motion: self.reduced_motion(),
            exiting: self.exits_pending(),
            dark: self.preferred_color_scheme() == ColorScheme::Dark,
            scroll: &self.input.scroll,
            position_tries: &self.position_tries,
        };
        // (anchored nodes that try other places: did their anchors scroll? anchor_pos.rs)
        self.frame.anchors_scrolled(&self.ctx, &self.input.scroll);
        let stats = self.frame.update(&mut self.ctx, &self.fonts, self.font_set, &inputs, width, height);
        if cfg!(feature = "inspect") && self.part_report.is_some() && (stats.styled > 0 || self.part_report_due) {
            self.part_report_pass(); // page rules that reach widget parts (part_report.rs)
        }
        // a new layout: scroll offsets past the end of shorter content
        // come back to it (scroll.rs)
        // (not to the layout at the end of the keyboard's slide: keyboard.rs)
        if stats.relayout && !self.keyboard_ahead() {
            self.clamp_scroll_offsets();
        }
        // the focused field above the keyboard on the screen (keyboard.rs)
        if self.keyboard_after_layout() {
            return self.update(width, height);
        }
        if self.exits_pending() {
            self.exits_after_update();
        }
        // animated images show the frames that are due; with the new layout
        // they know which nodes are on screen (images.rs)
        self.advance_animations();
        // a view transition whose pictures are taken: its parts, styled in one more pass
        if self.view_transition_begin() {
            return self.update(width, height);
        }
        // scroll-driven animations follow the scroll positions and the new
        // layout: the nodes whose progress changed are styled once more
        // (timeline.rs). Nothing is done without such animations.
        if self.timelines_pass(stats.relayout) && self.timeline_reruns < 4 {
            self.timeline_reruns += 1;
            return self.update(width, height);
        }
        self.timeline_reruns = 0;
        rf_trace::counter!("nodes", stats.nodes);
        rf_trace::counter!("restyled nodes", if stats.relayout || stats.styled > 0 { stats.styled } else { 0 });
        rf_trace::counter!("relayout", stats.relayout as u8);
        // images that nodes want and that are not registered: from the assets
        if (!self.frame.missing.is_empty() || !self.frame.css_missing.is_empty()) && self.assets_after_update() {
            return self.update(width, height);
        }
        // `content-visibility`: what came into view is laid out now, what
        // went far out of view is skipped (skip.rs)
        if !self.frame.skips.is_empty() {
            let view = self.view_key() ^ self.input.focused.and_then(|n| n.index()).map_or(0, |i| (i as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            if self.frame.skip_pass(&self.ctx, &self.input.scroll, self.input.focused, view, stats.relayout) {
                return self.update(width, height);
            }
        }
        // what moved on screen: for the passes that follow what can be seen
        let (view_changed, native_view_changed) = self.view_changed(&stats);
        // pictures from asset files: sizes, decode order, memory (image_cache.rs)
        self.image_cache_pass(&stats);
        // native widgets that wait for a frame and can be seen again (native.rs)
        if native_view_changed {
            self.native_wake();
        }
        // moving nodes that cannot be seen sleep; those that came into view
        // get the values of now in this update
        if (view_changed || self.frame.sleep_wanted()) && self.frame.sleep_pass(&self.ctx, &self.input.scroll, view_changed) {
            return self.update(width, height);
        }
        // virtual lists follow the scroll position: build what came into view
        if self.data.has_virtual && self.sync_virtual(stats.relayout) {
            return self.update(width, height);
        }
        // resize and intersection observers: after the layout, before the
        // frame is drawn; what markup handlers write shows in this frame (observe.rs)
        if self.observe_pass(stats.relayout) {
            return self.update(width, height);
        }
        self.data.virtual_passes = 0;
        // the events of animations and transitions: handlers in braces
        // write signals, which show in this frame (motion_events.rs)
        self.motion_events();
        // signals written while the frame was made (a widget in its layout)
        if self.signals.pending() && self.signal_reruns < 4 {
            self.signal_reruns += 1;
            return self.update(width, height);
        }
        self.signal_reruns = 0;
        self.observers_frame_done(); // the loop rule starts again next frame
        rf_trace::zone!(_after = "ui.after");
        // list items (markers.rs) and CSS counters follow the tree (counters.rs)
        self.markers_items();
        self.counters_pass();
        if self.markers_sync(stats.styled > 0) {
            return self.update(width, height);
        }
        // the HTML preset: list items have their markers (html.rs)
        if self.html_preset() && self.html_sync() {
            return self.update(width, height);
        }
        // ::before and ::after: the styled nodes have their generated children (generated.rs)
        if self.frame.keep_styled && self.sync_generated() && self.generated.depth < generated::PASSES {
            self.generated.depth += 1;
            return self.update(width, height);
        }
        self.generated.depth = 0;
        self.edit_autoscroll();
        // focus scopes (input.rs): modal nodes that opened or closed. A
        // scope that moves the focus changes `:focus` styles: they show in
        // this frame. (The next round finds the same scope: no loop.)
        if self.sync_scopes() {
            return self.update(width, height);
        }
        self.input.focus_seen = self.input.focused;
        if self.has_hooks() {
            self.hook_updated(); // rf-widgets in the UI: popups and parts follow the new layout
        }
        stats
    }


    /// True when something moved on screen in this update, so that what
    /// could not be seen may show now: a layout, a scroll offset, the
    /// window size, and a transform, a clip or a `visibility`. The first
    /// answer is for the moving nodes that sleep (`FrameState::sleep_pass`:
    /// only a change at or above one of them counts), the second for the
    /// native widgets that wait for a frame. Both are false, at no cost,
    /// when nothing sleeps and nothing moves.
    fn view_changed(&mut self, stats: &FrameStats) -> (bool, bool) {
        let natives = !self.native.get_mut().frames_asleep.is_empty();
        if !self.frame.sleep_used() && !natives {
            return (false, false);
        }
        let key = self.view_key();
        let changed = stats.relayout || key != self.seen_view;
        self.seen_view = key;
        (changed || std::mem::take(&mut self.frame.sleep_moved), natives && (changed || self.frame.style_moved))
    }

    /// True when something of the subtree of `node` can be seen in the
    /// window after the last update. False: a node at or above it is
    /// `display: none`, the node is `visibility: hidden` and has no
    /// children, or all it draws is outside the window or outside a box
    /// above it that clips (a scroll container). A pass that works per
    /// frame can leave such a subtree alone. When that is not known
    /// (below a transform, a `z-index`, in 3D) the answer is true.
    pub fn can_be_seen(&mut self, node: NodeId) -> bool {
        !self.frame.unseen(&self.ctx, &self.input.scroll, node)
    }

    /// The UI clock in seconds: the time given to `set_time`, else the
    /// seconds since the UI was created, or the time of the frame being
    /// made when that is later ([`Ui::set_present_time`]).
    pub fn now(&self) -> f64 {
        self.fixed_time.unwrap_or_else(|| self.started.elapsed().as_secs_f64().max(self.present_time))
    }

    /// The frame that is made next will be on the screen at `at` (the
    /// frame clock's `FrameTime::present`). Until the real time gets
    /// there, the UI clock shows that time: transitions, animations and
    /// scroll motions show the state the frame is seen in, and move by the
    /// same amount in every frame, at any refresh rate. The clock never
    /// goes back, and input that comes later reads the real time again.
    /// A window host calls this before each update (`rf_app::FrameClock`
    /// does). Nothing changes while `set_time` holds the clock.
    pub fn set_present_time(&mut self, at: rf_util::time::Instant) {
        // (a frame time far ahead would freeze the clock: a display has
        // no frame that is a second away)
        let ahead = at.saturating_duration_since(rf_util::time::Instant::now()).min(std::time::Duration::from_secs(1));
        self.present_time = self.present_time.max(self.started.elapsed().as_secs_f64() + ahead.as_secs_f64());
    }

    /// Use a fixed clock (seconds) for transitions. For tests and recordings.
    pub fn set_time(&mut self, seconds: f64) {
        self.fixed_time = Some(seconds);
        self.updated = None;
    }

    /// Back to the real clock.
    pub fn use_real_time(&mut self) {
        self.fixed_time = None;
    }

    /// Update for a viewport, then tell whether the picture changed since the
    /// last render. Event loops call this to skip frames that would look the same.
    pub fn needs_render(&mut self, width: f32, height: f32) -> bool {
        self.updated = None;
        self.update(width, height);
        // the frame that is drawn next (`prepare_frame`) is this update's
        if self.frame.settled() {
            self.updated = Some(Updated {
                size: (width.to_bits(), height.to_bits()),
                state: self.frame.paint_state(&self.ctx),
                structure: self.ctx.structure_version(),
                fixed_time: self.fixed_time.map(f64::to_bits),
                at: rf_util::time::Instant::now(),
            });
        }
        if self.is_holding() {
            return false; // hold_render_for_styles: stylesheets still loading
        }
        self.is_animating() || self.rendered != Some(self.frame.paint_state(&self.ctx))
    }

    /// True while a transition runs, a scroll container moves by itself
    /// (scroll.rs) or a drag selection scrolls its field: draw another frame soon.
    pub fn is_animating(&self) -> bool {
        // (a clock a tool paused moves nothing: the loop may sleep)
        (self.frame.is_animating() && !self.anim_clock.is_some_and(|c| c.paused())) || self.input.autoscroll.is_some() || self.native_animating() || self.is_scrolling() || self.motions_running() || self.drag_out_scrolling() || self.exits_pending() || self.view_transition_running() || self.observers.waiting() || self.keyboard_sliding()
    }

    /// Layout of a node from the last update (absolute border box, not
    /// scrolled, not transformed). Where the node is on screen:
    /// [`Ui::screen_rect`], [`Ui::node_to_screen`].
    pub fn layout(&self, node: NodeId) -> Option<&NodeLayout> {
        self.frame.layout(node)
    }

    /// True if `node` has a place on the page: it is laid out, and neither
    /// it nor a node above it is `display: none`. (The nodes inside a
    /// `display: none` node keep the layout they had: [`Ui::layout`] still
    /// gives it.)
    pub fn is_displayed(&self, node: NodeId) -> bool {
        self.frame.is_displayed(&self.ctx, node)
    }

    /// The transform from the layout coordinates of `node` (the ones of
    /// `layout(node).rect`) to the window: where a point of the node is
    /// drawn. It holds the scroll offsets of the scroll containers above
    /// the node and the CSS transforms of the node and of the nodes above
    /// it. `None`: the node has no layout.
    ///
    /// Use it for everything that must follow a node on screen: an overlay,
    /// a popup next to it, a pointer position ([`Ui::screen_to_node`]).
    pub fn node_to_screen(&self, node: NodeId) -> Option<Transform> {
        self.frame.layout(node)?;
        Some(self.frame.node_to_screen(&self.ctx, &self.input.scroll, node))
    }

    /// The other way of [`Ui::node_to_screen`]: a window point (a pointer
    /// position) in the layout coordinates of `node`. `None`: the node has
    /// no layout, or a transform like `scale(0)` squashes it to nothing.
    ///
    /// A widget that follows the pointer maps the pointer with it and then
    /// works with `layout(node).rect` as if nothing were scrolled or
    /// transformed.
    pub fn screen_to_node(&self, node: NodeId) -> Option<Transform> {
        rf_render::invert(&self.node_to_screen(node)?)
    }

    /// [`Ui::node_to_screen`] as a 3 x 3 matrix of the node's plane
    /// (`rf_render::effect::Homography`): exact also when the node is
    /// inside a 3D transform with perspective, where a 2D transform can
    /// only be close. Map a point with `rf_render::effect::map_point3d`.
    pub fn node_to_screen_3d(&self, node: NodeId) -> Option<rf_render::effect::Homography> {
        self.frame.layout(node)?;
        Some(self.frame.node_homography(&self.ctx, &self.input.scroll, node))
    }

    /// A window point (a pointer position) in the layout coordinates of
    /// `node`: [`Ui::screen_to_node`] for one point, exact also under 3D
    /// transforms. `None`: the node has no layout, it is squashed to
    /// nothing, or the point is behind the eye.
    pub fn screen_point_to_node(&self, node: NodeId, x: f32, y: f32) -> Option<(f32, f32)> {
        self.frame.layout(node)?;
        self.frame.point_to_node(&self.ctx, &self.input.scroll, node, x, y)
    }

    /// Where the node's border box is on screen: scrolled and transformed
    /// (for a node that is turned, the upright box around it).
    pub fn screen_rect(&self, node: NodeId) -> Option<Rect> {
        let rect = self.frame.layout(node)?.rect;
        Some(self.frame.rect_to_screen(&self.ctx, &self.input.scroll, node, rect))
    }

    /// The value of the CSS custom property `name` (like `"--rf-accent"`) in
    /// effect at `node`, as written in the stylesheet, after the last
    /// update. For code that draws with theme colors (canvas drawings,
    /// terminal palettes); `Ui::context().convert` turns it into a typed value.
    pub fn css_var(&self, node: NodeId, name: &str) -> Option<&str> {
        self.frame.css_var(node, name)
    }

    /// The font the engine draws the text of `node` with (its computed
    /// `font-family`, weight and slant), after the last update. For code
    /// that measures glyphs itself, like the cell size of a terminal.
    /// `None` when the node is not laid out or the UI has no fonts.
    pub fn text_font(&self, node: NodeId) -> Option<FontId> {
        let style = &self.layout(node)?.style.text;
        Some(frame::font_for(&self.fonts, &self.font_set?, style))
    }

    /// A property of `node` after the cascade: the value set on the node
    /// (attribute, code), else the one the stylesheets give it (as of the
    /// last update), else the type's default. `Ui::get` does not see
    /// stylesheets; widgets read with this the properties a skin may set,
    /// like `tree-view { row-height: 24 }`.
    pub fn cascaded(&self, node: NodeId, prop: impl rf_core::IntoAtom) -> Result<Value, Error> {
        let prop = self.ctx.atom_of(prop);
        if self.ctx.get_set(node, prop).is_none()
            && let Some(v) = self.frame.sheet_value(node, prop)
        {
            return Ok(v.clone());
        }
        self.ctx.get(node, prop)
    }

    /// Display list of the last update.
    pub fn display_list(&mut self) -> &DisplayList {
        if self.view_transition_running() {
            self.view_transition_paint(); // the new pictures of the named nodes
        }
        self.sync_debug_overlay();
        self.edit_scroll_into_view();
        let edit = self.edit_view();
        let now = self.now();
        let native = native::PaintHook::new(&self.native, &self.fonts, self.font_set, &self.vectors, now, self.native_focus());
        self.frame.display_list(&self.ctx, &self.input.scroll, edit, crate::vectors::Pictures { pixels: &self.images, vectors: &self.vectors }, &self.drawings, native)
    }

    /// The display list made in one piece, with nothing kept from earlier
    /// frames (see `FrameState::flat_list`).
    #[cfg(test)]
    pub(crate) fn flat_display_list(&mut self) -> DisplayList {
        self.sync_debug_overlay();
        self.edit_scroll_into_view();
        let edit = self.edit_view();
        let now = self.now();
        let native = native::PaintHook::new(&self.native, &self.fonts, self.font_set, &self.vectors, now, self.native_focus());
        self.frame.flat_list(&self.ctx, &self.input.scroll, edit, crate::vectors::Pictures { pixels: &self.images, vectors: &self.vectors }, &self.drawings, native)
    }

    fn edit_view(&self) -> Option<frame::EditView> {
        let e = self.input.edit?;
        // a readonly field shows its selection, no caret (as Chromium)
        let readonly = self.ctx.get_set(e.node, atoms::READONLY) == Some(&Value::Bool(true));
        if self.is_password(e.node) {
            // the layout holds one dot per character
            let text = self.ctx.get_set(e.node, atoms::TEXT).and_then(Value::as_str).unwrap_or("");
            let at = |i| frame::mask_offset(text, i);
            return Some(frame::EditView { node: e.node, caret: at(e.caret), anchor: at(e.anchor), preedit: 0, upstream: false, caret_shown: !readonly });
        }
        // (an input method's composition is the text before the caret: underlined)
        let preedit = self.composition().map_or(0, |c| c.text.len());
        Some(frame::EditView { node: e.node, caret: e.caret, anchor: e.anchor, preedit, upstream: e.upstream, caret_shown: !readonly })
    }

    /// Device pixels per logical pixel of the target (2.0 on HiDPI screens).
    /// Box edges are snapped to this pixel grid when painting. `render_into`
    /// sets it; GPU apps set it before `prepare_frame`.
    pub fn set_pixel_scale(&mut self, scale: f32) {
        if scale > 0.0 && scale != self.frame.pixel_scale {
            self.frame.pixel_scale = scale;
            self.frame.invalidate_paint();
            // (the widths of borders are whole device pixels)
            self.frame.scale_changed();
            // `@media (min-resolution: 2dppx)`: decided when the index is
            // made, so a new index (only when a sheet asks)
            if self.sheets.iter().any(|(_, s)| s.rules.iter().any(|r| r.media.as_ref().is_some_and(rf_markup::Media::reads_resolution))) {
                self.rebuild_style_index();
            }
        }
    }

    /// Set what CSS `env()` reads: the safe area insets of a screen with a
    /// notch or round corners (`env(safe-area-inset-top)` ...) and the
    /// title bar area of a window whose content goes under the title bar
    /// (`env(titlebar-area-x)` ...). All 0 and no title bar area by
    /// default (a desktop window). rf-app sets it from the platform. Only
    /// the nodes whose styles read `env()` are styled again. (The C API
    /// calls it `rfSetCssEnv`.)
    ///
    /// A new keyboard box (`keyboard`) slides as `keyboard_slide` says:
    /// `env(keyboard-inset-*)` moves frame by frame, and the focused node
    /// scrolls above the keyboard with the same time and curve (see
    /// [`Ui::keyboard_top`]).
    ///
    /// `device_tilt` is a reading of the device's motion sensor:
    /// `env(device-tilt-x)` and `env(device-tilt-y)` follow it smoothed,
    /// at most 30 times a second (see [`Ui::device_tilt_wanted`]).
    pub fn set_css_env(&mut self, env: CssEnv) {
        self.keyboard_env(env);
    }

    /// What CSS `env()` reads (see [`Ui::set_css_env`]): what the host
    /// set last. While the keyboard slides, `env(keyboard-inset-*)` reads
    /// a box on the way to this one.
    pub fn css_env(&self) -> CssEnv {
        self.keyboard.target
    }

    /// How the color stripes of the screen's pixels are laid out; `None`
    /// when unknown or when there are none (the default). With an order,
    /// `font-smooth: auto` draws LCD (subpixel) text at scales below 2. A
    /// window host passes on what the platform reports.
    pub fn set_subpixel_order(&mut self, order: Option<SubpixelOrder>) {
        if order != self.frame.subpixel_order {
            self.frame.subpixel_order = order;
            self.frame.invalidate_paint();
        }
    }

    /// How much of Chrome's text gamma on Linux (Skia's, which makes light
    /// text a little stronger) is used: 0 (plain coverage) to 1. The
    /// default is 1; a value that is not a number sets the default.
    pub fn set_text_contrast(&mut self, contrast: f32) {
        let contrast = contrast.is_finite().then(|| contrast.clamp(0.0, 1.0));
        if contrast != self.frame.text_contrast {
            self.frame.text_contrast = contrast;
            self.frame.invalidate_paint();
        }
    }

    /// Update, then return what to draw: the display list and the fonts it
    /// uses. For GPU backends; the frame counts as rendered (see `needs_render`).
    ///
    /// Right after [`Ui::needs_render`] for the same size, with nothing
    /// changed in between, the update is not done again: a frame is one
    /// update, and a running animation takes one step per frame.
    pub fn prepare_frame(&mut self, width: f32, height: f32) -> (&DisplayList, &FontCollection) {
        if !self.updated.take().is_some_and(|u| self.same_frame(&u, width, height)) {
            self.update(width, height);
        }
        self.paint_frame();
        // A glass came that the renderer has not measured yet: its look is
        // guessed from the list, and the frame is made again with it. So
        // the first frame shows the glass as it settles (light or dark,
        // its shadow), not as a glass over nothing; the renderer's own
        // numbers follow a frame or two later (glass.rs).
        if self.frame.glass_unseen.take() {
            let looks = &self.frame.glass_looks;
            let guesses = glass::guess_stats(self.frame.last_list(), self.clear_color, |k| !looks.contains_key(&NodeId(k)));
            if !guesses.is_empty() {
                // (what appeared in this frame still appears: the text of a
                // glass that turns dark starts light, it does not fade there)
                self.frame.appearing = self.frame.appeared.iter().copied().collect();
                self.set_glass_stats(&guesses);
                self.update(width, height);
                self.frame.appearing.clear();
                self.paint_frame();
            }
        }
        self.frame.appeared.clear();
        (self.frame.last_list(), &self.fonts)
    }

    /// The display list of the frame after an update (`prepare_frame`).
    fn paint_frame(&mut self) {
        if self.view_transition_running() {
            self.view_transition_paint(); // the new pictures of the named nodes
        }
        self.sync_debug_overlay();
        self.edit_scroll_into_view();
        let edit = self.edit_view();
        let now = self.now();
        self.rendered = Some(self.frame.paint_state(&self.ctx));
        let native = native::PaintHook::new(&self.native, &self.fonts, self.font_set, &self.vectors, now, self.native_focus());
        self.frame.display_list(&self.ctx, &self.input.scroll, edit, crate::vectors::Pictures { pixels: &self.images, vectors: &self.vectors }, &self.drawings, native);
    }

    /// True when nothing was changed since the update that left `u`
    /// (`needs_render`) and it was for this size, a moment ago: another
    /// update now would find no work but the next step of the animations.
    fn same_frame(&self, u: &Updated, width: f32, height: f32) -> bool {
        u.size == (width.to_bits(), height.to_bits())
            && u.state == self.frame.paint_state(&self.ctx)
            && u.structure == self.ctx.structure_version()
            && u.fixed_time == self.fixed_time.map(f64::to_bits)
            // (a frame drawn long after its update shows the time it is drawn at)
            && (self.fixed_time.is_some() || u.at.elapsed() < std::time::Duration::from_millis(2))
            && !self.styles_stale
            && self.frame.settled()
            && self.ctx.tree().changed().is_empty()
            && self.ctx.tree().detached().is_empty()
            // changes sent from other threads
            && self.ctx.pending() == 0
            && !self.signals_pending()
    }

    /// The thread count of the CPU renderer (`Ui::with_threads`; 0: all cores).
    pub fn render_threads(&self) -> u32 {
        self.threads
    }

    /// The numbers of the last update that did work, with those of the
    /// display list and the renderer after it. A frame can be more than
    /// one update, and the last one is often a small one: see
    /// [`Ui::frame_work`] for all of them.
    pub fn stats(&self) -> FrameStats {
        self.frame.stats
    }

    /// What all updates of the frame did: their sum, and the one that
    /// took the longest (see [`FrameWork`]). Read it after
    /// `prepare_frame` or `render`: then it is the frame that was just
    /// made. Before that it is the frame so far.
    pub fn frame_work(&self) -> FrameWork {
        let mut work = self.frame.work;
        (work.sum.render_micros, work.sum.glyphs) = (self.frame.stats.render_micros, self.frame.stats.glyphs);
        work
    }

    /// What the text cache holds and did: how many texts were shaped, how
    /// many layouts came from text that was shaped before, the entries and
    /// bytes it holds, and how many entries it dropped when it was full.
    pub fn text_stats(&self) -> TextStats {
        self.frame.text_cache().borrow().stats()
    }

    /// Queued changes that failed when applied.
    pub fn take_errors(&mut self) -> Vec<OpError> {
        self.ctx.take_errors()
    }

    /// Report a problem the way styling does: [`Ui::take_warnings`] gives
    /// it, once (the same message again is dropped). For widgets and app
    /// code that find a mistake in how they are used.
    pub fn warn(&mut self, message: impl Into<String>) {
        self.frame.warn(message.into());
    }

    /// Problems found while styling (unknown CSS properties, bad values).
    /// Each message is reported once.
    pub fn take_warnings(&mut self) -> Vec<String> {
        self.frame.take_warnings()
    }

    /// Show an outline and a label (type, id, classes, size) on the hovered
    /// node. For finding out which node is where while building a UI.
    pub fn set_debug_overlay(&mut self, on: bool) {
        self.frame.debug = on.then(|| frame::DebugOverlay { node: None, font_set: self.font_set, fonts: Some(self.fonts.clone()), look: None, label: None });
        self.frame.repaint();
    }

    /// Point the debug overlay at a node (it follows the hovered node otherwise).
    pub(crate) fn sync_debug_overlay(&mut self) {
        let hovered = self.input.hovered;
        if let Some(d) = self.frame.debug.as_mut()
            && d.node != hovered
        {
            d.node = hovered;
            self.frame.repaint();
        }
    }

    /// Text dump of the laid-out tree: one line per node with type, id,
    /// classes, rect and the properties set on it. For tests, diffs, and AI
    /// agents checking their UI without looking at pixels. With the HTML
    /// preset a node with `display: none`, and every node inside it, has
    /// the rect `[0 0 0x0]`, as `getBoundingClientRect` gives in a browser;
    /// so has a node with `display: contents`, whose children keep theirs.
    /// A node under a transform has the upright box around its border box
    /// as drawn (not scrolled). A sticky node, and what is in it, is where
    /// it sticks at the scroll offsets of now (the offsets themselves left
    /// out, as everywhere in the dump). So the dump of a web page compares
    /// with a browser's boxes.
    pub fn dump_tree(&self) -> String {
        self.frame.dump(&self.ctx, &self.input.scroll, self.languages.active_table(), self.html.is_some(), self.font_set.as_ref().map(|s| (&self.fonts, s)))
    }
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod ime_tests;
// upright text on whole device pixel rows, at every scale
#[cfg(all(test, feature = "cpu-renderer", not(target_arch = "wasm32")))]
mod text_snap_tests;
#[cfg(test)]
mod incremental_tests;
#[cfg(test)]
mod list_splice_tests;
#[cfg(test)]
mod feed_landing_tests;
// the guard against hidden work: extra content off screen costs a frame nothing
#[cfg(all(test, feature = "html-preset", feature = "observers", feature = "animations", feature = "jpeg"))]
mod hidden_work_tests;
#[cfg(test)]
mod anchor_pos_tests;
// bug hunt 2026-11-28: more random differential tests (tests only)
#[cfg(test)]
mod bughunt_tests;
#[cfg(test)]
mod cache_tests;
#[cfg(test)]
mod skip_tests;
#[cfg(test)]
mod observe_tests;
#[cfg(test)]
mod motion_events_tests;
#[cfg(test)]
mod sleep_tests;
#[cfg(test)]
mod columns_tests;
#[cfg(test)]
mod display_tests;
#[cfg(test)]
mod overflow_tests;
#[cfg(test)]
mod clip_chain_tests;
#[cfg(test)]
mod inline_box_tests;
#[cfg(test)]
mod deco_tests;
#[cfg(test)]
mod layer_tests;
#[cfg(all(test, feature = "svg-filters"))]
mod svg_filter_tests;
#[cfg(test)]
mod glass_tests;
#[cfg(test)]
mod placing_tests;
#[cfg(test)]
mod space3d_tests;
#[cfg(test)]
mod single_transform_tests;
#[cfg(test)]
mod scroll_timeline_tests;
#[cfg(all(test, feature = "motion-path"))]
mod motion_path_tests;
#[cfg(test)]
mod object_fit_tests;
#[cfg(test)]
mod values_tests;
#[cfg(test)]
mod tilt_tests;
#[cfg(test)]
mod kept_tests;
mod exit;
mod view_transition;
#[cfg(test)]
mod glide_tests;
#[cfg(test)]
mod motion_state_tests;
#[cfg(test)]
mod view_transition_tests;
#[cfg(test)]
mod html_tests;
#[cfg(test)]
mod blockify_tests;
#[cfg(test)]
mod atomic_inline_tests;
#[cfg(test)]
mod expr_load_tests;
#[cfg(test)]
mod line_width_tests;
#[cfg(test)]
mod season_tests;
#[cfg(test)]
mod litty_tests2;
#[cfg(test)]
mod span_paint_tests;
#[cfg(test)]
mod contents_stacking_tests;
#[cfg(test)]
mod will_change_tests;
#[cfg(test)]
mod containing_tests;
#[cfg(test)]
mod structural_tests;
#[cfg(test)]
mod html_elements_tests;
#[cfg(test)]
mod text_input_hints_tests;
#[cfg(test)]
mod autofill_tests;
#[cfg(test)]
mod html_all_elements_tests;
#[cfg(test)]
mod fontvariant_tests;
#[cfg(test)]
mod web_tests;
#[cfg(test)]
mod subgrid_tests;
#[cfg(test)]
mod first_line_tests;
#[cfg(test)]
mod skip_ink_tests;
#[cfg(test)]
mod svg_css_tests;
#[cfg(test)]
mod svg_text_bound_tests;
#[cfg(test)]
mod svg_presentation_tests;
#[cfg(test)]
mod svg_paint_tests;
#[cfg(test)]
mod svg_mask_tests;
mod svg_shapes;
mod tree_values;
#[cfg(test)]
mod tree_values_tests;
#[cfg(test)]
mod react_markup_tests;
#[cfg(test)]
mod textfield_tests;
#[cfg(test)]
mod text4_tests;
#[cfg(test)]
mod cascade_tests;
#[cfg(test)]
mod counters_tests;
#[cfg(test)]
mod inspect_tests;
#[cfg(test)]
mod invalidation_tests;
#[cfg(test)]
mod match_memo_tests;
#[cfg(test)]
mod scroll_tests;
#[cfg(test)]
mod scroll_range_tests;
#[cfg(test)]
mod scrollbar_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod gesture_tests;
#[cfg(test)]
mod touch_tests;
#[cfg(test)]
mod touch_scroll_tests;
#[cfg(test)]
mod dnd_tests;
#[cfg(test)]
mod rtl_tests;
#[cfg(test)]
mod writing_tests;
#[cfg(test)]
mod component_tests;
#[cfg(test)]
mod clipboard_tests;
#[cfg(all(test, feature = "contenteditable"))]
mod rich_tests;

/// The declarations of a node that exists: its type tells what it takes.
struct NodeDecls<'a> {
    ctx: &'a rf_core::Context,
    node: NodeId,
}

impl DeclTarget for NodeDecls<'_> {
    fn property(&self, name: &str) -> Option<Atom> {
        self.ctx.lookup_atom(name)
    }
    fn takes(&self, prop: Atom, value: &Value) -> Result<(), Error> {
        self.ctx.convert(self.node, prop, value).map(drop)
    }
    fn has(&self, prop: Atom) -> bool {
        // (a node that is gone: `takes` has the error for it)
        self.ctx.node(self.node).is_none() || self.ctx.has_property(self.node, prop)
    }
}

/// `decls` may have a value that only the cascade can work out (`inherit`,
/// `revert-layer`), in any case. (A quick look: a false yes costs a little.)
/// A value with a function that reads the node: `attr()`, `sibling-index()`,
/// `sibling-count()` or `if()`. It goes through the cascade.
fn has_node_function(decls: &str) -> bool {
    decls.contains('(') && ["attr(", "sibling-index(", "sibling-count(", "if("].iter().any(|f| decls.contains(f))
}

/// Is `k` one of the web's shorthands (`padding`, `background`, `border`)?
/// `v` is its value.
fn is_shorthand(k: &str, v: &str) -> bool {
    rf_markup::expand_shorthand(&k.to_ascii_lowercase(), v, &mut |_, _| ()) == rf_markup::Expanded::Yes
}

/// `decls` may have `initial`, `unset` or `revert` (a quick look: a false
/// yes costs a little).
fn has_wide_keyword(decls: &str) -> bool {
    let b = decls.as_bytes();
    [&b"initial"[..], b"unset", b"revert"].iter().any(|k| b.windows(k.len()).any(|w| w.eq_ignore_ascii_case(k)))
}

/// `decls` sets a physical property of the box (`padding-top`, `width`)
/// after a logical one (`padding-block`, `inline-size`). The two may set
/// the same side, and then the later one wins (CSS Logical 1). Values set
/// on the node have no order (of them, the logical one wins), so such a
/// style puts the values of the box through the cascade, which keeps it.
fn physical_after_logical(decls: &str) -> bool {
    // (a quick look first: nearly no style has a logical property)
    if !["-block", "-inline", "block-size", "inline-size", "border-start-", "border-end-"].iter().any(|n| decls.contains(n)) {
        return false;
    }
    let mut logical = false;
    for decl in rf_core::effects::split_top(decls, ';') {
        let Some((k, _)) = decl.split_once(':') else { continue };
        let k = k.trim().to_ascii_lowercase();
        if rf_markup::is_logical_box(&k) {
            logical = true;
        } else if logical && rf_markup::is_box(&k) {
            return true;
        }
    }
    false
}

/// A style attribute without the longhands that a later shorthand of
/// theirs in it sets again (`border-top-color: red; border-color: blue`
/// is `border-color: blue`): the values set on the node have no order of
/// their own. An `!important` longhand stays before a normal shorthand.
/// Nearly every style is given back as it is.
fn drop_reset_longhands(decls: &str) -> std::borrow::Cow<'_, str> {
    // (a quick look first: one declaration, or none of the families)
    if decls.bytes().filter(|&b| b == b':').count() < 2 || !["margin", "padding", "border", "overflow", "gap", "scroll-", "overscroll"].iter().any(|n| decls.contains(n)) {
        return decls.into();
    }
    let important = |v: &str| v.rsplit_once('!').is_some_and(|(_, i)| i.trim().eq_ignore_ascii_case("important"));
    let list: Vec<(String, bool, &str)> = rf_core::effects::split_top(decls, ';')
        .into_iter()
        .map(|d| match d.split_once(':') {
            Some((k, v)) => (k.trim().to_ascii_lowercase(), important(v), d),
            None => (String::new(), false, d),
        })
        .collect();
    let reset = |i: usize| {
        let (k, imp, _) = &list[i];
        !k.is_empty() && list[i + 1..].iter().any(|(s, simp, _)| rf_markup::is_longhand_of(s, k) && (*simp || !imp))
    };
    if !(0..list.len()).any(reset) {
        return decls.into();
    }
    let kept: Vec<&str> = (0..list.len()).filter(|&i| !reset(i)).map(|i| list[i].2).collect();
    kept.join(";").into()
}

fn has_cascade_keyword(decls: &str) -> bool {
    let b = decls.as_bytes();
    b.windows(7).any(|w| w.eq_ignore_ascii_case(b"inherit")) || b.windows(12).any(|w| w.eq_ignore_ascii_case(b"revert-layer"))
}

/// What [`Ui::set_stylesheet_with`] does with a sheet that has parse errors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SheetErrors {
    /// Nothing changes: the errors come back as `Err` (an app's own CSS,
    /// where an error is a bug to fix).
    #[default]
    Reject,
    /// The good rules are used and the bad ones left out, as a browser
    /// does (CSS text of a web page); the errors come back as `Ok`.
    KeepGoodRules,
}

/// A stylesheet for [`Ui::set_stylesheet_with`].
#[derive(Clone, Copy, Debug, Default)]
pub struct StylesheetInfo<'a> {
    /// The sheet's name: a sheet of the same name is replaced in its place.
    pub name: &'a str,
    /// The CSS text.
    pub css: &'a str,
    /// The file the text was read from, to show in tools (see
    /// [`Ui::set_stylesheet_from`]). It is not read.
    pub file: Option<&'a str>,
    pub errors: SheetErrors,
}

/// A box whose size does not depend on what it shows (the natural size of
/// a picture): its width and height are set in pixels, and as a flex item
/// it cannot shrink below them to its content (`flex-shrink: 0`, or set
/// minimum sizes; a flex item's automatic minimum size is the content's).
fn sized_by_style(style: &rf_layout::Style) -> bool {
    use rf_layout::Dimension::{Auto, Px};
    matches!((style.size.width, style.size.height), (Px(_), Px(_)))
        && matches!(style.flex_basis, Auto | Px(_))
        && (style.flex_shrink == 0.0 || (style.min_size.width != Auto && style.min_size.height != Auto))
}
mod open_component;
pub use open_component::{ComponentKind, ComponentUse};
#[cfg(test)]
mod open_component_tests;
#[cfg(test)]
mod component_equivalence_tests;
#[cfg(test)]
mod template_equivalence_tests;
#[cfg(test)]
mod block_in_line_tests;
#[cfg(test)]
mod hidden_in_line_tests;
#[cfg(test)]
mod blank_line_tests;
#[cfg(test)]
mod empty_text_item_tests;
#[cfg(test)]
mod positioned_in_line_tests;
#[cfg(test)]
mod flex_text_baseline_tests;
#[cfg(test)]
mod repeat_blocks_tests;
