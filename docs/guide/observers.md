# Reacting to layout: resize and intersection observers

Some parts of a UI depend on the layout: a chart that draws for its own width, a card that changes its layout when it is narrow, a row that loads its picture when it scrolls into view, a header that changes when a section reaches the top. On the web, `ResizeObserver` and `IntersectionObserver` do this. renderfi has both, with the same rules, and markup can use them with no code.

| need | what to use |
|---|---|
| the size of a node in a signal (`useMeasure`, `useResizeObserver`) | `content-width={bind path}`, `content-height={bind path}` |
| a node is in view, in a signal (`useInView`) | `in-view={bind path}` |
| an action when the size changed | `on-resize="name"` |
| an action when a node comes into view or leaves it | `on-intersect="name"` |
| a picture that loads when it comes near the view | `<image loading="lazy">` |
| the full entries in code (rects, ratios, all boxes) | `ui.create_observer`, `ui.observe`, `ui.take_observer_entries` |

Observers are the renderfi Cargo feature `observers` (on by default; see [slim builds](slim-builds.md)).

Both kinds look **after the layout of a frame and before the frame is drawn**, as on the web. So a signal that a binding writes shows in the same frame: no frame shows the old size or the old state. There is no effect and no dependency list: the value is a property of the node, and the readers follow it like any other signal ([state.md](state.md)).

## In markup

```html
<box style="flex-direction: column; gap: 8">
  <box content-width={bind panel.width} on-resize="panel.resized" style="height: 40"/>
  <box in-view={bind footer.shown} on-intersect="footer.seen" intersect-threshold="0 0.5 1" style="height: 40"/>
  <box in-view={bind ad.seen} intersect-margin="200px" intersect-once style="height: 40"/>
</box>
```

| property | what it does |
|---|---|
| `content-width`, `content-height` | written by renderfi: the size of the content box after the last layout. Read it with `{bind path}`. |
| `in-view` | written by renderfi: true while some of the node is in view. Read it with `{bind path}`. |
| `on-resize` | the action `resize` after a frame in which the content box got another size, and once after the node got the property. `dx` and `dy` of the action are the width and the height. |
| `on-intersect` | the action `intersect` when the node comes into view, leaves it, or crosses a value of `intersect-threshold`, and once at the start. The payload is true while it is in view; `dx` is the part that shows, 0 to 1. |
| `intersect-root` | the id of a node above (a scroll container) whose box is the view. Empty: the window. |
| `intersect-margin` | grows the view, as `rootMargin`: `200px`, or `0px 0px -50% 0px` (top, right, bottom, left; percent of the view). Negative values shrink it. |
| `intersect-threshold` | the parts of the node at which `on-intersect` comes: `0 0.5 1`. Empty: `0`. |
| `intersect-once` | stop watching the node after it came into view once; `in-view` stays true (`triggerOnce`). |

A handler in braces (`on-resize={layout.cols = 3}`) runs in the frame, before it is drawn. An action with a name goes to the app, like a click; the app takes it with `ui.take_actions()` (C: `rfNextAction`) after the update.

### Lazy content: build a row when it comes near

A long list builds the heavy part of a row only when the row comes near the view, and keeps it. `in-view` writes the row's signal, `intersect-once` keeps it true, and `<show>` builds what is inside:

```rust
// from: crates/renderfi/src/observe_tests.rs#observe-lazy
/// Posts that build their content when they come near the view, and keep
/// it (react-intersection-observer's `useInView({ triggerOnce, rootMargin })`).
#[test]
fn posts_build_their_content_when_they_come_near_the_view() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column">
                 <box id="feed" style="flex-direction: column; height: 200; overflow: scroll">
                   <repeat each={posts} style="flex-direction: column">
                     <box class="post" style="height: 100; flex-shrink: 0"
                          in-view={bind item.near} intersect-root="feed" intersect-margin="0px 0px 100px 0px" intersect-once>
                       <show when={item.near}>
                         <text class="body">{item.title}</text>
                       </show>
                     </box>
                   </repeat>
                 </box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_list("posts", (0..1000).map(|i| Row::new(i.to_string()).with("title", format!("Post {i}"))).collect());
    ui.update(400.0, 300.0);
    // in view and up to 100 px below it: posts 0, 1, 2 and 3 (it touches the edge)
    let built = |ui: &Ui| ui.select(".body").unwrap().len();
    assert_eq!(built(&ui), 4);
    // scrolled down: posts 9 to 13 came near and build theirs, the others keep theirs
    let feed = ui.find("feed").unwrap();
    ui.scroll_to(feed, ScrollOptions { y: Some(1000.0), behavior: ScrollBehavior::Instant, ..Default::default() });
    ui.update(400.0, 300.0);
    assert_eq!(built(&ui), 9);
    assert_eq!(ui.data("posts.12.near"), Some(&Value::Bool(true)));
    assert_eq!(ui.data("posts.20.near"), Some(&Value::Bool(false)));
}
```

