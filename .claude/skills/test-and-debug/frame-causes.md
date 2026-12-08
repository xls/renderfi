# Which markup and which state change made a frame slow

`ui.frame_report()` after `prepare_frame` gives the frame's work and its causes as text. `ui.frame_causes()` gives the causes as data, and `ui.recent_frames()` keeps the last 32 frames that did work. Over the inspection protocol, `Profiler.getFrames` with `slowest: true` gives the same, the slowest first.

- Each list change names the list, the rows put in, taken out or moved, the file and line of the row markup, and the nodes it made and destroyed.
- Each round of signal writes names the first signal that was written and the bindings it set again.
- The first line has the styles, the layout and the text of the whole frame, with the nodes styled and laid out.

In the profiler's flame chart the same list change is the zone `list <file>:<line>`.

```text
frame: 1 updates, 8.36 ms: style 3.52 ms (4002 nodes styled, 3800 nodes made), layout 3.43 ms (2965 laid out), text 1.40 ms; display list 0.22 ms
  list feed.rows: 20 rows put in at 20; the row markup (news.rfml:31) made 3800 nodes, 0 went, in 1.20 ms
```

A page of rows that lands out of view should cost the rows' own boxes, not the nodes in them. Give the rows `content-visibility: auto; contain-intrinsic-size: auto <height>`, or use a virtual `repeat`. `crates/renderfi/examples/feed_bench.rs` measures a feed in all three forms (`RF_FEED_ZONES=1` prints every zone and the frame report).
