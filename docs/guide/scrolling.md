# Scrolling

A node with `overflow: scroll` is a **scroll container**: its children can be larger than it, and the user scrolls them with the wheel, a touchpad, a finger or keys. renderfi gives every scroll container the feel of a native app:

- **Wheel notches glide.** Each notch moves the view smoothly to its target in about 150 ms. A notch that comes while the view still moves adds to the target, and the view goes on at the speed it has, so a quick spin of the wheel scrolls evenly. Every notch goes the same distance (48 px), as in browsers. With reduced motion (`ScrollConfig::reduced_motion`, from the system) a notch jumps; `ScrollConfig::smooth_wheel: false` makes notches jump too.
- **Touchpads follow the fingers exactly.** When the fingers leave, the view **flings** on with the speed they had and slows down. A new touch stops it.
- **Rubber band.** A touchpad can pull the view a little past its edge; it springs back when the fingers leave. A fling that hits an edge bounces. This is on by default on macOS and off elsewhere.
- **Snapping.** A container can come to rest where an item lines up (photos, pages, rows).
- **Mouse drags.** With `scroll-drag: mouse` a container also follows a mouse drag, and flings on when you let go. See [Dragging with the mouse](#dragging-with-the-mouse).
- **Keys.** Arrows, Page Up, Page Down, Space, Home and End glide the scroll container around the focused node (unless an `on-key` handler is nearer).
- **Scroll bars.** Drag the thumb, or click the track to page. See [Scroll bars](#scroll-bars).
- **Reduced motion.** When the user asks the system for less motion, nothing glides, flings or bounces: the view jumps.

A scroll only changes the scroll offset. It never restyles or lays out anything, so a scroll frame costs only a new display list, and virtual lists ([`repeat` with `item-size` or `virtual`](virtual-lists.md), `tree-view`) build only the rows that come into view. When nothing moves, `ui.is_animating()` is false and the app loop sleeps.

When the content of a scroll container gets shorter, or the container (or the window) gets larger, its offset comes back to the new end after the layout, as in a browser: a page scrolled far down that switches to a short page shows the short page from its top, and its fixed boxes take presses where they show. A glide or a snap that heads past the new end stops at it. A container that a finger or the mouse holds keeps its place until it is let go.

## The page scrolls

The root is the **viewport**, as the window of a browser is. When the root fills the window (its width and height are `auto`, `100%` or the window's size) and its `overflow` is `visible`, it is a scroll container: what does not fit in the window scrolls, with no `overflow` rule. This is the rule for every app, with or without the HTML preset:

- The wheel, a touchpad, a finger, the keys (when nothing that is focused takes them, also when nothing is focused) and the scroll bar at the right edge of the window scroll the page. A scroll container in the page takes the wheel first; at its end the scroll goes on to the page, unless it has `overscroll-behavior: contain` or `none`.
- `position: sticky` sticks to the edges of the window, and `position: fixed` stays where it is.
- `ui.scroll_offset(root)`, `ui.scroll_to(root, ..)` and `ui.scroll_into_view(node, ..)` work for the page.
- The root draws no clip of its own: the window is the clip. A root whose content fits draws as before.
- `overflow: hidden` or `clip` on the root stops the page from scrolling (`overflow-x: hidden` stops only the sideways scroll). With the HTML preset, the `overflow` of `body` goes to the viewport when the root's is `visible`, as CSS says; `body` itself then does not clip. So `body { overflow: hidden }` stops the page too.
- A root with another size (`height: 400px` in a larger window) is a plain box. It scrolls only when its `overflow` says so.
- `100vh` and `100dvh` are the height of the window.

Apps whose root is a column with its own scroll areas (a toolbar, a list that scrolls, a status bar) fill the window and do not overflow it: nothing changes for them.

```html
<link rel="preset" href="html">
<style>
  .bar { position: sticky; top: 0; height: 52px }
</style>
<body>
  <div class="bar">stays at the top</div>
  <div style="height: 2000px">the page scrolls</div>
</body>
```

## Scroll bars

A scroll container shows a bar on each side it can scroll: a vertical bar at the right edge (the left edge when the container is right to left) and a horizontal bar at the bottom edge. A bar shows only when the content is larger than the view. It is a thin thumb that floats over the content, as overlay scroll bars do on macOS and in browsers.

What the user can do with a bar:

- **Drag the thumb.** A press on the thumb holds it. The thumb follows the pointer at the place where it was grabbed, also when the pointer leaves the bar, and the content moves with it at once (no glide). When the button goes up, a container with `scroll-snap-type` snaps.
- **Click the track.** A press beside the thumb scrolls one page towards the pointer (a page is 87.5% of the view, as for Page Down). It glides, or jumps with reduced motion. While the button is held, the bar pages again after 0.35 s and then every 0.06 s, until the thumb reaches the pointer.
- **Jump.** Shift+click on the track puts the middle of the thumb at the pointer, and the thumb is then held, so the user can go on dragging. macOS users who chose "Click in the scroll bar to: Jump to the spot" in the system settings get this with a plain click (and page with Shift+click). `RF_SCROLLBAR_JUMP=1` does the same on any system; in code it is `ScrollConfig::jump_to_click` (`ui.set_jump_to_click`).
- **Hover.** While the pointer is over a bar, the thumb gets thicker and a faint track shows. The thumb has its own color under the pointer and while it is held.

A bar is on top of the content under it: a press there never reaches a row or a button below, and the pointer shows the default arrow. The strip that takes the pointer is as wide as the thickest thumb plus a small gap on both sides (14 px by default). A hidden bar (`--rf-scrollbar-size: 0`) takes nothing; the wheel, touchpads and keys still scroll.

### Room for the bar

A bar floats over the content, so a row with something at its right edge (an icon, a number) can lie under it. `scrollbar-gutter: stable` keeps room for the bar: the container adds the width of the bar's strip (14 px by default) to its padding at the end of the lines, also while no bar shows, so the layout does not jump when the bar comes. `scrollbar-gutter: stable both-edges` keeps the same room at the other side too. `auto` (the default) keeps none. With `--rf-scrollbar-size: 0` there is no bar and no room. The `tree-view` widget has `scrollbar-gutter: stable`, so the icons at the right of a row (the eye and the lock of an outliner) stay clear of the bar.

```css
.chat-list { overflow: scroll; scrollbar-gutter: stable }
```

A stylesheet sets the look with variables, on `:root` or on one container:

| variable | default | what |
|---|---|---|
| `--rf-scrollbar-color` | `#ffffff66` | the thumb |
| `--rf-scrollbar-size` | `5` | the thumb's thickness; `0` hides the bars |
| `--rf-scrollbar-radius` | half the thickness | the corners |
| `--rf-scrollbar-hover-size` | the size + 3 | the thickness under the pointer and while held |
| `--rf-scrollbar-hover-color`, `--rf-scrollbar-active-color` | the color, stronger | the thumb under the pointer, and held |
| `--rf-scrollbar-track-color` | the color, faint | the track under the pointer |

```css
:root { --rf-scrollbar-color: #00000055; --rf-scrollbar-size: 6; --rf-scrollbar-hover-size: 10 }
```

The web's properties work on top of the variables, on the scroll container:

| property | values | what |
|---|---|---|
| `scrollbar-width` | `auto`, `thin`, `none` | `thin`: the skin's thin size, `--rf-scrollbar-thin-size` (3 by default). `none`: no bar and no gutter, but the container still scrolls with the wheel, touchpads, keys and code |
| `scrollbar-color` | `auto`, or two colors | the thumb, then the track. The hover and held colors follow the thumb; the track shows while the pointer is over the bar, as with the variables. It is inherited, so one rule on `:root` colors every bar |

```css
.side-list { overflow: scroll; scrollbar-width: thin; scrollbar-color: #4a8cff #4a8cff22 }
.carousel { overflow: scroll; scrollbar-width: none }
```

### ::-webkit-scrollbar

The scroll bar pseudo-elements of Chrome and Safari work too. Their rules become rules for the scroll container itself, with the variables and `scrollbar-width` above:

| rule | property | becomes |
|---|---|---|
| `::-webkit-scrollbar` | `display: none` | `scrollbar-width: none` |
| `::-webkit-scrollbar` | `width` (else `height`) | `--rf-scrollbar-size` and `--rf-scrollbar-hover-size`: one thickness for both bars, also under the pointer |
| `::-webkit-scrollbar`, `::-webkit-scrollbar-track` | `background-color` (or `background`) | `--rf-scrollbar-track-color` |
| `::-webkit-scrollbar-thumb` | `background-color` (or `background`) | `--rf-scrollbar-color` |
| `::-webkit-scrollbar-thumb` | `border-radius` | `--rf-scrollbar-radius` |
| `::-webkit-scrollbar-thumb:hover` | `background-color` | `--rf-scrollbar-hover-color` |
| `::-webkit-scrollbar-thumb:active` | `background-color` | `--rf-scrollbar-active-color` |

```css
.no-bar::-webkit-scrollbar { display: none }
.list::-webkit-scrollbar { width: 8px }
.list::-webkit-scrollbar-thumb { background: #8888; border-radius: 4px }
.list::-webkit-scrollbar-thumb:hover { background: #aaa }
.list::-webkit-scrollbar-track { background: transparent }
```

What is different from a browser:

- The bars still float over the content. A browser gives a bar with `::-webkit-scrollbar` styles room of its own; here add `scrollbar-gutter: stable` for that.
- The track shows while the pointer is over the bar, as with the variables.
- The borders of the thumb (a transparent border with `background-clip: padding-box` makes a thin thumb in a wide bar), margins and shadows are left out without a warning. Set a smaller `width` instead.
- `::-webkit-scrollbar-corner`, `::-webkit-scrollbar-button`, `::-webkit-scrollbar-track-piece` and `::-webkit-resizer` take nothing: the bars have no corner, buttons or resizer.
- The other states of the parts that Chromium knows (`:horizontal`, `:vertical`, `:decrement`, `:start`, `:window-inactive`, `:hover` on the track ...) take nothing, without a warning: the bars cannot tell them apart. An unknown state is an error: the rule is skipped.
- A property the parts do not take is a warning.

Screen readers see each bar as a `scrollbar` with the scroll position as its value, from 0 to the largest offset; setting the value (AT-SPI `SetCurrentValue`) scrolls there. In code: the bars are children of the container in `ui.accessibility_tree()` (virtual ids `scrollbar::ACCESS_VERTICAL` and `ACCESS_HORIZONTAL`), and `ui.access_set_value(container, id, value)` scrolls.

### Scroll bars in native widgets

A native widget that scrolls on its own (the data grid, the code editor) uses the same bars through `renderfi::scrollbar`. It keeps a `Scrollbar` per bar, and describes the bar's place and range with a `BarGeom` at each call:

| call | when |
|---|---|
| `bar.widget_press(cx, &geom, &style, x, y, mods, pos)` | a primary press; `Some(new position)` when the bar took it (keep sending it the moves) |
| `bar.widget_drag(cx, &geom, &style, x, y, pos)` | a move while the bar holds the pointer |
| `bar.release()` | the button went up |
| `bar.widget_hover(cx, Some(&geom), &style, Some((x, y)))` | a move without a press, or a leave (`None`) |
| `bar.widget_frame(cx, Some(&geom), &style, pos)` | `Event::Frame`: the glide of a page and the pages of a held track |
| `bar.paint(&geom, &style).rects()` | the rectangles to draw: the track, then the thumb |
| `geom.describe(builder, id)` | the bar for screen readers; their new value comes as `Event::AccessSetValue` |

`cx.scrollbar_style("grid-", base)` reads the look from the `--rf-grid-scrollbar-*` variables, and `cx.scroll_config()` tells about reduced motion and jumping. The widget only stores the position it gets back. The code editor's bar also shows marks for find matches and problems: a click on a mark jumps there, as Shift+click does.

## The CSS

| property | on | values | default |
|---|---|---|---|
| `scroll-behavior` | the container | `auto`, `smooth`: `scroll_to` and `scroll_into_view` glide | `auto` |
| `overscroll-behavior` | the container | `auto` (at the end, the scroll goes on to the container around it), `contain` (it stays here), `none` (it stays here, and no rubber band). Two values: horizontal, then vertical | `auto` |
| `overscroll-behavior-x`, `overscroll-behavior-y` | the container | the same for one axis (`-inline` and `-block` are other names). A scroll is kept here when an axis it moves along says so | `auto` |
| `scroll-snap-type` | the container | `none`, or `x`, `y`, `both` (also `inline`, `block`), then `mandatory` or `proximity` | `none` |
| `scroll-snap-align` | an item | `none`, `start`, `center`, `end`; two values: vertical, then horizontal | `none` |
| `scroll-padding` | the container | edges (top right bottom left): space at the edges of the view that snapping and `scroll_into_view` leave free, such as under a header. One side: `scroll-padding-top` (`-right`, `-bottom`, `-left`); by the text direction: `scroll-padding-inline`, `scroll-padding-block` and their `-start` and `-end` forms | `0` |
| `scroll-margin` | an item | edges: room around the item that `scroll_into_view` keeps in view, and by which its snap area grows. The same longhands as `scroll-padding` | `0` |
| `scroll-snap-stop` | an item | `normal`, `always`: a fling or a key does not pass this item, it stops on it | `normal` |
| `scroll-drag` | the container | `none` (the wheel, touchpads, fingers and pens scroll it), `mouse` (a mouse drag scrolls it too) | `none` |

With `mandatory` the view always comes to rest on a snap position. With `proximity` it snaps only when one is near (within 30% of the view). It snaps after a fling, after a burst of wheel notches (150 ms after the last one), and keys go to the next snap position.

```css
.pages { overflow: scroll; scroll-snap-type: x mandatory; overscroll-behavior: contain }
.page { width: 100%; flex-shrink: 0; scroll-snap-align: center; scroll-snap-stop: always }
.section { scroll-margin-top: 48 }
.chat { overflow: scroll; flex-direction: column; scroll-behavior: smooth; scroll-padding: 48 0 0 0 }
```

A complete example, a photo strip and a list under a header:

```rust
// from: crates/renderfi/examples/guide_scroll.rs#gallery
/// A strip of photos that always comes to rest with one photo lined up at
/// the left, and a 40 px header over the top of a list that snapping and
/// `scroll_into_view` leave free.
const GALLERY: &str = r##"
<box style="flex-direction: column; width: 320; height: 400">
  <style>
    .strip { overflow: scroll; height: 120; gap: 0;
             scroll-snap-type: x mandatory; scroll-behavior: smooth; overscroll-behavior: contain }
    .photo { width: 200; height: 120; flex-shrink: 0; scroll-snap-align: start; background-color: #445 }
    .list { overflow: scroll; flex-direction: column; flex-grow: 1; scroll-padding: 40 0 0 0 }
    .row { height: 30; flex-shrink: 0 }
  </style>
  <box id="strip" class="strip">
    <box id="p0" class="photo"/><box id="p1" class="photo"/><box id="p2" class="photo"/>
    <box id="p3" class="photo"/><box id="p4" class="photo"/><box id="p5" class="photo"/>
  </box>
  <box id="list" class="list">
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
    <box class="row"/><box class="row"/><box class="row"/><box class="row"/><box class="row"/>
  </box>
</box>"##;
```

## Scrolling from code

`ui.scroll_to(container, ScrollOptions)` scrolls a container to an offset. `ui.scroll_into_view(node, ScrollIntoView)` scrolls every container around a node so it shows: `block` is the vertical place and `inline` the horizontal one (`Start`, `Center`, `End`, or `Nearest`, which moves as little as possible). `behavior` is `Auto` (the container's `scroll-behavior`), `Smooth` or `Instant`. `ui.scroll_target(container)` tells where a moving container will rest, and `ui.set_scroll_offset` jumps at once.

```rust
// from: crates/renderfi/examples/guide_scroll.rs#scroll-to
/// Show photo 3: the strip glides there (its `scroll-behavior` is smooth).
/// Scrolls need a layout, so call them after an update.
pub fn show_photo(ui: &mut Ui, strip: NodeId) {
    let photo = ui.find("p3").unwrap();
    ui.scroll_into_view(photo, ScrollIntoView { inline: ScrollAlign::Start, ..Default::default() });
    // where it will rest; it gets there over the next frames
    assert_eq!(ui.scroll_target(strip), (600.0, 0.0));
    // back to the start at once
    ui.scroll_to(strip, ScrollOptions { x: Some(0.0), behavior: ScrollBehavior::Instant, ..Default::default() });
    assert_eq!(ui.scroll_offset(strip), (0.0, 0.0));
}
```

In C it is `rfScrollTo(context, node, &info)` with an `RfScrollToInfo` and `rfScrollIntoView(context, node, block, inline, behavior)`.

## Dragging with the mouse

On the desktop a mouse does not scroll by dragging: a drag selects text. A carousel or a map is different: people expect to grab it and throw it. Give such a container `scroll-drag: mouse`:

```css
.strip { overflow: scroll; scroll-snap-type: x mandatory; scroll-drag: mouse; cursor: grab }
```

- **Press and move.** The drag starts when the pointer has moved 4 px from the press. Then the content follows the pointer exactly, and the cursor is `grabbing`.
- **Let go.** The view flings on with the speed of the last 100 ms, slows down, and snaps when the container has `scroll-snap-type`. When the pointer stood still before the release, the view stays where it is (or snaps).
- **Clicks still work.** A press that moves less than 4 px is a click, as always. A drag is never a click: when the button goes up after a drag, no `on-click` runs.
- **A press stops a fling.** A press on a container that still moves holds it there. That press is not a click.
- **Children keep their own drags.** A press on a text field, a slider (any node with `on-drag`), a splitter or a native widget does what it always does; the container does not move.
- **No text selection.** Plain text in the container cannot be selected with the mouse, because a drag scrolls.
- **Edges.** With the rubber band on (`ScrollConfig::rubber_band`), a drag can pull the view a little past its edge, and it springs back when you let go. `overscroll-behavior: none` turns this off for the container.
- **Reduced motion.** Nothing flings: the view stays where you let go, or jumps to the snap position.
- **Nested containers.** When containers inside each other both have `scroll-drag: mouse`, the drag takes the innermost one that can scroll in the direction of the first move. A carousel (`x`) in a page (`y`) moves sideways, and the page moves up and down. See [Drags, scrolls and pans](#drags-scrolls-and-pans).

Touchpads, fingers and pens scroll every container, with or without `scroll-drag`. A finger or a pen (`Input::Pointer` with `PointerKind::Touch` or `Pen`) drags a container the way a mouse drags a `scroll-drag: mouse` one, after 10 px instead of 4: see [Touch and pens](markup.md#touch-and-pens).

## Drags, scrolls and pans

A drag that starts in a scroll container goes up the tree to the first node that takes it, as browsers chain a scroll. This is the same for a finger, a pen and a mouse drag of a `scroll-drag: mouse` container. The direction of the first move (past 10 px for a finger, 4 px for the mouse) decides:

- **A container that can scroll that way takes it.** A list that has scrolled down takes a drag down; a list at its top takes a drag up.
- **A container at its edge that way passes it on**: to the container around it, or to a pan recognizer (`on-pan`, `on-swipe`) around it whose axis takes the move. So a drawer with `on-pan` moves when the finger pulls down in its list and the list is at its top, and the list scrolls in every other case. A recognizer inside the container still comes first: a row that swipes sideways in a vertical list takes the sideways drags.
- **A recognizer that claims the drag takes it first.** `gesture-claim` on a node with `on-pan` or `on-swipe` names the drags it takes also from a container inside it that could scroll that way: `up`, `down`, `left`, `right` (the way the pointer moves), `x`, `y` or `all`. This is what a web page does with `preventDefault` in its `touchmove` handler. A drawer that rests below its top stop has `gesture-claim="up"`: a push up on its list makes the drawer taller, and the list scrolls only when the drawer is at its top and the app has taken the claim away. The claim is read at the first move past the threshold, so a binding (`gesture-claim={drawer.claim}`) or the app's "press" action can set it for each drag. No claim: nothing changes, and nothing waits.
- **`overscroll-behavior: contain` or `none` stops the walk** on that axis: the container keeps the drag (its rubber band), and nothing around it moves.
- **`touch-action`** of the nodes from the press up to a container says which pans the container may take; one it may not take goes on up. The drag then moves the container only along the axes it may take. A recognizer around a list never takes a drag from the list while the list can scroll that way, whatever its own `touch-action` says.
- **The node under the press does not matter** for a finger or a pen: a button, a link, a video, a node with `on-click`. Only what uses the drag itself keeps it: `on-drag`, a `draggable` node with `drag-data`, a pointer capture, a native widget that used the press. See [Touch and pens](markup.md#touch-and-pens).
- **A finger's drag that starts mostly along one axis stays on it** (the axis lock: at least twice as far along one axis as along the other at the first move past 10 px). The first 10 px of a finger are not scrolled.
- **A press on a container that still moves** (a fling, a snap) stops it. It then follows the pointer at once along an axis that it scrolls; a move along another axis is decided as for any press, so a pan recognizer for that axis gets it.
- **Nothing takes it**: the innermost container that may take the pan does, for its rubber band.
- **The owner keeps it.** Once a container scrolls or a recognizer pans, it keeps the drag until the pointer goes up, also when the drag turns or the list reaches its edge. A drag does not switch between owners, as in Chromium.

The wheel and the touchpad do not pan: they scroll, and chain from container to container by `overscroll-behavior` ([The page scrolls](#the-page-scrolls)).

```html
<link rel="preset" href="html">
<div id="drawer" on-pan="drawer.pan" gesture-axis="y" style="position: absolute; bottom: 0; height: 300px; display: flex; flex-direction: column">
  <div class="grip"></div>
  <div class="list" style="flex: 1; min-height: 0; overflow-y: auto">...</div>
</div>
```

A drawer with stops claims the push up while it can still grow:

```html
<link rel="preset" href="html">
<div id="drawer" on-pan="drawer.pan" gesture-axis="y" gesture-claim={drawer.claim}>...</div>
```

The app sets `drawer.claim` to `up` while the drawer is below its top stop, and to an empty text at the top stop.

To test it headless, drag with a finger: `TestApp::touch_drag_by(id("list"), 0.0, 80.0)` ([Testing](testing.md)); `crates/rf-testkit/tests/scroll_chain.rs` has the cases.

## Input from the platform

`rf_app::map_event` turns the platform's wheel events into `Input::Scroll { dx, dy, source }` and its touchpad phases into `Input::ScrollPhase(..)`. The source says what made the scroll:

| `ScrollSource` | what | how it scrolls |
|---|---|---|
| `Wheel` | a mouse wheel with notches | glides |
| `Touchpad` | a touchpad, or a wheel with fine steps | follows exactly; flings after `ScrollPhase::Ended` |
| `Touch` | a finger on a touch screen (send the phases too) | like a touchpad |
| `Unknown` | the platform does not say | steps of 24 px or more glide, smaller ones follow |

`Input::Wheel { dx, dy }` scrolls by exactly that much at once, like a touchpad.

What each platform tells:

| platform | wheel or touchpad | fingers down and up | momentum |
|---|---|---|---|
| macOS | yes (`hasPreciseScrollingDeltas`) | yes | the system's own (`MomentumBegan`, `MomentumEnded`): renderfi does not fling |
| Wayland | yes (`axis_source`, `axis_value120`) | yes (`axis_source` finger, `axis_stop`) | renderfi flings |
| Windows | guessed: whole notches (120) are a wheel | no | a precision touchpad sends its own |
| X11 | always a wheel (core buttons 4 to 7) | no | none |

Without phases there is no fling and no rubber band, and a snapping container snaps 150 ms after the last scroll. Native widgets get each scroll as it comes, as `Event::Wheel`.

A finger scroll (`ScrollSource::Touch`, or a finger's `Input::Pointer` drag) moves only along the axes that the CSS `touch-action` of the nodes under the finger allows (`pan-x`, `pan-y`, `none`). The same rule limits the mouse drags of `scroll-drag: mouse` containers, together with the gesture recognizers inside them: see [Gestures](markup.md#gestures). A pinch of a touchpad (`Event::Pinch`, macOS) becomes `Input::Pinch` for `on-pinch`.

Tests send the same events with a set clock, so they never sleep:

```rust
// from: crates/renderfi/examples/guide_scroll.rs#fling
/// A touchpad swipe as the platform sends it: the fingers touch, move, and
/// leave. The strip flings on and comes to rest on a photo. A test sets the
/// clock (`set_time`) instead of sleeping.
pub fn fling(ui: &mut Ui, strip: NodeId) {
    ui.input(Input::PointerMove { x: 100.0, y: 60.0 });
    ui.set_time(1.0);
    ui.input(Input::ScrollPhase(ScrollPhase::Began));
    for i in 1..=8 {
        ui.set_time(1.0 + i as f64 * 0.01);
        ui.input(Input::Scroll { dx: 12.0, dy: 0.0, source: ScrollSource::Touchpad });
    }
    ui.set_time(1.09);
    ui.input(Input::ScrollPhase(ScrollPhase::Ended));
    assert!(ui.is_animating(), "it flings on: draw frames");
    ui.set_time(5.0);
    ui.update(320.0, 400.0);
    assert!(!ui.is_animating(), "at rest: the app loop sleeps");
    assert_eq!(ui.scroll_offset(strip).0 % 200.0, 0.0, "a photo lines up");
}
```

```rust
// from: crates/renderfi/examples/guide_scroll.rs#notches
/// Wheel notches glide; a notch during a glide adds to its target.
pub fn notches(ui: &mut Ui, strip: NodeId) {
    let list = ui.find("list").unwrap();
    ui.input(Input::PointerMove { x: 100.0, y: 200.0 });
    ui.set_time(10.0);
    ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
    assert_eq!(ui.scroll_offset(list), (0.0, 0.0), "it glides from here...");
    assert_eq!(ui.scroll_target(list), (0.0, 48.0), "...to here");
    ui.set_time(10.5);
    ui.update(320.0, 400.0);
    assert_eq!(ui.scroll_offset(list), (0.0, 48.0));
    let _ = strip;
}
```

## How it feels

`ui.set_scroll_config(ScrollConfig { .. })` sets the rubber band (`rubber_band`), gliding notches (`smooth_wheel`) and reduced motion (`reduced_motion`, also `ui.set_reduced_motion`). rf-app's `AppWindow` takes reduced motion from `Platform::appearance()`; an app with its own loop calls `ui.set_reduced_motion(platform.appearance().reduced_motion)`.

```rust
// from: crates/renderfi/examples/guide_scroll.rs#settings
/// How scrolling feels. rf-app's `AppWindow` sets reduced motion from the
/// system (`Platform::appearance().reduced_motion`); then nothing glides.
pub fn settings(ui: &mut Ui) {
    ui.set_scroll_config(ScrollConfig { rubber_band: true, ..ScrollConfig::default() });
    ui.set_reduced_motion(true);
    let list = ui.find("list").unwrap();
    ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
    assert_eq!(ui.scroll_offset(list), (0.0, 96.0), "a jump");
}
```
