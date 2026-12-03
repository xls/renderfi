# Showcase bugs

Bugs found with the showcase: by the user, by the game HUD, and by an
audit of every live demo (`tests/audit.rs`: each demo in the dark and the
light scheme, through its control, Replay, stress x50 and reduced motion,
with every frame drawn from kept pieces and compared with a frame drawn
from scratch).

Status: **fixed** (the commit), or **open** (why).

## Reported by the user

| # | bug | status |
|---|---|---|
| 1 | Accordion: the first item opens too far, then shrinks back | **open**. The arrow is now an `svg` node whose picture comes from the CSS `icon` property (skinnable; the skinning guide says so). Not seen headless: the heights only grow and land on the measured end (test `the_accordion_opens_without_overshoot`, also with the system fonts). Needs a look in the window (GPU, frame clock). |
| 2 | Box properties: the radius tile shows a round ring around a square box | **fixed** (c82b0dc5). Not the shadow ring: the tile's own 1px border, with radius 55, around an inner box that was not clipped. Browsers draw the same; the tile now clips its inside (`overflow: hidden`). |
| 3 | Font size: the text aliases while its size animates | **fixed** (the commit 'Text that moves or grows is drawn off the pixel grid'): while a node's layout animates (font-size, width, ...), it and what is in it are drawn off the pixel grid: boxes are not snapped, text is unhinted and placed on quarter pixels in both directions. At rest, sharp and hinted again. The glyph cache keys gain a vertical quarter pixel (at most 4 more variants of a glyph while it moves). |
| 4 | Every easing: mark the back curves as overshooting on purpose | **fixed** (c82b0dc5) |
| 5 | Reduced motion stops all CSS animations (the spinners) | **fixed** (merge of the reduced-motion branch). The stop came from the showcase's own rule. Now `@media (prefers-reduced-motion: reduce \| no-preference)` follows `Ui::set_reduced_motion`, and each demo says what it does with less motion. |
| 6 | Pulse: the ring is not centred on the dot | **fixed** (rf-layout: an absolute child with no insets sits where its flex parent aligns it, CSS Flexbox 4.1) |
| 7 | Buttons: the ripple is a circle fading in the middle | **fixed** (merge of the press point branch): a press gives `--rf-press-x`/`--rf-press-y` (px in the node's own box) to the nodes an `:active` rule styles; the ripple starts there, grows to cover the button and fades, clipped to its corners. Open: a very short click makes it jump to full size before it fades, because a transition starts from the last target style, not from what an animation showed (CSS says the latter). |
| 8 | Filtered grid: cards fly around | **fixed** (merge of the layout glide branch): `transition: layout 250ms` glides a node to its new place (paint only); the demo fades cards out in place, then the rest glide. |
| 9 | Snapping carousel: no mouse drag | **fixed** (merge of the scroll-drag branch): `scroll-drag: mouse` on any scroll container, with fling and snapping, and a 4 px threshold so clicks still work. |
| 10 | Sticky headers draw over the scroll bar | **fixed** (92af8209): a sticky node without a z-index is drawn in its scroll container, before the bar. |
| 11 | aspect-ratio: centred text jitters while the box animates | **fixed** (same commit as 3): this holds for every alignment, since the whole subtree of a node whose layout animates is drawn off the grid. |
| 12 | Card component: the text is blurry when scaled up | **open**. (Text under a still transform that scales is unhinted, as before; it is drawn for that exact transform.) Headless, the transform is marked still at rest (test `a_transform_at_rest_is_drawn_sharp`), so text goes through the sharp path. Text at scale(1.02) is unhinted, which may be what looks soft. |
| 13 | Masks: the text of the list does not fade out | **fixed** (the commit 'Showcase: its own rules start at an id'). The mask was drawn right on every backend (CPU, Vulkan; the same layer code feeds D3D12, Metal and WebGPU). The showcase's own `.list` rule (the list of demos: `flex-grow: 1`) also matched the demo's `.list`, so the list grew to the stage's height and all its lines sat in the opaque 60% of the mask. The same leak gave the container demo's `.handle` a height of 5, and touched `.bar`, `.side`, `.body`, `.title` and `.grow` of other demos. The showcase's rules now start at an id. The shine was as wide as the stage, so the mask (200% of that) was over the text a short time only; it is now as wide as its text (`align-self: flex-start`). Tests: `the_mask_demo_fades_the_list_and_sweeps_the_shine`, and on each GPU `a_masked_subtree_fades_its_children_and_text`. |

## Found by the game HUD

| bug | status |
|---|---|
| A blurred or spread box-shadow on a box with no background | **fixed** (621240dc): a see-through box shows its shadow only outside (CSS), drawn on the four sides around the box. |
| `background-gradient-to` with a transparent end turned the gradient off | **fixed** (621240dc and the next commit): `transparent` is a gradient to transparent, `none` turns it off (the Harbor skin uses `none` now). |
| An opaque tooltip showed the slot text of a panel that ran a transform animation | **open**: not reproduced on the CPU renderer: the test `an_opaque_tooltip_covers_a_panel_that_ran_a_transform_animation` (kept pieces and damage, every frame) passes, and the HUD's own `--shots` inventory scene with the panel's `rise-in` animation put back shows the tooltip whole. If it is real, it is in the GPU path or the window's frame order. |

## Found by the audit

| bug | status |
|---|---|
| Transform demo: the scale shape is a tall bar | **fixed** (c82b0dc5): its class `grow` is also a class of the app's sheet (`flex-grow: 1`). |
| Gap and flex-grow: the bars are 24 high, not 70 | **fixed** (c82b0dc5): the skin gives buttons a height; the bars take `height: auto` (as in CSS). |
| Stale pixels | none found: on the CPU renderer, the frames drawn from kept pieces and with damage match frames drawn from scratch in all 38 live demos, both schemes. |
| Typewriter: the caret blinks between full and half | open (demo): `steps(2)` from 1 to 0 gives 1 and 0.5, as in CSS. |