Give the root (`intersect-root`) when the list scrolls inside the page: the margin grows the view of the root, and a scroll container between the node and the root cuts the view, as on the web.

For pictures, `loading="lazy"` does it with no signal: the file of `<image src="photos/a.jpg" loading="lazy">` is asked for when the node comes within 1250 px of the view, also inside scroll containers. The HTML preset's `<img loading="lazy">` is the same. (Without it a picture is fetched at once, and the [image cache](assets.md) decodes it when it comes near the screen.)

### A layout by the node's own width

`content-width` is the hook `useMeasure`: the width is in the signal in the same frame, and so is what follows from it. Use it for what CSS cannot say (a number of columns for a chart, a text). For styles alone, a media query on the window is cheaper.

```rust
// from: crates/renderfi/src/observe_tests.rs#observe-measure
/// A card that changes its layout with its own width, as a container query
/// does (react-use-measure's `useMeasure`: a `ResizeObserver` in a hook).
#[test]
fn a_card_reads_its_own_width() {
    let mut ui = Ui::new();
    ui.set_stylesheet("app", ".card { flex-direction: column } .card.wide { flex-direction: row }").unwrap();
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column">
                 <box id="card" content-width={bind card.width} class={card.width > 400 ? "card wide" : "card"}>
                   <text>{card.width > 400 ? "wide" : "narrow"}</text>
                 </box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    // the width is in the signal in the first frame, and so is what follows from it
    ui.update(600.0, 300.0);
    assert_eq!(ui.data("card.width"), Some(&Value::Float(600.0)));
    let card = ui.find("card").unwrap();
    assert_eq!(ui.get(card, "class").unwrap().as_str(), Some("card wide"));
    ui.update(300.0, 300.0);
    assert_eq!(ui.get(card, "class").unwrap().as_str(), Some("card"));
    assert!(ui.take_warnings().is_empty());
}
```

## In code

An observer is one call with an info struct, like the web's constructor. `kind` says which one; the fields of the other kind are not used.

```rust
// from: crates/renderfi/src/observe_tests.rs#observe-api
#[test]
fn observers_tell_when_a_node_comes_into_view_and_when_it_gets_another_size() {
    let mut ui = Ui::new();
    let root = ui
        .load_markup(
            r#"<box style="flex-direction: column">
                 <box id="list" style="flex-direction: column; height: 100; overflow: scroll">
                   <box id="a" style="height: 80; flex-shrink: 0"/>
                   <box id="b" style="height: 80; flex-shrink: 0"/>
                 </box>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let (list, a, b) = (ui.find("list").unwrap(), ui.find("a").unwrap(), ui.find("b").unwrap());
    // new IntersectionObserver(callback, { root: list, threshold: [0, 1] })
    let seen = ui.create_observer(&ObserverInfo { kind: ObserverKind::Intersection, root: Some(list), thresholds: &[0.0, 1.0], ..Default::default() }).unwrap();
    // new ResizeObserver(callback), observed with { box: "border-box" }
    let sizes = ui.create_observer(&ObserverInfo { kind: ObserverKind::Resize, resize_box: ResizeBox::BorderBox, ..Default::default() }).unwrap();
    ui.observe(seen, a).unwrap();
    ui.observe(seen, b).unwrap();
    ui.observe(sizes, a).unwrap();

    // after the layout of a frame, before it is drawn: the first entries
    ui.update(300.0, 200.0);
    let e = ui.take_observer_entries();
    assert_eq!(e.len(), 3); // by observer, then in document order
    assert_eq!((e[0].node, e[0].is_intersecting, e[0].ratio), (a, true, 1.0));
    assert_eq!((e[1].node, e[1].is_intersecting, e[1].ratio), (b, true, 0.25)); // 20 of 80 px show
    assert_eq!((e[2].node, e[2].border_box), (a, (300.0, 80.0)));

    // scrolled to the end: a and b cross a threshold (1 down, 1 up)
    ui.scroll_to(list, ScrollOptions { y: Some(60.0), behavior: ScrollBehavior::Instant, ..Default::default() });
    ui.update(300.0, 200.0);
    let e = ui.take_observer_entries();
    assert_eq!(e.iter().map(|e| (e.node, e.ratio)).collect::<Vec<_>>(), [(a, 0.25), (b, 1.0)]);

    // a frame where nothing moved: no entry, and no work
    let before = ui.observer_stats();
    ui.update(300.0, 200.0);
    assert!(ui.take_observer_entries().is_empty());
    assert_eq!(ui.observer_stats(), before);
}
```

