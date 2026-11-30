# The modeler's timeline

The timeline panel of the modeler app (`apps/modeler`). It is app code, not part of renderfi: the crate is `modeler-timeline` (its Rust name is `timeline`), a member of the workspace like the modeler's `mesh` crate. It shows how far an app can go with the public renderfi and rf-widgets APIs alone.

It is a whole timeline editor in the style of After Effects and Final Cut Pro: layers with keyframes, a graph editor with bezier handles, audio clips with waveforms and video clips with film strips. It is built on rf-widgets (`select`, `number-field`, `checkbox`, `slider`, `time-ruler`, context menus) and on `canvas` and `image` nodes.

```html
<timeline id="timeline" style="width: 900; height: 300"/>
```

The node is empty in markup. `TimelineView::new` fills it and shows a `Timeline` (the data: tracks, properties, keyframes; it has no UI types):

```text
let mut widgets = Widgets::install(&mut ui, &WidgetsInfo::default())?;
timeline::register(&mut ui)?;                                 // the node types and icons
ui.set_stylesheet("timeline", timeline::STYLE)?;              // after the widgets' style
let mut model = timeline::demo::timeline();                   // or your own Timeline
let node = ui.find("timeline").unwrap();
let mut view = TimelineView::new(&mut ui, &widgets, node, &model)?;
// events: instead of widgets.input
for action in view.input(&mut ui, &mut widgets, &mut model, event) { /* the app's own actions */ }
for e in view.take_events() { /* Event::Playhead(frame), KeysChanged, SelectionChanged, ... */ }
// once per frame, after ui.update and widgets.frame
view.frame(&mut ui, &widgets, &mut model);                    // waveforms, film strips, curves; scrolls while dragging
```

In the modeler, `apps/modeler/src/modeler.rs` does this with an empty `Timeline`; `apps/modeler/src/anim.rs` fills it with the scene's active animation. The modeler sets the class `tl-plain` on the `<timeline>` node: the columns of a video editor (blend modes, track mattes, parents, audio, solo, shy layers, frame blending, motion blur) are not shown. It gives the timeline to the shared loader of `examples/modeler` (`crates/renderfi/tests/common/modeler.rs`) as a `Panel`. Tests, examples and benchmarks of other crates use that loader without the timeline: there the `<timeline>` node is an empty box.

- The view changes the model itself and tells the app with events. After the app changed the model, call `view.sync`; for a new playhead frame only (playback) the much cheaper `view.set_playhead`.
- Undo: every change (keys, handles, interpolation, values, clips, the work area, markers, switches, parents) also comes as one `Event::Edit` (one per drag, sent when it ends). Keep it on your undo stack; `edit.revert(&mut model)` and `edit.apply(&mut model)`, then `view.sync`. Its `key` is a language key (`timeline.undo.move-keyframes`; all are in `timeline::edit::LABELS` with English text). For rf-app-kit's `UndoStack` wrap it in a small command type (see `timeline::edit` and `apps/modeler/src/history.rs`).
- Graph editor: the button at its top right switches between the value graph (bezier handles) and the speed graph (speed and influence of each key side, as in After Effects). On continuous keys, and on easy ease and auto bezier keys, the two handles stay on one line; Alt while dragging breaks the tangent. Each value of a property (x, y) has its own handle time. The curves and their keys are drawn on a canvas, not made of nodes, so a file with hundreds of curves (a walking man has some 200 with 50 keys each) pans and zooms without layout; a press on the graph finds the key under the pointer. The handles of the selected keys are nodes.
- Dragging keys, a clip, the work area, a marker or the playhead past the left or right edge scrolls the view, faster the further out the pointer is (that is why `frame` takes the model).
- Switches: the shy switch of a layer and the "hide shy layers" tool hide shy layers from the list; frame blending and motion blur are flags of the model (`Event::SwitchChanged`); drag from a layer's pick whip (the spiral) onto another layer to make it the parent.
- `Property::evaluate(frame)` gives the values of an animated property. `TimeAxis` is the zoom and pan math without UI types; it comes from rf-charts, which shares it with charts and the profiler's flame graph.
- Mouse and keys: drag in the ruler to scrub; click keys (Shift or Ctrl adds), drag a box around them, drag them (they snap to frames, the playhead and markers); right-click a key for its interpolation; F9 easy ease; Delete; Ctrl+wheel zooms at the pointer, the wheel pans; J and K jump to the previous and next key.

| type | what |
|---|---|
| `timeline` | the editor; `TimelineView::new` fills it |
| `tl-key` | a keyframe in a lane (an `svg`; its icon shows the interpolation); `checked` when selected |
| `tl-graph-handle` | the end of a bezier handle in the graph editor |

Everything else is boxes with `tl-` classes (`tl-row`, `tl-lane`, `tl-bar`, `tl-clip`, `tl-wave`, `tl-playhead`, `tl-shy`, `tl-whip`, the row the pick whip points at gets `tl-whip-target`, ...); see `src/timeline.css`. Theme variables (all with fallbacks to the widget ones): `--tl-row`, `--tl-line`, `--tl-header`, `--tl-accent`, `--tl-key`, `--tl-value`, `--tl-lane`, `--tl-grid`, `--tl-curve-x`, `--tl-whip-target` ... The colors of what is drawn in code (curves, grid) are the `color` of the nodes `tl-c-grid`, `tl-c-axis`, `tl-c-handle` (also selected keys), `tl-c-curve-0` to `tl-c-curve-5`.

The timeline has no C functions: it is app code, and the C API covers renderfi and its widgets.

## Tests and the example

```sh
cargo test --release -p modeler-timeline                    # the editor alone
cargo run --release -p modeler-timeline --example timeline  # pictures and timings in out/
cargo test --release -p modeler --test golden               # the whole modeler with its timeline
```
