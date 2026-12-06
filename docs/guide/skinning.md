# Skinning widgets

A skin is a stylesheet that gives every widget a whole look. The widgets are made of parts with fixed names, and everything about the look is CSS: colors, borders, fonts, sizes, icons and timings. So a skin is a plain `.css` file, and an app can switch skins while it runs.

Four skins are built in, next to the default look. All have a dark and a light side.

| skin | what it looks like |
|---|---|
| `Skin::Default` | the default look (`rf_widgets::STYLE`) with a look for `button`, `input` and the dock |
| `Skin::Harbor` | made to look like macOS (Sonoma, Sequoia) with the metrics of AppKit's regular controls: push buttons 20 points high with a radius of 5, a default button in the accent color, check boxes and radio buttons of 14 points, a small switch of 26 x 15 points, segmented controls with a raised selected segment, popup buttons with an accent cap and an up-down chevron, a focus ring of 3 points in the accent color at half alpha, glass menus. The platform skin on macOS |
| `Skin::Mono` | flat: square corners, outlines only, one text color, monospace. Chosen things are shown inverted |
| `Skin::Slate` | made to look like Windows 11 (the Fluent controls of WinUI): boxes of 32 pixels with a radius of 4, text of 14 pixels, an accent line under the field that has the focus, soft fills for chosen rows, acrylic menus. The platform skin on Windows |
| `Skin::Tokyo` | the colors of the Tokyo Night theme: a deep navy with soft blue, purple and cyan, controls of 28 pixels with a radius of 7, a default button that is a gradient from blue to purple, a focus ring with a soft glow, navy glass menus and the syntax colors of Tokyo Night in the code editor. The light side is Tokyo Night Day |
| `Skin::LiquidGlass` | the look of macOS 26. It builds on Harbor: `harbor.css` is loaded first and `liquid-glass.css` goes on top (`Skin::sheets`). Menus, popovers, dialogs, drawers, toasts, floating panels, the title bar, `toolbar`, `tab-strip` and `segmented` have renderfi's glass material ([`material: liquid-glass`](css.md#liquid-glass)): the curved rim bends what is behind it like a lens and a light shines on it, and a tint that adapts keeps the text readable. The variables `--rf-glass-refraction`, `--rf-glass-bezel`, `--rf-glass-dispersion`, `--rf-glass-highlight`, `--rf-glass-light-angle`, `--rf-glass-light-elevation`, `--rf-glass-shade`, `--rf-glass-adapt` and `--rf-glass-tint` set the glass of all parts: set `--rf-glass-light-angle` on the root from the pointer for a light that moves. On a phone or a tablet the light already follows the tilt of the device a little (`env(device-tilt-x)` and `env(device-tilt-y)`; not with reduced motion), and only the glass is styled again when it moves. A pressed part of glass (the buttons of a dialog, a tool bar, a tab strip, a segmented control, the knobs of switches and sliders, the small buttons of toasts) glows from under the finger ([`glass-glow`](css.md#liquid-glass)); `--rf-glass-glow-time` is how long the glow takes to come and go (300ms, 100ms with reduced motion). Menus, popovers, dialogs and toasts come and go by bending the light ([`glass-presence`](css.md#liquid-glass)), not by a fade, while their content fades; `--rf-glass-in` and `--rf-glass-out` are the times (240ms and 120ms, shorter with reduced motion). The sidebar is large enough that the color of what is next to it spills onto its rim and its shadow ([`glass-spill`](css.md#liquid-glass)). The glass is Regular or Clear (`--rf-glass-variant`, see below). Harbor itself stays the classic look |

The skins are drawn with CSS and their own SVG icons. They use no images or other assets of an operating system. They name the system's fonts, which apply when the app turns system fonts on (see **Fonts** below).

