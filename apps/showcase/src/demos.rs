//! The list of demos. Each demo is two files in `assets/demos`:
//! `<id>.css` (its stylesheet) and `<id>.rfml` (its markup). The folder of
//! the id is the demo's group. To add a demo, write the two files and add
//! a line here.

/// One demo of the showcase.
#[derive(Clone, Copy, Debug)]
pub struct Demo {
    /// The path of its files under `assets/demos`, without the extension.
    pub id: &'static str,
    pub title: &'static str,
    /// One line about it, shown under the title.
    pub about: &'static str,
    /// The work it waits for, when it uses CSS that is still being merged
    /// (`None`: it works on master today). The app finds out at run time
    /// whether this build has it: a demo whose CSS or markup gives an
    /// error or a warning shows a card that names this work instead.
    pub needs: Option<&'static str>,
    /// The demo shows widgets at rest: its picture does not change by
    /// itself over time (the Widgets and Skinning demos).
    pub still: bool,
}

const fn live(id: &'static str, title: &'static str, about: &'static str) -> Demo {
    Demo { id, title, about, needs: None, still: false }
}

const fn waits(id: &'static str, title: &'static str, about: &'static str, needs: &'static str) -> Demo {
    Demo { id, title, about, needs: Some(needs), still: false }
}

/// A demo of widgets at rest (see [`Demo::still`]).
const fn still(id: &'static str, title: &'static str, about: &'static str) -> Demo {
    Demo { id, title, about, needs: None, still: true }
}

/// A demo of widgets at rest that needs a crate the web build leaves out.
const fn still_waits(id: &'static str, title: &'static str, about: &'static str, needs: &'static str) -> Demo {
    Demo { id, title, about, needs: Some(needs), still: true }
}

const EFFECTS: &str = "the effects work";

/// The groups, in the order of the list: the folder name and its title.
pub const GROUPS: &[(&str, &str)] = &[
    ("transitions", "Transitions"),
    ("keyframes", "Keyframes"),
    ("interaction", "Hover and press"),
    ("layout", "Layout motion"),
    ("scrolling", "Scrolling"),
    ("text", "Text"),
    ("modern", "Modern CSS"),
    ("components", "Components"),
    ("effects", "Effects"),
    ("widgets", "Widgets"),
    ("skinning", "Skinning"),
];