| `ObserverInfo` field | web | meaning |
|---|---|---|
| `kind` | the constructor | `ObserverKind::Resize` or `ObserverKind::Intersection` |
| `resize_box` | `observe(el, { box })` | `ContentBox` (default), `BorderBox`, `DevicePixelContentBox` (for a canvas or a render target that must match the screen pixels) |
| `root` | `root` | a node above the observed ones; `None`: the window |
| `root_margin` | `rootMargin` | CSS margin text in `px` or `%` |
| `scroll_margin` | `scrollMargin` | grows the box of each scroll container between a node and the root |
| `thresholds` | `threshold` | values from 0 to 1; empty: `[0]` |
| `owner` | (none) | the observer ends when this node is destroyed: one observer per screen or panel |

`ui.observe(observer, node)`, `ui.unobserve`, `ui.disconnect_observer` and `ui.destroy_observer` are the rest. An `ObserverEntry` has the node, the time, the three sizes, and for an intersection the `bounding_rect`, the `intersection_rect`, the `root_bounds` (window coordinates, scrolled and transformed), the `ratio` and `is_intersecting`.

## When entries come

- **After the layout, before the frame is drawn.** `ui.update` makes them; `ui.take_observer_entries()` gives them.
- **Batched.** One entry per node per frame, with the last state. The entries of a frame come by observer (in the order they were made), then in document order.
- **The first entry** of a node comes after the next layout, whatever its size or place (an intersection entry may say "not in view").
- **Resize** entries come when the size of the observed box changed. A node that is `display: none` has the size 0.
- **Intersection** entries come when the node comes into view, leaves it, or the visible part crosses a threshold. A box of no area that touches the view counts as in view. The view is cut by every node that clips (a scroll container) between the node and the root. Transforms count: the boxes are where the node is drawn.
- **Destroyed nodes** are no longer watched. An observer with an `owner` ends when that node is destroyed.
- **`content-visibility: auto`.** A skipped row has its box, so it can be observed. A node inside a skipped row has no box: it is not in view until the row shows.
- **The loop rule.** A handler in the frame can change the layout again; then the frame looks again, but only at nodes deeper in the tree than the shallowest node it told about. The other changes come in the next frame, with the warning "ResizeObserver loop completed with undelivered notifications" (`ui.take_warnings()`), and `is_animating` stays true until then. So a size that feeds back on itself moves by one step per frame and never hangs the UI.

## What it costs

| case | cost |
|---|---|
| a UI with no observer | one check per frame |
| a frame in which nothing moved (no layout, no scroll, no resize, no animation) | one compare |
| a resize observer after a layout | a size compare per observed node |
| an intersection observer, a scroll frame | one test per group of 64 children, and a measure of the nodes near the view and of the ones that were in view |
| markup properties | one search in the sorted properties of each node that changed |

So 10,000 observed rows in a scroll container cost a scroll frame about 160 group tests and a few dozen measures (the test `intersection_thresholds_while_a_list_of_10000_rows_scrolls_look_only_near_the_view` checks the counters, `ui.observer_stats()`). Below a transform the groups are not known in advance, and each observed node there is measured.

## From C and the bindings

