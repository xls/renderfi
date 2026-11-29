# Porting gaps of APP NAME

Copy this file to `PORTING_GAPS.md` in the root of the ported app. Add one section per gap, when you find it. A gap is anything the web app does that the port cannot do the same way: a missing CSS feature, a missing API, a difference in layout that CSS cannot fix, a bug.

Put the inventory (see [inventory.md](inventory.md)) above the gaps.

## The rules for a gap

- **One gap, one section.** Give it a short name that says the web feature.
- **What**: the web feature, where the app uses it, and what renderfi does today (the warning or error text, word for word).
- **Workaround**: what the port does now. Write "none" when there is none, and say what the user loses.
- **Minimal example**: the smallest markup and CSS (or code) that shows the gap. It must load by itself. Someone who fixes renderfi starts from it.
- **Parity matrix**: the row of `docs/parity.md` that covers it, or "no row" (then the matrix needs one).
- Do not write a gap for a legacy feature (floats, table layout, quirks). Port it to Flex or Grid.

## Template of a section

```text
## <the web feature>

- Where: <screen or component>, <file of the web app>
- Parity matrix: <part and row, or "no row">
- Status in renderfi: missing | partial
- What happens: <the warning or error text, or the visible difference with the sizes of both sides>
- Workaround in the port: <what you did, or "none">
- What the user loses: <nothing | text>

Minimal example:

<markup and CSS, 20 lines at most>

Expected (browser): <one line>
Actual (renderfi): <one line>
```

## An example of a section

```text
## position: sticky inside a table header

- Where: the orders screen, OrdersTable.jsx
- Parity matrix: part 1, "position"
- Status in renderfi: partial
- What happens: the header row scrolls away. No warning.
- Workaround in the port: the header is a box above the scroll box.
- What the user loses: nothing

Minimal example:

<link rel="preset" href="html">
<div style="height: 100px; overflow: auto">
  <table><thead style="position: sticky; top: 0"><tr><th>Name</th></tr></thead>
  <tbody><tr><td>one</td></tr><tr><td>two</td></tr><tr><td>three</td></tr><tr><td>four</td></tr><tr><td>five</td></tr></tbody></table>
</div>

Expected (browser): the header stays at the top while the rows scroll.
Actual (renderfi): the header scrolls with the rows.
```

(The example above shows the form of a section. It is not a known gap of renderfi.)
