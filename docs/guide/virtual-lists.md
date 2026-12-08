# Virtual lists

A list of 100 000 rows does not need 100 000 sets of nodes. A **virtual list** builds only the rows near the view of its scroll container, and builds the others when they come into view. It is one building block: a `<repeat>` with `item-size`, `virtual` or `estimate-size`. The rows are plain markup with bindings, so they can be anything: a line of text, a card, a message, a photo.

Virtual lists are the renderfi Cargo feature `virtual-lists` (on by default; see [slim builds](slim-builds.md)).

| what you want | write |
|---|---|
| rows of one height (the fastest form) | `<repeat each={rows} item-size="24">` |
| rows of any height, measured as they come | `<repeat each={rows} virtual estimate-size="80">` |
| a horizontal list | `axis="x"` |
| a grid (rows side by side) | `lanes="4"`, or `lane-size="160"` for as many as fit |
| group headers that stick to the top | `sticky-field="header"` |
| a chat or a log that stays at the end | `stick-to-end` |
| more rows when the view comes near the end | `on-end-reached="feed.more"` |
| go to a row, also one with no nodes yet | `ui.scroll_to_index(list, index, ScrollToIndex { .. })` |
| what is in view now | `ui.virtual_range(list)`, or `on-range="list.seen"` |

## How it works

- The `repeat` is as long as all its rows together, so its scroll container scrolls as if every row were there, and the scroll bar is right.
- Only the rows in view and `overscan` lines beyond each end (4 by default) have nodes. Each row is placed with `position: absolute` at its offset. A scroll step that stays inside the overscan builds nothing.
- With `item-size` every row has that height and nothing is measured. With `virtual` each row is laid out and measured when it is built; rows not built yet count as `estimate-size` (0: the height of the first row measured). The scroll bar grows more exact as the user scrolls.
- The list keeps what the user looks at in place: when rows above the view get another height (they were measured, or their data changed), or rows are put in or taken out above it, the scroll offset moves with them. This is the CSS `overflow-anchor` behavior; `overflow-anchor: none` on the scroll container turns it off. As in a browser, a list at the very top (offset 0) keeps no anchor: rows put in above show. A list with `stick-to-end` (a chat) keeps its anchor there too.
- A list with signals costs only its visible rows: `set_list`, `splice_list`, `move_list_row` and `patch_row` touch only the rows that are built. A splice in the middle of 100 000 rows builds nothing unless the view shows it.
- Put the `repeat` in a node with `overflow: scroll` (with `axis="x"`: one that scrolls across). Without one, the window is the view. Do not give the `repeat` padding: pad the scroll container.

```html
<box style="flex-direction: column; height: 300; overflow: scroll">
  <repeat each={people} virtual estimate-size="56">
    <box class="person" role="listitem" style="flex-direction: column; padding: 8">
      <text>{item.name}</text>
      <text class="muted">{item.about}</text>
    </box>
  </repeat>
</box>
```

## The attributes