The C API has the same shape: `rfCreateObserver` with an `RfObserverInfo`, `rfObserve`, `rfUnobserve`, `rfDisconnectObserver`, `rfDestroyObserver`, and `rfNextObserverEntry` until `RF_EMPTY` after `rfUpdate`. The markup actions come from `rfNextAction` as `RF_ACTION_RESIZE` and `RF_ACTION_INTERSECT`. In Python:

```python
# from: examples/python/guide.py#py-observers
def observers():
    """A resize observer and an intersection observer (ResizeObserver,
    IntersectionObserver). The entries of a frame come after rfUpdate."""
    info = rf.RfContextCreateInfo(apiVersion=rf.RF_HEADER_VERSION, workerThreads=1, loadDefaultFonts=0)
    with rf.create_context(lib, info) as ctx:
        markup = rf.utf8("<box style='flex-direction: column'>"
                         "<box id='list' style='flex-direction: column; height: 100; overflow: scroll'>"
                         "<box id='a' style='height: 80; flex-shrink: 0'/><box id='b' style='height: 80; flex-shrink: 0'/>"
                         "</box></box>")
        root = rf.RfNode()
        check(lib.rfLoadMarkup(ctx, markup[0], markup[1], ctypes.byref(root)))
        check(lib.rfSetRoot(ctx, root))
        check(lib.rfUpdate(ctx, 300.0, 200.0))
        def node(name):
            n, p = rf.RfNode(), rf.utf8(name)
            check(lib.rfGetNodeById(ctx, p[0], p[1], ctypes.byref(n)))
            return n
        thresholds = (ctypes.c_float * 2)(0.0, 1.0)
        seen_info = rf.RfObserverInfo(kind=rf.RF_OBSERVER_KIND_INTERSECTION, root=node("list"),
                                      pThresholds=thresholds, thresholdCount=2, rootMargin="0px 0px 50px 0px")
        sizes_info = rf.RfObserverInfo(kind=rf.RF_OBSERVER_KIND_RESIZE, resizeBox=rf.RF_RESIZE_BOX_BORDER_BOX)
        with rf.create_observer(lib, ctx, seen_info) as seen, rf.create_observer(lib, ctx, sizes_info) as sizes:
            for name in ("a", "b"):
                check(lib.rfObserve(ctx, seen, node(name)))
            check(lib.rfObserve(ctx, sizes, node("a")))
            check(lib.rfUpdate(ctx, 300.0, 200.0))
            entries = []
            while (e := rf.next_observer_entry(lib, ctx)) is not None:  # None: RF_EMPTY
                entries.append((e.kind, e.isIntersecting, round(e.intersectionRatio, 3), e.borderBox.height))
            return entries
```

`rf.create_observer` frees the observer at the end of the `with` block. C++ (`renderfi.hpp`), Swift and AngelScript get the same functions from the spec.

## Porting from React

| React | renderfi |
|---|---|
| `useInView()` (react-intersection-observer) | `in-view={bind path}` on the node |
| `useInView({ triggerOnce: true, rootMargin: "200px", threshold: 0.5 })` | `intersect-once intersect-margin="200px" intersect-threshold="0.5"` |
| `<InView onChange={...}>` | `on-intersect="name"` (or a handler in braces) |
| `useMeasure()` (react-use-measure), `useResizeObserver` | `content-width={bind path}`, `content-height={bind path}` |
| `new ResizeObserver(cb).observe(el)` in a `useEffect` | `on-resize="name"`, or `ui.create_observer` and `ui.observe` |
| `new IntersectionObserver(cb, options)` | `ui.create_observer(&ObserverInfo { kind: ObserverKind::Intersection, .. })` |
| the cleanup `observer.disconnect()` | nothing: a destroyed node is no longer watched; `owner` ends an observer with its screen |
| `<img loading="lazy">` | `<image loading="lazy">` (`<img>` with the HTML preset) |
| infinite scroll: a sentinel at the end of the list | `on-intersect="feed.more"` on a node after the `repeat`; a [virtual list](virtual-lists.md) has `on-end-reached` itself |
| a list of thousands of rows that builds only what is near the view | a [virtual list](virtual-lists.md): `repeat` with `item-size` or `virtual` |

The showcase has a live demo: "Observers" (`apps/showcase/assets/demos/scrolling/observers.rfml`).
