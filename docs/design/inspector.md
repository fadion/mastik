# Inspector cards

The inspector's cards for v1 tools: Transform (single and multi), Position, Item and Container,
the frame cards, Effects, Credit, Export, Appearance, Fill and Stroke with their mixed states, Group
Colors and Missing fonts. The Type card is in `type-panel.md`.

## 9.4 v1 tools — inspector

### Card order and composition

- **Every state starts at its identity card** (or the page card). Everything below is the Design
  cards; in prototype mode (`MastikApp::prototype_mode`, switched from the top bar) the inspector
  shows the Prototype cards instead, described in `prototyping-authoring.md`. The mode is
  remembered per document by the library, as its camera is, and survives a change of selection;
  each tab shows its own.
- **Nothing selected:** the current page — a page card in the identity card's place (`page_header`: the page's name, renamed here as in the Pages section; *Page n of m*; its mode rows (`styles-variables.md`, *Frame mode rows*); the *Draft* switch; no eye or lock, a page not being a layer), then its Appearance card (the page's ground as drawn, the theme's canvas for a page with no colour of its own; picking writes `SetPageGround { ground: Some(..) }`, and the reset clears the page's own colour with `ground: None`, dead while it has none), then *Missing fonts* while the document has any.
- **Single layer:** identity, *Frame templates* (frames only), Align, Transform, Position, Item, Container, *Layout grid*, Appearance, Type (text), Fill, Stroke, Effects, *Credit* (only on a layer carrying one), Export.
  - A group's or a frame's identity card carries a row under the boolean row: *Resize to fit content* (`build::fit_frame`) at its end, and a dropdown filling the rest. The button moves the frame to its children's union and gives it that size, every child left where it is drawn (a pinned child's insets re-derived by the commit's `keep_insets`; a slice lends no bounds). It is disabled, with the reason, on a group (which always fits), on a frame with a layout (which sizes itself through `fit-content`, so fitting it is a layout edit), on an empty frame and on one that already fits.
  - The dropdown, *Frame* / *Group*, shows the container's kind and turns one into the other (`identity_kind_row`, `MastikApp::convert_container`, `build::convert_container`): the new container takes the old one's slot, name and every layer setting both kinds hold (its HTML element and address, layout-item settings, insets, pivot, bindings, blend, effects, exports, mask), the children keep their ids and places, a group becomes a frame of its own box (masked runs cut to their mask, slices left out) with no fill and no clip, and a frame's own fills move onto a *Background* rectangle under its children and its strokes onto a *Border* rectangle over them, the order a frame paints in, its clip and layout dropped. A main, a layer in a main, an instance and a component set are refused, since their copies link to the node a conversion replaces; so are an empty group, an empty unpainted frame, a frame that sets a variable mode (only a frame may, and dropping it would recolour what it holds), a chart (*A chart stays a frame: flatten it first*: a chart is a frame its description regenerates, which a group could not hold), a mask group and a group inside a boolean or a mask (`build::convert_container_refusal`), the dropdown disabled with the reason.
  - **Element** (`identity_element_row`): the HTML element code export writes the layer as (`core-model.md`, `element`), under the *Frame* / *Group* row, or under the boolean row on any other kind. A full-width `ComboBox` whose face is `icon::CODE`, the element's name and its tag (`ui::glyph_text_and_tag`: *Header `<header>`*; *Automatic* shows `element::automatic_tag`: `div` for a frame, a group or a text, whose paragraphs are `p`s inside it, `li` in a list, and no tag on a shape, which may be an `svg`, an `img` or a box); its rows are bare `ui::menu_row`s, the current one lit (`MenuRow::selected`) rather than ticked, *Automatic* then the kind's elements, each with its tag in the accelerator column, a choice `element::refusal` refuses dimmed with the reason as its tooltip. On a variant root or a set it writes every root (`element::set_ops`). Undo step *Element*. Disabled with the reason on a kind offered none (`element::kind_refusal`) and on a layer an instance copies from its main (*Set on the main component — “‹main›”*), whose element is the main's. A slice shows no row.
  - A Link adds an address row under it: `ui::text_field_glyph` with `icon::LINK_SIMPLE`, applied when it loses focus, `Escape` abandoning what was typed (`ui::defocus_commits`), undo step *Link address*. An address `element::is_href` refuses is kept as typed, ringed, with *Not an address a link can take* under the field (the shared refused look, `app-chrome.md`), and nothing is written. What was typed is a `ui::Draft` (`href_edit`), dropped if the selection moves on mid-typing.
  - A slice is a box and what it exports, so it shows identity, Transform (position and W/H; `edit::resizable_size` counts it a sized kind) and Export, nothing else.
- **Multi-selection:** the whole inspector, not a count. Transform, Appearance, Fill, Stroke, Group Colors and Export, all on §5.7a's bulk builders, so the app, MCP and CLI agree on what "set the fill of these" means.
  - Text layers add the Type card (the several-layer card writes per layer, §15 D1077). Frames add *Frame templates* and *Layout grid*. Pinnable layers add Position; frames, groups or children of laid containers add Container and Item.
- **"Mixed" is a panel, not a label** (§15 D53). Every control with room says *Mixed*; only controls too small show a dash (§15 D130): `ui::Swatch::Mixed`, a 16px chip, `ui::segment_mixed`.

### Transform (single layer)

**W and H for kinds with no authored size.** `Path`, `Boolean` and `Group` show W/H, with
`inspector_single`'s `size0` falling back to `preview_local_box`, the box the canvas handles use.
An empty group shows no row.

- **The write.** An authored `size` is replaced. Anything else goes through `edit::resize_box_to`, which puts a pointer at the corner the new box wants and calls `edit::resize_layer`, the bottom-right drag's path, so a typed number and a dragged handle mean the same thing. It asks for geometry only, with no modifiers; the proportion lock is applied to the target size first, and passing `keep_ratio` too would apply it twice.
- **Committed values.** Box and transform come from the committed tree, not the preview, so a scrub does not compound.
- **`Line` and `Arc`** have no W/H. They show one full-width **`L`** row (a line's length, an arc's chord), written through `edit::move_line_end`, anchoring the start point; a `Spiral` has an authored size and shows W/H.

**The proportion lock** is a 28×28 `link-simple` button after W and H (broken chain unlocked, whole
chain locked); W is exactly X's width.

- Editing either field scales the other by the aspect measured before either was touched.
- **Stored on the node** at `Node::proportions_locked` (§5.3) and saved, because it is a constraint on gestures. It reads `DisplayNode::proportions_locked()` and commits `SetProportionsLocked` straight through `session.commit`, a toggle with no valve. The per-corner radius disclosure is view state in `MastikApp`.
- `canvas::keep_ratio` is the lock XOR Shift, so Shift on a locked layer releases it. Snapping always applies, and the aspect constraint is applied to the snapped pointer: the constraint wins.
- **Over a set,** the lock reads as all-locked through `edit::proportions_locked` on the whole selection; an empty selection is not locked. Users: handles, multi W/H, `Ctrl`+arrows, the multi chain button.
- The numeric doors pair through `edit::paired_size`, not the handles' `Resize` flag, which takes the larger factor and would refuse a one-axis shrink.

**Sizing modes on W/H** (`layout::size_modes`). The unit is a menu: `px` always; `fit-content` for a
frame with a layout; `auto` for a group with one; `%` for an in-flow kind that layout can resize;
*Ratio* for any kind with a stored size (`container::holds_ratio`: frames and shapes, not text).

- A keyword side shows the size it resolved to, with the keyword where the unit goes. The menu opens under the unit (`ui::value_field_unit`).
- **Picking a mode** (`layout::size_mode_tx`) moves nothing: it converts what the axis *specifies* (a number as is, `auto` as the stored size, the drawn size only under a keyword). Picking the lit row does nothing, so a re-pick cannot rewrite `33.33%` as `33.3%`.
- **`px`** writes the picked axis only. For text it goes through `baked_ops` and keeps the stored mode: W gives an auto-width label `AutoHeight`, H fixes the box.
- Typing writes px, or `%` in `%` mode; a click in and out writes nothing; a typed size keeps a text's stored sizing mode.
- **Ratio** (`layout::side_mode`): picked on one side, it holds that side to the other at the drawn W : H; picked on W while H holds it, it moves to W; any other mode on that side takes it off. The field shows the ratio (`container::ratio_words`, `16 : 9`, or a decimal where no fraction with a denominator up to 32 names it) and takes `16:9`, `16/9` or `1.78`; scrubbing steps the quotient by 0.01. The hover names the side's drawn size. Typing the other side resizes both.
- The lock is disabled while either side is a keyword or `%`, with the reason on hover. While either side is a ratio it is not drawn, since the ratio holds the proportions itself, and H takes its width. Multi W/H are plain fields.

**X/Y of an in-flow item are disabled** with the reason on hover: its container places it, and
`keep_flex_sizes` drops a typed translation. On the multi card they are disabled while any outermost
member is in flow. The hover suggests dragging only when every member is an in-flow item of one
container (`inspector::drags_as_a_block`). `inspector::laid_out_xy` answers both gate and hover.

**The Scale row** appears only while the Scale tool is held: a percentage in W's slot, with `0.5x`
and `2x` buttons filling the row.

- It passes `edit::Scaling::Photographic`, so strokes, radii and font size scale with the layer. Every W/H path passes `Resize::geometry`.
- **No stored scale.** The field is a verb with a live readout: it applies against the committed box every frame and returns to 100 when the valve closes or the row disappears. The write is `inspector::scale_tx`, resizing the union from `Handle::BottomRight` so the top-left holds, through the ordinary edit valve.
- During a canvas Scale drag it reads `canvas::live_scale_pct`, the geometric mean of the previewed and committed factors, and commits nothing.
- `0.5x`/`2x` are `ui::label_button` at `FieldButton::Off`, straight to `commit_edit`; never shown as selected.
- **Named rows.** Because the row comes and goes, every row from it downwards is drawn through `inspector::transform_row` and identified by name; positional ids would renumber and lose half-typed `DragValue` state.

**Rotation and skew** share a row at X/Y widths. Below, five equal buttons (`ui::field_button_sized`):
turn 90° counter-clockwise, turn 90° clockwise, flip H, flip V, *Repeat…*. The last
opens and closes the Repeat card (`tools.md`), On while it is up and Disabled with
`repeat_refusal`'s reason as its tooltip. It wears the glyph of the way it opens on
(`repeat::way_glyph` of `repeat_door_way`), as that way's palette row does.

- **Skew** is clamped at `edit::MAX_SKEW` (±89°), with the `SKEW` glyph. It reads `build::Basis::of` and rebuilds by replacing `skew` alone, keeping `angle` and `mirror` and multiplying the residual world-basis scale back on.
- **Rotation** shows `Basis::of`'s angle at rest, a latched number during a gesture (§15 D206). It writes by composition (`inspector::turned_about`, `rotate_about · old_world`), never by rebuilding, which would spin a mirrored layer past ±90°. A `Line`'s or `Arc`'s rotation is the world-space start→end angle, written as the delta (typed minus shown) about the pivot.
- **No `-0°`.** `inspector::shown_degrees` snaps magnitudes under 1e-9° to +0. Tests assert `is_sign_positive`, because `-0.0 == 0.0`.
- **Quarter turns** go through `edit::rotate_node` about the pivot read from the committed tree (adding 90 to the field is wrong for mirrored and sheared layers). Mirrors use `build::flip`. Both cards draw the row through `inspector::quarters_row(TurnScope)`.

### Transform (multi-selection)

**Position and size describe the union box; rotation and skew describe the layers.**

- **X/Y/W/H** move and scale the union, every member following. Scale % also acts on the union, about its top-left.
- **Rotation/skew** show the shared value or `Mixed`. Dragging nudges every layer by the same amount; typing sets each absolutely. Both act about each layer's own origin, placed set origin or not; turning the set about its origin is the canvas ring's, and the quarter turns' while one is placed. Skew clamps to `MAX_SKEW`.
- Rows match the single card, named. **Quarter turns** (`inspector::rotate_selection_quarter`) turn each layer about its own origin in one transaction and stay live over a mixed rotation; with the set's origin placed (`tools.md` *The transform origin*) they turn the set as one arrangement about it. **Mirrors** use `build::flip` about the union centreline, or `build::flip_about` through a placed set origin. The tooltips say which: *— each layer about its own origin* / *— the selection about its origin*, *— the selection swaps sides as one arrangement* / *— the selection swaps sides about its origin*.
- **The chain button** shows whole only when every member is locked; a press drives the set to `!all_locked`. **The pivot toggle** is live and toggles the same `show_pivot` as the single card's, arming the set's origin on the canvas; tooltip *Move the selection's transform origin — the point rotation and mirroring turn it about*.
- **Cost guard.** The six fields build a transaction only while mid-edit, because `resize_selection` recurses through every descendant. X/Y/W/H return an empty transaction when nothing changed; W/H compare after `paired_size`.

### Position (§5.3c)

Offered for layers whose parent is an `Artboard`, or a `Group` with `display`, and whose kind takes
insets (`inset_subjects`). A laid group's child is measured against the group's laid box
(`inset_placement`, through `preview_frame`). Each edit applies to every subject at its own distances.

- **Pin diagram**: one of three equal columns, as wide as each field beside it and each button below, so the card's three columns line up; two field rows tall, a little wider than it is tall. A well with the layer at its centre and four struts, no container outline. A pinned edge is solid accent, an unpinned one dashed and faint, an edge pinned between two auto margins solid `color::MEASURE`. Clicking the band between the layer edge and the well pins or unpins that edge where it is (`container::with_edge`).
- **Four fields** (L/R over T/B). A pinned inset shows in its own unit with an accent edge and a clickable `px`/`%` suffix that converts without moving anything; a unit switch converts existing pins and never makes one (`inset_flip_ops`). An unpinned edge reads `auto` with its current distance underneath; typing or dragging pins it in px through the valve, after writing the item's drawn placement so the other axis holds (`typed_inset_ops`). A field only clicked through pins nothing.
- **Default hold.** Outside a layout, top and left are held by default: an axis with neither inset keeps its offset from the container's top-left. It shows as held (solid strut, distance with no unit) without writing an inset. Clicking a held strut pins it; pinning the opposite edge ends the default.
- **Centre buttons**, one per axis: both insets at their current distances plus `margin: auto`. Off unpins the end edge and the margins.
- **Badge.** The *Absolute* header badge (`ui::section_head_badged`) shows only inside a container with a layout, with the selection not mixed and the insets authored.
- **Baked placement.** Every pin, unpin, centre and *Scale* commit also writes where the layer is drawn into its stored transform, and for a stretched layer its stored size (`baked_placement`), so unpinning never jumps. Taking an in-flow item out of a hugging container re-pins it against that container's post-edit box (`kept_in_place`), so it never moves; a plain group or boolean is re-pinned from its contents' box with `container::inverse_group`, as `place_group` reads it back.
- Reads `DisplayNode::insets`.

### Item and Container (§5.3c)

The order is Transform, Position, Item, Container, Layout grid: from the layer in its parent to its
children. Subjects come from `item_subjects` and `container_subjects`, on `frame_subjects`' rule.
Labels use CSS names in sentence case (*Justify content*, *Flex start*), with lower-case units.
Flex's and grid's alignments are the exception: pictures with dots (`panels/layout/flow.rs`,
`panels/layout/grid/map.rs`), the CSS words in their tooltips.

**Container.** `display` is a segmented row: `none` / `flex` / `grid`.

- **Under `flex`:** direction and wrap with per-cell tooltips (`ui::segmented_tipped`); then the flow well, its readout, *Spread* with *Stretch* and *Baseline*, and *Lines* (below); two gaps under the eyebrow *Gap*, each named by its glyph and its tooltip, no trailing word; padding under *Padding*, as two paired fields that open to four, the pairs wearing `SIDES_LEFT_RIGHT` and `SIDES_TOP_BOTTOM` (the four wear `SIDE_*`, the button that opens them `SIDES_SEPARATE`). The first pair is exactly half the row and the second the rest beside the button, so the split lines up with the halved rows around it, as the Transform card's W and H do. Grid's *Gap* and *Padding* are the same rows.
  - **The flow well** (`ui::flow_well`, `WELL_H` 112) draws the flex model, not the frame: generic boxes (`flow::stand_ins`, three of unlike sizes on one line, seven smaller ones once wrapping so *Lines* has two lines to move; shorter along for a column) laid out by the first container's own direction, wrap, alignments, padding and gaps (`flow::picture`), the padding and gaps drawn up to 14 and 10 (`as_drawn`) so the boxes keep room to move, the padding as a tinted edge. It is not a preview: the frame is on the canvas beside it, and the real children laid out again at the well's width would break their lines where the well's width does, not where the frame's does (the Item card's picture scales their laid boxes instead). A disagreeing selection draws its first container, faded.
  - **Nine dots over it set `justify-content` (along) and `align-items` (across) in one click**, placed in the frame's own left, right, top and bottom (`flow::dot_places`): a column turns the axes, a reversed direction mirrors along, `wrap-reverse` mirrors across, as CSS swaps cross-start and cross-end. Lit dots show where the children sit (a spread justify lights every dot along the flow at its place across, a stretch or baseline every dot across at its place along), half-lit where the other axis is mixed. A pick keeps a spread justification spread; one changing both is one step *Alignment*, else *Justify content* or *Align items*. The well is one focus stop, and the arrows move the lit dot.
  - **The well is also a handle.** Its boxes sense nothing; the padding bands and the gaps between boxes and between lines scrub at the padding and gap fields' rate (`Scrub::whole(0.5)`), inward growing a padding side, measured from the committed number (the card's values carry the valve's preview, which would add the drag again every frame), through the valve as one step; a band writes the padding pair unless the sides are apart. A bound number's band is not dragged and is tipped *Bound to ‹var› — detach to edit here*.
  - **The readout** (`READOUT_H` 34) says it in words, two lines at most cut with an ellipsis and whole in its tooltip: *Left to right, packed at the left, centred top to bottom.*; over a disagreeing selection *These frames are aligned differently. Drawn: ‹name›, 1 of N.*
  - **A row of *Spread*, *Stretch* and *Baseline*.** *Spread* is a four-cell `ui::segmented_marked` (packed, `space-between`, `space-around`, `space-evenly`, its pictures turning with the container through `layout::Orient`, a transpose and a mirror, never a rotation); packed keeps a packed justification where a frame has one. *Stretch* and *Baseline* are `ui::field_button_drawn` toggles; a lit one clicked goes back to `flex-start`.
  - **Lines** is a full-width seven-cell segmented under its own `ui::labelled` eyebrow of every `align-content`, disabled with *Needs wrap — lines only exist when the children wrap* until the children wrap, and live while it carries an override mark so the mark can be reset.
  - **Each override mark sits on the one control that shows its value**: a spread justify on *Spread*, a stretch or baseline on its toggle, a packed justify and a placed align on the well (its dot at the well's top right, its reset on the well's right-click menu).
  - The well and the readout are fixed and *Lines* is always there, so the card never changes height as values change.
- **Under `grid`** (`panels/layout/grid.rs`, `grid/map.rs`): `grid-auto-flow` (*Row*/*Column*); then *Tracks* (the map, its readout, the counts, the picked track's fields), the alignments (*In each cell*, *Tracks in the frame*, *Columns*, *Rows*; no *Alignment* eyebrow over them, as flex has none), *Gap*, *Padding*, and the *As CSS* fold. The tracks are drawn, not listed.
  - **The track map** (`ui::track_map`, `MAP_H` 174, the chips' strips 34 across and 24 down) draws the first container's laid tracks (`laid_grid`) at their laid proportions (`map::lay`: 3pt between tracks whatever the gap, none under 10pt), each template entry's size a chip on its edge, columns on top and rows on the left. A repeat is one chip over the tracks it makes (*auto-fill · 100 · 3 now* for one that repeats to fit); `fr` chips are tinted. Implicit tracks after the template draw fainter under a faint `auto` chip, whose click writes it and those before it into the template as `auto` (*Add column track* / *Add row track*). An axis with no tracks draws one empty track under a `none` chip, whose click adds `1fr`. Leading implicit tracks (negative lines) are not drawn: CSS's line 1 is the map's first track. Past 24 tracks a side (`MAP_MAX`) the map says *Too many tracks to draw*. The cells are dashed; the children are drawn numbered in child order where the layout placed them (`LaidGrid::areas`), sized by their alignments (an item's own over the container's), and sense nothing, as the flow well's boxes do. A selection disagreeing on tracks draws its first grid faded, its chips dead.
  - **A chip picks its track**: the chip is ringed and the track's fields show under the counts, beneath an eyebrow naming it (*Column 2*) with *Remove* at its right (`ui::labelled_act`, tipped *Remove this track — column 2*, step *Remove column track*). A keyword (`auto`, `min-content`, `max-content`) is the kind dropdown alone, full width; `px`, `%` and `fr` put the dropdown at half width beside the number; `minmax` and the repeats keep the dropdown full width with the function's fields on a second row: `minmax`'s ends half width each, prefixed *Min* and *Max*, a count repeat's count (×) half width beside its track, an automatic repeat's track across the row. The fields sit in the card, not a popover, because the kind and unit menus are popups themselves and popups do not nest. The pick starts on the first column, else the first row. A drag along the edge reorders the entries (`InFlight::track_drag`, `paint::forward_landing` over the chips' own rects; a right-click cancels it through `cancel_gesture`, and `end_released_gestures` ends it at any release), one step *Grid columns* / *Grid rows*, the moved track staying picked. The edge between two neighbouring `px` chips is a handle of its own (a resize cursor and an accent line down through the grid): dragged, the two tracks trade size in whole px, their sum kept and neither below zero, so the rest of the grid stays put and the line follows the pointer at the map's scale (read with the pair, from the committed grid, when the drag starts). Previewed through the valve, one step *Grid columns* / *Grid rows*. An edge beside any other kind is not a handle: one side would have no px to give.
  - **Paint areas** is a word act at the right of the *Tracks* eyebrow (`ui::labelled_act`), reading *Done* while painting; `Escape` also leaves. It is disabled with its reason without both a column and a row, past `MAP_MAX`, or when the selection disagrees on areas. While painting the grid senses drags (the gestures are *Named areas*' in `layout.md`) and the areas are washed and named; otherwise they are outlined. The areas' override mark is the map's: its dot at the top right, its reset on the map's right-click menu.
  - **The readout** (two lines, 34): *3 columns, 2 sharing what is left × 2 rows, filled row by row. Items fill their cells.*; over a disagreeing selection *These grids have different tracks. Drawn: ‹name›, 1 of N.*
  - **The counts** are two scrubbable `value_field`s on one row, half width each, prefixed *Cols* and *Rows* (`Prefix::Label`; `map::count_field`, 0 to `COUNT_MAX`). More copies the last size (`1fr` to an empty list); fewer drops tracks from the end, a count repeat losing one repeat at a time, and shrinks the areas over the cut tracks (`map::resized`). Off, reading *fit*, while a list repeats to fit, since a new entry could not stand beside the repeat; off, reading *Mixed*, over a selection that disagrees on tracks; each tipped with why. Each list's override mark is on its field. One step *Grid columns* / *Grid rows*; a scrub previews through the valve.
  - **The alignments** are two `ui::flow_well` pictures (70 tall, half the row), each under its own eyebrow, left-aligned, with a two-line readout beside it as the Item card's *In its cell* has. *In each cell*: one item in a dashed cell, whose dots write `justify-items` and `align-items`, beside *Items fill their cells.* or *Items centred across and at the bottom of their cells.*; under it a row of four word toggles (`field_button_drawn`): *Normal* (both `normal`; clicked off, both `start`), *Fill width* (`justify-items: stretch`), *Fill height* (`align-items: stretch`) and *Baseline* (`align-items: baseline`), a lit one clicked going back to `start`. *Tracks in the frame*: a 2 × 2 block, whose dots write `justify-content` and `align-content`, beside *Columns at the left; rows fill the height (fr).* Then *Columns* and *Rows*, each a full-width five-cell segmented under its own eyebrow (packed, `space-between`, `space-around`, `space-evenly`, `stretch`), disabled on an `fr` axis with *An fr column takes the free width — there is nothing to spread* (or the row's). A dot changing both is one step *Alignment*. On an axis where an `fr` track takes the free space, the content picture's boxes fill that axis, its dots there are all lit, a pick leaves that axis alone, and an amber `ui::note_line` after the spreads says so (*Left to right does nothing: an fr column takes the free width*, or the rows' or both). Each override mark sits on the control that shows its value: a picture for start, center or end, else the toggle or the spread. A held `justify-items: baseline`, which no control offers, is drawn as start and keeps its mark on *In each cell*.
  - **As CSS** (`map::CSS_FOLD`, closed at first through `MastikApp::collapsed_panels`' starting set) holds the *Columns*, *Rows* and *Areas* lines: applied on a committing defocus, never on `Escape`, a refusal as a `ui::note_line` in the danger ink under its line, and the amber repeats-once note. It opens by itself and cannot be closed while the selection disagrees on tracks or areas, or a list has more than 12 entries (`CSS_OPENS_PAST`), so every size stays readable somewhere. Folded, a refusal from a chip's fields or from painting an area shows under the fold.
- Switching between flex and grid keeps padding and gaps. Picking *Grid* writes two `1fr` columns and an `auto` row per two children, at least one (`new_grid`), so the map has tracks the moment it appears.
- **Flex on a container with none reads the layout from where the in-flow children sit** (`build::flex_from_placement`). Each child's slot is its unrotated box where the layout would place it (`container::slot_of`).
  - Direction: row unless the slots' centres spread further in y than in x.
  - Gap: the mean gap between consecutive slots, on the main axis's gap only. Padding (a frame): the distances from the edges of the box it is laid out at (a parent's stretch included) to the slots' union. Both clamped at 0 and rounded to whole px. A flow holds one gap, so only evenly spaced children stay put: uneven ones are re-spaced at the mean, and overlapping ones are laid end to end.
  - `align-items`: the cross start the slots share, else the centre, else the end, else start. Never `stretch`, which would resize the children.
  - The in-flow children are reordered into main-axis order (ties by cross start) within the places in-flow children held; out-of-flow ones keep theirs. No reorder when a child is a mask, since a mask masks what is above it.
  - A group gets no padding. A laid group's box starts at its origin, so the group moves to the slots' union corner and every child back by it; without that the content jumps to the group's origin (`flex_from_placement_reads_a_column_in_a_group`). A group in its parent's flow is placed there and is not moved.
  - *Add flex layout* (`Shift+A`, `MastikApp::add_layout`) is the same reading without the card: on every selected frame and group with no layout, or, when the selection holds any other layer, on a frame wrapped around it (`build::frame`), in one undo step.

**Item.** In flex (`flow::item_well_rows`, first in `flex_item_rows`):

- **The parent's picture** (`ui::parent_well`, `ITEM_WELL_H` 64, full width), read-only: the parent's in-flow children at their laid boxes (preview local transform × local box), the parent's box scaled to fill the well on each axis with a 6pt inset, as the grid map lays its tracks. Unlike the Container's well it lays nothing out again, so its lines break where the frame's do. The subjects are lit, siblings grey. Each child's base size (`base_size`) is its basis, or under `auto` its width or height, held to its px max then px min; a text's or hugging frame's auto size is its laid size, so it never reads as grown. Growth past the base is hatched at the end of the flow it grew toward (a reversed direction mirrors it); a child laid below its base is amber, a selected one keeping its accent outline. Tipped *‹parent›, its parent. Solid is each child's base size; hatched, the free space it grows into; amber, a child squeezed below its base*.
- **Its readout** (`READOUT_H`, two lines), from the laid sizes, led by the layer's name: *Search: 60 to start, then takes all the free width.*; beside other growers *grows 1 against Main's 2, so it gets a third of the free width* (or *against the 3 others' 4*; a share is *half*, *a third*, *two thirds*, *a quarter*, *three quarters*, else a percentage); *160 wanted, squeezed to 76 because it may shrink and the row is too narrow* (a column's *too short*); *‹n›, and may grow, but the row has no free width*; else *‹n› wide, its own size* (*tall* in a column). Then where it sits across (*Centred across*, *Stretched across*, *On the text baseline*, *At the top*…), with *, from the container* while `align-self` is `auto`. Several items: *3 items. Drawn lit where each sits.*; across parents the first subject's parent is drawn faded, *3 items in 2 frames. Drawn: ‹parent›, the first's.*
- Then grow, shrink, basis and `align-self`.

In grid (`map::item_map_rows`, `item_cell_rows`):

- **The parent's map** (`ui::track_map`, 132 tall, edge strips 22 and 20): the track numbers on the edges, one more track on each axis drawn fainter, the siblings grey where they sit and the selection lit, an auto-placed item outlined dashed. For one item not placed by an area, a left drag across cells places it, writing `grid-column`/`grid-row` as `start / span n` (`start / auto` for one track), one step *Grid placement*; a drag into the extra track makes a track of its own. Under it a readout: *‹name›: columns 1 to 2, row 1. Spans 2 × 1.*, *‹name›: placed automatically, 3rd in order.*, *‹name›: in the area “head”.*, and during a drag *… — makes a track of its own.*
- Then *Grid area*, *Grid column* and *Grid row*, each an eyebrow over its controls: the area dropdown full width, each line's start and end as CSS fields half width each (`layout.md`, *Named areas*). Each override mark is on the eyebrow (`component::labelled_marked`): both ends are one property.
- **In its cell**: a `flow_well` of one cell (64 tall, half the row) whose dots write `justify-self` and `align-self` (one step *Alignment* when both change), `auto` drawn as the container's value, and beside it a sentence (*Centred across, from the container; at the bottom.*). Then the *Justify self* and *Align self* combos, the latter with *Baseline*. An unset self-alignment reads *Auto · \<inherited\>*.
- Both: four limits under a *Min / max* section (`ui::fold_rule_noted`, closed at first), whose note after the title is read per item: *All auto*, *n set*, or *Mixed* when items differ on which limits are set. Open, each axis heads its two rows with a rail (`ui::limit_rail`), the height's `CARD_ROW_GAP` under the width's fields: the band the limits allow on a scale of 0 to 1.25 × the largest of them and the layer's drawn size, a tick at each limit set, the knob where the first item is now, and the numbers under it (*240*, *320 now*, *480*). A layer held at a limit ticks it, and its *now*, in the warning ink, and the tip says *Width 240 — held at its min width*. A percentage is read against the parent's content box. An axis whose items share no limit draws the rail disabled, so setting the first limit does not push the rows down. A basis or limit left at a keyword shows the keyword in the digits' place, with no unit; typing a number leaves it.
- **Skipped layers.** For a layer the flow skips, the card says why (*Absolutely positioned* and which edges hold it, *Hidden*, or a mask), with one button that restores every subject skipped for that reason.

**`display: none`** from the card writes every child's drawn transform and size into its stored
values, and a hugging frame's hugged size into its own (`build::baked`, `build::baked_ops`), so
nothing moves. Every child is covered, pinned ones included, with their insets kept; a child
container keeps the size it was given. *Unpin and return to the layout* does the same.

**Receipts.** When a resize flips grow, shrink, basis, `align-self`, or a grid item's
`justify-self`/`align-self` on the user's behalf, the inspector names it and outlines the changed
rows (all but basis). An Undo takes back the whole step. Each property is described from the items
that changed, every distinct value once.

Fields read `DisplayNode::display` and `item` and commit through `layout::edited`'s latch (§9.3). A
number field over a disagreeing selection reads *Mixed* (`layout::mixed_if`); a mixed segmented row
draws `segment_mixed`'s dash in its first cell; a sizing field's unit reads `–` beside *Mixed*.
Neither card has a header badge.

### Frame cards (§5.3b)

**Frame templates.** Second card, above Align and Transform, collapsed by default. Not shown when
any selected frame is a main, variant, set or instance root.

- Five groups (Phone/Tablet/Desktop/Print/Social) in a scroll box capped at `TEMPLATE_LIST_H` (184pt) that draws no scrollbar, two cells across. Each cell draws the template at its proportions in a 20×28 slot, floored at 5pt a side, beside its name and size. Cells are hand-painted with no resting ground; lit and hovered inks are `button_face`'s.
- **It reads as well as writes.** The size every selected frame agrees on, from the committed document, lights a cell; a match is exact and orientation-sensitive. Two entries may not share a box, because `preset_named` returns the first match. Print sizes are points at 72/inch (A4 = 595×842).
- **The write.** Picking one writes `GeometryPatch::Size`, the patch W/H write. Clicking the lit cell writes nothing. Over a multi-selection it writes each frame's own size and leaves children alone, unlike multi W/H, which resizes the union as a rigid body. Disagreement lights nothing.

**A frame's paint** uses the shared Fill and Stroke panels (`PaintScope::Node`). There is no separate
background card, and an empty fill reads *No fill* as on every layer.

**Layout grid.** Under Container. One block per grid: an axis switch (`columns`/`rows`), an eye and
an ✕; the grid's colour on a Fill row; `N`/`G` and `M`/`W`; a four-cell alignment strip whose glyphs
follow the axis.

- Fields an alignment does not read are dimmed, not hidden, so their values survive a switch.
- **`+`** adds columns to a frame with none, rows to a frame that already has columns. It takes the first `layout::GRID_COLORS` entry the frame is not using (`next_grid_color`) and opens the card.
- The card rests closed while there is no grid and closes again when the last is deleted (`sync_paint_collapse`, through its own `synced_selection` entry).
- A hidden grid's controls are `disable`d except the eye and ✕. The eye is `FieldButton::Off` in both states, with `EYE`/`EYE_SLASH`. Rows sit at `ui::CARD_ROW_GAP`, grids twice that apart.
- *View ▸ Show layout grid* sits above the eye. With it off nothing draws and the card does not say so: workspace state and document state never write to each other.

**Subjects.** Both frame cards find their own subjects (`frame_subjects`), filtered out of the
selection. Over several frames the grid card has three states:

| State | Card |
| --- | --- |
| none has a grid | rests closed; `+` writes one grid to all |
| all agree | shows the list; edits reach every frame in one undo step |
| any differ | open with *Mixed layout grids; add one to override them* and no rows; `+` replaces every list |

Rows draw only when the frames agree, which makes the first frame a safe anchor for
`PaintSlot::Grid(i)`. The detached picker closes when `shared_grids` answers `None`. The agreed list
comes from the committed document.

### Effects (§5.3a)

- **Rows.** One per effect: kind glyph, name, one headline number and ✕, with the eye outside the field. The headline is a shadow's alpha %, a blur's radius (a progressive one's two, start first: `24 → 0`), a glass's blur radius, a sharpen's amount and radius (`60% · 1.5`), a noise's density, a texture's amount, or the count of off-neutral channels for Filters. `+` adds a drop shadow.
- **Sharpen's popover** holds one row of two half-width fields, as a shadow's Blur and Spread: *Amount*, a plain `ui::value_field` in percent (0–200%), and *Radius*, the layer blur's field. Metered fields are for photo adjustments only: the picture card's Adjustments tab and the Filters effect. Its glyph is `icon::SHARPEN`, a cut gem, not the layer blur's soft dots.
- **Noise's popover**, below Sharpen in the kind list: *W* | *H* (one grain's size); *Density* (a plain field, 0–100%, as a sharpen's amount) | *Seed*; then two colour rows (chip, hex, %), each its own slot, `PaintSlot::Effect(index, 0)` and `(index, 1)`, or, when multicolour, one *Opacity* field; the blend combo; the *Multicolour* switch. The blend combo is the shadow's, one helper (`inspector::effect_blend_combo`), and its pick is one step, *Noise blend · Mode*; the switch's steps are *Multicolour noise* and *Two-colour noise*. Its glyph is `icon::GRAIN`, eight scattered dots in two sizes, named for its drawing.
- **Texture's popover**, below Noise: Noise's *W* | *H* grain row; *Amount* (the layer's units, 0–100) | *Seed*; *Detail*, full width, 1–5. The row's hint says it runs before the layer's other effects, since dragging its row does not move its stage (§6.4). Its glyph is `icon::TEXTURE`, a square with torn right and bottom edges.
- **A blur's popover** leads with a `ui::segmented` *Even* | *Progressive* under the kind combo (`Effect::with_progressive`). Even shows *Radius*. Progressive shows *Start* | *End* (`effect_number_field`s, both bindable, the end in the spread slot); the angle (`icon::ROTATION`, the gradient's field, 0–360°, *90° is top to bottom*) | an *Ease* combo (*Linear*, *Ease in and out*); then the note *Drag the ends on the canvas to move the ramp.* The row's hint names the radius at each end.
- **Glass's popover**, below Background blur: *Blur* (bindable) | *Frost* %; under the eyebrow *Edge*, *Bend* % | *Depth*, then *Dispersion* %; under the eyebrow *Rim*, the light's angle (`icon::ROTATION`, 0–360°, *90° is above, 180° the left*) | *Width*, then the rim's colour row on `PaintSlot::Effect(index, 0)`. Fractions are plain percent fields, as a sharpen's amount. Its glyph is `icon::GLASS`. Its hint: *Frosted glass: blurs and bends what lies behind the layer, with a lit rim. A translucent fill lets it show. The number is the blur's radius*.
- **Order.** Model order, first at the top: effects are a pipeline (§6.4). Fill draws upside down because paints stack in space.
- **Popover.** A card whose title is a kind combo; retyping carries shared fields over (`EffectKind::retyped`). It sits in the shared popover lane and dismisses through `panels::dismissed_by_click`; a press on a progressive blur's ramp handles counts as one on the picker (`on_picker`), so the popover stays open through the drag.
- **A first backdrop thins the fill.** A background blur or a glass shows only through a fill that is not opaque, so on an opaque layer one appears to do nothing. When a row is retyped to either (a new row is always a drop shadow first) on a layer whose stack held neither before the retype, the retyped row included, its fills change in the same step (`inspector::see_through_ops`, `paint::see_through_fills`): one visible, unstyled, literal, opaque solid fill drops to `paint::SEE_THROUGH_ALPHA` (20%), same colour; no fill gains white at 20%. Any other fill is the user's choice and stays: a styled, bound, gradient, image, hidden, translucent or second fill, a text's (its fill is its glyphs), a line's (no inside); a group has no paint. The status line says *Fill set to 20% so what is behind shows through*. Only the panel does this; an MCP or script write of the effects leaves the fills alone.
- **Shadow colour** is a Fill row (chip, hex, %) on `PaintSlot::Effect(i, 0)`; the % *is* the alpha. The slot's second number is which colour of the effect, 0 for a shadow's; `paint::effect_colour` / `set_effect_colour` read and write it.
- **Shadow blend** is a shadow popover's last row: a full-width combo, the intersect-three glyph before the mode as the Language combo leads with its glyph, its tooltip naming it, listing the sixteen modes in families, no Pass through. A pick writes the effect list through `write_effects` as one step, *Shadow blend · Mode*. It has no hover preview, unlike the Appearance header's menu.
- **A Filters row** uses `ui::value_field_metered`, a bar growing from the middle, plus a per-channel reset. Ranges are 0…200%, symmetric about the 100% neutral, so the meter reads `factor − 1.0`.
- Opens on a layer with effects and shuts on one without, through its own `synced_selection` *Effects* entry.
- **Multi-selection.** Export's shape: one agreed stack, or *"These layers have different effects"*, where `+` replaces every stack. The `Effect(i, _)` write reads each subject's own list rather than cloning the anchor's, because the detached picker can outlive an agreeing state.
- **Rows drag-reorder** as fills and strokes do (`paint::EffectDrag`). Order changes pixels only among `Filters`, `LayerBlur`, `Sharpen` and `Noise`, among textures, among glasses and the background blurs around them, among progressive background blurs, and between two shadows on the same side.

### Credit (§5.3)

- On a single layer carrying a credit (`panels/credit.rs`, `inspector_credit`), read-only: the sentence, the author's and provider's names in it as links where they have an address (hover names the host; a click goes through `open_doc_link`), then a caption, the licence and *inserted 8 Nov 2026*. The head's `⋯` opens *Copy credit* (`Credit::plain`) and *Open photo page*, *Open the set's page* for an icon, disabled without an address.

### Annotation (§5.3)

- On every single layer, the identity card's last row, under the component rows (`panels/annotation.rs`, `annotation_field`): the layer's note (`Node::note`) in a `ui::text_area` that grows with its lines, unlabelled as a component's description is, its hint *Add an annotation* and its hover what it is for, a `ui::Draft` committed trimmed on leaving the field as one *Annotation* step (`icon::NOTE`). Private mode empties and disables it, as it hides a description. It is not shown in prototype mode's identity card.
- **On the canvas**, while the chrome shows, an annotated visible layer wears a 14-point accent mark with `icon::NOTE` (`annotation_marks`) when it is hovered (the hover outline's layer) or selected, or while the pointer is on the mark, so the pointer can travel from the layer onto it; hovering the mark shows the note. *View ▸ Show annotations* (`ViewSwitch::Annotations`, `MastikApp::show_annotations`, kept in `prefs::ViewPrefs::annotations`; off by default, unbound, not on the canvas's context menu) marks every annotated layer, for reading a design rather than drawing it. A layer wearing a name tag (a top-level frame) has its mark 4 points after the tag (and past the dot of its own *After delay* leaving from the tag in prototype mode, `tag_dot_reach`), centred on it, clear of the buttons over the frame's top-right corner; any other layer's sits 4 points outside its top-right corner.

### Export (§7)

- **Rows.** One per `ExportSpec` on a `74px 1fr 28px 28px` grid: scale dropdown, format dropdown, settings button, ✕. An icon row's first cell is 88 (`ICON_SET_W`), the widest set name's (*Windows*), so it never widens with its value; only icon rows take it, since at 88 the format cell has too little left for *WebP*, while ICO and ICNS are short. `every_export_row_keeps_the_inspector_its_width` lays every format out and holds the column to its width. Scale is dimmed, not hidden, for SVG and PDF; the dimmed combo has an id of its own, since its one-line popup would leave the live list short. The format dropdown lists ICO and ICNS under a rule after PDF (§7, *Icon files*); on their rows the scale cell is the size-set cell (`icon_set_cell`, its id per format): the format's `IconSet`s by name, the size line listing their sizes, then *Custom*. *Custom* is lit when the ticks match no set or when picked; picking it changes no sizes (`export_custom_sizes`, view state keyed on the selection and the row) and the size line reads *Pick your own sizes in settings* behind the settings glyph until a size is ticked. Switching between ICO and ICNS clears the ticks, so each starts on its own set; switching to any other format keeps them, inert.
- **Size line.** Under each row a faint line gives the pixel size it will produce. An icon row's lists its sizes, `16, 32, 48 px`, or past four `16 – 1024 px · 7 sizes`, then `· padded to square` for a layer that is not square, `· N from their own frames` and `· pixel-fitted` (`icon_size_line`). Row and line are one unit 3 apart; units are 6 apart; `item_spacing` is zero inside the region and both gaps are allocated. A row without a size line (every row over a multi-selection, a single layer's SVG or PDF row) spends 6 + 3; the last row allocates nothing. The line zeroes `interact_size.y`, so 13pt ink is not placed in a 24pt slot.
- Closed on a layer that exports nothing; the header `+` opens it, through its own `synced_selection` *Export* entry.
- **Settings popover** (272 wide, `menu_frame` padding, `popover_anchor` lane, `ui::POPOVER_SECTION_GAP`, head `ui::popover_head` *Export settings*; under the head the rows scroll once the card would pass the window, in a body pinned to the window's height as the Type popover's is, so it never ratchets shorter): prefix, suffix, JPEG quality, the SVG settings (below), *Text* for SVG and PDF (*Text* or *Embedded fonts*, against *Outlines*; `ExportText`), background, two switches, then *Each variant as its own file* (`FOLDER_SIMPLE`), only when every selected layer is a component set, and *One file per row* (`FOLDER_SIMPLE`, `per_row_rows`; `export.md`, *Plan*). Only one of those two can be on: the other is dimmed, tipped *Each variant as its own file: off while One file per row is on* or *One file per row: off while Each variant as its own file is on*; with no tables *One file per row* is dimmed, tipped *This document has no tables*. Switched on, it takes the document's first table and opens two rows under it: *Table* (`list_data::table_combo`, its face *Speakers · 24 rows*; *From a file…* opens `table_file_dialog`) and *Name by* (*Row number*, a separator, then the table's columns); on a PDF row a third, *As*, is a segmented pair *Files* / *One PDF* (`RowsAs`). For one selected layer a fold follows, *Fill · ‹layer›* with the count of slots filled (`per_row_fill`, its fold kept as *Export fill*), built as the List card's *Fill*: a labelled dropdown per slot (`list::row_slots`), *None* then the columns, showing what fills it now; a pick is a `RowPick` on the row. Picking another *Table* moves the picks as the List card moves a list's fills (`PerRow::moved_onto`): each keeps its column where the new table has one of that name and is dropped where it has none, and *Name by* starts over. With no slot it says the List card's `NO_FILL_TARGETS` on an instance, else *It holds no text or picture layer a column can fill*. On, the row's caption line wears the folder glyph and reads *N files in folder/* for variants, or the size and *3 files, a row each of Speakers* for rows (`export_size_label`, `per_row_line`); *One PDF* reads *One PDF · 3 pages, a row each of Speakers* and wears no folder. A row that cannot write a file per row wears the `WARNING` glyph in the warn ink instead: the List card's `MISSING_TABLE` (*Its table is not in this document: pick one*), *Speakers has no rows: nothing to export*, or *No column fills anything in ‹layer›*. Each change is an *Export* step, as any setting's is. *Trim transparent edges* is disabled when every selected layer is a slice, tipped *A slice exports its whole box* (`plan::raster_opts` ignores trim for one); a trim stored on a slice's spec does not mark the settings button (`read_on_slices`). *Frame's own* wears the frame glyph in the dim ink, with a plural tooltip over a multi-selection; `Solid` shows a chip in its colour and `Transparent` the checkerboard. Outlines kept on a spec switched to a raster are inert, and do not mark the settings button; nor do SVG settings on any format but SVG.
- **An icon row's settings** add *Sizes* after the suffix: a chip per size the format holds, five to a line (`ui::toggle_grid`); the last ticked size refuses to go out, tipped *An icon file needs one size*. *Text* is hidden and *Pad out to a square* is held on and dimmed (`ui::toggle_row_held`, tipped *Icon files are always square*), the stored pad untouched. Two switches follow: *Use frames named for their size* (`FRAME`), which while on has a caption saying which sizes come from which frames and which from the layer, or that no such frame is on the page; and *Pixel-fit each size* (`PIXEL_FIT`), with no caption, its tooltip saying a copy is fitted and the document is not changed. When every selected layer is a slice, both are disabled, tipped *A slice is drawn through its box, as the page shows it*, and the frames caption is not shown; the caption line names neither, and neither marks the settings button.
- **SVG settings** (§7, `svg::svg_spec`), on an SVG row only: three `ui::segmented_tipped` pairs, *Colour* (*As painted* | *currentColor*), *Strokes* (*Keep* | *Outline*) and *viewBox* (*From the frame* | *Fit the artwork*), then *Precision*, a `value_field_suffixed` in *decimals*. Under *currentColor* a single layer whose solids are more than one colour shows *N colours will all become currentColor* under the pair, a `ui::note_line` behind the warning glyph in the warn colour (`Export::merged`, counted once per edit in `export_merged`), so the merge is never silent. *From the frame* is unavailable, tipped *Only a frame has its own viewBox*, when no subject is a frame.
- **Panel menu popover:** presets (named by what they hold, `preset_name`: `PNG 1x, 2x + SVG`, an icon row by its sizes or by its format alone when it holds every size the format can), copy/paste a whole list, folder rule, re-export-on-save. It and the settings popover are mutually exclusive, both are in all three lane sets, and one `key_pressed(Escape)` block at the foot of `export_buttons` clears both, reporting to the router only while one is open.
- **`+` over a multi-selection** stays live; over a disagreeing selection it replaces every list with the one seeded export. Its tooltip is three-way.
- **Seeding.** `ladder_scale` climbs 1×, 2×, 3×, then 4× forever, by row count; every rung is in `ExportScale::COMMON`. The format is inherited from the last row, PNG otherwise. Duplicate names are de-collided on disk.
- **Preview** section at the foot, collapsed by default; opening it renders and encodes once per edit, keyed on `EditorSession::revision`. A slice previews its region of the page, as its file is (`plan::slice_region` → `png::raster_region`). A *One file per row* row previews one row's file, drawn from that row's filled copy (`plan::filled_copy`, keyed on `PreviewKey::row`), with a stepper under the picture: `CARET_LEFT` and `CARET_RIGHT` icon buttons at `CONTROL_H` (*Previous row*, *Next row*, each disabled at its end) around the dim caption *Row 2 of 24 · Alan Turing*, the *Name by* cell after the number when there is one (`preview_rows`). The row is the app's (`export_preview_row`), held to the table's last row. The ground (`preview_ground`) is a checkerboard with a control's 5pt corners (`ui::paint_checkerboard_rounded`) and a field hairline; a raster is fitted inside the 10pt inset on every side, never magnified (`preview_fit`). On an SVG or PDF row the section is shut and disabled, its stored open state kept for the next raster row; its tooltip says the format has no pixels to preview and, worked out only while it shows, the fidelity clauses (`vector_note`: `svg::svg_spec`, the writer of the file, or `pdf::approximated` over a slice's origins), so a loss is still read before exporting. An icon row previews every size at actual size on the checkerboard, its number under it, as many to a line as fit (`icon_preview`); a size wider than the column takes its own line, drawn to the column's width and labelled `256, shown at N`, and a size drawn from its own frame wears the frame glyph.
- **JPEG quality and SVG precision** are the scrubbable export settings, one field (`export_number_field`, `ExportNumber`). The one dragged holds its in-flight value in `export_scrub` and bypasses both committers: `commit_run` would make it uncancellable, and `RenderOverrides` treats `SetExports` as a no-op. A right-click mid-scrub puts the value back and commits nothing. The decision is `scrub_step`.

### Appearance (single layer)

| Kind | Rows |
| --- | --- |
| Frame, rect | opacity and radius; the per-corner and smoothing disclosures open under them, above a frame's Clip content and Show fill in exports |
| Polygon, star | opacity, radius (bindable, chip and doors as a rect's) and the smoothing button; the smoothing field opens under them, above the count row. A polygon's Sides takes the whole count row; a star's Points lines up under opacity and Inner ratio takes the rest |
| Ellipse | a 2 × 2 grid of equal fields: opacity and Sweep, then Start and Ratio; icons only (pie slice, arc start, dashed circle), no labels, the polygon's pattern |
| Spiral, arc | one row of two equal fields: opacity, then a spiral's *Turns* (`SPIRAL` glyph, two decimals) or an arc's *Sweep* (`ARC` glyph, signed degrees, negative bulging the other way) |
| Group, text, line, boolean | opacity alone, the full width |
| Path | the per-corner button (inert: a path's radius is per anchor), then the smoothing button; the smoothing field opens under them |

Override marks on an instance cover the arc, turns, sweep and smoothing on every kind.

### Appearance (multi-selection)

- Opacity, and corner radius when any member is a frame, rect, polygon or star (`build::any_cornered_in`; tip "Corner radius of every shape in the selection"); both absolute, *Mixed* on disagreement. Opacity is set on outermost members, radius on the whole subtree (§5.7a).
- The per-corner and corner-smoothing buttons are present and inert; the fields keep single-card widths.
- "Disagree" is a tolerance, `build::OPACITY_AGREEMENT`/`RADIUS_AGREEMENT`, read by `inspector::shared_opacity_shown`/`shared_radius_shown`.

### Appearance header: blend mode

- Both Appearance cards carry the blend mode as a small dropdown on the right of the header (`ui::HeadDrop`, through `panel_full`'s `drop`; `inspector::appearance_panel`). It reads `build::shared_blend` over the targets (the outermost members on a selection): the mode's label, *Mixed* when they differ, muted while every target is at its kind's default and strong otherwise.
- Its menu (an egui `Popup`, 210 wide, `blend_menu`) lists `BlendMode::ALL` in families, a separator after each of `BlendMode::FAMILY_ENDS`, a check on the current mode and each chord as its hint (`shortcuts.md` §2). Normal drops its hint when a target is a frame or group, where `Shift+3` means Pass through. Pass through is dimmed with the hint *groups* when no target is a frame or group.
- Hovering a row previews it on the canvas through the session preview; leaving the rows or the menu closing (Esc, a click away) puts the old mode back (`end_blend_preview`, also called at the top of `inspector_ui` when the menu is gone). A click commits `build::set_blend_all` as one step named *Blend · <Mode>*.

### Fill and Stroke

**One implementation over a `PaintScope`** (`Node(NodeId)` or `Selection`).

- **Shared lists.** Over a selection the shown list is `build::shared_fills`/`shared_strokes`, a `PaintShown` that is either a `List` all targets agree on by value (item ids ignored) or `Mixed`.
- **Writes** go through `build::retarget_fills_all`/`retarget_strokes_all` (`inspector::write_fill_list`, `write_strokes`). Every target gets the edited values under its own item ids: the anchor's mapped by position, one fresh id per added row on every target (§5.3d). `write_paint_list` is generic and carries whole `Fill`/`Stroke` values, so visibility, order and stroke properties survive.
- Both panels are hidden when nothing in scope takes paint (`build::any_paint_in`). Rows ride `PaintSlot::Selection(PaintTarget, usize)`.

**A disagreeing selection draws one stand-in row**, for any disagreement, including one unpainted
layer. The empty state is only for nothing painted at all.

- **Per-property values** (`build::shared_over_fills`/`shared_over_strokes`, through `MastikApp::shown_over_fills`/`shown_over_strokes`, one walk `shown_over` over `display_node`): what the paints agree on shows as itself.
- **Display vs operation.** `inspector::Spread<T>` separates what the row says (`agreed()`) from what controls operate from (`base()`, the first paint in scope). The chip shows the dash and the hex says *Mixed*, while the picker opens on a real colour and the weight scrubs from a real number. `shown_brushes` is the single entry for chip, hex and picker. A mixed row always uses the hex field, even when the base is a gradient.
- **Seeded fields** write only where the value differs from the seed, including the single-layer radius field showing `largest(corners)` (guard `shared.is_some() || r != seed`).
- **Hex field** (`paint_hex_field`) shows hex and reads any colour `colour_text` does (`app-dataflow.md`, *Colour picker*). On an agreeing row it compares bytes (`colour_text::matches`: the RGB, and the alpha when one was typed) before writing. A typed alpha sets the opacity too, for every paint in scope; a colour without one keeps it. Text that is not a colour writes nothing and says so on the floating status. Defocus uses `ui::defocus_commits`, so `Escape` does not commit. It is buffered, not valved, because partial hex like `6D8` is a valid, different colour.
- **One property per control** (`build::edit_fills_all`/`edit_strokes_all`). Chip and picker set the whole brush; hex sets RGB and keeps each alpha unless one was typed; % sets alpha and keeps each colour or gradient. The picker's text field, its pick button (both `write_slot_rgb`) and swatches go through `edit_paints_all`; its plane and strips set the whole brush.
- The eye reads *any* paint on. `+` is inert (`ui::HeadAction::inert`, with the reason). The ✕ clears every target.
- **Slot after agreement.** The stand-in rides `PaintSlot::SelectionAll(PaintTarget)`. When a write brings the targets into agreement, `write_slot`/`valve_slot` call `retarget_mixed_paint` to move the picker and hex buffer to `Selection(target, 0)`.

**Stroke properties over a scope.** `stroke_properties` works over a selection. Four controls are
offered only when every target qualifies, through `MastikApp::stroke_rule(scope, applies)`:

| Control | Shown when every target | Predicate |
| --- | --- | --- |
| alignment | has a closed outline | `geometry::stroke_align_applies` |
| sides | is a rect | `stroke_sides_apply` |
| join | has a corner | `stroke_join_applies` |
| ends | has an open end | `marker::applies` |

**Mixed stroke unit** (`mixed_stroke_properties`), laid out by the same `inspector::paint_unit`: the
position dropdown (`inspector::align_combo`, shared) shows *Mixed* as its text but never lists it and
lights no cell, both falling out of `Option<StrokeAlign>`; weight is *Mixed*, absolute, starting from
0, written through `set_stroke_weight`; the dash, cap, join and ends popup and sides selector are present and
`FieldButton::Disabled`, with tooltips.

**A live brush heads the Stroke section** of a single brushed layer (`brush_row`;
`app-booleans.md`, *Apply brush*), which then does not collapse for want of strokes: the brush's
kind glyph, *Brush · ‹name›*, and its mode (*Art* / *Scatter*) at the end. While it draws nothing
the row is amber with `live_brush::broken`'s reason as its tooltip (*Flat* reads *‹name› has no
length to lay along the path*). A click opens *Edit brush*, ✕ is *Remove brush*, and the eye beside
it hides or shows the brush (steps *Hide brush* / *Show brush*). While the brush shows, the note
*The brush draws in place of the strokes. Remove it to draw them again* sits under it, and the
path's own strokes stay below at `HIDDEN_OPACITY`, so removing the brush gives them back as they
were. On the brush layer itself the identity card carries a `ui::note_line_acts` line, *The brush
of N layers. Editing it redraws them.*, with *Select them* and *Bake them*, counted from
`Resolved::brushed`.

**Paint rows** carry a grip and an eye. `RowCtx::grip: Option<(PaintList, usize)>`: canvas ground,
guide colour, decorations and Group Colors pass `None`; a frame's fill is a real list entry.

- **A pattern row**'s swatch is its source's thumbnail (`pattern_swatch`), and in place of the hex the label *Pattern*, as a gradient's row names its kind, hovered *Edit this pattern*, opens the picker; the source's name is left to the picker, since a name would crowd the opacity. A source that is gone turns the label `color::warn()`, its tooltip saying so.
- **Hidden rows** draw at `HIDDEN_OPACITY` (60%). The swatch is painted at full opacity inside a nested `set_opacity(1.0)`, because `mask_corners` paints ground-coloured slivers that would turn translucent.
- **Grip.** Drawn on a list of one too, but `RowCtx::reorderable = false` stops it sensing and drops its tooltip (`ui::grip(ui, enabled, row_h)`). The grab band is the field's whole left end up to the glyph's right edge.
- **Stroke unit.** A colour row, then position + weight + options + sides (`1.2fr 1fr 28px 28px`), then sides rows when open. `paint_unit` sets `item_spacing.y` to 0 and allocates both gaps: rows one `CARD_ROW_GAP` apart, strokes two apart, nothing after the last. The sides rows add explicit `add_space` and their own scope. The position dropdown is set to the full 28 through `interact_size.y`/`button_padding.y`. The row is the same for every shape: on an open one the position is dimmed with its reason, as it is anywhere it does not apply, and the line's ends are picked only in the stroke popover's Ends group.
- **Drop targets.** `paint::Slots` records the spans actually laid out; drops resolve from those, never by dividing by a pitch.
- **Live reorder.** `MastikApp::paint_order` runs before drawing and returns the indices in dropped order, so there is no insertion line. `inspector::carried_unit` lifts the carried entry into an `Order::Tooltip` layer and translates its shapes, layout untouched (§15 D59, D61). The stroke options popup closes when a drag starts. Helpers: `paint::PaintDrag`, `display_order`, `landing`, `reordered`, `reordered_index`, `removed_index`. The layers tree deliberately does not reuse them (§15 D306). The **Effects card's rows** reorder the same way by the same grip (`paint::EffectDrag`, `MastikApp::effect_order`, `finish_effect_drag`), but its stack is drawn in model order, first at the top, so it uses `forward_order` and `forward_landing`; the row's popover closes at the grab, a picker on a shadow's colour follows its effect, and the write goes to every agreeing subject (`write_effects`).
- **Weight** scrubs in whole units (`ui::Scrub::whole(0.5)`) and types any number. `ui::MAX_STROKE_WIDTH` (10 000) caps weight, per-side widths and dash numbers; it is `mastik_core::node::MAX_STROKE_WIDTH`, the limit the model clamps a stroke to (invariant 8). It is the master: `inspector::set_stroke_weight` re-broadcasts to all four sides of a `Custom` set, zeroes included; named single sides are left alone.
- **Valve.** Every scrubbable stroke number goes through `inspector::stroke_valve`; `strokes_tx` fans the write out and returns empty when nothing changed.

**Sides selector:** rows in the card, not a popover, because it carries values beside the weight,
two strokes would otherwise occlude each other, and the rows travel with a reorder.

- Shown when `sides_apply && stroke_sides_open.contains(&index)`. The button opens and closes it without touching the stroke, and shows `FieldButton::Set` while the sides hold a value. "All sides" is in the dropdown.
- **Index-keyed chrome.** `forget_stroke_chrome` drops it (popup, open sides, dash buffer) on a subject change only. `remap_paint_indices(anchor, list, map)` renumbers it on reorder or removal: popup, sides, dash buffer, detached picker and hex buffer.

**Dash, cap, join and ends popover** (`app::POPOVER_W`, 272): four dash modes, each showing its own fields, then width, cap, join and ends.

- The mode comes from `Stroke::dash_style()`. `pattern_for` carries numbers across switches; a mode with nothing to inherit falls back to multiples of the width.
- **Dash offset** (`Stroke::dash_offset`, SVG's `stroke-dashoffset`) is one full-width field under each mode's own row: signed, capped at ±`MAX_STROKE_WIDTH`, valved like the other dash numbers.
- **One height across the tabs.** *Solid* shows *Dashed*'s rows (length, gap, fit, then the offset) disabled, with the hover reason *A solid stroke has no pattern*, so all four tabs are one height. The popover is constrained against the window's edge by last frame's size, so a taller tab would draw clipped for a frame and then jump.
- **Width** (`stroke_popover_width`) follows the dash rows under the eyebrow *Width*: a segmented *Even | Profile*, and under *Profile* a combo (glyph `icon::STROKE`) listing the presets by name, its face *Custom* when the profile matches none, then a note line, *Drag the width handles on the path. Click the path to add one.* (the handles: `tools.md`, *Width handles*). Switching to *Profile* starts at *Taper both*; picking a preset replaces the points. On a stroke laid per side the group is dimmed with *A stroke with a width per side can't take a profile*, since such a stroke draws even.
- Cap and join are common to all modes. Cap is a named combo, *Straight / Rounded / Extended* (`cap_combo`, `cap_label`). On a shape with no open end one Cap combo sits above Join and writes both ends (clearing `end_cap`), for its dashes; on a shape with ends it leaves this place and each end's cap sits in Ends. The join row is `Ui::disable`d where the kind has no corner: dimmed, not reset. Mitre angle shows only when `joins && join == Miter`.
- **Custom list.** A buffered comma-separated field applied on `ui::defocus_commits`. Unparseable, all-zero or single-number input leaves the model alone. It writes only when the text differs from what `dash_list_text` would print.
- **Ends** (`stroke_popover_ends`) follows Join under the eyebrow *Ends*: the start dropdown (glyph and word), a swap button (`icon::ARROWS_LEFT_RIGHT`, *Swap the ends*, trading markers and caps; disabled with *Both ends are the same* while both match, `Stroke::ends_alike`), the end dropdown; under them each end's cap combo (*Cap at the start*, *Cap at the end*), the swap button's column left empty; then *Size* (a percent field, 25–1000%, disabled while both ends are None). Each list is every marker as glyph and name, the end's glyphs pointing right and the start's mirrored. Where the shape has no open end the whole group, without its cap row (the one Cap combo above Join takes its place), is dimmed with *Only a line, an arc, a spiral or an open path has ends*, so the popover keeps one height.
- The popover stays open when a cap is chosen: the dismiss test asks whether the click landed on a layer floating above. It stays open through a press on the canvas's width handles or the path they add a point on, too (`width_claims`).

### Group Colors

Lists every distinct solid colour in scope as an editable row. Editing one recolours every fill and
stroke using it, in one transaction.

- **Scope.** The selection, except that a single selected container contributes its children rather than itself (`group_color_scope`). The listing, both edits and `group_color_shown` all use this one function.
- **Colour slot.** `PaintSlot::GroupColor([u8; 4])` is keyed by the committed colour. After a commit, row and picker are retargeted to the new colour, from both `write_slot` and `valve_slot` through `inspector::retarget_after`. `group_color_shown` finds uses in the committed document and shows the override's value.
- **Row ending.** A layer count (`ColorUse::nodes.len()`) and a reticle that selects those layers. `uses` counts paint slots instead, so the two differ.
- **Locked layers.** The reticle goes through `MastikApp::may_select_in_bulk` and leaves locked layers out, saying so (*"Selected 2 of 3 layers with this colour — 1 locked"*). The count is not narrowed. If every user is locked, nothing changes.
- **Gradients** are listed under the solids (`build::gradients_in`, §5.7a) on `PaintSlot::GroupGradient(PaintAt)`, keyed by first location, stable because the census orders its roots. Edits read the brush from the committed document and `build::repaint` every use. A location key needs no retargeting (§15 D135).

**Group vs frame.** A group gets Fill and Stroke in `PaintScope::Selection` over its contents plus
Group Colors. A frame gets its own `PaintScope::Node` Fill and Stroke plus Group Colors for its contents.

### Missing fonts

The document's families this machine can never have, and a replace-all for each
(`MastikApp::missing_fonts_card`). The count is in the header.

- **Listing.** `mastik_core::families::families_in_use` names every family text layers draw with — a layer's own family, or every value of its bound family variable, plus its runs', and a chart frame's (its description's family, else a new text's) — each with its layers, the vault left out. It is memoized by revision (`font_uses`) and filtered by `FamilyStatus::Missing`.
- **Row.** The family's name after a `TEXT_AA` glyph in `color::warn()` (a click selects the layers set in it that are not locked, `may_select_in_bulk`), *N layers* right-aligned, then, when the family is drawn in a stand-in (`FontService::drawn_in`, `text.md`), a faint *Drawn in X* line, since an approximation is said rather than hidden, then a *Replace with…* dropdown over the Type panel's family list (`family_list`), which opens scrolled to and highlighting the stand-in, the likeliest replacement.
- **Replacing** is `families::replace_family`, one transaction through `commit_edit`, with the status line *Replaced X with Y*. It rewrites the document's own text styles (their users follow through `style::settle`); a layer's own family, from that layer's own style so a copy's other overrides stand, except under a text style, where writing the defaults would detach it; matching runs on every layer; and matching cells of bound family variables and of every variable their aliases reach, where the family is held. A style or a layer's defaults that change family drop their axis and feature settings, as a family pick in the Type panel does; a run's stay. Kit styles and variables and the vault are left: a kit's mains are rewritten by its next update, and a family named only there says so on the status line instead. Names match without case. Through the commit door, instances whose family follows their main keep following.

### Clip content and Show fill in exports

"Clip content" is a `switch_row`, the same control the OpenType list uses, not an `egui::checkbox`, at every switch list's height (`settings::SWITCH_H`, 22).

"Show fill in exports" sits directly under it on a frame, a `ui::switch_row_marked` that reads on while the file draws the frame's fills (`!Node::fill_hidden_in_export`, `export.md`, *Plan*). Tooltip *Paint this frame's fill in exported files. Off, the files are transparent behind its content*; undo step *Show fill in exports* with `icon::EXPORT`. A copy's override is marked through `AppearanceMarks::fill_in_export`, whose mark text names the switch's on or off.

## Traps

- **Three doors on a click-through.** A bare click through a multi X/Y/W/H field is stopped by the panel's empty-transaction arms, by the valve's engagement latch, and by `changes_nothing` at `commit_inner`. A click-through test stays green with any of them removed, so each door needs its own test.
- **Seeded from one member.** Any field seeded from one member of a disagreeing set must write only on a real change, or a bare focus flattens the set.
- **Hex quantisation.** A colour field shows the colour as 8-bit hex. Compare bytes before writing, or a click-through rewrites the colour and spends an undo step.
- **Value keys.** Value-keyed slots (`GroupColor`, `SelectionAll`) name something that stops existing after the commit. Retarget from every slot verb, or the picker closes in the user's hand.
- **Synced-selection edges.** `paint_subject_changed` consumes its edge. Each card that opens and closes on the subject (Fill, Stroke, Effects, Export, Layout grid) needs its own `synced_selection` entry.
- **Inherited spacing.** A scope's `item_spacing` does not apply before its first item. Spacing inside `paint_unit` must be explicit.
- **Over the map, not in it.** The grid map's area name field is drawn in a `ui.new_child` that allocates nothing. `Ui::put` looks the same but moves the card's cursor up to the area, and every later row is laid over the map (`naming_an_area_leaves_the_rows_under_the_map`).
- **Committed-tree reads.** Template lighting, grid agreement and Group Colors keys read the committed document. Reading the preview mid-drag gives the wrong answer.
- **Effect write from the picker.** `PaintSlot::Effect(i, _)` must read each subject's own list, never clone the anchor's. The picker outlives the card's agreement.