| attribute | default | what it does |
|---|---|---|
| `item-size` | 0 | when more than 0: the list is virtual and every row is this long along the axis (its height; its width with `axis="x"`). Nothing is measured |
| `virtual` | false | the list is virtual and rows may have any length: they are measured when they are built |
| `estimate-size` | 0 | the length a row counts as before it was measured. More than 0 also makes the list virtual. 0 with `virtual`: the length of the first row measured |
| `axis` | `y` | `y`: rows go down. `x`: rows go right, and the scroll container scrolls across |
| `lanes` | 1 | a grid: this many rows side by side in each line, of equal width. A line is as long as its longest row |
| `lane-size` | 0 | when more than 0: as many lanes as fit, each at least this wide (like `repeat(auto-fill, minmax(N, 1fr))`). Wins over `lanes` |
| `overscan` | 4 | lines built beyond each end of the view |
| `keep-rows` | -1 | rows that left the view and are kept with their nodes, out of the tree (see [Rows keep their nodes](#rows-keep-their-nodes)). -1: three times the rows built for the view, at least 64. 0: none |
| `sticky-field` | | the name of a field that is true on the header rows of groups. The header of the group at the top of the view sticks there until the next header pushes it out (one lane only) |
| `stick-to-end` | false | the list starts at its end, and while the view is at the end it stays there when rows are added or grow |
| `threshold` | 5 | how many rows from the end or the start count as near, for the next two |
| `on-end-reached` | | an action, sent as `end-reached` when the view comes within `threshold` rows of the last row. Once per length of the list. Payload: the number of rows |
| `on-start-reached` | | an action, sent as `start-reached` when the view comes within `threshold` rows of the first row. Once per first row. Payload: the number of rows |
| `on-range` | | an action, sent as `range` when the rows in view change. Payload: `"first last"`, the indexes of the first and the last row in view |

The `gap` of the `repeat` (its `row-gap` and `column-gap`) is the space between lines and between lanes. These three come with `update`, like the actions of a long press: take them with `ui.take_actions()` after the update.

## Rows of any height, and more at the end

```rust
// from: crates/renderfi/examples/guide_virtual.rs#feed
/// A feed: posts of any height. Only the posts near the view have nodes;
/// they are measured as they come, and the others count as 120 px.
/// `on-end-reached` asks for more when the view comes near the end.
const FEED: &str = r##"
<box style="flex-direction: column; width: 360; height: 480; overflow: scroll">
  <repeat id="feed" each={posts} virtual estimate-size="120" on-end-reached="feed.more">
    <box class="post" role="listitem" style="flex-direction: column; padding: 8; gap: 4">
      <text style="font-weight: bold">{item.author}</text>
      <text>{item.body}</text>
    </box>
  </repeat>
</box>"##;

/// Rows `from..to` of the feed (an app reads them from a server).
fn posts(from: usize, to: usize) -> Vec<Row> {
    (from..to).map(|i| Row::new(format!("p{i}")).with("author", format!("Author {}", i % 17)).with("body", "word ".repeat(5 + i * 13 % 80))).collect()
}

/// The app's loop: after each update, the actions; `end-reached` puts
/// the next page at the end of the list.
fn feed_actions(ui: &mut Ui) {
    for a in ui.take_actions() {
        if &*a.name == "feed.more" && a.event == "end-reached" {
            let have = ui.list_keys("posts").len();
            ui.splice_list("posts", have, 0, posts(have, have + 50));
        }
    }
}
```

- A good `estimate-size` is the height of a typical row. A wrong one only makes the scroll bar less exact until the rows are measured.
- A row may change its height at any time (an image arrived, text was edited, a part opened): it is measured again in the next update, and the rows below it move.
- The list sends `end-reached` once for each length. When the next page comes (`splice_list` at the end), it can send it again.

## A chat

```rust
// from: crates/renderfi/examples/guide_virtual.rs#chat
/// A chat: it starts at the end and stays there while new messages come,
/// as long as the view is at the end. Older messages put in at the start
/// (`on-start-reached`) do not move what the user reads.
const CHAT: &str = r##"
<box style="flex-direction: column; width: 320; height: 400; overflow: scroll">
  <repeat id="chat" each={messages} virtual stick-to-end on-start-reached="chat.older">
    <box class={["msg", item.who]} style="padding: 4 8"><text>{item.text}</text></box>
  </repeat>
</box>"##;
```

- `stick-to-end` follows the end while the view is at the end. When the user scrolls up to read, it stops; when the user scrolls back to the end, it follows again.
- Older messages go in at the start with `splice_list(path, 0, 0, rows)`. Scroll anchoring keeps the message the user reads in place, also at the very top (a browser keeps no anchor at offset 0; a list with `stick-to-end` does, so loading older messages never jumps).
- A chat with few messages starts at the top. To keep them at the bottom, put the scroll container in a column and give the `repeat` `margin-top: auto`, or use `justify-content: flex-end` on the scroll container.

## A grid

```rust
// from: crates/renderfi/examples/guide_virtual.rs#grid
/// A photo grid: as many lanes as fit, each at least 120 px wide, lines
/// 130 px apart (`gap` of the repeat). Only the lines near the view have
/// nodes.
const GRID: &str = r##"
<box style="flex-direction: column; width: 520; height: 400; overflow: scroll">
  <repeat id="photos" each={photos} item-size="120" lane-size="120" style="gap: 10">
    <box class="photo" style="border-radius: 6; background-color: #345"><text>{item.title}</text></box>
  </repeat>
</box>"##;
```

- Row `i` is in line `i / lanes`, lane `i % lanes`. With `virtual`, a line is as long as its longest row.
- When the scroll container gets wider or narrower, `lane-size` changes the number of lanes, and the first row in view stays in view.
- A wide table whose columns must be virtual too (thousands of columns) is a job for the [data grid](data-grid.md).

## Going to a row

```rust
// from: crates/renderfi/examples/guide_virtual.rs#jump
/// Go to row `index`, also one that has no nodes yet, and give it the
/// focus. Rows that are measured on the way move the target; the scroll
/// follows them until it rests on the row.
pub fn jump(ui: &mut Ui, list: NodeId, index: usize) {
    ui.scroll_to_index(list, index, ScrollToIndex { align: ScrollAlign::Center, behavior: ScrollBehavior::Smooth, focus: true });
}
```

- `align`: `Start`, `Center`, `End`, or `Nearest` (move as little as possible; no move when the row shows).
- `behavior`: `Smooth` glides (a jump with reduced motion), `Instant` jumps, `Auto` follows the scroll container's `scroll-behavior`.
- `focus: true` gives the focus to the first node of the row that can take it, when the row is built and the view rests. This is how the keyboard reaches a row that has no nodes yet (Ctrl+End to the last row, a search result).
- It works before the first update too: it is done after the first layout.
- `ui.repeat_row(list, index)` gives the first node of a row that is built (None for a row without nodes).

## The keyboard

- The row with the focus always keeps its nodes, also when the user scrolls far away, and so do the rows just before and after it. So Tab and Shift+Tab always find the next row.
- When the focus moves into a row that is not fully in view, the list scrolls it into view (`Nearest`), as a browser does for a focused element.
- Arrow keys, Page Up, Page Down, Home and End scroll the container as in any scroll container ([scrolling.md](scrolling.md)). To move a selection with the arrows, handle `on-key` and call `scroll_to_index` with `focus: true`.

## Screen readers

A screen reader must hear "row 5 001 of 100 000", not "row 3 of 20". Every row of a virtual list gets two properties on its first node:

| property | value | HTML |
|---|---|---|
| `set-size` | the number of rows of the list | `aria-setsize` |
| `pos-in-set` | the place of the row, from 1 | `aria-posinset` |

Give the rows a role (`role="listitem"`, `role="option"`, `role="row"`) and the scroll container the role of the list (`role="list"`, `role="listbox"`). The accessibility tree has `AccessNode::set_size` and `pos_in_set`, and the platforms get them (AT-SPI `setsize` and `posinset`, UI Automation `SizeOfSet` and `PositionInSet`, `aria-setsize` and `aria-posinset` on the web). Any node can have them; with the HTML preset `aria-setsize` and `aria-posinset` set them.

## Rows keep their nodes

Rows are keyed, as in every `repeat`. A row that leaves the view is not destroyed at once: up to `keep-rows` rows are kept with their nodes, out of the tree. When the row comes back, the same nodes come back, with all their state (a text field's text and caret, a component's state, a scroll offset, an open part). Nothing is built again.

The nodes of a row always show that row: they are never given to another key. So a binding never changes, and state can never show on the wrong row, a known bug of lists that reuse nodes by position. The state a user should keep after a row was destroyed belongs in the row's fields (`checked={bind item.done}`).

A row whose key leaves the list loses its nodes at once, kept or not.

## Virtual lists, content-visibility, observers and the widgets

- The rows of a virtual list are real nodes while they are built, so [observers](observers.md) work in them as anywhere: `in-view`, `on-intersect`, `content-width` and `<image loading="lazy">` in a row see the row while it has nodes. A virtual list needs no sentinel for loading more: `on-end-reached` is the sentinel. `on-range` tells which rows are in view without an observer per row.
- `content-visibility: auto` on rows that are real nodes skips the layout and the drawing of the rows out of view, but every row still has its nodes and its bindings. It is right for a long page of mixed content. A list from data is much cheaper as a virtual list. The numbers are below.
- The [tree view](widgets.md) and the [data grid](data-grid.md) have rows of their own: rows of a tree model, cells drawn by the widget. They keep their own windows: a few slots that show whatever row is at their place (a tree row has no key in a list signal). The data grid takes its row geometry from the same [`Virtualizer`](#the-virtualizer) as a virtual `repeat`.

## The virtualizer

`renderfi::Virtualizer` is the math of a virtual list without nodes, for a widget that draws its own rows: the length of every row (one for all, or one per row), the offset of a row, the row at an offset, the rows in a range, splices. Lookups cost O(1) while all rows have one length and O(log n) with lengths of their own (a Fenwick tree); a splice costs O(n) then.

| method | what it gives |
|---|---|
| `Virtualizer::new(count, size, gap)` | `count` rows of `size`, `gap` apart |
| `set_size(i, Some(len))`, `size(i)` | the length of a row (None: the estimate again) |
| `start(i)`, `end(i)`, `total()` | where a row starts and ends, the length of all |
| `index_at(offset)`, `range(from, to)` | the row at an offset, the rows `[first, last)` from `from` to `to` |
| `splice(i, remove, lengths)`, `set_len(n)`, `set_estimate(len)`, `set_gap(gap)` | changes |

## From C and the bindings

The attributes are properties as any other (`rfSetProperty`, markup). Two functions and three action events are the rest:

| C | Rust | what |
|---|---|---|
| `rfScrollToIndex(ctx, node, index, &info)` with `RfScrollToIndexInfo { align, behavior, focus }` | `ui.scroll_to_index` | go to a row |
| `rfGetVirtualRange(ctx, node, &range)` (`RfVirtualRange`) | `ui.virtual_range` | the rows in view and built, the offset, the length |
| `RF_ACTION_END_REACHED`, `RF_ACTION_START_REACHED`, `RF_ACTION_RANGE` | `Action::event` `"end-reached"`, `"start-reached"`, `"range"` | the events |

The bindings have them from the spec: C++ `ctx.scrollToIndex` and `ctx.getVirtualRange` (an `std::optional`), Swift `scrollToIndex` and `getVirtualRange`, AngelScript `scrollToIndex` and `getVirtualRange`, Python `lib.rfScrollToIndex` and `renderfi.get_virtual_range` (None for RF_EMPTY).

## What it costs

`cargo run --release -p renderfi --example virtual_bench` (100 000 rows with a title and one to four lines of text, a view of 700 px, release; a step is an update and a display list):

| form | first frame | scroll step 7 px | jump 20 000 px | a row put in the middle | a row taken out of the middle | nodes | heap |
|---|---|---|---|---|---|---|---|
| `item-size="40"` | 67 ms | 0.020 ms | 0.24 ms | 0.08 ms | 0.05 ms | 315 | 64 MB |
| `virtual estimate-size="40"` | 49 ms | 0.016 ms | 0.28 ms | 0.22 ms | 0.14 ms | 258 | 66 MB |
| 100 000 real rows with `content-visibility: auto` | 628 ms | 8.4 ms | 71 ms | 58 ms | 57 ms | 300 003 | 374 MB |

Most of the first frame and of the heap of a virtual list is `set_list`: the fields of 100 000 rows as signals. Measured on a Ryzen laptop.

- A virtual list costs what its view shows: the first frame, a scroll step and a splice do not grow with the list. Only `set_list` itself writes every row's fields as signals.
- With `virtual`, a jump measures the rows it comes to, so it costs a few more updates than with `item-size`.

## Porting from the web

| web | renderfi |
|---|---|
| react-window `FixedSizeList` (`itemSize`) | `item-size` |
| react-window `VariableSizeList`, TanStack Virtual `estimateSize` + `measureElement` | `virtual estimate-size` (rows are measured by themselves) |
| `FixedSizeGrid`, TanStack `lanes` | `lanes`, `lane-size` |
| `horizontal` / `layout="horizontal"` | `axis="x"` |
| `overscanCount`, `overscan` | `overscan` |
| `scrollToItem(i, align)`, `scrollToIndex(i, { align, behavior })` | `ui.scroll_to_index(list, i, ScrollToIndex { align, behavior, focus })` |
| `onItemsRendered`, `rangeChanged` | `on-range` |
| react-virtuoso `endReached`, `startReached` | `on-end-reached`, `on-start-reached` |
| react-virtuoso `followOutput`, `initialTopMostItemIndex={last}` | `stick-to-end` |
| react-virtuoso `firstItemIndex` (prepend without a jump) | nothing to do away from the top: scroll anchoring keeps the view; at the top with `stick-to-end` |
| `GroupedVirtuoso`, sticky group headers | `sticky-field` |
| `itemKey`, `getItemKey` | the row key of the list signal |
| `content-visibility: auto` | the same, or a virtual list for a list from data |
