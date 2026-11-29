//! The timeline panel of the modeler app, in the style of After Effects
//! and Final Cut Pro: layers with keyframes, a graph editor, audio clips
//! with waveforms and video clips with film strips.
//!
//! It is app code, not part of the framework. It is built only on the
//! public renderfi and rf-widgets APIs, like any app widget could be.
//! README.md in this folder tells how to use it.
//!
//! # Parts
//!
//! - The data ([`Timeline`], [`Track`], [`Property`], [`Keyframe`]) knows
//!   nothing about the UI. [`Property::evaluate`] gives the value at a time.
//! - [`TimeAxis`] is the math of the time axis (the part in view, zoom at
//!   a point, pan, the scrollbar thumb). It comes from rf-charts, which
//!   shares it with charts and the profiler's flame graph.
//! - [`TimelineView`] shows a `Timeline` and edits it. It follows the
//!   pattern of [`rf_widgets::Widgets`]: `input`, `handle`, `frame`.
//!
//! # Use
//!
//! ```no_run
//! use renderfi::{Input, Ui};
//! use timeline::{Event, TimelineView};
//! use rf_widgets::Widgets;
//! let mut ui = Ui::new();
//! let mut widgets = Widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
//! timeline::register(&mut ui).unwrap();
//! ui.set_stylesheet("timeline", timeline::STYLE).unwrap();
//! let root = ui.load_markup(r#"<box><timeline id="tl" style="flex-grow: 1"/></box>"#).unwrap();
//! ui.set_root(root).unwrap();
//! ui.update(1200.0, 600.0);
//! let mut model = timeline::demo::timeline();
//! let node = ui.find("tl").unwrap();
//! let mut timeline = TimelineView::new(&mut ui, &widgets, node, &model).unwrap();
//! // in the event loop, instead of `widgets.input`:
//! # let event = Input::PointerLeave;
//! for action in timeline.input(&mut ui, &mut widgets, &mut model, event) {
//!     // actions of the app's own nodes
//! }
//! for event in timeline.take_events() {
//!     if let Event::Playhead(frame) = event {
//!         println!("frame {frame}");
//!     }
//! }
//! // once per frame, after `ui.update` and `widgets.frame`:
//! ui.update(1200.0, 600.0);
//! widgets.frame(&mut ui);
//! timeline.frame(&mut ui, &widgets, &mut model); // waveforms, film strips, curves; scrolls while dragging
//! ```
//!
//! The view changes the model itself (keys move, values change) and tells
//! the app what happened with [`Event`]s. When the app changes the model
//! (playback, undo, a new layer), it calls [`TimelineView::sync`] or the
//! cheaper [`TimelineView::set_playhead`].
//!
//! # Looks
//!
//! [`STYLE`] is the default look. Every color is a theme variable with a
//! fallback (`--tl-bg`, `--tl-row`, `--tl-line`, `--tl-accent`, ... and the
//! rf-widgets ones like `--fg` and `--muted`), so light themes work.
//! Curves and waveforms are drawn in code; their colors are read from the
//! computed style of small nodes (`tl-c-grid`, `tl-c-curve-0`, the `color`
//! of a `canvas.tl-wave`), so CSS sets them too.
//!
//! # Speed
//!
//! Keys, bars and clips are placed in percent inside boxes that are as
//! wide as the whole timeline at the current zoom. Zooming and panning set
//! the `left` and `width` of those few boxes; no key is touched. Hover and
//! selection change only paint (`:hover`, `:checked`). Waveforms and curves
//! are canvases: a new drawing is a repaint, not a layout.

pub mod demo;
pub mod edit;
mod icons;
pub mod model;
mod view;

// the time axis math is shared with charts and the profiler
pub use rf_charts::{TimeAxis, nice_step};
pub use edit::{Edit, Part, Target};
pub use model::*;
pub use view::{Event, GraphKind, Mode, Switch, TimelineView};

use renderfi::{Error, Ui};
use rf_widgets::tree::add_type;

/// The default look. Load it after `rf_widgets::STYLE` and before the
/// app's own stylesheets: `ui.set_stylesheet("timeline", timeline::STYLE)`.
pub const STYLE: &str = include_str!("timeline.css");

/// Every action with this prefix belongs to [`TimelineView::handle`].
pub const ACTION_PREFIX: &str = "timeline:";

/// Action names the timeline puts on its nodes.
pub(crate) mod action {
    /// Keys from the focused timeline.
    pub const KEYBOARD: &str = "timeline:keyboard";
    /// A keyframe in a lane.
    pub const KEY: &str = "timeline:key";
    /// A keyframe in the graph editor.
    pub const GRAPH_KEY: &str = "timeline:graph-key";
    /// A bezier handle in the graph editor.
    pub const GRAPH_HANDLE: &str = "timeline:graph-handle";
}

/// Register the timeline node types and icons. Call it once, after
/// `Widgets::install` and before loading markup with a `<timeline>`.
pub fn register(ui: &mut Ui) -> Result<(), Error> {
    icons::register(ui)?;
    let ctx = ui.context_mut();
    add_type(ctx, "timeline", "box", "A timeline editor. Give the node to TimelineView::new, which fills it.", &[("on-key", action::KEYBOARD), ("flex-direction", "row"), ("overflow", "hidden"), ("user-select", "none")], vec![])?;
    // what every node of these types has is a default of the type, so the
    // many key nodes carry only their place, icon and state
    let part = |name: &'static str| [("position", "absolute"), ("on-press", name), ("on-click", name), ("on-drag", name), ("focusable", "false"), ("cursor", "pointer")];
    add_type(ctx, "tl-key", "svg", "A keyframe in a lane; `checked` when selected. Made by the timeline.", &part(action::KEY), vec![])?;
    add_type(ctx, "tl-graph-key", "box", "A keyframe on a curve of the graph editor; `checked` when selected. Made by the timeline.", &part(action::GRAPH_KEY), vec![])?;
    add_type(ctx, "tl-graph-handle", "box", "The end of a bezier handle in the graph editor. Made by the timeline.", &part(action::GRAPH_HANDLE), vec![])?;
    Ok(())
}