**Glass.** In every skin but `Mono` the lists that pop up (menus, menus of a menu bar, context menus, the list of a select or combo box, the calendar and color popups, the code editor's lists) and toasts are glass: `backdrop-filter` blurs what the app drew behind them, and a tint lies over that. It works with every renderer, also in an opaque window. Over a plain background a blur shows nothing, so the tints are half see-through and have a light line at the top edge.

| skin | what is glass |
|---|---|
| `Default` | lists that pop up and toasts: a light glass (`--rf-glass`, `--rf-glass-filter`) |
| `Harbor` | like macOS: menus and lists (`--rf-menu`, `--rf-menu-filter`, `--rf-menu-sheen`), dialogs, sheets, drawers, toasts and floating dock panels (`--rf-sheet`, `--rf-sheet-filter`, `--rf-toast-glass`), and the classes `sidebar`, `titlebar`, `popover` and `command-palette`. In a window with a material of the system (`window-material`), the sidebar lets more of it through |
| `LiquidGlass` | the parts of `Harbor`, and the title bar, `toolbar`, `tab-strip` and `segmented`: all with the glass material. Each toast card is glass, also the cards of a pile, and the close button, the count of a pile and the buttons of a group are small glass drops. Over the glass lie the fills `--rf-menu-liquid`, `--rf-sheet-liquid`, `--rf-toast-liquid` and `--rf-bar-liquid`. A dialog with buttons is an alert of macOS 26: a radius of 30, no close button, the icon, the bold title and the small message at the left, and buttons of 28 points: capsules in a row of equal parts (one or two buttons), rounded rectangles in a column with the default on top (three or more). The default button is glass tinted with the accent (`--rf-alert-default`), the others clear glass (`--rf-alert-button`); the text field is a clear well (`--rf-alert-field`). A modal drawer is a sheet: inset and round. Push buttons are capsules 24 points high, a tool bar is a capsule of glass with round buttons, segmented controls and tab strips are capsules, the `.sidebar` floats as an inset panel of glass, menus have a radius of 14 with round highlights, popovers 20 |
| `Slate` | acrylic like Windows 11: lists that pop up, toasts, drawers and the classes `popover` and `command-palette` (`--rf-menu`, `--rf-menu-filter`) |
| `Tokyo` | navy glass: lists that pop up, toasts and the classes `popover` and `command-palette` |

**Liquid Glass: data and input.** `LiquidGlass` also gives the controls for data and input the look of macOS 26. The content stays readable: rows, cells and the text of fields have no glass behind them. Glass is where macOS 26 puts it: the class `sidebar` is a pane of glass that floats inside the window (a margin of 8, corners of 18), a search field in a `toolbar` is a capsule of glass, and the knob of a `slider` or a `toggle` becomes a lens of glass while the user holds it. The rest is rounder than Harbor: a selected `tree-row` is a capsule inside the view (in a sidebar a neutral one), the twirls are chevrons, the `select` has a neutral up-down chevron and no accent cap, fields have corners of 6, check boxes and radio buttons are 16 points, the switch is wider with a knob that is a capsule, the slider's knob is a capsule of 24 x 16 on a track of 6, and the dock's tab bars have a raised tab. The data grid has rows of 24, stripes, no lines between cells and a selection with round corners (`--rf-grid-selection-radius`). The scroll bars are thin capsules (7, 11 under the pointer). The fill of the sidebar is `--rf-sidebar-liquid`, its selection `--rf-sidebar-selection`; the held knobs are `--rf-knob-liquid`.

**Liquid Glass: how clear the glass is.** As in iOS 26 (Settings, Liquid Glass), the user can choose how liquid the glass is. The variable `--rf-glass-clarity` goes from 0 to 1, with the three levels of iOS 26 on it: 1 is More Clear (thin fills and tints, almost no blur on the bars, strong color, a bright rim, the lens bends the most), 0.7 (the default) is Default (a light tint: white-ish in light, dark gray in dark), 0 is More Tinted (deep frost and thick fills, nearly white or charcoal, the lens still faint), so text reads best. Every glass part of the skin gets its fills, tint, blur, saturation, highlight and refraction from this one number, and a change moves in a short transition. The bars, tab strips, segmented controls and search fields of a tool bar are capsules with a wide rim that bends what is behind them like a rod of glass (`glass-profile: circle`), sharp and with almost no blur at the default level; menus, dialogs and sidebars keep their frost (they carry text) and bend only a thin band at the edge. The tint never gets much thinner than at 0.7 (0.8 of it), and it adapts to the backdrop, so text stays readable over a busy page. The showcase demo "Liquid Glass next to iOS" (`effects/glass-reference`) shows a tab bar and a search field at the three levels, light and dark. The chosen segment of a segmented control and the chosen tab of a tab strip sit on a capsule with a fill of its own, as in macOS 26: dark gray (dark) or white (light) with a hairline edge. It is thicker in less clear glass, never thinner than a floor (`--rf-glass-pick-floor`), so its text reads over a white, black or colored page. Set it with `skin::set_setting(&mut ui, Setting::GlassClarity, 0.3)` (C: `rfSetSkinSetting`), which sets the variable on the root. For one part of the window, set the variable on a node that has the class `dark` or `light` (`ui.set_css_var(node, "--rf-glass-clarity", Some("1"))`). The showcase has a Glass control (Clear, Tinted and a slider) in its header when the skin is Liquid Glass. A pressed part of glass lights up a little under the finger: `--rf-glass-touch` (0.3) is its `glass-glow`, faint as on iOS.

**Liquid Glass: Regular and Clear.** As in iOS 26 and macOS 26, the glass has two variants, and a UI uses one of them: Apple says they should never be mixed. `--rf-glass-variant` on the root says which: `regular` (the default) or `clear`. Set it with `skin::set_setting(&mut ui, Setting::GlassVariant, 1.0)` (1 is Clear, 0 Regular; C: `rfSetSkinSetting` with `RF_SKIN_SETTING_GLASS_VARIANT`).

- **Regular** adapts to what is behind it. The small parts (`segmented`, `tab-strip`, `toolbar`, the search field of a tool bar, the small buttons of toasts) have `glass-tint: auto`: they turn light or dark with their backdrop, and their text, symbols and chosen capsule follow (`:glass-dark`). In the first frame renderfi guesses the backdrop from what is drawn behind the part; the measured numbers follow a frame or two later. Shadows follow the backdrop (`glass-shadow: auto`). The clarity works as above.
- **Clear** does not adapt. It is as clear as the clearest Regular glass, with a thin tint and a shadow as written, and it has a dimming layer: the fill of each glass part is `--rf-glass-dim` (`#0000007a`), and the text and symbols on it are white in both schemes. It is for glass over photos and video. The clarity does not change it.

The skin reads the variant on the root only (`--rf-glass-is-clear` inherits from there), so a node below that sets `--rf-glass-variant` changes nothing: the two cannot mix.

### Liquid Glass in motion

Apple says that "both the visuals and motion of Liquid Glass were designed as one". This is what iOS 26 does when the glass is used, from Apple's own words and from people who measured or rebuilt it, and how the Liquid Glass skin does it.

**What Apple's glass does.**

| when | what iOS 26 does | source |
|---|---|---|
| a touch on glass | the glass "illuminates from within ... starting right under your fingertips, the glow spreads throughout the element and onto any Liquid Glass elements nearby"; it responds "by instantly flexing and energizing with light". Interactive glass "reacts to user interaction by scaling, bouncing, and shimmering" | WWDC25 "Meet Liquid Glass" (219); "Build a SwiftUI app with the new design" (323) |
| a tab is chosen | the chosen tab has a colored symbol and a capsule of glass under it; the capsule moves to the new tab. Rebuilds of the bar move it on a spring (damping about 0.77) and stretch it in the direction it goes, a "squash and stretch" with the speed, then let it settle | MacStories iOS 26 review; Apple forums (the "selected capsule" of `UITabBar`); the Flutter packages `liquid_glass_floating_tab_bar`, `liquid_glass_bottom_navbar_plus` |
| a press held on the tab bar | the capsule turns into a "selection bubble": a lens of glass with the "familiar lensing and chromatic aberration effects"; the finger slides it along the bar and one sees what is "inside" the bubble. Rebuilds: it follows the finger, is about 1.18 times wider while held, sticks out a little above and below the bar, the symbol under it grows about 1.12 times, and on release it springs to the nearest tab | MacStories iOS 26 review; `liquid_glass_floating_tab_bar` |
| the page scrolls down | "the tab bar on iPhone floats above the content, and can be configured to minimize on scroll" (`tabBarMinimizeBehavior(.onScrollDown)`): only the chosen tab stays, as a small round button; "the tab bar re-expands when scrolling in the opposite direction", or at the top of the page, or with a tap on the chosen tab | WWDC25 session 323; Apple newsroom; MacStories |
| glass comes and goes | "Instead of fading, Liquid Glass objects materialize in and out by gradually modulating the light bending and lensing" | WWDC25 session 219 |
| between states | "Liquid Glass dynamically morphs between the controls in each context"; a menu "simply pops open"; the glass has "an inherent gel-like flexibility" and moves "like a lightweight liquid" | WWDC25 session 219 |
| content under the bar | the bar adapts to what is behind it, and content moves under it, so the bend at its rim changes as the page moves | WWDC25 session 219 |

Apple gives no times or spring numbers; "instantly" is the only word about time. The numbers below are renderfi's, tuned to look like the screen recordings and to the rebuilds' springs.

**What the skin does** (rf-widgets gives the classes, the skin's CSS gives the motion; another skin can do the same with its own numbers):

- **The lens.** The capsule of the chosen segment (`segmented-thumb`) and tab (`tab-indicator`) is placed by its `left` and `right`, so each edge moves on its own. After a move the widget gives it the class `forward` (it went right) or `backward` (left). The skin moves the edge in front on a faster spring (0.3 s, damping 0.72) than the edge behind (0.45 s, 0.8): the capsule stretches toward the new tab, a little past it, and settles like a drop. The springs are `linear()` curves: `--rf-spring-lead`, `--rf-spring-trail`.
- **A press lifts it.** A press on the control gives the capsule the class `lifted` and moves it to the pressed item. The skin makes it grow (`--rf-lens-lift`, 1.12 wide and 1.3 high, on a bouncy spring), puts it in front of the tabs (`z-index`) and turns it into clear glass by `glass-presence` (0 at rest): it bends and magnifies what is under it, with a color fringe at the rim. The item under it has the class `lensed` and grows by `--rf-lens-magnify` (1.12).
- **A drag moves it.** A drag along the control (a pan along x, with a mouse or a finger) keeps the capsule under the pointer (class `dragging`): its middle follows the pointer, a little past the first and last item, and its width blends between the items' widths. The release chooses the item under it (the control sends `on-change`) and the capsule springs there. A control whose items do not fit scrolls instead.
- **Buttons of glass** grow on a press (a tool bar's buttons by 1.12, the buttons of alerts by 1.04) on the bouncy spring and glow from under the finger, as before.
- **The bar gets small.** `tabs` with the class `minimize` inside a scroll container with `container-type: scroll-state` fold their other tabs away and shrink while the page scrolls down, and come back when it scrolls up: a [scroll-state container query](css.md#container), `@container scroll-state(scrolled: bottom)`.
- **Reduced motion.** No stretch, no lift, no bounce: short eases.

The showcase demo "Liquid Glass" (`effects/liquid-glass`) has a phone made of the real widgets (`tabs` with icons, a `toolbar` with a `search-field`) to try all of it.

Tooltips stay solid in every skin. With `@media (prefers-reduced-transparency: reduce)` (the system's Reduce Transparency, see [@media](css.md#media)) the glass parts of the built-in skins are opaque, whatever the clarity, except in Liquid Glass: there the glass is frostier, as in iOS 26 (as tinted as at clarity 0, a deeper blur, no refraction and no color fringe), in Regular and in Clear. With `@media (prefers-contrast: more)` they are opaque too, except in Liquid Glass: there the glass stays, at a third of the clarity the app set. In a window that does not have the focus (`@media (window-focus: inactive)`) the glass of Liquid Glass recedes, as in macOS 26: its light is half as bright and its fills are thicker, in 250ms.

**The system's accent color.** `ui.set_system_accent(Some(0xFFFF2D55))` sets three variables on the root (a stylesheet called `system-accent`): `--rf-system-accent`, `--rf-system-accent-on-dark` (a lighter shade for dark backgrounds) and `--rf-system-accent-on-light` (a darker shade). rf-app's `AppWindow` does it with the accent of `Platform::appearance` when the window opens. `Harbor` takes its `--rf-accent` from `--rf-system-accent`; `Slate` takes the two shades, as Windows shows its accent. Without them both use the blue of their system. The other skins keep their own accent.

**Less motion.** The knob of the switch slides in every skin; in `Harbor`, `Slate` and `Tokyo` the track fades to the accent too. With `ui.set_reduced_motion(true)` (rf-app sets it from the system) it flips at once: the default look has a `@media (prefers-reduced-motion: reduce)` rule for the knob and the track that wins over the skins' rules.

The gallery shows every widget in every skin: `cargo run --release -p skins` (a window), or `cargo run --release -p rf-widgets --example skins` (PNGs in `out/`).

## Use a skin

```rust
// from: crates/renderfi/examples/guide_skins.rs#use-skin
const SETTINGS: &str = r##"
<box id="page">
  <style> #page { flex-direction: column; gap: 10; padding: 16; background-color: var(--rf-bg, #1d1f23) } </style>
  <box style="flex-direction: row; gap: 8; align-items: center">
    <button id="apply" class="primary" on-click="apply"><text>Apply</text></button>
    <button on-click="cancel"><text>Cancel</text></button>
    <select id="quality" value="high" style="width: 110">
      <option value="low">Low</option><option value="high">High</option>
    </select>
  </box>
  <checkbox id="shadows" checked>Shadows</checkbox>
  <toggle id="snap">Snap to grid</toggle>
  <slider id="strength" min="0" max="1" value="0.4" style="width: 220"/>
  <input id="name" text="Lamp" style="width: 220"/>
</box>"##;

/// A page that uses a skin. `skin::set` loads the default look and the
/// skin on top of it. Call it before the app adds its own stylesheets, so
/// the app's rules win over the skin.
pub fn settings_page() -> Harness {
    let mut ui = Ui::new();
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).expect("widget types");
    skin::set(&mut ui, Skin::Harbor).expect("the skin parses");
    let mut h = Harness::new(ui, SETTINGS, (360.0, 200.0));
    // every skin has a light and a dark side: a class on the root node
    skin::set_scheme(&mut h.ui, Scheme::Light);
    h.frame();
    h
}

/// Another skin at run time: only a stylesheet changes, the nodes stay.
pub fn built_in_skins(h: &mut Harness) {
    let apply = h.ui.find("apply").unwrap();
    let radius = |ui: &Ui| ui.layout(apply).unwrap().style.paint.border_radius;
    assert_eq!(radius(&h.ui), 5.0); // Harbor: the push buttons of macOS
    h.png("skin-harbor");

    skin::set(&mut h.ui, Skin::Mono).unwrap();
    skin::set_scheme(&mut h.ui, Scheme::Dark);
    h.frame();
    assert_eq!(radius(&h.ui), 0.0); // Mono: square corners
    h.png("skin-mono");

    // the skin made for the system the app runs on (apps opt in)
    let picked = h.widgets.use_platform_skin(&mut h.ui);
    assert_eq!(picked, Skin::platform());
    h.frame();
    h.no_problems("the platform skin");
}
```

| call | what it does |
|---|---|
| `skin::set(&mut ui, Skin::Harbor)` | use a built-in skin. Loads the default look too if it is not loaded yet |
| `skin::set_css(&mut ui, css)` | use a skin given as CSS text. A bad sheet changes nothing and returns the problems |
| `skin::set_file(&mut ui, "skins/mine.css")` | use a skin from an [asset file](assets.md). With an asset folder the file reloads when it changes, so you can edit a skin while the app runs |
| `skin::set_scheme(&mut ui, Scheme::Light)` | show the light or the dark side: the class `light` or `dark` on the root node. Call it again after `set_root` |
| `skin::set_setting(&mut ui, Setting::GlassClarity, 0.3)` | change a setting of the skin: its CSS variable on the root (`Setting::variable`), kept in the setting's range. `GlassClarity` is how clear the glass of `LiquidGlass` is (`--rf-glass-clarity`, 0 tinted to 1 clear, 0.7 by default). `GlassVariant` is its variant (`--rf-glass-variant`: 0 `regular`, 1 `clear`). A skin without the setting ignores it. Call it again after `set_root`. C: `rfSetSkinSetting` |
| `widgets.use_platform_skin(&mut ui)` | the skin made for the running system: `Harbor` on macOS and iOS, `Slate` on Windows, else the default look. Returns the skin. Apps opt in with this call |
| `Skin::platform()`, `Skin::ALL`, `skin.name()`, `skin.css()` | the same choice without a `Ui`, the list, the short names (`default`, `harbor`, `mono`, `slate`, `tokyo`, `liquid-glass`) and the CSS text (all sheets of the skin as one text) |
| `skin.sheets()` | the sheets of the skin in cascade order, each with its file name. One for most skins; a skin that builds on another has that skin's sheet first (`LiquidGlass`: `harbor.css`, then `liquid-glass.css`). `skin::set` loads the first as the sheet `widgets-skin` and the second as `widgets-skin-more` |

**The order of the sheets.** A skin is made of three named stylesheets, in this order: `widgets` (the default look), `widgets-code` (the code editor's colors for both sides, from `rf_syntax`), `widgets-skin` (the skin). Sheets apply in the order they were first added. So call `skin::set` before you add the app's own sheets: then the app's rules win over the skin, and a later `skin::set` keeps the place.

**Dark and light.** A skin sets its variables for the dark side on `:root, .dark` and for the light side on `.light`. The class also works on any other node: the nodes below it get that side, so one window can show both.

The CSS property `color-scheme` does not choose the side of a skin: it picks the side of `light-dark()` (see [light-dark() and color-scheme](css.md#light-dark-and-color-scheme)). To keep the skin and your own colors in step, set the class with `skin::set_scheme` and write your colors with `light-dark()` under a `color-scheme` that follows the app (the default).

**The accent color.** The filled parts of the checkbox, toggle, radio, slider and progress use `-rf-accent(var(--rf-accent))`: the node's `accent-color` (inherited), or the skin's `--rf-accent` while it is `auto`. In a skin of your own, write the filled parts the same way, so `accent-color` works with it (see [accent-color and appearance](css.md#accent-color-and-appearance)). When `--rf-accent` is not a color (an app sets `--rf-accent: 0 156 171`), `-rf-accent()` gives the default accent `#4a8cff`, with no warning, so the controls keep their look.

**Fonts.** `Harbor`, `Mono` and `Slate` name font families with fallbacks. `Harbor` names the system font of macOS (the file `SFNS.ttf` names it `.SF NS` or `System Font`), then `"SF Pro Text"`, `"Helvetica Neue"`; `Slate` names `"Segoe UI Variable"`, `"Segoe UI"`. The names apply when the app calls `ui.enable_system_fonts()` and the system has one of them. Without that, the built-in fonts are used and the app looks the same on every machine.

## The names of the theme variables

Every CSS variable that renderfi and its widgets read or set starts with `--rf-`: `--rf-accent`, `--rf-bg`, `--rf-code-keyword`, `--rf-scrollbar-size`, `--rf-press-x`. Web pages use short names such as `--accent`, `--bg`, `--text` or `--radius` for their own tokens, often in another form (`--accent: 0 156 171` for `rgb(var(--accent))`). With the prefix, those never reach a widget: the page's checkbox keeps its look, as a browser's does, and nothing warns.

To theme the widgets, set the `--rf-*` variables (`:root { --rf-accent: #e0347c }`), or `accent-color` for the filled parts of the checkbox, radio, toggle, slider and progress. A ported page can map its own tokens: `:root { --rf-accent: rgb(var(--accent)) }`.

**Migration.** Before gap 562 the names had no prefix. Each old name below is now the same name with `rf-` after the two dashes (`--accent` is `--rf-accent`, `--term-ansi-3` is `--rf-term-ansi-3`):

| group | old names |
|---|---|
| code | `--code-added`, `--code-attribute`, `--code-bg`, `--code-bracket`, `--code-breakpoint`, `--code-caret`, `--code-change-width`, `--code-comment`, `--code-constant`, `--code-current-line`, `--code-current-stop`, `--code-deleted`, `--code-emphasis`, `--code-error`, `--code-escape`, `--code-fg`, `--code-fold`, `--code-fold-width`, `--code-folded`, `--code-function`, `--code-gutter`, `--code-heading`, `--code-hint`, `--code-icon-fold-closed`, `--code-icon-fold-open`, `--code-indent-guide`, `--code-info`, `--code-invalid`, `--code-keyword`, `--code-line-number`, `--code-line-number-active`, `--code-link`, `--code-macro`, `--code-marker-width`, `--code-match`, `--code-match-current`, `--code-minimap`, `--code-minimap-slider`, `--code-modified`, `--code-number`, `--code-operator`, `--code-popup`, `--code-popup-border`, `--code-popup-fg`, `--code-popup-hover`, `--code-popup-radius`, `--code-popup-selected`, `--code-property`, `--code-punctuation`, `--code-scrollbar`, `--code-scrollbar-active-color`, `--code-scrollbar-color`, `--code-scrollbar-hover-color`, `--code-scrollbar-hover-size`, `--code-scrollbar-radius`, `--code-scrollbar-size`, `--code-scrollbar-track-color`, `--code-selection`, `--code-selection-other`, `--code-string`, `--code-tag`, `--code-type`, `--code-variable`, `--code-warning`, `--code-word` |
| grid | `--grid-accent`, `--grid-accent-fg`, `--grid-bg`, `--grid-cell-line`, `--grid-cell-padding`, `--grid-check-radius`, `--grid-check-size`, `--grid-fg`, `--grid-header-bg`, `--grid-header-fg`, `--grid-header-font-weight`, `--grid-header-height`, `--grid-icon-check`, `--grid-icon-group-closed`, `--grid-icon-group-open`, `--grid-icon-sort-asc`, `--grid-icon-sort-desc`, `--grid-line`, `--grid-muted`, `--grid-row-height`, `--grid-scrollbar-active-color`, `--grid-scrollbar-color`, `--grid-scrollbar-hover-color`, `--grid-scrollbar-hover-size`, `--grid-scrollbar-radius`, `--grid-scrollbar-size`, `--grid-scrollbar-thumb`, `--grid-scrollbar-thumb-active`, `--grid-scrollbar-track-color`, `--grid-selection`, `--grid-selection-inactive`, `--grid-stripe` |
| graph | `--graph-bg`, `--graph-control-active`, `--graph-control-bg`, `--graph-control-fg`, `--graph-control-hover`, `--graph-control-line`, `--graph-control-radius`, `--graph-control-shadow`, `--graph-grid`, `--graph-header`, `--graph-label-size`, `--graph-lod`, `--graph-node`, `--graph-node-line`, `--graph-node-radius`, `--graph-panel`, `--graph-port`, `--graph-port-border`, `--graph-select`, `--graph-shadow`, `--graph-text`, `--graph-title`, `--graph-title-size`, `--graph-wire`, `--graph-wire-width` |
| term | `--term-ansi-0` to `--term-ansi-15`, `--term-bg`, `--term-cursor`, `--term-cursor-style`, `--term-cursor-text`, `--term-fg`, `--term-font-family`, `--term-font-size`, `--term-scrollbar`, `--term-scrollbar-width`, `--term-selection-bg`, `--term-selection-fg` |
| chart | `--chart-1`, `--chart-2`, `--chart-3`, `--chart-4`, `--chart-5`, `--chart-6`, `--chart-7`, `--chart-8`, `--chart-axis`, `--chart-bg`, `--chart-grid`, `--chart-muted`, `--chart-text`, `--chart-tooltip` |
| md | `--md-accent`, `--md-accent-fg`, `--md-code-bg`, `--md-code-fg`, `--md-em`, `--md-fg`, `--md-heading`, `--md-line`, `--md-link`, `--md-muted`, `--md-quote`, `--md-table-head`, `--md-table-odd` |
| carousel | `--carousel-arrow`, `--carousel-arrow-fg`, `--carousel-arrow-hover`, `--carousel-dot-active-color`, `--carousel-dot-color`, `--carousel-dot-gap`, `--carousel-dot-size`, `--carousel-dots`, `--carousel-effect`, `--carousel-indicator` |
| tree | `--tree-active`, `--tree-expand-easing`, `--tree-expand-time`, `--tree-guide`, `--tree-guide-offset`, `--tree-guide-width`, `--tree-hover`, `--tree-icon`, `--tree-match`, `--tree-odd` |
| scrollbar | `--scrollbar-active-color`, `--scrollbar-color`, `--scrollbar-hover-color`, `--scrollbar-hover-size`, `--scrollbar-radius`, `--scrollbar-size`, `--scrollbar-thin-size`, `--scrollbar-track-color` |
| slider | `--slider-halo`, `--slider-halo-active`, `--slider-thumb`, `--slider-thumb-hover`, `--slider-thumb-shadow`, `--slider-track` |
| tooltip | `--tooltip`, `--tooltip-delay`, `--tooltip-fg`, `--tooltip-gap`, `--tooltip-line`, `--tooltip-shadow` |
| drawer | `--drawer-close-time`, `--drawer-fling-speed`, `--drawer-push`, `--drawer-shadow`, `--drawer-time` |
| menu | `--menu`, `--menu-edge`, `--menu-filter`, `--menu-line`, `--menu-separator`, `--menu-sheen` |
| popup | `--popup`, `--popup-gap`, `--popup-line`, `--popup-shadow` |
| button | `--button`, `--button-edge`, `--button-fg`, `--button-hover`, `--button-line`, `--button-press` |
| accent | `--accent`, `--accent-2`, `--accent-3`, `--accent-fg`, `--accent-hover`, `--accent-press`, `--accent-top` |
| system-accent | `--system-accent`, `--system-accent-on-dark`, `--system-accent-on-light` |
| sheet | `--sheet`, `--sheet-edge`, `--sheet-filter` |
| glass | `--glass`, `--glass-edge`, `--glass-filter` |
| toast | `--toast-close-time`, `--toast-glass`, `--toast-shadow` |
| dialog | `--dialog-close-time`, `--dialog-shadow` |
| edge | `--edge`, `--edge-dash`, `--edge-dash-offset`, `--edge-marker-end`, `--edge-marker-start`, `--edge-width` |
| seg | `--seg-edge`, `--seg-thumb`, `--seg-track` |
| selection | `--selection`, `--selection-fg` |
| tab | `--tab-hover`, `--tab-indicator` |
| minimap | `--minimap-node`, `--minimap-view` |
| knob | `--knob`, `--knob-edge` |
| field | `--field`, `--field-edge`, `--field-line` |
| control | `--control`, `--control-edge`, `--control-line` |
| math | `--math-font`, `--math-style` |
| other | `--backdrop`, `--bg`, `--border`, `--chosen`, `--chosen-fg`, `--color-cursor`, `--color-cursor-shadow`, `--danger`, `--default-edge`, `--dim`, `--dock-ghost-offset`, `--fg`, `--focus-ring`, `--focus-ring-width`, `--glow`, `--header`, `--hover`, `--icon-size`, `--line`, `--muted`, `--ok`, `--panel`, `--press-x`, `--press-y`, `--pressed`, `--profiler-gpu`, `--progress-track`, `--radius`, `--select-height`, `--shadow`, `--sidebar`, `--sidebar-clear`, `--strong`, `--surface`, `--switch-off`, `--text`, `--titlebar`, `--track`, `--warn` |

The value of a variable is checked where it is used. A value that `var()` gives and that the property cannot hold (a triple where a color goes) is invalid at computed-value time: the property is unset (inherited or its initial value), as in browsers, with no warning. The log has a line at the debug level (source `css`), which the inspector's console shows.

## What a skin can change

Everything a widget shows is one of these four things.

| what | how a skin changes it |
|---|---|
| a **part** (a node the widget makes: a thumb, a track, a label) | normal CSS on the part's name: every [property](css.md#properties) works on every part |
| an **icon** (a check mark, an arrow, a close cross) | the `icon` property on the icon's part |
| a **metric** the widget's code reads (a row height, a delay, a gap) | a CSS property of the widget, or a CSS variable |
| the paint of a **native widget** (data grid, code editor) | CSS variables on the widget, and its CSS font and `color` |

The parts of every widget, with their states, icons and metrics, are listed in [Styling each widget](widgets.md#styling-each-widget).

### Parts and states

A part is a node with its own type name (`slider-thumb`) or a class (`.check-mark`). The names are a public interface: they do not change. Use them like any selector. `widget::part(name)` reaches the same nodes: `slider::part(thumb)`, `checkbox::part(mark)`. A `::part()` rule wins over the other rules for that node, so use it when your skin must win. The naming rule is in [Styling each widget](widgets.md#styling-each-widget). The names work from any sheet, also from the page: there is no wall around the parts, as there is around a browser's form controls. So a page rule such as `body * { padding: 0 }` reaches them too. The part report (`Ui::set_part_reach_report`) lists such page rules: see [Page rules and widget parts](porting-from-the-web.md#page-rules-and-widget-parts).

```css
slider-track { height: 4; border-radius: 2; background-color: var(--rf-line, #3a3d44) }
slider-thumb { width: 18; border-radius: 9; box-shadow: 0 1px 2px rgba(0, 0, 0, 0.3) }
slider:focus-visible slider-thumb { box-shadow: 0 0 0 3px #3a95ff80 }
checkbox:checked check-box { background-color: var(--rf-accent, #4a8cff) }
tree-row.selected { background-color: var(--rf-selection, #4a8cff55) }
select::part(arrow) { width: 16; height: 16; border-radius: 4; background-color: var(--rf-accent, #4a8cff) }
checkbox:checked::part(box) { border-color: var(--rf-accent, #4a8cff) }
```

States are pseudo-classes of the widget, or classes and attributes the widget sets:

| state | selector | on |
|---|---|---|
| pointer over it, button down on it | `:hover`, `:active` | every widget and part |
| has the keyboard focus | `:focus` | every widget that takes keys. A `date-picker`, `time-picker`, `combo-box` or `number-field` has it while its inner field takes the keys; the inner part (`date-input`, `combo-input`, `number-editor`, `time-segment`) has no `:focus`, as in a browser |
| has the focus, and the user should see it: the focus came from the keyboard, or from code after a key press, or the node takes text | `:focus-visible` | the same. Use it for focus rings. A click on a button then shows none |
| on | `:checked` | `checkbox`, `toggle`, `radio`, `segment`, `password-toggle`, a toolbar `button` with a `group` |
| cannot be used | `:disabled` | every widget |
| wrong value | `:invalid`, `:user-invalid` | fields and widgets inside a [form](app-kit.md#form-validation) |
| its popup is open | `.open` | `select`, `menu`, `combo-box`, `date-picker`, `color-picker`, `toolbar-overflow`, `crumb-more`; `dialog.open` |
| shut | `.closed` | `accordion-section`, `prop-body`, a `prop-category` or group row |
| the chosen one | `.active`, `.selected`, `.current`, `.highlight` | `tab-button.active`, `dock-tab.active`, `tree-row.selected` and `.active`, `calendar-day.selected`, `crumb.current`, `popup-item.highlight` |
| being typed in | `.editing`, `.focused` | `number-field.editing`; `search-field.focused`, `password-field.focused` (the focus is in the field inside); `time-segment.focused` (the segment that takes the keys) |
| direction | `[orientation=vertical]`, `.vertical` | `toolbar` |
| sort order | `[order=asc]`, `[order=desc]` | `tree-column` |
| right to left | `[dir=rtl]` | above the widget (see [right to left](css.md#right-to-left)) |

### Icons

Every icon of a widget is an `svg` node. The widget sets its built-in picture as `src`. The CSS property `icon` shows another picture in its place. It works on an `svg` node of your own markup too, so an app's own marks (the arrow of an accordion, say: see the showcase's `transitions/accordion` demo) can be skinned the same way:

| `icon` value | meaning |
|---|---|
| `'<svg viewBox="0 0 16 16">...</svg>'` | inline SVG, in single quotes. `currentColor` is the part's CSS `color` |
| `my-check` | a name registered with `ui.add_svg("my-check", source)` |
| `url(icons/check.svg)` | an [asset file](assets.md) |
| `none` | the built-in picture again |

```css
.check-mark { icon: '<svg viewBox="0 0 14 14" fill="none" stroke="currentColor" stroke-width="2"><path d="M3.5 7.5 L6 10 L10.5 4.5"/></svg>' }
tree-twirl { icon: '<svg viewBox="0 0 14 14"><path d="M5 3.5 L10 7 L5 10.5 Z" fill="currentColor"/></svg>' }
tree-row.open tree-twirl { icon: '<svg viewBox="0 0 14 14"><path d="M3.5 5 L10.5 5 L7 10 Z" fill="currentColor"/></svg>' }
password-toggle:checked > svg { icon: none }
```

A state can change the icon, as `tree-row.open` does above. Its color is `color`. The icon parts are in the table of [Styling each widget](widgets.md#styling-each-widget).

**Icon slots.** Every icon of a widget sits in a slot: a square box with the side `--rf-icon-size`. The default is `1em`, the font size where the icon is. The picture is fitted into the slot and centered, whatever its own size, so an icon never makes a control larger and is never cut. A 2000 x 2000 SVG under a built-in icon name, or as an app's own icon in a button, shows as large as the slot.

- Set `--rf-icon-size` on `:root` for all icons, or on one widget or part: `select { --rf-icon-size: 12 }`.
- A few parts set their own size, because their icons are larger than their text: `toolbar > button` and `tree-row` (16) and `toast` (18). A value on `:root` does not reach below them: set it on them.
- An app's own `svg` in a `button`, a `menu-item`, a `segment`, a `crumb` or a `tab-button` is a slot too. An svg with a `width` or a `height` of its own (size hints, as in HTML) keeps that size, as in a browser, alone or beside text. A rule of the page wins over both.
- The painted widgets use the same size for their icons when `--rf-icon-size` is a number of pixels: the sort and group arrows of the data grid and the fold arrows of the code editor (12 when it is not set).
- The parts of a field never lie on each other. The icons and buttons of a field keep their size, and the text part gets narrower (`min-width: 0`) and ends with an ellipsis. The arrows of a `number-field` have their own room at the ends; they show on hover and hide while one types.

```css
:root { --rf-icon-size: 14 }
toolbar > button { --rf-icon-size: 20 }
```

### Metrics

Sizes of parts are CSS: `width`, `height`, `padding`, `gap`, `margin`. The widgets place moving parts in percent, so a larger thumb or a taller track needs no code.

```css
slider { height: 22 }
slider-thumb { width: 22 }
slider-rail { right: 22 }
toggle-track { width: 38; height: 18 }
toggle:checked toggle-knob { left: 23 }
tree-view { row-height: 26; indent: 20 }
time-ruler { label-room: 80 }
```

- The thumb of a slider moves inside `slider-rail`. Give the rail the thumb's width as `right`.
- The built-in skins give a `button` a `min-height` (24 in the default skin) and `height: fit-content`, not a fixed height: a label that wraps makes the button taller, as a browser's button grows with its text, and its lines never run out of it. `fit-content` keeps the button from stretching to the height of its row. For a button lower than the skin's, set `min-height` too: `.small { height: 20; min-height: 20 }`.
- The knob of a toggle is moved by the stylesheet: set `left` for the checked state.
- `row-height` and `indent` of a `tree-view`, and `label-room` and `tick-room` of a `time-ruler`, are properties of the widget. A stylesheet can set them. An attribute on the node wins over the skin.

What the widgets' code needs to know is a CSS variable. The code reads it when something happens (a popup opens, a dialog closes), not every frame. Set them on `:root`, or on one widget.

| variable | default | meaning |
|---|---|---|
| `--rf-tooltip-delay` | `0.5s` | how long the pointer rests before a tooltip shows |
| `--rf-tooltip-gap` | `18` | distance of a tooltip from the pointer |
| `--rf-popup-gap` | `6` | distance of a popup placed at the side of its owner |
| `--rf-dialog-close-time` | `120ms` | how long the closing animation of a dialog runs. Set it together with the animation of `dialog.closing` |
| `--rf-toast-close-time` | `160ms` | the same for `toast.closing` |
| `--rf-toast-placement` | `bottom-right` | where the toasts show when the toaster has no `placement`: `top-left`, `top-center`, `top-right`, `bottom-left`, `bottom-center`, `bottom-right`. `Harbor` sets `top-right`. A media query can change it (see [Toasts](widgets.md#toasts)) |
| `--rf-toast-spring-stiffness`, `--rf-toast-spring-damping` | `260`, `33` | the spring that moves toasts and piles to new places (a toast comes or goes, a pile opens or closes) |
| `--rf-toast-move-time`, `--rf-toast-move-easing` | `300ms`, `cubic-bezier(0.2, 0.9, 0.3, 1)` | how the cards behind a pile grow into the list and shrink back |
| `--rf-toast-fling-speed` | `500` | a swipe faster than this (px/s) closes a toast however far it moved |
| `--rf-dock-ghost-offset` | `12` | distance of a dragged dock tab from the pointer |
| `--rf-tree-expand-time`, `--rf-tree-expand-easing` | `150ms`, `ease-out` | the slide of a tree-view item that opens or closes. `0`: no slide |
| `--rf-tree-guide`, `--rf-tree-guide-width`, `--rf-tree-guide-offset` | `#ffffff1c`, `1`, `7` | the indentation lines of a tree-view with `guides="true"` (`tree-guide` parts): color, width, and where the first one is (under the middle of the parent's twirl) |
| `--rf-tree-match` | `--rf-accent` | the part of a tree-view label that matches the filter (`tree-match`) |
| `--rf-scrollbar-color`, `--rf-scrollbar-size`, `--rf-scrollbar-radius` | `#ffffff66`, `5`, half the thickness | the thumb of every scroll container's bars (`overflow: scroll`) at rest. Size 0 hides the bars |
| `--rf-scrollbar-hover-size` | the size + 3 | the thickness of the thumb and the track while the pointer is over the bar or holds it |
| `--rf-scrollbar-hover-color`, `--rf-scrollbar-active-color` | the color, stronger | the thumb under the pointer, and the thumb while it is held |
| `--rf-scrollbar-track-color` | the color, faint | the track while the pointer is over the bar (`transparent`: no track) |

Times are `120ms` or `0.12s`. Lengths are pixels (`12` or `12px`).

### Scroll bars

A scroll bar is not a node: the engine draws it on top of its scroll container, and native widgets draw theirs the same way. So it has no `::part()` name and no `:hover` rule. Its parts and states are variables instead, one per part and state:

| part | at rest | pointer over the bar | held |
|---|---|---|---|
| thumb | `--rf-scrollbar-color`, `--rf-scrollbar-size` | `--rf-scrollbar-hover-color`, `--rf-scrollbar-hover-size` | `--rf-scrollbar-active-color`, `--rf-scrollbar-hover-size` |
| track | not drawn | `--rf-scrollbar-track-color`, `--rf-scrollbar-hover-size` | the same |

`--rf-scrollbar-radius` rounds both. Set them on `:root` for every bar, or on one container. The data grid and the code editor read the same names with their prefix (`--rf-grid-scrollbar-hover-size`, `--rf-code-scrollbar-active-color`). How the bars work for the user is in [scrolling](scrolling.md#scroll-bars).

```css
:root { --rf-scrollbar-size: 4; --rf-scrollbar-hover-size: 10; --rf-scrollbar-color: #ffffff40;
        --rf-scrollbar-hover-color: #ffffff80; --rf-scrollbar-active-color: #4a8cff; --rf-scrollbar-track-color: #ffffff14 }
.log { --rf-scrollbar-size: 0 } /* no bar here: the wheel and the keys still scroll */
```

The shadows and a few colors of the default look are variables too, so a skin can set them without a new rule: `--rf-popup-shadow`, `--rf-dialog-shadow`, `--rf-toast-shadow`, `--rf-tooltip-shadow`, `--rf-slider-thumb-shadow`, `--rf-slider-halo`, `--rf-slider-halo-active`, `--rf-slider-thumb-hover`, `--rf-color-cursor`, `--rf-color-cursor-shadow`. The theme variables are listed in [themes](themes-and-languages.md#themes).

### Native widgets

The data grid and the code editor paint in code. A skin reaches them in two ways:

- **CSS on the node**: `font-family`, `font-size`, `font-weight`, `font-style`, `letter-spacing` and `color` are the font and the text color of the widget. `background-color`, `border-*`, `border-radius` and `box-shadow` are its box.
- **CSS variables** for everything inside. The widget parses them once when they change, not at every paint.

```css
data-grid { font-size: 12; --rf-grid-row-height: 22; --rf-grid-header-bg: #ffffff; --rf-grid-cell-line: transparent; --rf-grid-stripe: #00000009 }
node-graph { --rf-graph-node-radius: 0; --rf-graph-wire-width: 1; --rf-graph-node-line: #141414 }   /* rf-nodegraph: its nodes are boxes, these feed its default look */
code-editor { font-family: mono; font-size: 13; --rf-code-scrollbar-size: 8; --rf-code-popup-radius: 8 }
```

**data-grid**

| variable | default | meaning |
|---|---|---|
| `--rf-grid-bg` | `--rf-field` | background of the cells |
| `--rf-grid-fg` | the CSS `color` | text of the cells |
| `--rf-grid-header-bg`, `--rf-grid-header-fg` | `--rf-header`, the cell text color | the header row, the row numbers, the footer and group rows |
| `--rf-grid-header-font-weight` | `bold` | `bold` or `normal`: the header and footer text |
| `--rf-grid-line`, `--rf-grid-cell-line` | `--rf-line`, the line at 56% | strong lines (around the headers), and the lines between cells. `transparent`: none |
| `--rf-grid-stripe` | a faint light or dark veil | every second row |
| `--rf-grid-muted` | `--rf-muted` | row numbers, group counts, empty check boxes |
| `--rf-grid-accent`, `--rf-grid-accent-fg` | `--rf-accent`, `--rf-accent-fg` | the active cell, sort arrows, checked boxes |
| `--rf-grid-selection`, `--rf-grid-selection-inactive` | the accent at 22% and 13% | the selected cells with and without the focus |
| `--rf-grid-selection-radius` | `0` | the corners of a block of selected cells (Liquid Glass rounds them) |
| `--rf-grid-row-height`, `--rf-grid-header-height` | the attributes (24, 28) | an attribute on the node wins |
| `--rf-grid-cell-padding` | `8` | room left and right of a cell's text |
| `--rf-grid-check-size`, `--rf-grid-check-radius` | `14`, `3` | the check box of a yes/no cell |
| `--rf-grid-scrollbar-color`, `--rf-grid-scrollbar-active-color`, `--rf-grid-scrollbar-size`, `--rf-grid-scrollbar-radius` | muted at 50% and 82%, `5`, `3` | the scroll bars: the thumb at rest and held, its thickness and corners. The bars take a band of the size + 5 px at the edges. The other [scroll bar variables](#scroll-bars) work with the `grid-` prefix. The old names `--rf-grid-scrollbar-thumb` and `--rf-grid-scrollbar-thumb-active` still work |
| `--rf-grid-icon-check`, `--rf-grid-icon-sort-asc`, `--rf-grid-icon-sort-desc`, `--rf-grid-icon-group-open`, `--rf-grid-icon-group-closed` | built-in shapes | icons: inline SVG in single quotes, or a registered name |

The editor over a cell is a node with the class `.grid-editor` (an `input`, a `select` or a `color-picker`): style it with rules.

**node-graph** (the crate [rf-nodegraph](node-graph.md))

The nodes of a graph are boxes, so rules style them (`graph-node`, `node-port`, `graph-edge`). The default look of rf-nodegraph reads these variables, so a skin sets the look of every graph in one place:

| variable | default | meaning |
|---|---|---|
| `--rf-graph-bg`, `--rf-graph-grid` | dark gray | the background and its grid marks |
| `--rf-graph-node`, `--rf-graph-header`, `--rf-graph-node-line` | grays | the body of a node, its title bar, its border |
| `--rf-graph-text`, `--rf-graph-title` | the text color | the text in a graph, and the title of a node |
| `--rf-graph-wire`, `--rf-graph-port`, `--rf-graph-wire-width` | grays, `2` | wires and ports |
| `--rf-graph-shadow`, `--rf-graph-node-radius` | black at 31%, `8` | the shadow and the corners of a node |
| `--rf-graph-select`, `--rf-graph-lod`, `--rf-graph-panel` | `--rf-accent`, the wire color, `--rf-surface` | the selection box, a node far away, the panels over the graph |
| `--rf-graph-control-bg`, `--rf-graph-control-fg`, `--rf-graph-control-line` | the node colors | the buttons of `graph-controls`, their icons and the lines between them (also the minimap and the panels) |
| `--rf-graph-control-hover`, `--rf-graph-control-active`, `--rf-graph-control-radius`, `--rf-graph-control-shadow` | light tints, `6`, a soft shadow | a button under the pointer and pressed, the corners and the shadow of the controls |

**code-editor**

The colors are the `--rf-code-*` variables of [the code editor](code-editor.md) (background, gutter, selection, every token kind). A skin adds:

| variable | default | meaning |
|---|---|---|
| `--rf-code-marker-width`, `--rf-code-fold-width`, `--rf-code-change-width` | `14`, `14`, `4` | the columns left of the text: markers, fold arrows, changed lines |
| `--rf-code-scrollbar-size`, `--rf-code-scrollbar-radius` | `6`, `3` | the scroll bars: the thumb's thickness and corners (its color is `--rf-code-scrollbar`). The vertical bar's column, with the marks of find matches and problems, is the size + 6 px wide. The other [scroll bar variables](#scroll-bars) work with the `code-` prefix |
| `--rf-code-popup-radius` | `4` | the corners of the completion list and the other popups |
| `--rf-code-icon-fold-open`, `--rf-code-icon-fold-closed` | built-in arrows | the fold arrows: inline SVG in single quotes, or a registered name |

## Write a skin

Start from a built-in skin (`crates/rf-widgets/skins/*.css`) or from nothing: the default look is always under your skin, so a skin only says what differs.

A skin names node types. Its `input` is the text field type, also on a page of the HTML preset, where a page's own `input` rule also reaches the `date-picker` of an `<input type="date">` (and the other widgets made of an `<input>`). The skin sheets of rf-widgets say so themselves. A skin of your own that is a sheet of another name says so with `ui.set_types_only_stylesheet("my-skin")`.

```rust
// from: crates/renderfi/examples/guide_skins.rs#own-skin
/// A skin is CSS: variables for both sides, rules for the parts, icons and
/// metrics. This one is small; the built-in ones in crates/rf-widgets/skins
/// are complete.
const CANDY: &str = r##"
:root, .dark { --rf-bg: #2b1b2e; --rf-fg: #ffe9f5; --rf-accent: #ff5fa2; --rf-accent-fg: #2b1b2e; --rf-field: #3b2540; --rf-line: #6d4a73;
               --rf-button: #4a2f50; --rf-button-hover: #5b3a62; --rf-muted: #c9a7c4 }
.light { --rf-bg: #fff3f9; --rf-fg: #4a2040; --rf-accent: #e0347c; --rf-accent-fg: #ffffff; --rf-field: #ffffff; --rf-line: #e6bcd3;
         --rf-button: #ffd9ea; --rf-button-hover: #ffc4de; --rf-muted: #8a5a78 }
:root, .dark, .light { color: var(--rf-fg) }

/* parts: plain CSS on the part names */
button { height: 26; padding: 0 14; border-radius: 13; background-color: var(--rf-button) }
button.primary { background-color: var(--rf-accent); color: var(--rf-accent-fg) }
button:focus-visible { box-shadow: 0 0 0 3px var(--rf-accent) }
check-box { width: 18; height: 18; border-radius: 9 }

/* icons: the `icon` property replaces the picture of a part */
.check-mark { width: 12; height: 12;
  icon: '<svg viewBox="0 0 12 12"><path d="M6 10 L1.5 5.2 A2.6 2.6 0 0 1 6 2.8 A2.6 2.6 0 0 1 10.5 5.2 Z" fill="currentColor"/></svg>' }

/* metrics: sizes are CSS too */
slider { height: 22 }
slider-thumb { width: 22; border-radius: 11 }
slider-rail { right: 22 }

/* what the widgets' code needs to know is a variable */
:root { --rf-tooltip-delay: 200ms; --rf-scrollbar-size: 8 }
"##;

pub fn own_skin(h: &mut Harness) {
    skin::set_css(&mut h.ui, CANDY).expect("the skin parses");
    h.frame();
    let part = |ui: &Ui, id: &str, ty: &str| find_type(ui, ui.find(id).unwrap(), ty).unwrap();
    assert_eq!(h.ui.layout(part(&h.ui, "strength", "slider-thumb")).unwrap().rect.width, 22.0);
    assert_eq!(h.ui.layout(part(&h.ui, "shadows", "check-box")).unwrap().style.paint.border_radius, 9.0);
    assert_eq!(tree::var_number(&h.ui, h.ui.find("apply").unwrap(), "--rf-tooltip-delay", 0.5), 0.2);
    h.png("skin-own");
}
```

A complete skin has these sections, in this order (see `skins/harbor.css`):

1. **Variables** for the dark side (`:root, .dark`) and the light side (`.light`): the [theme variables](themes-and-languages.md#themes), the variables of the native widgets, and your own. Variables a side does not set keep the value of the other side, or the default look's fallback.
2. **Text**: `:root, .dark, .light { color: var(--rf-fg) }` and `:root, .dark, .light, .ui-font { font-family: ...; font-size: ... }`. The font is inherited by every widget, popup, menu and tooltip. The widgets' own popups (the calendar, the colour picker, the list of a combo-box and of autofill) have the class `ui-font`: they do not take the text style of the page around the widget, as a browser's calendar does not, so the skin names them here to give them its font.
3. **Rules for the parts**, widget by widget. Where the default look has a rule you do not want (a border color on `:focus`), write the same selector with your value: a later sheet wins.
4. **The plain `button`, `input` and `textarea`**: the default look leaves them to the app, so a skin styles them. Also the dock (`dock-tabs`, `dock-tab`, `dock-handle`).

Things to know:

- An `input` puts its line in the middle of its content box, as browsers do. A box lower than the line cuts it at the top and the bottom alike (at the padding box). Give it a `height` and a `padding` that leave room for the line (`height: 28; padding: 5 10`).
- A property set as an attribute or from code wins over every stylesheet. Do not give a widget sizes in its markup when a skin is to set them.
- Check a skin with the gallery: `RF_SKIN_FILE=mine.css RF_ASSETS_DIR=folder cargo run --release -p skins`. The window follows the file while you edit it, and prints every warning.
- `crates/rf-widgets/tests/skins.rs` opens every widget and popup in every built-in skin and fails on a warning. Add your skin to such a test.
- Text must be readable in every state. A common mistake: a skin's `:hover` rule (`calendar-day:hover { background-color: var(--rf-hover) }`) has the same weight as the default look's rule for the chosen state (`calendar-day.selected`), and comes later, so the chosen item loses its fill under the pointer while its text keeps the color made for that fill. Write the chosen state under the pointer too (`calendar-day.selected:hover`).
- The test `every_text_is_readable_in_every_skin_and_state` in the same file checks it: in each skin and side it points at every control, presses it, clicks it, moves the keyboard focus through all of them and opens every popup, and fails on any text with a contrast under 3:1 to what is behind it. The check, `rf_testkit::low_contrast`, reads the display list, so it sees the text of native widgets too. Use it on your skin and your app.

## A native widget of your own

Step by step: [How to make a CSS-aware native widget](howto-css-aware-native-widget.md).

A [native widget](native-widgets.md) follows the skin when it reads its look from CSS variables. `rf_widgets::skin::Kept` keeps the parsed values and reads them again only when the variables at the node changed (`WidgetCx::vars_changed`): a paint then costs no style lookups.

```rust
// from: crates/renderfi/examples/guide_skins.rs#native-skin
/// What the skin gives the widget: read from CSS variables.
struct GaugeSkin {
    track: u32,
    fill: u32,
    radius: f32,
}

impl GaugeSkin {
    fn read(cx: &WidgetCx) -> GaugeSkin {
        GaugeSkin {
            // the widget's own variable, else the theme's, else a fixed color
            track: skin::color_or(cx, &["--gauge-track", "--rf-field"], 0xFF1B_1D21),
            fill: skin::color_or(cx, &["--gauge-fill", "--rf-accent"], 0xFF4A_8CFF),
            radius: skin::px_or(cx, "--gauge-radius", 4.0),
        }
    }
}

/// `<gauge value="0.4"/>`: a native widget that follows the skin.
#[derive(Default)]
pub struct Gauge {
    skin: Kept<GaugeSkin>,
    reads: u32,
}

impl NativeWidget for Gauge {
    fn measure(&mut self, _cx: &mut WidgetCx, _available: Size) -> Option<Size> {
        Some(Size::new(160.0, 12.0))
    }

    fn paint(&mut self, cx: &mut WidgetCx, p: &mut Painter) {
        // parsed again only when the variables at the node changed
        if self.skin.refresh(cx, GaugeSkin::read) {
            self.reads += 1;
        }
        let Some(skin) = self.skin.get() else { return };
        let s = cx.size();
        p.rounded_rect(Rect::new(0.0, 0.0, s.width, s.height), skin.radius, skin.track);
        p.rounded_rect(Rect::new(0.0, 0.0, s.width * cx.prop_f32("value"), s.height), skin.radius, skin.fill);
    }
}

pub fn native_widget() {
    let mut ui = Ui::with_threads(1);
    ui.register_native("gauge", "box", vec![renderfi::native::prop("value", renderfi::Kind::Float, 0.0)], &[], |_| Box::<Gauge>::default()).unwrap();
    ui.set_stylesheet("skin", ":root { --rf-accent: #ff5fa2; --gauge-radius: 6 }").unwrap();
    let root = ui.load_markup(r#"<box style="padding: 10"><gauge id="g" value="0.4"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    let gauge = ui.find("g").unwrap();
    let reads = |ui: &mut Ui| ui.with_native::<Gauge, _>(gauge, |g, _| g.reads).unwrap();
    let picture = ui.render(180, 32, 1.0);
    assert_eq!(picture.pixel(14, 16), 0xFFFF_5FA2); // the skin's accent
    // more paints do not read the skin again
    ui.set(gauge, "value", 0.8).unwrap();
    let _ = ui.render(180, 32, 1.0);
    assert_eq!(reads(&mut ui), 1);
    // another skin: one more read
    ui.set_stylesheet("skin", ":root { --gauge-fill: #30d158 }").unwrap();
    let picture = ui.render(180, 32, 1.0);
    assert_eq!((picture.pixel(14, 16), reads(&mut ui)), (0xFF30_D158, 2));
    assert!(ui.take_warnings().is_empty());
}
```

| helper | what it does |
|---|---|
| `skin::Kept<T>`: `refresh(cx, read)`, `get()`, `take()`, `put(v)` | values kept until the variables change. `refresh` returns true after a new read |
| `skin::color(cx, &names)`, `color_or(cx, &names, fallback)` | the first of the variables that is set and is a color |
| `skin::px(cx, name)`, `px_or(cx, name, fallback)` | a variable as pixels |
| `skin::icon(cx, name)` | a variable that names an icon; draw it with `Painter::svg(src, rect, color)` |
| `skin::bold(cx, name, fallback)` | a variable that is `bold` or `normal` |
| `tree::var_number(&ui, node, name, fallback)` | for widgets made of nodes: a variable as a number (pixels, or seconds for a time) |
| `tree::metric(&ui, node, prop)`, `ui.cascaded(node, prop)` | a property of a widget with the value a stylesheet gives it (`Ui::get` does not see stylesheets) |

## A template for a part

The parts a widget makes are fixed in its code. A skin styles and sizes them, hides them (`display: none`), reorders them and replaces their icons. Harbor reorders the header of a dialog with `flex-direction: row-reverse`: the close button is then at the left.

When a part needs more than one box (a thumb with a grip, a track with marks, layers of shadows), give the part a template. The template is a [markup component](components.md) with the name of the part's type and `-skin` at the end:

```html
<box style="padding: 20">
  <component name="slider-thumb-skin" scoped style="position: absolute; left: 0; top: 0; right: 0; bottom: 0; justify-content: center; align-items: center">
    <box part="grip" style="width: 2; height: 8; background-color: #4a8cff"/>
  </component>
  <slider min="0" max="10" value="5" style="width: 200"/>
</box>
```

- Every `slider-thumb` made after the component is defined gets one instance of it inside. Define the templates before the markup that uses the widgets loads: with `ui.load_components(source)`, a component file, or `<component>` at the top of the markup.
- The part stays: the widget places it, and it takes the pointer and the keys. The template is what the part shows. So a template cannot break a widget.
- The instance is the part `<name>-skin` of the widget: `slider::part(thumb-skin)`. Its own nodes are styled by its `<style scoped>`, and from outside through the `part` names it gives them.
- Parts that are an `svg` or a text take no template: replace an icon with the `icon` property.
- The template has no props yet: it does not know the value of the widget. Use the widget's states in CSS for that (`slider:active::part(thumb-skin)`).

When a look needs another structure of the whole widget, write the widget as a [composite widget](widgets.md#composite-widgets), a [component](components.md) or a [native widget](native-widgets.md) with the same properties and actions.

## Limits

- Most built-in skins use a small paint model: one border for all sides, one radius, a vertical two-color gradient (`background-gradient-to`; your own CSS writes `linear-gradient`), few shadows, `font-weight` normal or bold. `Tokyo` also uses `linear-gradient` for its default button, slider and tab line. [CSS](css.md#properties) has more (a border per side, a radius per corner, gradients, several shadows), and your skin can use it. A focus ring is a shadow with spread and no blur (`box-shadow: 0 0 0 3px color`). A control has one shadow, so it shows no drop shadow while it has the ring. In a skin of your own, use `outline` and `outline-offset` for the ring, or two shadows separated by a comma: then the drop shadow stays. `backdrop-filter` gives a real glass panel in place of a half-transparent color.
- The "open" state is the class `.open`, not a pseudo-class.
- A part template is made when the part is made. Parts that exist do not get a template that is defined later.
- A few parts that the widgets make without the shared helpers have no `::part()` name yet (rows of the property grid made for groups). The backdrop of a modal dialog is styled with `dialog::backdrop`. Their type names and classes work.
- The width of the code editor's minimap is fixed.