/// Every demo, by group (the list shows them in this order).
pub const DEMOS: &[Demo] = &[
    live("transitions/color", "Colours", "background-color, color and border-color"),
    live("transitions/accordion", "Accordion", "height to and from auto"),
    live("transitions/box", "Box properties", "padding, border-radius, border-width, opacity"),
    live("transitions/transform", "Transform", "translate, rotate and scale"),
    live("transitions/origin", "Transform origin", "the point a node turns around"),
    live("transitions/font-size", "Font size", "text that grows, line by line"),
    live("transitions/flex", "Gap and flex-grow", "a row that lays out again in every frame"),
    live("transitions/easings", "Every easing", "ease, linear, cubic-bezier presets and steps()"),
    waits("transitions/springs", "Springs with linear()", "an easing given as points", "linear() easing"),
    live("keyframes/spinner", "Loading spinners", "rotate, staggered dots, rising bars"),
    live("keyframes/pulse", "Pulse", "scale and opacity, a heart beat"),
    live("keyframes/bounce", "Bounce", "alternate with an ease-out curve"),
    live("keyframes/shake", "Shake", "many keyframes, then a rest"),
    live("keyframes/typewriter", "Typewriter", "steps(): one jump per letter"),
    live("keyframes/marquee", "Marquee", "a ticker through a clipping box"),
    live("keyframes/stagger", "Staggered entrance", "the same animation with growing delays"),
    live("keyframes/iterations", "Iterations", "infinite, alternate, a count, forwards"),
    live("keyframes/chain", "A chain", "three animations, one after another"),
    live("interaction/buttons", "Buttons", "lift, press, ripple, focus rings"),
    live("interaction/cards", "Cards", "lift, tilt and zoom under the pointer"),
    live("layout/filter", "Filtered grid", "cards fade out where they are, the rest glide over"),
    live("layout/order", "Order", "flex items placed with order"),
    live("layout/tree", "Tree view", "templates per kind, guides, lazy folders, drag and drop"),
    live("scrolling/snap", "Snapping carousel", "scroll-snap-type, mouse drags (scroll-drag) and smooth scroll_into_view"),
    live("scrolling/scroll-to", "Smooth scroll_to", "scroll-behavior: smooth"),
    live("scrolling/sticky", "Sticky headers", "position: sticky in a long list"),
    live("scrolling/parallax", "Parallax", "layers at three speeds"),
    live("scrolling/overscroll", "Overscroll", "overscroll-behavior and the rubber band"),
    live("text/decoration", "Decorations", "underline, overline, line-through and their styles"),
    live("text/ellipsis", "Ellipsis", "text-overflow in a box that grows"),
    live("text/columns", "Columns", "multi-column flow with a rule"),
    live("text/color-cycle", "Colour cycling", "text and gradient colours through the hues"),
    live("text/scripts", "Emoji and right to left", "colour emoji, Hebrew and Arabic"),
    still_waits("text/math", "Math", "math: TeX and MathML, as a block and in a line", "rf-math (the web build leaves it out)"),
    live("modern/has", "The :has() selector", "parents that follow their children"),
    live("modern/pseudo", "::before and ::after", "text and marks from CSS"),
    live("modern/container", "Container queries", "cards that follow their container"),
    live("modern/clamp", "clamp(), min(), max()", "fluid sizes"),
    live("modern/aspect", "aspect-ratio", "boxes that keep their shape"),
    live("components/card", "A card component", "props, scoped style and ::part()"),
    waits("effects/glass", "Glass", "backdrop-filter over moving shapes", EFFECTS),
    waits("effects/filters", "Filters", "blur, brightness, grayscale, hue-rotate ...", EFFECTS),
    waits("effects/blend", "Blend modes", "mix-blend-mode", EFFECTS),
    waits("effects/mask", "Masks", "mask-image with gradients", EFFECTS),
    waits("effects/clip-path", "clip-path", "circle() and polygon()", EFFECTS),
    waits("effects/flip", "Card flip", "perspective and rotateY", EFFECTS),
    waits("effects/cube", "Cube", "preserve-3d and translateZ", EFFECTS),
    waits("effects/coverflow", "Cover flow", "the carousel widget in 3D", EFFECTS),
    waits("effects/morph", "Morph", "button to pill, card to panel, icon to icon, a menu and a search field that open", EFFECTS),
    waits("effects/gradients", "Gradients", "many stops: linear, radial, conic", EFFECTS),
    waits("effects/shadows", "Shadows", "inset and several shadows", EFFECTS),
    waits("effects/borders", "Borders and outline", "per side, dashed, outline-offset", EFFECTS),
    waits("effects/text-shadow", "Text shadow", "soft, neon, hard", EFFECTS),
    waits("effects/weights", "Font weights", "100 to 900 and a variable axis", EFFECTS),
    still("widgets/buttons", "Buttons", "button: plain, primary, with an icon, a toggle group, disabled"),
    still("widgets/checkbox", "Checkbox and toggle", "checkbox and toggle: on, off, mixed, disabled, invalid"),
    still("widgets/radio", "Radio and segmented", "radio-group, radio, segmented and segment: one choice of a few"),
    still("widgets/slider", "Slider", "slider: a value between min and max, with steps"),
    still("widgets/number", "Number field", "number-field: drag, type or step a number, with a unit"),
    still("widgets/text-fields", "Text fields", "input, password-field, search-field and textarea"),
    still("widgets/rich-text", "Rich text", "text with span, b, i and code, and widgets in the line"),
    still("widgets/select", "Select and combo-box", "select, option and combo-box: a list that opens"),
    still("widgets/pickers", "Date, time and colour", "date-picker, time-picker and color-picker"),
    still("widgets/progress", "Progress and spinner", "progress (a value, or indeterminate) and spinner"),
    still("widgets/tabs", "Tabs", "tabs and tab: pages with a strip, closable and scrolling"),
    still("widgets/accordion", "Accordion", "accordion and accordion-section: parts that slide open"),
    still("widgets/breadcrumbs", "Breadcrumbs", "breadcrumbs and crumb: the path to here, with a menu for the rest"),
    still("widgets/menus", "Menus", "menu-bar, menu, menu-item, menu-separator and context-menu"),
    still("widgets/toolbar", "Toolbar", "toolbar, toolbar-separator, button groups, and the overflow menu"),
    still("widgets/tooltip", "Tooltips", "the tooltip attribute on any widget, and --tooltip-delay"),
    still("widgets/toast", "Toasts", "short messages at the corner: info, success, warning, error"),
    still("widgets/dialog", "Dialogs", "dialog, dialog-message, dialog-buttons and dialog-button"),
    still("widgets/drawer", "Drawers", "drawer: a panel from an edge, modal or not, over the page or pushing it"),
    still("widgets/tree-view", "Tree view", "tree-view with columns; the Layout motion group has the big demo"),
    still("widgets/data-grid", "Data grid", "data-grid: a table for a lot of data, filled from code"),
    still("widgets/property-grid", "Property grid", "property-grid: an inspector made from a schema"),
    still("widgets/dock", "Docking", "dock, dock-split, dock-area and dock-panel: drag the tabs around"),
    still("widgets/code-editor", "Code editor", "code-editor: colours, folding, many carets, find"),
    live("widgets/node-graph", "Node graph", "node-graph (rf-nodegraph): nodes are real UI with widgets inside, the graph draws the wires"),
    still("widgets/time-ruler", "Time ruler", "time-ruler: the header of a timeline, to scrub"),
    live("widgets/carousel", "Carousel", "carousel: slides with swipe, keys, arrows, dots and autoplay; the glide comes from CSS"),
    still("widgets/splitter", "Splitter and scroll area", "splitter and overflow: auto, with the scroll bar variables"),
    still_waits("widgets/charts", "Charts", "chart: line, area, bar, pie, donut and sparkline", "rf-charts (the web build leaves it out)"),
    still_waits("widgets/markdown", "Markdown", "markdown: a document as nodes", "rf-markdown (the web build leaves it out)"),
    still("skinning/variables", "Theme variables", "edit --accent and the other variables: the whole app follows"),
    still("skinning/custom", "A skin from scratch", "a retro look for every widget, in plain CSS"),
    still("skinning/parts", "Styling parts", "widget::part(name): the thumb, the box, the arrow"),
    still("skinning/icons", "Icons", "the icon property: new pictures for marks and arrows"),
    still("skinning/overrides", "One widget, one look", "classes, variables on a panel, and style on one node"),
    still("skinning/schemes", "Dark and light", "the dark and the light side of the skin, side by side"),
];

impl Demo {
    /// The folder of the demo: its group.
    pub fn group(&self) -> &'static str {
        self.id.split('/').next().unwrap_or("")
    }

    /// The asset path of its stylesheet.
    pub fn css_path(&self) -> String {
        format!("demos/{}.css", self.id)
    }

    /// The asset path of its markup.
    pub fn markup_path(&self) -> String {
        format!("demos/{}.rfml", self.id)
    }
}

/// The index of the demo with this id.
pub fn find(id: &str) -> Option<usize> {
    DEMOS.iter().position(|d| d.id == id)
}
