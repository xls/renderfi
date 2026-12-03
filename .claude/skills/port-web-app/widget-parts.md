# Page rules and widget parts

renderfi has no wall around the inner parts of a control, as a browser has. The page's CSS reaches them: the `date-input` inside a date field, the `combo-arrow` of a combo-box, the `slider-thumb` of a range. Each part has a `part` attribute.

These page rules reach parts:

- `*`, `body *`, `.app *` and the reset `*, *::before, *::after { ... }`.
- Bare pseudo-classes: `:hover`, `:focus-visible`, `:checked`. Example: `:hover { background: ... }` colors the button of a date field under the pointer. Before gap 592, `:focus-visible { box-shadow: ... }` drew a ring round the inner field of a date field.
- Attribute selectors that a part has (`[class]`, `[part]`), and the type of a part (`slider-thumb`).

`div`, `span` and `input` do not reach parts: a part is a renderfi node type, not an HTML element.

The fixes:

```css
*:not([part]) { margin: 0; padding: 0 }
body *:not([part]) { box-sizing: border-box }
:focus-visible:not([part]) { box-shadow: 0 0 0 2px #2563eb }
date-picker::part(input) { padding: 0 8px }
```

The checklist:

1. Turn on the part report: `ui.set_part_reach_report(true)`, or `RF_PART_REPORT=1`.
2. Load each main screen. Hover, focus and open its controls.
3. Read the notes: in the log (source `css`, the inspector's console) or from `ui.rules_reaching_parts()`. Each note names the rule, its file and line, the part and the widget.
4. Fix each note in the port's CSS. Add `:not([part])`, or style the part on purpose by its part name (`widget::part(name)`).
5. Do it again until the report is empty. Keep `rf_testkit::assert_no_page_rules_reach_parts(&ui)` in the test of each screen.

Details: "Page rules and widget parts" in [porting-from-the-web.md](../../../docs/guide/porting-from-the-web.md#page-rules-and-widget-parts).
