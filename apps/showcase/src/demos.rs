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

const EFFECTS: &str = "the effects work";

/// The groups, in the order of the list: the folder name and its title.
pub const GROUPS: &[(&str, &str)] = &[
    ("transitions", "Transitions"),
    ("keyframes", "Keyframes"),
    ("interaction", "Hover and press"),
    ("layout", "Layout"),
    ("scrolling", "Scrolling"),
    ("text", "Text"),
    ("modern", "Modern CSS"),
    ("parity", "Web parity"),
    ("components", "Components"),
    ("effects", "Effects"),
    ("pictures", "Images and SVG"),
    ("input", "Input"),
    ("widgets", "Widgets"),
    ("skinning", "Skinning"),
    ("app", "App parts"),
];

/// Every demo, by group (the list shows them in this order).
pub const DEMOS: &[Demo] = &[
    live("transitions/color", "Colours", "theme palettes (Tokyo Night, Dracula, Nord ...) that move from one to the next"),
    live("transitions/accordion", "Accordion", "height to and from auto, with a card, a chart and a form inside"),
    live("transitions/box", "Box properties", "radius, shadow, border, gradient, glow and padding"),
    live("transitions/transform", "Transform", "translate, rotate and scale"),
    live("transitions/origin", "Transform origin", "the point a node turns around"),
    live("transitions/font-size", "Font size", "text that grows, line by line"),
    live("transitions/flex", "Gap and flex-grow", "a row that lays out again in every frame"),
    live("transitions/easings", "Every easing", "ease, linear, cubic-bezier presets and steps()"),
    waits("transitions/springs", "Springs with linear()", "an easing given as points", "linear() easing"),
    live("transitions/enter-exit", "Enter and exit", "@starting-style, and allow-discrete for display and overlay"),
    live("transitions/view", "View transitions", "a card that morphs into a page: start_view_transition"),
    live("keyframes/spinner", "Loading spinners", "rotate, staggered dots, rising bars"),
    live("keyframes/pulse", "Pulse", "radar, heart beat, badge, breathing orb and ripples"),
    live("keyframes/bounce", "Bounce", "alternate with an ease-out curve, squash and a soft shadow"),
    live("keyframes/shake", "Shake and friends", "error shake, earthquake, wobble, rubber band, tada, and a button that runs away"),
    live("keyframes/typewriter", "Typewriter", "steps(): one jump per letter"),
    live("keyframes/marquee", "Marquee", "a ticker through a clipping box"),
    live("keyframes/stagger", "Staggered entrance", "photos, avatars and cards, with growing delays"),
    live("keyframes/iterations", "Iterations", "infinite, alternate, a count, forwards"),
    live("keyframes/chain", "A chain", "three films from keyframes: a card turns over and unlocks, an island grows into a player, a logo builds itself"),
    live("interaction/buttons", "Buttons", "lift, press, ripple, focus rings"),
    live("interaction/cards", "Cards", "lift, tilt and zoom under the pointer"),
    live("layout/filter", "Filtered grid", "cards fade out where they are, the rest glide over"),
    live("scrolling/bar-styles", "Scroll bar styles", "scrollbar-width, scrollbar-color, scroll-margin and scroll-snap-stop"),
    live("modern/backdrop", "A backdrop", "dialog::backdrop with a color, a blur and @starting-style"),
    live("input/form-states", "Form states", ":required, :in-range, :out-of-range, :indeterminate, :default"),
    live("text/caps", "Caps, kerning and tabs", "font-variant-caps, font-kerning, tab-size and font-stretch"),
    live("modern/values", "Math, env() and style queries", "round(), mod(), sin(), env() and @container style()"),
    live("modern/motion-path", "Motion paths", "offset-path with path(), circle(), ray() and inset(); offset-distance and offset-rotate"),
    live("layout/presence", "A keyed list", "rows that come, go with :exiting and glide, like Framer Motion"),
    live("layout/order", "Order", "flex items placed with order"),
    live("layout/tree", "Tree view", "templates per kind, guides, lazy folders, drag and drop"),
    still("layout/subgrid", "Subgrid", "grid-template-rows: subgrid: the heads, lists and prices of cards line up"),
    still("layout/anchor", "Anchor positioning", "anchor-name, position-area and anchor-size(); position-try-fallbacks flips popovers at the edge"),
    still("layout/writing-modes", "Writing modes", "vertical-rl, sideways-lr, and logical properties that follow the direction"),
    still("layout/contents", "display: contents", "a row box that gives its children to the grid around it"),
    still("layout/masonry", "Cards in columns", "a pin board from column-width, with break-inside: avoid"),
    still("layout/field-sizing", "Fields that grow", "field-sizing: content: inputs and a textarea as large as their text"),
    live("scrolling/snap", "Snapping carousel", "scroll-snap-type, mouse drags (scroll-drag) and smooth scroll_into_view"),
    live("scrolling/scroll-to", "Smooth scroll_to", "scroll-behavior: smooth"),
    live("scrolling/sticky", "Sticky headers", "position: sticky in a long list"),
    live("scrolling/parallax", "Parallax", "a night lake in 3D depth: aurora, moon rays, mountains, fog, fireflies; the camera follows the pointer"),
    still("scrolling/scroll-driven", "Scroll-driven animations", "animation-timeline: scroll() and view(), named timelines, animation-range"),
    still("scrolling/reading", "Reading progress", "an article: a progress bar on scroll(), pictures that come in with view() and animation-range"),
    still("scrolling/webkit-bars", "::-webkit-scrollbar", "the scroll bar rules of Chrome and Safari: width, thumb, track, hover"),
    live("scrolling/overscroll", "Overscroll", "overscroll-behavior and the rubber band"),
    live("scrolling/observers", "Observers", "in-view, content-width and intersect-once: rows that fade in, a size in a signal"),
    live("scrolling/virtual-list", "Virtual list", "100 000 rows of many heights: repeat virtual, sticky headers, scroll to a row"),
    live("scrolling/chat", "Chat", "repeat virtual stick-to-end: new messages, older ones at the start"),
    live("text/decoration", "Decorations", "underline, overline, line-through and their styles"),
    live("text/ellipsis", "Ellipsis", "text-overflow in a box that grows"),
    live("text/columns", "Columns", "multi-column flow with a rule"),
    live("text/color-cycle", "Colour cycling", "text and gradient colours through the hues"),
    live("text/scripts", "Emoji and right to left", "colour emoji, Hebrew and Arabic"),
    still("text/math", "Math", "math: TeX and MathML, as a block and in a line"),
    live("text/fonts", "Fonts", "@font-face, OpenType features (liga, tnum) and a variable axis"),
    still("text/languages", "Languages", "text-key translations that switch while the app runs, and right to left"),
    still("text/markers", "List markers", "@counter-style with fixed, cyclic and extended styles, and ::marker with content"),
    still("text/quotes", "Quotes", "open-quote and close-quote, quotes: auto by lang, quotes inside quotes"),
    still("text/drop-cap", "First letter and line", "::first-letter for a large capital, ::first-line in small capitals"),
    still("text/wrap", "Line breaks", "text-wrap: balance and pretty, hyphens: auto in a narrow column"),
    still("text/features", "Font features", "font-variant-numeric, font-variant-caps and font-feature-settings, with switches"),
    still("text/skip-ink", "Underlines", "text-decoration-skip-ink, text-underline-position and offsets that move"),
    live("modern/has", "The :has() selector", "parents that follow their children"),
    live("modern/pseudo", "::before and ::after", "text and marks from CSS"),
    still("modern/counters", "Counters", "numbers from counter-reset and counter-increment, nested with counters()"),
    live("modern/container", "Container queries", "cards that follow their container"),
    still("modern/media", "matchMedia and media signals", "media.compact: one markup, a phone and a desktop layout by the window width"),
    live("modern/clamp", "clamp(), min(), max()", "fluid sizes"),
    live("modern/aspect", "aspect-ratio", "boxes that keep their shape"),
    still("modern/top-layer", "The top layer", "top-layer: above every clip and turn, like a popover; the widgets' popups are there"),
    still("modern/colors", "Colors", "lab(), lch(), color(), relative colors, light-dark() with a toggle, accent-color and appearance"),
    still("modern/scope", "@scope", "two cards with the same classes, each styled in its scope; a scope with a lower limit"),
    live("modern/attr", "attr() and sibling-index()", "bars from typed attributes, a list that comes in one by one, a ring of dots"),
    still("modern/contrast", "contrast-color() and if()", "text that reads on any colour, button sizes and tones from variables"),
    still("parity/layout", "Boxes in a line", "boxes in a text break like words, two full-width boxes take a line each, the width of a scroll box"),
    still("parity/forms", "Fields that follow the page", "date, time and combo fields take the page's font and focus ring; accent-color"),
    still("parity/touch", "Drags that scroll", "a drag from any element scrolls, a swipe while a list flings, a drawer with gesture-claim"),
    live("parity/events", "Animation and transition events", "on-transitionend, on-animationiteration and on-animationend with counters, as React's onTransitionEnd"),
    live("parity/sleep", "Animations no one sees", "120 pulsing rows: a frame styles only the rows in view (Ui::stats)"),
    still("parity/feed", "A long feed", "100 to 3000 posts: a scroll frame costs what is in view (Ui::stats)"),
    still("parity/theme", "Variables", "a small theme editor with --rf-accent, a page's own --accent, a var() that does not fit"),
    live("components/card", "A card component", "props, scoped style and ::part()"),
    waits("effects/glass", "Glass", "backdrop-filter over CSS art that moves", EFFECTS),
    live("effects/liquid-glass", "Liquid Glass", "material: liquid-glass over a feed: buttons on a capsule, drops that flow together and part, the rim's profiles, the light, size, a popover that materializes, color spill, Regular and Clear"),
    still("effects/glass-reference", "Liquid Glass next to iOS", "the skin's glass as iOS 26 shows it: a tab bar over a photo, a search field at the three levels of glass"),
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
    live("effects/single-transforms", "translate, rotate, scale", "the single transform properties, each animated by itself"),
    live("effects/border-image", "Border images", "border-image from a gradient, an image cut in nine and a turning light"),
    still("effects/shapes", "Shapes that morph", "clip-path with path(), shape() and polygon(); point at them"),
    still("effects/mask-layers", "Mask layers", "mask-composite: add, subtract, intersect, exclude; mask-mode: luminance"),
    still("effects/blend-gallery", "Every blend mode", "the 16 values of mix-blend-mode over a photo, and duotones with background-blend-mode"),
    live("effects/svg-filters", "SVG filters", "filter: url(#id) and backdrop-filter: url(#id): goo, a duotone, a coloured shadow, liquid glass"),
    live("pictures/formats", "Image files", "PNG, JPEG, and animated GIF, APNG and WebP"),
    live("pictures/fit", "Image fit", "object-fit, object-position and image-rendering: pixelated"),
    live("pictures/render-target", "Render target", "a live panel drawn into a texture, shown by an image"),
    live("pictures/svg", "SVG", "inline SVG, currentColor and var(), moved by CSS"),
    still("pictures/icons", "Icons from files", "svg src=\"icons/star.svg\" and the icon property"),
    live("pictures/image-set", "image-set() and cross-fade()", "a picture per screen scale, and two pictures mixed by parts"),
    still("pictures/css-icons", "Icons styled by CSS", "stroke=\"currentColor\" icons: color, stroke-width and fill from CSS, on hover"),
    still("input/drop", "Drops from other apps", "on-drop, drop-accept and :drop-target: drag files or text in"),
    still("input/swipe", "Swipe gestures", "a card to throw away and rows that show buttons: on-pan and motion values in a few lines"),

    still("input/selection", "Selecting text", "user-select: text, Ctrl+C and the edit menu"),
    still("input/rich-text", "Rich text editor", "contenteditable with a toolbar: commands, undo, lists, and the styles at the selection"),
    still("input/math-editor", "Equation editor", "math with editable: a caret through fractions, scripts and matrices, templates by typing, a toolbar"),
    still("input/forms", "Forms", "required, pattern, min and max; :user-invalid and field-error (rf-app-kit)"),
    still("input/autofill", "AutoFill", "autocomplete: sign in, a new password, an address; the system fills them in, :autofill shows it"),
    still("input/keyboard", "Keyboard", "the focus order, :focus-visible, shortcuts and menus by keys"),
    still("widgets/buttons", "Buttons", "variants, icons, shapes and sizes, groups, toggles, a loading state and a floating button"),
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
    still("widgets/tooltip", "Tooltips", "the tooltip attribute on any widget, and --rf-tooltip-delay"),
    still("widgets/toast", "Toasts", "short messages at the corner: info, success, warning, error"),
    still("widgets/dialog", "Dialogs", "dialog, dialog-message, dialog-buttons and dialog-button"),
    still("widgets/drawer", "Drawers", "drawer: a panel from an edge, modal or not, over the page or pushing it"),
    still("widgets/kanban", "Kanban board", "sortable: drag and drop inside the app, cards between columns, reorder by keys"),
    still("widgets/tree-view", "Tree view", "tree-view with columns; the Layout group has the big demo"),
    still("widgets/data-grid", "Data grid", "data-grid: a table for a lot of data, filled from code"),
    still("widgets/property-grid", "Property grid", "property-grid: an inspector made from a schema"),
    still("widgets/dock", "Docking", "dock, dock-split, dock-area and dock-panel: drag the tabs around"),
    still("widgets/code-editor", "Code editor", "code-editor: colours, folding, many carets, find"),
    live("widgets/node-graph", "Node graph", "node-graph (rf-nodegraph): nodes are real UI with widgets inside, the graph draws the wires"),
    still("widgets/time-ruler", "Time ruler", "time-ruler: the header of a timeline, to scrub"),
    live("widgets/carousel", "Carousel", "carousel: slides with swipe, keys, arrows, dots and autoplay; the glide comes from CSS"),
    still("widgets/splitter", "Splitter and scroll area", "splitter and overflow: auto, with the scroll bar variables"),
    still("widgets/charts", "Charts", "chart: line, area, bar, pie, donut and sparkline"),
    still("widgets/markdown", "Markdown", "markdown: a document as nodes"),
    still("skinning/variables", "Theme variables", "edit --rf-accent and the other variables: the whole app follows"),
    still("skinning/custom", "A skin from scratch", "a retro look for every widget, in plain CSS"),
    still("skinning/parts", "Styling parts", "widget::part(name): the thumb, the box, the arrow"),
    still("skinning/icons", "Icons", "the icon property: new pictures for marks and arrows"),
    still("skinning/overrides", "One widget, one look", "classes, variables on a panel, and style on one node"),
    still("skinning/schemes", "Dark and light", "the dark and the light side of the skin, side by side"),
    still("app/accessibility", "Accessibility tree", "the roles, names and states a screen reader gets, as text"),
    still("app/sandbox", "Untrusted markup", "a document in a box, with a policy: what it may draw and send"),
    still("app/own-widget", "Your own widget", "a native widget written in the app: painting, keys, actions"),
    still("app/devtools", "Developer tools", "the inspector, the profiler and the layout editor: how to open them"),
    still("app/state", "State and signals", "signals: expressions, bind, show, and handlers that write, with no code"),
    still("app/store", "A store and live lists", "rf-store: live queries bound to repeat lists"),
    still("app/net", "Requests", "rf-net: GET from a server inside the program, no network"),
    still("app/router", "Routes and history", "rf-router: a route table in markup, links, params, back and forward"),
    still("app/scripts", "Script sections", "script sections need a script host: the AngelScript example runs them"),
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
