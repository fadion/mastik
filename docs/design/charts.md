# Charts

A chart is a frame that carries a chart description and whose children are ordinary shapes and
text generated from it: columns, bars, lollipops, lines, areas, pies, scatters, Sankey flows,
waterfalls and radars drawn from
a table typed in, pasted or imported from a CSV or JSON file. The parts are laid out with the
container layout, so a chart resizes as a layout does, live or flattened. The chart stays editable through the options it
was made with until it is flattened, which leaves the shapes and drops the description. Built:
everything below.

## Model

### A chart is a frame with a description

- **`Node::chart: Option<Box<chart::Chart>>`**, set only on an `Artboard`. It is a flag on a
  frame rather than a `NodeKind`, for the reason components are (`components.md`): a new kind
  answers `false` to every kind predicate (`clips_children`, `takes_paint`, `steps_into`, …)
  nobody added it to, and nothing fails to compile.
- **A frame, not a group.** A chart has a size of its own that its contents are laid out into;
  a group's box is derived from its contents, and resizing one scales its children, which would
  stretch the type. The frame also gives the chart its background (its fills, the first place
  the chart reads its ground: *Ground and theme*, below), corner radii, clip and a place as a
  layout item, so a chart in a flex card can fill its width.
- **The children are the chart's parts**, real nodes: `Rect`s, `Path`s, `Ellipse`s and `Text`s
  inside named frames (*Laid out, not placed*, below). Every renderer, writer, the snapshot, the clipboard, the contrast
  check and the vision simulation draw them as they draw any layer, with no per-chart code.
- **The parts are derived, and nothing else writes them.** A regeneration is a transaction
  carrying `SetChartParts` for its chart (the parts by role, and the mark that it ran).
  `chart::guard` judges every op of every transaction against the tree it meets and refuses one
  that writes a node under a chart frame, adds or moves a child into one, or sets the frame's
  `display`, unless the transaction regenerates that chart: `OpError::ChartPart`, said as *Part of
  a chart — edit the chart, or flatten it first*. An agent setting a bar's colour gets the refusal
  rather than a colour the next commit overwrites. The chart frame's own fields, and creating,
  moving, copying or deleting it whole, are not part edits.
- **`SetChart`** writes the whole description (`None` flattens), refused off a frame and for a
  description `Chart::validate` refuses: the table's limits and shape, a mapping naming columns the
  table has and each series once (a series' parts are keyed by its column), every option finite
  and in range. The loader holds a file to the same rule and refuses
  it rather than loading the parts as plain shapes.
- **Where a chart may sit.** Anywhere a frame may, except inside a main component, an instance,
  a kit main, a boolean or a mask (*A chart can't be part of a component — flatten it first*;
  `chart::check`, over the whole document after every transaction and on load). An
  instance resized away from its main would regenerate parts its main does not have, and a linked
  copy has no meaning for a part that is rebuilt. A chart frame's own `display`, and the layout
  of everything inside it, are written only by its regeneration. It sets no variable modes or
  width queries, is not a component set, and holds no guides or layout grids; nor is a guide
  scoped to one of its part frames, which a regeneration deletes (`chart::check`; the loader
  moves such a guide onto the nearest frame or page above the chart). As an item in its
  parent's layout it is a frame like any other: it can fill, grow, stretch or hold a ratio.

### The description (`chart::Chart`)

- **`kind`** — `Column`, `Bar`, `Line`, `Area`, `Pie`, `Scatter`, `Sankey`, `Waterfall`,
  `Radar`, in `ChartKind::ALL`'s order (*Chart types*, below). `has_axes` is every kind but Pie
  and Sankey; `rect_plot`, which gates the plot background and references, is those less Radar.
  The variant lives in the options of the kind's family, so switching kind keeps it:
  `bars.stacking` (Grouped, Stacked, 100%), `lines.curve` (Straight, Smooth, Step),
  `lines.area_stacking` (Overlapping, Stacked, 100%), `slices.donut`, `waterfall.horizontal`
  (Column, Bar), `radar.filled` (Lines, Filled), and a scatter is a bubble chart while its
  mapping has a size column.
- **`table`** — `Table { columns: Vec<Column { id, name }>, rows: Vec<Vec<String>> }`: every cell
  is text, one per column, and a column is a number column while every non-empty cell parses as
  one (`chart::parse_number`). A file's header named twice and a rename onto another
  column's name are numbered past it (*Price 2*, `Table::free_column_name`), since a list's
  fill and a re-read's remap find a column by its name. The number fits within the
  256-character limit, the name cut to make room (`naming::free_or_numbered`), and so does a
  data set's numbered name. An agent's table is taken as written, except that one written
  through to a data set has its repeated names numbered past (`Table::name_columns_apart`).
- **`mapping`** — which column is the category (or, for a scatter, X), which columns are series,
  for a scatter the optional size and group columns, and for a Sankey the *From*, *To* and
  *Value* columns. Columns are named by `ColumnId`, so a rename keeps the mapping.
- **`series: Vec<SeriesStyle>`** — one per series column, keyed by its `ColumnId`: colour (an
  `Option<BrushSource>`: unset draws its place's colour, `chart::place_fill` — the *From
  variables* group's, else the palette's in the theme the chart is drawn in; set, a colour variable binds to it through the existing binding chrome),
  visible, and the per-series line dash and point shape.
- **A chart's colours bind** (`Chart::brushes`: series, nodes, the options' own
  (`Options::brushes`: the axes' and gridlines' colours, the text ink and each role's, the plot
  background, the mark stroke, below zero, the stem, the steps and the *From variables* group),
  the muted and reference colours; an unset
  colour holds none). The parts are generated with the bound brush itself, so they read the
  variable as any layer does and a mode switch recolours them with no regeneration; an outlined
  mark's tint is the binding at 14% of its alpha. To the variable flows the **chart frame is
  the user**, its parts never: `variable::reads`, `users` and `users_by_field` count the frame
  once; `bound_in` lists the description's colours as fills, so the scope is judged on the
  description, and `variable::check` skips the scope (not the kind) of a chart's listed parts,
  which may draw a fill colour as a line's stroke. A delete or a scope that drops the binding
  (`detach_ops`) detaches the description to the colour it drew through `chart::rebind_ops`: one
  `SetChart`, which leaves the chart stale, and settle remakes the parts from it. The step never
  writes a part: a part id in an undo step would outlive the regeneration that deletes it, and
  the undo would fail. Until settle, a stale chart's parts may still draw a variable the commit
  deleted (`variable::check` allows it, drawn transparent); a settle that refuses the chart
  writes such a binding transparent before it stamps the chart fresh. A copy carries the description's variables (`variable::carried`); a paste
  rebinds them by the fill's rule and clears the stamp so settle remakes the parts
  (`variable::land`), and a copy leaving its document detaches them (`detached`). A kit's rebind
  never meets a chart, which cannot sit in a main. *Bind other uses*, Colour review, Find
  (so *Replace all*), Group colours' recolour and the multi-selection corner radius
  (`build::writable_nodes`) leave a chart's parts out, as no edit but the regeneration may
  write them. *Missing fonts* lists a chart frame under the family it draws in (its description's, else a
  new text's, `TextStyle::default().font_family`, the one settle generates it in), and
  *Replace* (so `replace_font`) writes the new family into the description
  (`families::families_in_use`, `replace_family`).
- **`nodes: Vec<NodeStyle>`** — a Sankey's node colours, keyed by node name, so a
  re-import or a reorder keeps them. A node with no style draws its place's colour in node
  order (`chart::place_fill`); editing or binding its swatch stores one (`chart::with_node_fill`). A
  style whose name no row uses stays, drawing nothing, and applies again if the name returns;
  only picking a palette or a *From variables* group clears them (`chart::with_palette`,
  `with_variables`).
- **`highlight: Highlight`** — the marks drawn as they are, by name so a re-import or a reorder
  keeps it: `target` (`Highlighted::None`, `Categories(names)`, `Series(names)`; a grouped
  scatter's groups are series), `others` (*Muted* or *Faded*), `muted` (unset: `Chart::muted`,
  the ink at 25% over the ground) and `values_only` (on by default). It belongs to the chart,
  not its data (*Highlight*, below).
- **`references: Vec<Reference>`** — lines and bands on an axis (*References*, below), at most
  `MAX_REFERENCES` (16) with distinct ids, else `ChartRule::References`.
- **`options`** — every kind's options at once (*Options*, below), so switching kind and back
  keeps what was set.
- **`source: Option<chart::DataLink>`** — the linked file, if any (*Import and the linked file*).
- **`data: Option<list::DataSetId>`** — the document's data set the chart reads (`lists.md`,
  *Data sets*), `None` for a table of its own. While set, `table` is a copy of the set's table,
  column ids included, and the chart has no `source`: the set holds the link. The chart still
  draws its own copy, so a chart whose set the document lacks (pasted from another document)
  keeps drawing its rows. Saved skipped when `None`, additive with no version bump.
  - **`Chart::reading(set, &table)`** puts a chart onto a set: the table taken as it is, the
    mapping and series styles moved onto its columns, and `source` dropped. On the set it
    already reads, a column is kept by id, so a rename in the set keeps the mapping and the
    series' style; moved onto a set, a column is kept under the same id and name, else on the
    column of its name, else dropped. `Mapping::guess` when no series and no Sankey value
    survives; on the set it already reads, a mapping that drew none before the edit (the
    person unticked the last series) stays as it is, so an unrelated cell edit never re-guesses
    it.
  - **The commit keeps the copy in step.** `list::chart_follow_ops` answers a `SetChart` for
    every chart the transaction moved onto a set (its own `SetChart`), whose set it wrote
    (`SetDataSet`, through `list::charts_over`), or that it dirtied while reading a set (a pasted
    chart carries the table it was copied with), through `reading`, skipped when the set is
    missing or the table already matches. `list::regenerate_in_history` commits them first and
    joins them onto the edit's undo step (`lists.md`, *Regeneration and undo*), so one undo takes
    the set's edit and every chart's copy back
    (`tests/all/lists.rs · a_chart_reads_a_data_set_and_follows_its_edits`).
- **`parts: Vec<(PartKey, NodeId)>`** — the generated nodes by role (`PartKey { role, series,
  index }`), ids saved in the file's wire spelling. Never shown. A copy's keys follow its new ids
  (`document::remap_subtree`).
- **`minted: u64`** — the highest sequence number a regeneration has given a part under the
  chart's actor, raised by every `SetChartParts` and never lowered (its inverse included), and
  saved, skipped at 0. Never shown.

### Regeneration (`chart::generate`, `chart::settle`)

- **`chart::generate_on(&Chart, size, family, &Ground) -> Result<Generated, Refusal>`** is pure:
  it lays the chart out into the frame's size, every unset colour derived for the ground it is
  passed (*Ground and theme*), and returns the frame's own `display` and each part's key,
  parent key, kind, geometry, transform, paint, name and layout (insets, display, item settings),
  parents first, plus the values it left out with their reasons. Every part carries both its place
  at this size and the layout that keeps it there, so the parts draw right before any layout runs.
  `family` stands in when the chart names none. It lives in core so MCP, the CLI and Command Mode
  make the same chart. Label widths come from the same parley layout a text node uses. A plot
  the labels leave no length still draws finite geometry, its lengths floored above zero. A chart
  past its limits is a `Refusal` (*Too many marks*), and settle keeps the parts it has.
  `chart::generate(&Chart, size, family)` wraps it on the chart's ground stamp as a plain colour
  (white before the chart has been drawn), for a picture or preview drawn apart from the document.
- **`chart::settle`** runs after layout resolves, as `Document::settle_widths` picks modes by
  width: **the parts are derived state, written outside history**. After any commit, undo, redo
  or load that sets a chart's description, changes the size the frame is drawn at — its own
  resize, a parent's layout giving it a new used width, a font arriving — or changes the ground
  under it — a fill on it or a frame above it, a move into another frame, the page's ground —
  settle regenerates it in
  a transaction of its own carrying `SetChartParts`, applied to the document directly. The undo
  step holds only the edit; undoing it changes the description back and settle follows. That is
  why `SetChart` keeps a chart's own parts: an undone description must not put back a parts list a
  later regeneration replaced. Settle reads the **used** size from `Resolved`, because a chart
  filling a flex card is drawn at the card's width, not its stored one, and it owns the frame's
  whole subtree: a descendant no part key names is deleted. A chart is stale (`chart::stale`)
  while `Chart::generated`, the size `SetChartParts` stamped, differs from its drawn size, or
  `Chart::grounded`, the ground colour it stamped beside it, differs from `chart::ground_of`'s; a
  changed description clears the size stamp, and `SetChart` keeps the ground stamp, which
  *Auto* reads until the next regeneration. `Resolved::settle` runs it after the width picks (so a
  load, an export and compare settle as the app does) and the session after every commit, undo
  and redo. New parts take ids under an actor derived from the chart frame's id
  (`settle::part_actor`), past every id of that actor the document holds and past the chart's
  `minted`, so settle needs no session's id source and a part a regeneration deleted, which no
  history step remembers, never lends its id to another part (invariant 3). A deleted chart's
  part ids live on in its undo step; only that chart mints under their actor, and it is absent
  while they are, so no other chart re-mints them.
- **Ids are kept by role.** Settle diffs the new parts against `parts` by `PartKey` (`role`,
  then the series' column id or 0, then the row, tick or node index): a kept key keeps its
  `NodeId` and gets `SetGeometry`, `SetFills`, `SetTransform`, `SetInsets` and the rest only where
  it changed, and a move or a reorder where its place did. A part whose kind no geometry patch
  reaches (a text whose content changes, a `Rect` that becomes a `Path`) is deleted and made
  again under a new id; a new key is created with a minted id; a missing one is deleted.
  Compare and the snapshot see the change that was made, not the whole chart rebuilt.
- **A part keeps its id only while its old parent is the chart or is itself kept**, repeated
  until nothing changes: the delete walk takes out every parent no key keeps, and its subtree
  with it, so a kept part under one would be moved out of a deleted node. Such a part is made
  again under a new id.
- **Previews.** A resize drag mostly needs nothing of its own: the layout reflows the parts as the
  frame is dragged (*Laid out, not placed*), and the release regenerates for the new size. A pie
  is the exception, since its square frame sits centred at its own size and no inset can make it
  follow the smaller side: `set_preview` generates a pie the preview resizes at the size drawn.
  Scrubbing an option field generates the edited description the same way, into
  `RenderOverrides::replace_chart`, the new parts drawn as ghosts in place of the frame's own,
  since a patch cannot add a tick or a bar; their bound colours read in the modes in force at
  the chart (`RenderOverrides::paint_owner`). A previewed `SetFills` on a chart frame (a picker
  drag on its background) generates the chart the same way for the ground those fills make
  (`chart::ground_with`), so *Auto* and the colours derived from the ground turn during the drag
  rather than on release. Each generation is kept by chart, description and
  size until the next preview (`EditorSession::chart_generated`), so a field held focused, which
  previews the same edit every frame, lays the chart out once, and a chart past its limits is
  refused once. Nothing enters the document until release (invariant 5).

### Laid out, not placed

The parts are built on the container layout (`layout.md`), so the chart reflows the moment its
size changes — during a drag, when a flex card grows, after a flatten, and in code export —
and regeneration only has to redo what layout cannot: the tick values, which labels are thinned
or turned, which value labels fit.

- **The structure.** The chart frame is a flex column with the chart's padding and gap: *Legend*
  (a frame 100% wide and `fit-content` tall, a flex row that wraps, so a narrow chart puts its
  legend on two lines; each *Legend · ‹series›* a `fit-content` flex row of swatch and label) and
  *Body* (a frame 100% across, `flex-grow: 1` from a basis of 0, a grid). The Body's grid gives
  each axis a px track as thick as its labels and tick marks, which only regeneration changes,
  an axis with a title a second px track past it as thick as the title, and the plot
  `minmax(0, 1fr)` both ways: a bare `1fr` keeps the plot's stored size as its least, so a chart
  made smaller would not shrink its plot. Its cells, each 100% of its area, are *Value axis*
  (tick labels, tick marks and title, spanning the title's track), *Plot*, and *Category axis*
  under the plot; a bar chart swaps the two axes' places, and an axis's *side* moves its tracks
  to the other edge. A title is centred along its axis at the frame's far edge, a side axis's
  turned a quarter to read upwards; one longer than its axis is cut to the axis's length with an
  ellipsis (*Revenue in thous…*). A legend placed left or right makes the chart a flex row.
- **Inside the plot, marks are pinned by percentage insets** of the plot (`container::Insets`,
  `LengthPct::Percent`). A column's left and right insets are its slot's edges in the band, its
  top inset its value, its bottom inset the baseline, so a wider or taller plot stretches the
  column and keeps it on its value. A gridline, and an axis line, is a `Rect` as thick as its
  width (`Gridlines::width`, `Axis::line_width`, 1 px by default) centred on its value and
  pinned between left 0 and right 0; a dashed gridline is a line path with the dash on its
  stroke, the dash scaled by its width, pinned the same way. Baselines and tick marks take
  their axis's line width. The category axis line is the baseline at zero, or the plot's
  edge on its axis's side when zero is out of range; the value axis line runs along the plot's
  edge on its axis's side. A point, a tick label, a tick mark and a category label are centred on
  their percentage by both insets and auto margins (layout's absolute-centring), so they keep
  their size while their place follows the plot; a tick mark (4 px) is pinned against the plot,
  a tick label the axis gap past the tick marks on the other axis, a turned category label as
  deep as its turned box reaches. A turned tick or category label whose turned box would reach
  past an end of its axis is pinned inside that end instead of centred on its tick, so the last
  label is not drawn over the legend (`generate::turned_label`, the one placement every axis
  label takes). Value tick marks sit at the ticks, category ones at the centre of every category
  a label is written for, thinned with the labels (a scatter's at its X ticks). Past
  `MEASURE_ALL_CATEGORIES` categories each label's width is estimated as the sum of its
  characters' advances (each character measured once, whitespace between two letters), only the
  widest by that estimate are measured, the rest standing in at the widest and tallest of those and
  of the estimates for the axis's reach and thinning (a count of characters would let a few long
  narrow labels stand in for many wide ones), and the labels
  written are measured again once thinned (`generate::category_boxes`): measuring every label of a
  long axis cost most of a generation. A pie or donut sits in a square frame
  (`aspect-ratio: 1`) centred in the plot.
- **Value labels** sit outside, inside or at the end of their bar. In a stack only the outermost
  segment each way takes an outside or end label, and a zero, covering nothing, is never the
  outermost; the segments it covers take theirs inside, and a label that does not fit inside is
  left out. A value label writes as many places as the value has, up
  to three; a 100% chart's labels and ticks are whole percentages of each category's total.
- **Stack totals** (`Values::totals`, stacked columns and bars, not 100%): each stack's net
  total sits past its end, in a *Totals* frame beside *Values* (`PartRole::Values`, series 1),
  each `PartRole::Total` named *Total · ‹category›*, in the value role's type 200 heavier
  (at most 900). With totals on, a segment label set Outside goes inside, since the total holds
  the place past the end.
- **Line-end labels** (`Legend::line_ends`, lines and areas): each series is named at its last
  drawn value in a px grid track past the plot's right edge (outside a value axis on the right),
  as wide as the widest label plus the axis gap. They sit in a *Line ends* frame
  (`PartRole::EndLabel`, index 0), each label an `EndLabel` keyed by its column at index 1,
  named *End · ‹text›*, in the series' colour (or under `EndInk::Text` the legend role's ink)
  and the legend role's type. They are centred on
  their value, then pushed apart down and back up inside the plot's height. *Name, value* (`EndLabel::NameValue`) writes the series' own last value after its name
  in the values' format.
- **Every container is a frame**, unpainted, never a group, because a group takes no insets,
  and unclipped unless its part is drawn to clip (`Part::clip`, which settle writes as
  `SetClip`: a line's or area's *Below zero* frame, and a line, area or scatter chart's *Series*
  frames when a mark reaches past a typed range). Past a typed range a bar or waterfall step
  ends at the plot's edge instead, and the card says once *Values past the axis's range are
  cut at the plot's edge*. The tree, bottom to top: *Legend*,
  then in the Body *Value axis*, *Category axis*, *Plot* and, with line-end labels, *Line ends*;
  in the Plot, *Ground* (the plot background, a `Rect`, absent without one), *Grid*,
  *References* (the bands), one *Series ‹name›* per series (its bars, its line and area, its
  points, its slices; a Sankey's *Flows* and *Nodes*; a line's or area's *Below zero*), *Values*
  and, with stack totals, *Totals*, then *Reference lines*. A lollipop chart's bars are frames
  (*Lollipops*, below), a dumbbell's joining lines a *Connectors* frame under the series; a
  waterfall's plot holds *Steps* and its own *Connectors* in place of the series frames. A radar's Body holds a square
  *Radar* frame in place of the grid (*A radar*, below). On the kinds whose series overlap
  (lines, areas, radars, scatters) a highlight moves each lit series' frame, with its subtree,
  after the last unlit one so it draws over it. Part names say what they are: *Revenue · Mar*, *Tick 200*, *Legend ·
  Revenue*. The live chart and the flattened one have the same tree.
- **Lines, areas, slices and flows are paths pinned on both edges** of the plot (or of the pie's
  square), which stretch with it, their stroke width unscaled (`layout.md`, *What stretches*).
  Each is pinned by its own box's place as percentages of the plot, so a resized line lands point
  for point where regeneration at the new size would draw it.
- **What a flattened chart keeps.** Resized after a flatten, it reflows exactly as the live chart
  does during a drag: columns stretch, labels stay their size and follow their places, the
  legend wraps. What it no longer does is regenerate, so its tick values and the labels shown stay
  as they were at the flatten.

## Chart types

Nine kinds, each with its variants. The category axis is always categorical: labels are spaced
evenly, as typed, so a date column reads as text and no time scale is inferred. They run in table
order unless a column, bar or pie chart sets its *Order* (a waterfall's walk is its order).

| Kind | Variants | Reads |
| --- | --- | --- |
| **Column** | Grouped, Stacked, 100% | category + 1 or more series; vertical bars, or lollipops (grouped only) |
| **Bar** | Grouped, Stacked, 100% | the same, horizontal; categories top to bottom |
| **Line** | Straight, Smooth, Step | category + 1 or more series |
| **Area** | Overlapping, Stacked, 100% | category + 1 or more series; Straight or Smooth |
| **Pie** | Pie, Donut | category + one series; the donut's hole is an option, so a one-row donut is a progress ring |
| **Scatter** | Scatter, Bubble | X + Y number columns; Bubble adds a size column; an optional group column splits the points into series |
| **Sankey** | — | From + To text columns and a Value column: one row per flow between two named nodes |
| **Waterfall** | Column, Bar | category + one series of changes, walked from zero |
| **Radar** | Lines, Filled | what a line chart reads; 3 to 36 categories, one spoke each |

- **Smooth** is a monotone cubic (Fritsch–Carlson), so a smoothed line never overshoots a peak
  the data does not have; points with no width between them have no slope to take and draw
  straight, while a run right to left (a stacked area's floor, back along the curve below it) is
  smoothed as the curve it follows. **Step** turns halfway between points. A line's points sit at the
  centres of the category bands, as columns do.
- **Lines and areas** are one series frame each: the area (a closed path down to the baseline or
  to the stack beneath it, at the area opacity), the line over it (round joins and caps, the
  series' dash), and the points (centred on their values in the series' own point shape, a
  circle when it has none; *Hollow* is filled with the plot background when one is set, else the
  ground's brush, with the series' stroke). A line's value labels sit above their point. A line's axis starts at zero only
  while *Start at zero* is on; an area's always holds zero, and a 100% area's runs to 100%, from
  −100% when any value is negative, as a 100% bar's does.
- **Lollipops** (`Bars::shape`: `Bars` or `Lollipops`; columns and bars, grouped only:
  `Chart::validate` refuses them stacked, `ChartRule::LollipopsStack`, *lollipops don't stack:
  make the chart grouped first*). Each bar becomes a frame keyed and named as the bar would be,
  holding a `Stem` rect (`stem` wide, 2 by default) centred across the slot along its whole
  length, and a `Head` (`head`, 12; `head_shape`, a `PointShape`) centred on the value's end:
  *Filled* as a mark (the mark stroke applies), or *Hollow* on the ground's brush with a stroke
  in its colour 1 to 3 px wide (`head_style`). The stem draws in `stem_colour`, unset each
  series' own. A value label sits outside past the head whatever the position, since a
  lollipop has no inside. *Connect series* (`connect`, with two or more series shown) makes a
  dumbbell: every series' head sits on its band's centre, and a `Connector` rect per band runs
  from the least value to the greatest, as wide as the stem, in the stem colour else the muted
  colour, in a *Connectors* frame under the series.
- **A waterfall** walks the first series shown (`generate::walk`): each row is a step from the
  running total to the total plus its value (*Increase* or *Decrease* by its sign); a category
  named in `waterfall.totals` is a total from zero to the running total, its own cell ignored and,
  when that holds a number the walk disagrees with, said on the left-out line (*‹name›: the table
  says ‹X›, the steps sum to ‹Y›*); `final_total` (default *Total*) adds a last total after the
  table. More than one series draws the first only, said as *Draws ‹name› only*. The walked
  names are the category axis, and the Auto range is the walk's, holding zero. The bars sit in a
  *Steps* frame (`Series`, keyed by the column), each `Bar` named *Step ‹name›*, the group gap
  across its band and the bar radius on every corner, drawn as a mark; each takes its step's
  colour (`waterfall.increase`, `decrease`, `total`, unset `Waterfall::starting`: blue
  `#3B6FE0`, orange `#E06C1E`, slate `#5D6D7E`, and `#6B95F0`, `#F08C3C`, `#8E9DAD` drawn dark;
  green and red merge under deuteranopia). With `connectors` on, a *Connectors* frame
  (`PartRole::Connectors`) holds a `Connector` path at each step's end from its bar to the next,
  1 px in the value axis's colour, dashed 3/3 while `dashed`. A step's value label is signed
  (*+420*), a total's plain. The legend lists *Increase*, *Decrease* and *Total*. References
  apply; *Order* does not. A row whose value is empty is not a step.
- **A radar** (`generate::radar`; `Options::radar`, saved skipped at its default) reads what a
  line chart reads, one spoke per category clockwise from `start_angle` (degrees from twelve
  o'clock, −360 to 360). Fewer than 3 categories say *A radar needs at least 3 categories* and
  more than 36 say *Too many spokes: N, at most 36* (`RADAR_SPOKES`), each drawing nothing; past
  2,000 points it is refused as too many marks. It draws in a *Body* frame holding a square
  *Radar* frame (`PartRole::PieFrame`, as a pie's), centred at its own size so it stays regular
  as the body resizes. The outer ring's radius leaves room for the longest category label (its
  width or height) and the axis gap, never under a quarter of the side. In the square:
  - *Grid*: rings at the value axis's ticks (`Gridline` series 0; `RadarGrid::Polygon` or
    `Circle`) in the value gridlines' colour, width and dash while the value axis and its
    gridlines show; spokes (`Gridline` series 1) by the radar's own `spokes` switch, in the
    category gridlines' colour, width and dash.
  - The value axis runs from the centre out and always holds zero, unless a range is typed. A
    value below the axis's start draws at the centre and is said (*‹series›, row N: below the
    axis's start*); one past its end draws on the outer ring and is said (*… past the axis's
    end*).
  - One *Series* frame per series: an `Area` while `filled` (at the area opacity) and a closed
    `Line` through its values in its dash, joined across empty cells; a series with fewer than
    two values draws none. Points (`Point`, in the series' own point shape, a circle when
    it has none) follow `Lines::points`, hollow on the
    ground's brush, filled as a mark.
  - *Category labels* (`CategoryAxis`) outside the outer ring in the tick role, anchored by
    angle: starting at the point on the right, ending there on the left, centred near the top
    and bottom; ring labels (`TickLabel`) up the first spoke in a *Value axis* frame.
  - No value labels, plot background or references: a radar never builds the rectangular axes
    those hang on.
- **A scatter** reads its category column as X, numbers on a tick axis like the value axis (a row
  whose X is not a number is left out and said), and each series column as a Y series; with a
  group column, the first series split into one series per group value, coloured through the
  palette in first-seen order unless the group's name is styled (*Colours by name*, below). With
  a size column it is a bubble chart: a bubble's side is the
  largest size times the square root of its share of the largest value, so its area follows the
  value, and a row with no size, or a size below zero, which has no area, is left out and said
  (*Row 4: no size*, *Row 5: a negative size*), once however many series it holds. A note names
  the table's row, counting rows with no X. Points are circles, squares, or diamond and triangle
  paths, centred on their place at their own size: a series' own shape, else the chart's (a
  group takes its series'). Vertical gridlines follow the category axis's
  *Gridlines*. *Start at zero* is off by default on every axis; columns, bars and areas hold zero
  whatever it says.
- **A pie** reads the first series by category, each slice its palette colour by category unless
  its name is styled (*Colours by name*, below), and its legend lists the slices. A zero is not
  drawn; *Group small slices* folds two or more slices under its share into *Other* (the
  palette's last colour, under *From variables* the group's last), and never every slice, which would leave one slice to draw as a
  progress ring. The pie sits in a square frame
  centred in the body at its own size, so it stays round as the chart resizes; each slice is a
  wedge path pinned by its own box; its corner radius rounds the wedge's corners as a path's
  per-anchor radii, and the box is the rounded outline's. Labels sit two thirds out on a pie, mid-ring on a donut, or
  outside on a leader line, the pie shrunk to leave them room; a slice too thin to draw past its
  pad angle gets no label and no leader line, unless it is the only slice. **One slice of at most 100 is a
  progress ring**: its share of 100 drawn over a *Track* in the value gridline colour.
- **Values the kind cannot draw are left out, and said.** Negative values in a pie, text in a
  series column, a row with an empty category, a Sankey row whose value is not above zero or whose
  From is its To: the card's data line says *2 values left out* with the reasons in its tooltip. Column, bar and area charts draw negatives below the baseline;
  stacked variants stack positives and negatives apart.
- **Colours by name.** A pie's slices, a grouped scatter's groups, a Sankey's nodes and the bars
  of a chart coloured by category (`chart::by_category`: *Colour by category* on a column or bar
  chart showing one series; a category's place is its row among the rows with a category, and
  the legend lists the categories) are coloured by name, not by series: each takes the style `Chart::nodes` holds under its name, else
  the palette at its place (`chart::named_marks`, in the generator's order). *From variables*
  binds these by name in order, as it binds a series chart's series, so the colours drawn are
  the ones bound and the dropdown lights only when they are.
- **Empty cells**: a bar is not drawn; a line breaks, unless *Connect gaps* is on. In a stacked
  or 100% area with *Connect gaps*, a gap stands on the stack beneath it, zero thick, so the
  gapped series' line dips to the series below there rather than cutting across it; a gap at a
  run's start or end is not drawn. A value with no neighbour to join is drawn as a dot as wide as
  the line, and counts as a mark.
- **Limits.** A table holds at most 10,000 rows and 64 columns, a cell at most 256 characters.
  A chart draws at most 2,000 marks (bars, points, slices, a waterfall's steps); past that it draws nothing new and the
  card says *Too many marks: 3,400 bars, at most 2,000*. A line or area is one path per series and
  takes all 10,000 rows, but its points and its value labels are one mark per value each, so
  either shown counts (*points*, else *value labels*). A column or bar chart draws at most
  2,000 categories, series or none (*Too many marks: 3,000 categories*). A pie draws at most 100 slices, and *Group small slices* folds those under
  a percentage into *Other*. A Sankey draws at most 200 nodes and 1,000 flows. A pie's and a
  scatter's limits are judged before the legend is laid out, and a Sankey's names are looked up
  by hash, so a table past a limit costs its rows, not rows × names.

### Sankey

- **The data is a list of flows**, not categories by series: *From*, *To*, *Value* per row
  (`Search, Signup, 1200`). Rows with the same From and To add up. A node's value is the larger
  of what flows in and what flows out, so a node that leaks (more in than out) shows the leak as
  the unfilled end of its bar.
- **Columns by depth.** A node with nothing flowing in is in the first column; every other node
  is one column past the furthest node flowing into it. *Alignment* then moves nodes: *Justify*
  (the default) sends every node with nothing flowing out to the last column, *Left* leaves them
  where depth put them, *Right* counts depth from the end, *Centre* moves a node with nothing
  flowing in next to the first node it feeds.
- **Order within a column** starts in table order (the first row naming a node places it) and is
  improved by six relaxation passes (`RELAX_PASSES`), alternately left to right toward what flows
  in and right to left toward what flows out, each moving nodes toward the flow-weighted centre
  of what they connect to and then pushing overlaps apart down and back up from the bottom. A
  fixed count, not a convergence test, so the same table always draws the same chart. *Order:
  Table order* skips the passes. One height scale serves every column, so a value is as tall
  everywhere; a node's place and height are pinned in percent of the body and its width stays.
  The node gap gives way in a crowded column: the gaps of the column with the most nodes take at
  most half the body's height, so its nodes keep the rest.
- **Flows** are ribbons, each a filled path between two cubic curves, as thick as its value,
  stacked on each node in the order of the nodes at their other ends so ribbons cross as little
  as they can.
- **Loops are refused**: a table where flows lead back to a node already passed draws nothing,
  and the card says *Flows loop back: Signup → Search → Signup*. Drawing a loop needs ribbons that
  turn backwards, a different picture (`non-goals.md`).
- **Colours belong to nodes.** The Data tab's Series block is *Nodes* for a Sankey: one row per node name
  with its swatch, bindable like a series'. A flow is coloured by its *Source* node (the default),
  its *Target*, a *Gradient* between the two (a linear-gradient fill across the ribbon), or one
  *Neutral* colour (the value axis's colour), at the flow opacity. A *Gradient* runs across the
  ribbon from the source node's edge to the target's; a node colour bound to a variable has no
  stop to give, so such a flow takes its source's paint.
- **Labels** are the node's name, or name and value, beside the node: outside for the first and
  last columns, on the side away from the chart's middle for the rest. There is no legend and
  there are no axes.
- **Double-click** on a node selects the first row naming it; on a flow, its row.

## Options

All live in the chart's own inspector card (*The Chart card*). Each is shown only for the kinds
it applies to; switching kind keeps the others' values.

- **Style presets** (`chart::Preset`). A preset is a set of option values written over the
  description's style fields in one step, not a link: *Clean* (the defaults, no mark stroke),
  *Soft* (rounded marks and slices, filled points, a dashed value grid, a *Solid* mark stroke of
  1.5 px in the background), *Bold* (heavy marks, no grid, large values outside at weight 600
  with stack totals, but not on a scatter, which draws no value labels; a Sankey's nodes 18 wide
  and its flows at 60%), *Minimal* (no axes, no grid, no legend, no Sankey labels: a sparkline
  when the chart is small), *Outline* (an *Outline* mark stroke at 1.5 px and lines as thin,
  `chart::OUTLINE_WIDTH`). Every preset changes something each kind draws, so no two cells of a
  kind look alike. A preset owns exactly the options some preset sets, writing *Clean*'s value
  into each it does not set itself (`Preset::apply`): the whole mark stroke, its colour
  included, stack totals and the value role's weight among them, and no other role setting.
  Everything else is left alone: data, palette, theme, text family, number formats, and an option no
  preset sets, so a user's bar gap survives a Style while the group gap (*Bold*) and the radius
  (*Soft*) follow it.
- **Palette** — *Mastik* (eight colours, every two at least 7 apart (CIE76) under protanopia,
  deuteranopia and tritanopia, on either theme: `vision.rs ·
  the_mastik_chart_palette_survives_the_dichromacies`), *Cool*, *Warm*, *Mono* (one hue in steps), or *From
  variables*: a group of colour variables
  that may bind a fill (the name before the last `/`, else the collection's name; its variables
  in the table's order), stored bound in `Options::palette_group` (at most
  `MAX_PALETTE_GROUP`): an unset series or named mark takes the group's colour at its place,
  round again past the last (`chart::place_fill`, the one read of a place's colour, which the
  generator and the card share), so a mode switch recolours the chart and a series added later
  takes the next colour. Picking a group (`chart::with_variables`) or a palette
  (`chart::with_palette`, which clears the group) puts every series and named mark back to
  unset, unbound; a series' own swatch, once edited, is its own. The group is stored rather than
  bound series by series so that a chart style's palette moves exactly the unset series. The
  palette dropdown lists the four palettes, then the groups under *From variables*; a group lights
  while the stored group runs through it in order, or, in a file whose series were bound one by
  one, while the series do (`chart::bound_variables`), and the dropdown reads *From variables ·
  ‹group›*.
- **Ground and theme.** The text ink, the axes' and gridlines' colours, a series' colour and a
  named mark's are each an `Option`: unset, the generator derives it from the ground the chart
  is drawn on and `Options::theme` (*Auto*, *Light*, *Dark*; *Auto* for a new chart). Nothing is
  rewritten when the ground or theme changes, so a mode switch, a width pick, the page's ground
  or a moved parent each draw right; set, a colour stays what it is.
  - **The ground** (`chart::ground_of`) is the chart frame's own visible fills, else each
    ancestor frame's in turn (groups skipped), else the page's ground
    (`DEFAULT_CANVAS_BACKGROUND` when the page has none), each translucent layer composited
    over what is under it until opaque; a gradient reads as its first stop, an image not at all.
    Its brush is the frame's own fill as it is, binding included, while that one opaque fill
    alone makes the ground; anything else passes as its literal colour, so the chart frame stays
    the only user of its variables. `Ground::vars` carries the colour each variable the chart
    binds draws at the chart, so the generator judges contrast without the document. `Ground::from`
    says where it was read (the frame, an ancestor, the page).
  - **The theme drawn** (`Chart::drawn_dark`): *Light* and *Dark* are fixed; *Auto* reads the
    ground stamp and draws dark when the dark ink contrasts more with it (WCAG) than the light
    ink does by more than 0.25 (`chart::dark_on`), so a mid grey does not flip per nudge.
  - **The chrome** (`Chart::chrome`, read through `Chart::ink`, `axis_colour` and
    `grid_colour`): *Light* and *Dark* take `chart::chrome(dark)`'s fixed greys — ink, axes,
    gridlines and ground 0.35, 0.75, 0.9 and white on light; 0.72, 0.38, 0.22 and `#18181B` on
    dark. *Auto* takes the drawn theme's ink and draws gridlines at 12% and axes at 30% of that
    ink over the ground.
  - Each palette has dark colours (`chart::palette(p, dark)`), each its light twin at the same
    place lifted for a dark ground, so a series keeps its hue. Dark *Mono* runs brightest first,
    so the first series still leads. An unset series or mark draws `palette(p, drawn_dark)`.
  - The frame's background stays the frame's fill. Only the card's *Light* and *Dark* pick turn
    it, and only while it is still a theme's ground (*The Chart card*, the picture's theme
    cells); the generator
    never paints it.
- **Plot background** (`Options::plot`: a fill, unset by default, and a radius) — a
  `PartRole::Ground` `Rect` named *Ground*, the Plot's first child, under the grid. Only kinds
  with a rectangular plot (`ChartKind::rect_plot`) draw one. Hollow points fill with it. A progress ring's track is `PartRole::Track`.
- **Marks**:
  - *Bars* (Column, Bar): group gap (% of a band), bar gap (% of a bar), corner radius on the end
    away from the baseline or all corners, and *Order*: *Table order*, *Largest first*, *Smallest
    first* (`Bars::order`). The key is the first series shown, or each stack's total when
    stacked; the sort is stable, a category with no value last. `chart::category_order` gives
    the drawn order: a mark's index counts drawn places, so `chart_data::cell_of` maps a
    double-clicked mark back to its row through it. Shape: *Bars* or *Lollipops*, with the
    stem width, head size, head shape, head fill, *Connect series* and the stem colour
    (*Lollipops*, above). A waterfall takes the group gap and radius, never the bar gap or
    *Order*.
  - *Steps* (Waterfall, `Options::waterfall`, saved skipped at its default): the three step
    colours, the categories that are totals, the final total's name (`None` adds none), and
    *Connectors* and *Dashed connectors*.
  - *Mark stroke* (every kind, `Options::stroke`: `MarkStroke { style, width, colour }`): bars,
    slices, points and Sankey nodes take an inside stroke of the given width, none at 0 (the
    default). *Solid* fills the mark in its colour and strokes it in the stroke's colour, unset
    the ground's brush, which separates neighbouring marks. *Outline* strokes it in the stroke's
    colour, unset each mark's own, over a 14% tint of the mark (`chart::OUTLINE_TINT`; a bound
    colour keeps its binding at that alpha). The stroke is inside so a mark keeps the size its
    value gives it. Lines are strokes already and areas keep their opacity; a legend swatch
    stays solid.
  - *Lines* (Line, Area): width, curve (Straight, Smooth, Step), points (None, Hollow, Filled) and
    their size, per-series dash, area opacity, *Connect gaps*.
  - *Slices* (Pie): hole (% of the radius, 0 for a pie), pad angle, corner radius, start angle,
    *Order* (`Slices::order`, the same three, clockwise from the start angle), *Group small
    slices* below a percentage.
  - *Points* (Scatter): size, shape (Circle, Square, Diamond, Triangle), opacity, the bubble's
    largest size.
  - *Flows* (Sankey): node width, node gap, node corner radius, alignment (Justify, Left, Right,
    Centre), order (Automatic, Table order), flow colour (Source, Target, Gradient, Neutral),
    flow opacity, labels (Name, Name and value, Off).
  - *Fade* (`Options::fade: Fade { on, to }`, `to` 0 to 100, saved skipped at its default;
    columns, bars, waterfalls and areas; not lollipops, not a radar's areas): a generated linear
    gradient from the mark's colour at its value end to `to`% of its alpha at its baseline end.
    A bar's runs in its own box (top of a rising column, right of a rising bar, the other way
    when negative), a waterfall step's from its far end to its near one; an area's runs in the plot's space from the area's edge farthest from the
    baseline to the baseline (zero clamped to the plot). A bound colour has no stop to give, so
    it draws flat, said once per series on the left-out line (*Fades need an unbound colour:
    ‹series› draws flat*; `generate::fade_last`), on a waterfall once per step kind, whose colour
    it is (*Increase draws flat*). Legend swatches stay solid. No preset owns it.
  - *Radar*: grid (Polygon, Circle), *Spokes*, start angle, and from the Lines options the
    width, point size, points and area opacity, and the per-series dash.
- **Axes** (not Pie or Sankey): per axis, *Show*, its line (off by default on the value axis, whose
  gridlines carry it), its tick marks, the colour both draw in, its labels and their angle (Auto,
  0°, 45°, 90°, on either axis and either side of the plot; Auto turns category labels under
  columns 45° and then thins them to every *n*th when they would touch, and keeps every other
  axis's flat; a set angle beside the plot thins a bar chart's category labels by their turned
  height),
  a title, and for a value axis its range (Auto or a typed min and max, refused past
  `chart::MAX_AXIS_VALUE` either way or when its width is thinner than a billionth of its ends;
  a value past the range is placed at most a million ranges off and clipped by the plot; a reference's typed value keeps the same magnitude cap, so a range it widens stays finite),
  *Start at zero* (always
  on for columns and bars, whose length is the value), the tick count (Auto aims for five on
  1-2-5 steps), side (left or right, top or bottom), number format and line width
  (`Axis::line_width`, for its line, baseline and tick marks). Gridlines per axis: on or off,
  solid or dashed, colour, width (`Gridlines::width`); a band axis (columns, bars, lines, areas) draws none, so only a
  scatter has category gridlines, and a radar's category gridline settings style its spokes.
- **Values** (value labels): Off, Inside, Outside, End; a label that does not fit inside its mark
  is not drawn. Pie labels: the value, the percentage or the category, inside or outside with a
  leader line. A scatter and a radar draw no value labels. *Inside ink* (`Values::inside_ink`, *Auto* or
  *Text*): under *Auto* a label inside its mark (a bar's or a waterfall step's at Inside or End, a
  stack segment's, a pie label on its slice) is written in the ground's brush when the ground contrasts more with
  the mark than the value role's ink does. A mode switch that recolours only a bound mark does
  not regenerate, so that choice is remade at the next regeneration. *Stack totals*
  (`Values::totals`) on stacked, not 100%, columns and bars.
- **Legend** (not Sankey): Off, Top, Bottom, Left, Right, with its alignment; a one-series chart
  starts with it off. *Swatch* (`Legend::swatch`: Square, Circle, Line): *Line* is a 14 × 2
  stroke in the series' dash, drawn only on lines and areas (elsewhere it draws Square); a line
  chart's sample starts on it. *Label line ends* (`Legend::line_ends`, lines and areas) and what
  they say (`Legend::end_label`: *Name*, *Name, value*), in the series' colour or the legend's
  ink (`Legend::end_ink`: *Series*, *Text*). A switch, not a legend position, because every
  preset writes the position.
- **Highlight** (`Chart::highlight`; not Sankey), applied over the finished parts by key
  (`generate::apply_highlight`). *Categories* reaches bars, slices and category labels, not on a
  scatter; *Series* reaches bars, lines, areas and points (a scatter's groups by name), not on a
  pie (`ChartKind::highlights`, which `set_chart` reads too). A waterfall's legend swatches key
  its step kinds and stay as they are. When the target names
  something drawn, every other mark (bars, slices, points, lines, areas, legend swatches) takes
  the muted colour, or under *Faded* its own at `FADED` (30%) of its alpha; a muted line's stroke
  is 75% as wide, and the lit series draw over the unlit (the tree, above). Under *Highlighted
  only* (`values_only`) the value labels on unlit marks are dropped; unlit category labels take
  the muted colour, or under *Faded* their own ink at 30%. A target naming nothing drawn changes nothing.
- **Below zero** (`Options::below_zero`, a colour, off while `None`; columns, bars, lines and
  areas, not 100%): a bar with a negative value takes it (stacked, the negative segments). A
  line or area draws again in it inside a *Below zero* frame (`PartRole::Series` index 1)
  clipped to the plot under the baseline, holding a copy of the line (`Line` index 1) and area
  (`Area` index 1), so the two colours meet on the baseline exactly whatever the curve. The
  legend gains one *Below zero* swatch while some drawn value is below zero, except on a 100%
  chart, where the colour draws nothing. Limits: a
  translucent area's copy draws over the area's own colour there, and a scrub preview's ghost
  parts have no clip, so the copy shows unclipped while dragging.
- **References** (`Chart::references`; kinds with a rectangular plot: columns, bars, lines,
  areas, scatter, waterfall).
  `Reference { id, kind, axis, at, to, label, colour, width, dash, label_at, in_range, visible }`:
  a *Line* or a *Band* (from `at` to `to`) on the *Value* or *Category* axis. Where it stands
  (`At`) is a typed value, a category (its band's centre), a statistic (*Average*, *Median*,
  *Min*, *Max*) of one series or every series shown, or for a band's end the axis's start or
  end. A statistic is over the values drawn, a stacked chart's over its stack totals, a 100%
  chart's over each value's share of its category; a scatter's X takes a typed number. New
  references default to a dashed 1.5 px line in `#C0392B`, labelled *Reference*, its label at
  the end, taken into the range.
  - An Auto value-axis range takes in each visible typed value with `in_range` (both ends of a
    band).
  - Bands sit under the marks in a *References* frame after *Grid* (`PartRole::References`),
    each a `Band` rect at 7% of its colour (`BAND_TINT`), clamped to the plot, its label at its
    top-left; a band's `{value}` writes both ends (*a–b*, an axis end left out).
  - Lines sit over the marks and value labels in a *Reference lines* frame (`References`
    series 1), each a `Reference` rect as thick as its width when solid, else a dashed path. Its
    `ReferenceLabel` is in the value role's type and the reference's colour, `{value}` written
    as where it stands, placed by `label_at` along the line: above a horizontal line (below
    when there is no room), right of a vertical one (left when there is none). A label that
    would cover one already placed (bands first, then lines in list order) takes the line's
    other side; with both taken it is left out and the left-out line says *‹label›: its label
    would cover another reference's*. An empty label writes none.
  - A line outside the axis's range is left out, and the card's left-out line says *‹label› is
    outside the axis's range*.
- **Number format** (one per value axis and one for values): decimals, thousands separator,
  prefix and suffix (`$`, `%`, ` kg`), *Compact* (1.2k, 3.4M), *Percent* (×100 with `%`). Auto
  decimals are the tick step's own (a step of 1e-9 writes nine places), and a number past 21
  digits takes an exponent (`1e200`, `2.5e-25`; `chart::scale::format`).
- **Text**: one family and weight for the chart, a size each for tick labels, values, legend and
  axis titles, and the ink colour, from the Type controls the inspector already has. A chart starts
  with the document's default text family, as the Text tool's first node does. **By role**:
  `ChartText::tick`, `value`, `legend` and `title` (`RoleText { weight, ink }`) each override the
  chart's weight and ink, unset taking the chart's. Every label and every measurement in the
  generator names its role (`generate::Role`): tick and category labels are *tick*; value
  labels, stack totals and pie labels *value*; the legend, line-end labels and Sankey node labels
  *legend*; axis titles *title*. A pie's leader lines stay in the chart's ink.
- **Colours** for axes, ticks, grid, text, the role inks and the mark stroke are unset (derived:
  *Ground and theme*, or for a role the chart's ink, for the stroke the ground or the mark) until
  picked, then `BrushSource`s like the series', so they bind to variables the same way, and the
  card edits each. A Sankey's *Neutral* flows draw in the value
  axis's colour and a progress ring's *Track* in the value gridlines', so their rows on the card
  write those two.

A chart has no title or caption of its own: a text layer next to it does that, and stays free.

## Chrome

### Making one

- **The tool rail's Chart slot**, after Place image: a grouped slot (`rail::Group`) whose members
  are the nine kinds, holding the last kind picked (`switches.rail_chart`, `prefs.view.rail_chart`). Key
  `J`, the chart tool's letter in Illustrator; it arms the slot's shown member. Each member wears
  its kind's glyph.
- **The gesture** is the frame tool's: drag a box with the create box and size pill, or click for
  a 480 × 280 chart at the click (`tools::CHART_CLICK_SIZE`), named for its kind (*Column
  chart*). It starts with a white fill, or none when any frame from its parent up is painted
  (`chart::starting_ground`), so a chart drawn on a card reads the card; the canvas drop and
  `insert_chart` start the same way. The new chart has the kind's sample table (`Chart::sample`: *Category*,
  three series, six rows: *Jan*–*Jun*; a scatter's numeric *Hours* and two Y series; a Sankey's
  *From*, *To*, *Value* with eight flows over three columns; a waterfall's *Step* and *Change*:
  *Revenue* 420, *COGS* −180, *Gross* as a total, *Opex* −120, *Other* 20, *Tax* −30, then the
  final total *Net*; a line chart's legend on the *Line* swatch), the *Clean* preset and the *Mastik*
  palette. The data window stays closed: drawing is not the moment to edit the table, and
  double-click or the card's *Edit data…* opens it. Undo step *Insert chart*. A press where the chart would land inside a main component, an instance or a
  mask makes nothing and says *A chart cannot go inside a component, an instance or a mask*
  (tried on a copy of the document, so the placement rule stays the core's).
- **Other doors**: the palette's *Insert chart* (aliases *chart*, *graph*, *plot*, *waterfall*,
  *bridge*, *lollipop*, *dumbbell*, *radar*, *spider*), which arms the tool on the rail's current kind,
  or on the kind the query names (*waterfall* and *bridge* a Waterfall, *radar* and *spider* a
  Radar, `menu::Item::CHART_KIND_WORDS`), which the rail then keeps; *lollipop* and *dumbbell* are
  column options, not kinds, and only find the row; a `.csv` or `.tsv` dropped on the canvas, which makes a chart at the drop from the file
  (*Import*, below): a Scatter when the file's first column is numeric, a Sankey when it has
  exactly two text columns followed by one number column, else a Column chart. A dropped file's
  chart opens with the data window on it (`insert_chart_at`).

### On the canvas and in the layers tree

- **A chart selects as one layer.** `query::hit_test` answers a hit on any part with its chart
  frame, once, so a click, a hover, a double-click and `Enter` all meet the frame and never step
  inside it; the app's own pick (`pick_leaf`) takes the chart frame as the leaf. Every older canvas
  door meets it as one layer too:
  - The frame index (`FrameIndex`) leaves out its part frames, and the chart frame is never a draw,
    drop, paste or guide target (`target_artboard`, the move destinations,
    `paste_into_selected_frame`, `frame_at_world`): the layer lands beside it in what holds it.
  - Bulk selects take no part (`may_select_in_bulk`): the marquee and `Ctrl+A` offer a chart on
    the page whole (`marquee_range`), and *Select same* and the Group colours' select pass over
    its parts.
  - Its generated padding and gap offer no spacing handles (`spacing_subject`); the Chart card
    owns them.
- **Double-click opens the data window** with the cell behind the clicked mark selected
  (`query::chart_part_at` finds the part, `chart_data::cell_of` its cell): a bar's, point's or
  value label's series at its row (a lollipop's stem and head its bar's; a waterfall step's row
  through `chart::waterfall_step_categories`, its final total the last row), a stack total's
  first series at its row, a slice's value (its
  value label's too), a category label's row, a flow's row, a Sankey node's first row naming it;
  a line, an area or a legend entry its column's first row, a line-end label its column's last
  row. `chart_part_at` skips container parts, since a series frame spans the plot and would
  otherwise win over the mark drawn inside it; the context menu's *Highlight* rows find their
  mark the same way. A category mark counts the categories, which leave out the rows with an
  empty category, so its row is found by skipping those; a scatter's point carries its row.
  Anything else selects the first cell. A reference line, band or label opens that reference's
  popover on the Chart card instead (`InspectorPopovers::reference`), on the References tab.
- **Resize** is the frame's: the chart lays itself out again into the new size, its type staying
  the size it is.
- **The layers tree** shows a chart as one row with the chart glyph and no disclosure; its parts
  are not listed, matched by the layer search or the palette, and the row takes no drop. A
  chart wears `CHART` wherever a layer's glyph is shown (`ui::node_glyph`). After a flatten
  the row is a frame and its tree opens.

### The Chart card

The chart's inspector card (`panels/chart/`), after Item, so a chart frame shows identity,
Align, Transform, Position, Item, **Chart**, Appearance (the frame's ground and opacity), Fill,
Stroke, Effects, Export. A frame's *Frame templates*, *Layout grid* and Container cards, and the
group colours of what is inside it, are not shown (`inspector_single`'s `is_chart`). Every edit is
one `SetChart` of the whole description; a scrubbed number previews through
`EditorSession::set_preview`, which draws the parts the new description generates in place of the
chart's own (`RenderOverrides::replace_chart`: the children hidden by the child-order patch, the
new parts as ghosts) and remembers the description (`EditorSession::chart_drawn`) for the card
and the picker. Its rows follow the card rules: dropdowns `CONTROL_H` tall (`ui::combo_height`),
switch rows `ui::SWITCH_ROW_H` as Settings', and each colour row one `ui::field_row_pressable`
whose whole width opens the picker, lit while the picker serves it.

Nothing on the card folds. A head stays put — the type, a picture of the chart, its readout, the
preset cells and a tab strip — and the open tab's rows follow it, then **Flatten chart**
(`ui::action_button`, `Ctrl+E` in its tooltip) at the foot.

- **Type** — a `ComboBox` with the kind's glyph and name (`ui::combo_chevron`, `ui::menu_rows`,
  each row its glyph, `rail::chart_glyph`; tooltip *Chart type*) and beside it the kind's
  variants as drawn square cells (`ui::segmented_square_w`), each named in its tooltip. A
  switch to or from a Sankey re-reads the mapping off the table's columns (`Chart::with_kind`,
  which the verb uses too). Undo step *Chart type*. While a column or bar chart draws
  lollipops, the stacking cells are disabled with *Lollipops do not stack*.
- **The picture** (`chart_head`, `chart_picture::anatomy::draw`) — the chart's own description,
  its bindings resolved (`ChartCardCache::drawn`), its table cut to a few rows (8; a scatter's
  80, a Sankey's 40) so the marks read at this size and a long table costs nothing. It is
  generated on a scratch document at 1.75 world units a point, so a 10-point tick label comes
  out near 6, and rendered on the CPU renderer on the frame's own solid background, else the
  drawn theme's ground, inside a `ui::preview_tile` `CHART_TILE_H` (142) tall, the plate inset
  under a corner row. The parts the open tab edits stay lit and the rest fade to 20% of their
  opacity through `RenderOverrides`, since the document refuses ops on a chart's parts:

  | Tab | Lit |
  | --- | --- |
  | Data | marks, legend |
  | Marks | marks, the plot's ground |
  | Axes | the open axis, gridlines |
  | Labels | values, legend, tick and category labels, axis titles |
  | References | references |

  It is cached through `ui::tile_image`, keyed by the card cache's key, what is lit, the ground,
  the plate's size and the display scale; while a scrub previews it draws at one pixel a point.
  - *Parts that open a tab*: the plot (else the body) opens Marks, an axis opens Axes turned to
    it (not on a radar, whose axis frames are its whole square), the legend opens Labels, and each reference line or band (given at least 8 pt each
    way) opens References (`part_tab`). They are sensed after the tile, so they take the
    pointer from it; a hovered one draws a 1 px `accent_400()` hairline, and its tooltip says
    what a click opens (*Legend · opens Labels*, a scatter's *X axis · opens Axes*).
  - *Corners*: top left, `ui::tile_corner_label` names what is lit (the tab, or on Axes the
    axis, `axis_titles`). Top right, the theme as three `TOOLBAR_CELL_H` cells
    (`chart_theme_cells`), each wearing the ground it picks, *Auto* split light and dark corner
    to corner; tooltips *Auto theme*, *Light theme*, *Dark theme*, undo step *Chart theme*,
    setting every chart the card writes. Picking *Light* or *Dark* (`chart_set_theme`)
    also turns, in the same step, each such chart's background that is a lone visible literal
    solid (no fill style, no variable) still at either theme's ground (`theme_default`:
    `chart::chrome(false).ground` white, `chrome(true).ground` `#18181B`) to the picked theme's
    ground, since such a background is no choice of the person's; one they chose stays. *Auto*
    leaves the background alone.
- **The readout** (`ui::readout_line`), two lines: what the chart is and what it reads
  (*Grouped columns · 3 of 3 series over 6 rows*, *Donut · 5 slices*; a waterfall, which steps
  through its first series, reads *1 of N series*), then its preset or
  *Custom* and how it is dressed (*Custom: no legend, values outside, dashed grid, drawn dark*).
- **Presets** — the preset cells in a row, each a drawing of its preset for the chart's kind
  (`panels/chart_picture.rs`) on a 44 × 32 grid, not the chart shrunk: few, thick marks that
  change only what the preset changes. A narrow cell draws it smaller, keeping 5 px each side
  as above it so it clears the lit ring; the cells sit 2 px apart so the width goes to the
  pictures. It is rasterised at a whole-pixel size with every straight edge and hairline
  snapped to the pixel grid, and drawn at a pixel-aligned spot, so a smaller picture stays
  crisp. Donut, Bubble and a column or bar chart's lollipops have drawings of their own;
  stacking variants keep their kind's. The marks wear the chart's first colours (series, a
  pie's first slices, a Sankey's first nodes, a waterfall's increase, decrease and total; the
  palette in the theme drawn fills the rest), so a chart drawn dark
  has cells in its dark colours; the chrome is the app theme's text ink, and
  there is no ground: a 1 px frame sits over the cell's hover and lit fills. Outline's tint is
  22% there, against the chart's 14%, which vanishes at this size. The pictures are rasterised
  through `rasterize_paths` and cached with the generator's left-out values while the
  description, its bound colours resolved, the ground stamp, the drawn size, the display scale
  and the app theme are unchanged (`ChartCardCache`), so a bound variable's new value, a mode
  switch or a theme switch redraws them (`style_pictures_follow_a_bound_variables_value`). The
  preset the options are exactly at lights. Undo step *Chart style*.
- **Tabs** — `ui::segmented_words` over *Data*, *Marks*, *Axes*, *Labels*, *References* (*Refs*
  when the words do not fit). The open tab is app-wide (`MastikApp::chart_tab`), so every chart
  opens on it. A tab the kind lacks is greyed with its reason as its tooltip (*A pie has no
  axes*, *A Sankey has no axes*, *A radar takes no references*, *Only a chart with axes takes
  references*), and the card shows Data, keeping the remembered tab for the next chart
  (`shown_tab`). A tab switch (`open_chart_tab`) closes the reference popover and a picker
  serving a chart slot, since the rows they hang from are no longer drawn.

Inside a tab, each block is a `ui::block_eyebrow` scope (`chart_block`). A choice that is a shape
is **drawn** (`panels/chart/glyph.rs`): painted on a 26 × 16 grid in the segment's ink, centred
and shrunk to fit a narrower cell, named by its cell's tooltip, a disabled cell in the disabled
ink. Each field's undo step is its label (*Bar radius*, *Legend position*). Each segmented, drawn
or dropdown option is one table of value and name (`chart_segments_of`, `chart_drawn_of`,
`chart_menu_of`), and a value outside it lights no cell. An option the chart does not draw stays
on the card, disabled with its reason.

- **Data** — led by the table the chart reads (`chart_table_dropdown`), the List card's Data
  dropdown, `list_data::table_combo` (`lists.md`, *The List card*), with a first row *Own table*
  (`TableRows { own }`, tooltip *A table of the chart's own, which nothing else reads*), a
  separator, every data set in the document (*name · N rows*, or *name · not used*), a separator,
  *Save as table* (`icon::FLOPPY_DISK`, while the chart reads no set the document has) and *From
  a file…*. The closed face shows *Own table*, the set's name, or *Missing data* with
  the note *Its table is not in this document: pick one*. Picking a set
  moves the chart onto it (`move_chart_to_set`, `Chart::reading`), undo step *Chart data*,
  status *The chart reads ‹name›*; *Own table* keeps the rows as they are and stops reading the set, which
  stays (`chart_own_table`), undo step *Chart data*; *From a file…* reads the picked file on the
  worker (`chart_data_dialog`, `Then::ChartData`) into a new data set named for the file, linked,
  and moves the chart onto it in one step; *Save as table* is the data window's (*The data
  window*). Then the summary (*3 series · 12 rows*, a Sankey's
  *8 flows*; a `ui::selection_note`), *Edit data…* (an `ui::action_button`, tooltip *Open the chart's table over the
  canvas*), the source line while linked (`chart_source_line`; a chart reading a set shows the
  set's, the List card's `data_set_link_rows`; both painted by `chart_import::link_rows`), the
  left-out line (*2
  values left out*, the reasons in its tooltip) or the refusal (*Too many marks: …*, *Flows loop
  back: …*) as a warning `ui::note_line`, as the List card's, and the mapping: *Category* (*X axis* for a scatter) or a Sankey's
  *From*, *To* and *Value* as dropdowns of columns. Then a block of the chart's colours, *Series*
  (or *Slices*, *Nodes*, *Groups*, *Categories*, `named_mark_noun`; a waterfall's *Steps*), then
  a *Highlight* block (not a Sankey). Several charts show only *Edit data one chart at a time*,
  as their tables differ.
  - *Steps* (a waterfall, in place of Series): the *Increase*, *Decrease* and *Total* colour
  rows (`ChartColour::Step`, *From the theme* while unset), *Totals at* (a labelled dropdown of
  the categories, each listed once, then each total the data no longer names so it can be
  turned off (`totals_listed`); each pick turning one on or off; step *Waterfall totals*), *Final total* with
  its name field while on, *Connectors* and, while on, *Dashed connectors*, each its own step.
  - *Series*: the palette dropdown, unlabelled under the block's eyebrow, its face showing the chart's first four colours short of the
  chevron (not while bound, when the face names the group), then one row per column but the
  category: its colour row (swatch and name; on columns, bars, lines, areas and radars also a
  40 × 14 sparkline of what the series reads, in the order the chart draws, sampled to 48
  points with its ends kept, and its last value in the values' format, both in its colour; a
  bound row gives the sparkline up to its capsule), which opens the picker on `PaintSlot::Chart` (solid colours, and the *Variables* tab: a
  binding written into the description, `chart_bind_tx`, *Solid* detaching it to the colour
  drawn), and the eye, which
  shows the column as a series or hides it (a hidden series keeps its place and colour; its row
  shows that colour dimmed, and is disabled with *Show the series to change its colour*). A bound
  colour row (a series', a node's, and the card's other colour rows) shows its variable's name
  right-aligned in a capsule (`binding::capsule`, at most half the row, `binding::chip_tip` its
  tooltip). On a
  line, area or scatter chart a `…` button between them opens the series' style menu: its line's
  dash (*Solid*, *Dashed*, *Dotted*; not a scatter) and its points' shape, each group under a
  `ui::menu_eyebrow` (*Line*, *Points*) parted by `ui::menu_sep` (a line's unshaped
  points are circles; a scatter's take the chart's shape), undo steps *Series dash* and *Series
  point shape*. A chart coloured by name lists its named marks here instead
  (`chart::named_marks`, written through `chart::with_node_fill`): a Sankey's *Nodes*, a pie's
  *Slices* (by category) and a grouped scatter's *Groups*, one row per name in the generator's
  order with its swatch, and no eye. A node's row also shows, right-aligned in the muted ink,
  its total (`chart::sankey_totals`: the larger of what flows in and out) in the values' number
  format, a bound node's capsule before it. A chart coloured by category lists *Categories*
  (`named_mark_noun`).
  Picking a palette puts every series and node back on it (`chart::with_palette`). Columns and
  bars add *Colour by category*, disabled with *Colour by category needs one series* unless one
  series is shown.
  - *Highlight*: a dropdown, named by the block's eyebrow alone, reading *None*, the one or two names lit, or
    *‹n› categories* / *‹n› series*. It lists *None*, then, each after a `ui::menu_sep`, a
    *Categories* `ui::menu_eyebrow` over the categories and a *Series* one over the series (a
    grouped scatter's groups); lines,
    areas and scatters list series only, pies categories only, and a one-series chart
    categories only. Each pick turns one name on or off, a pick of the other kind starts over,
    and the dropdown closes after each pick. Steps *Highlight* and *Clear highlight*. While
    something is highlighted, *Highlight others* (*Muted* / *Faded*, each drawn with its word), under *Muted* the
    *Muted colour* row, and *Highlighted only* (values on the lit marks only).
- **Marks** — the kind's rows, then a *Stroke* block and a *Ground* block. Number fields sit two
  to a line.
  - *Bars* (columns, bars, waterfalls): the shape (*Bars* / *Lollipops*, drawn, step *Bar
    shape*; *Lollipops* disabled with *Lollipops do not stack* while stacked; none on a
    waterfall) and the fade (*Flat* / *Fade*, drawn, step *Fade*; none on lollipops) share a
    line. Then *Group gap* / *Bar gap* (*Bar gap* disabled with *A waterfall draws one bar a
    step*, or *Connected heads share one place* on a dumbbell). Lollipops then show *Stem* /
    *Head* (steps *Stem width*, *Head size*), *Head shape* and *Head fill* (*Filled* /
    *Hollow*) drawn on one line, *Connect series* (disabled with *Connecting needs two series*)
    and the *Stem colour* row, whose unset chip reads *Series*, with its restore button (*Use
    each series' colour* / *Already each series' colour*; step *Stem colour*). Other bars show
    *Radius* with a drawn *Round every corner* toggle beside it (`ui::field_button_drawn`, on
    while every corner rounds; not on a waterfall, whose steps round every corner already),
    then, while fading, *Fade to* (a percent field). Columns and bars end with a *Bar order*
    block: three drawn cells (*Table order*, *Largest first*, *Smallest first*) and, while
    sorted, a note naming the key (*By Revenue, the first series shown*, *By each stack's
    total*). A waterfall runs in table order and has none.
  - *Lines* and *Areas*: an area's *Curve* (drawn: *Straight*, *Smooth*, *Step*, every curve it
    draws; a line's curve is its Type variant) and fade share a line, then *Fade to*; *Width* /
    *Points* (the size), *Points* drawn (*None*, *Hollow*, *Filled*), an area's *Opacity*,
    *Connect gaps*.
  - *Radar*: *Radar grid* (*Polygon* / *Circle*), *Spokes*, *Start* (step *Radar start
    angle*), then the line's own rows (`chart_line_style_rows`): *Width* / *Points* (the size),
    *Points* drawn, and *Area* opacity, disabled with *Only a filled radar paints its area*
    unless filled. Its Series rows have the style button (the
    dash) as a line's, and its *Highlight* lists series only.
  - *Pie*: *Hole* (disabled with *Only a donut has a hole* on a plain pie) / *Pad*, *Radius* /
    *Start*, a *Slice order* block (the three orders, drawn), *Group small slices* with its
    threshold, and *Track colour* on a progress ring. *Scatter*: *Size* / *Largest* (disabled
    without a size column), *Opacity*, *Point shape* drawn. A Sankey's flow rows are here; its
    *Node labels* are on Labels.
  - On columns, bars, lines and areas, *Colour below zero* (disabled on a 100% chart with *A
    100% chart draws shares, none below zero*), and while on its *Below zero* colour row, which
    has no reset: turning the switch off is the way back.
  - *Stroke*: *Solid* / *Outline* drawn (step *Mark stroke*) beside a `CHART_SIDE_FIELD_W` (92)
    *Width* (step *Mark stroke width*), then the *Colour* row, whose unset chip reads
    *Background* (Solid) or *Series* (Outline), with its restore button (*Reset to the default stroke
    colour* / *Already the default stroke colour*, step *Mark stroke colour*).
  - *Ground*: *Background*, a colour row on the chart frame's own fill, opening the picker on the
    frame's Fill slot (`chart_background_row`), so its steps are the Fill slot's and it offers
    gradients as Fill does; a gradient shows its ramp in the swatch and reads *Gradient*.
    Disabled, naming why, over a fill style, several fills or an image (*The background is an
    image: edit it in Fill*). With no fill it reads *None*, and a click gives the frame the drawn
    theme's ground (undo step *Chart background*) and opens the picker. Its restore button is
    live while the lone fill is anything but the drawn theme's ground and writes that ground
    (step *Chart background*; *Reset to the theme's background* / *Already the theme's background*).
    It writes only the shown chart, even with several selected: it edits that frame's own fill,
    as the Fill card does. Then *Plot background*, reading *None* until a click sets `F2F3F5`
    and opens the picker; its restore button clears it (*No plot background* / *No plot
    background to remove*; undo step *Plot background*). Then *Pad*, *Gap* and *Rad*
    three to a line, prefixes cut short to leave a third-width field room for its value (steps
    *Chart padding*, *Chart gap*, *Plot radius*; the canvas offers no spacing handles for them,
    since padding is one value), *Rad* disabled with *No plot
    background to round* while unset. The plot rows are disabled off a rectangular plot (pies,
    Sankeys, radars): *Only a chart with a rectangular plot has a plot background*.
- **Axes** — a *Value* / *Category* strip (a scatter's *Y* / *X*; each cell a drawn glyph and
  its word, its tooltip `axis_titles`, which never names a side, since the axis can be moved
  off one) picks the axis the rows edit, kept app-wide (`MastikApp::chart_value_axis`). It is
  drawn in the card's head under the tabs, so it stays live over a styled chart's capsule. Then *Show value axis* (*Show category axis*), and while on:
  - *Line and ticks*: two drawn toggles, the axis line and the tick marks (drawn upright or
    across as the axis runs; steps *Value axis line*, *Value tick marks*, …) and *Width* beside
    them (step *Axis line width*), disabled with *No axis line or ticks to size* while neither
    draws; then the axis colour row, disabled with *No axis line or ticks to colour* while
    neither.
  - *Gridlines*: one drawn *None* / *Solid* / *Dashed* choice over `grid.show` and
    `grid.dashed` (`gridlines_at`; *None* keeps the dash, so the gridlines come back as they
    were), its step *‹Axis› gridlines* when the show changes, else *Dashed ‹axis› gridlines*,
    with *Width* beside it (step *Gridline width*, disabled with *No gridlines to size*); then
    the gridline colour row while they show. On a band category axis every cell is disabled
    with *Only a scatter's X axis and a radar's spokes draw category gridlines*, which also
    stands under it. A radar's category gridlines are its spokes, switched by Marks' *Spokes*:
    *None* is disabled with *The spokes are on: turn them off in Marks*, and the other cells set only
    the dash; while *Spokes* is off every cell is disabled with *The spokes are off: turn them
    on in Marks*, with no colour row. The block stays while the category axis is hidden, since
    the spokes still draw. Both widths run 0.5 to 8 and are not snapped to halves: a slow scrub's tenth would
    round back every frame and never move.
  - *Range* (the value axis, a scatter's X): *Start at zero* (on a line or a scatter), *Auto
    range*, which turned off starts at the extent the chart draws at its own size
    (`Generated::extents`, the generator's ticks at the frame's drawn size), with *Min* and *Max*
    fields that refuse to cross and scrub in whole numbers while the span is 10 or more, in the
    span's own fractions below that; *Format*; *Auto ticks*, and while off *Ticks*. *Format* is
    one control: a dropdown whose closed face is 12,345.6 written through the format, opening on
    *Prefix* and *Suffix*, *Decimals* (Auto, 0–3), and *Thousands separator*, *Compact* and
    *Percent*, the same rows whatever is set so the popup keeps its size; the popup is as wide
    as the dropdown, and the face is the only sample. The value labels have one too.
  - *Labels*: the label angle (*Auto* as its word, then *0°*, *45°*, *90°* drawn) and the side
    (two drawn square cells, *Left* / *Right* or *Bottom* / *Top* as the axis runs, a Bar
    waterfall's as a bar chart's: `axis_upright`) on one line, then the axis *Title*.
  - On a radar, which draws its labels round the ring and up the first spoke, *Line and ticks*
    is disabled with *A radar draws no axis line or ticks*, the angle and side cells with *A
    radar sets its labels round the ring*, and the title with *A radar draws no axis title*.
- **Labels** — what the chart writes:
  - *Values*: *Value labels* drawn (*No values*, *Inside*, *Outside*, *End*), or a pie's *Slice
    labels* switch, *Slice label* (*Value* / *Percent* / *Category*) and *Outside with a leader
    line*. A scatter's and a radar's rows stay, dimmed under *A scatter draws no value labels* /
    *A radar draws no value labels*. Columns and bars have *Stack totals*, disabled with *Every
    stack of a 100% chart totals 100%* or *Only stacked bars have a total*. *Inside ink*
    (`ui::labelled` over *Auto* / *Text*) shows only while some label can sit inside its mark: a
    bar or waterfall label Inside or End, or a bar's Outside on a stack, or a pie label on its
    slice. Then *Format*.
  - *Legend*: *Legend position* as five drawn cells (*No legend*, *Top*, *Bottom*, *Left*,
    *Right*) and, while it shows, *Legend alignment* drawn (*Start*, *Centre*, *End*), turned
    upright for a side legend. *Label line ends*, disabled off lines and areas with *Only lines
    and areas end where a label can sit*, with *Line end label* (*Name* / *Name, value*) and
    *Line end ink* (*Series* / *Text*) under it while on; then, while the legend shows, a *With
    a legend box* eyebrow over *Legend swatch* drawn (*Square*, *Circle*, and *Line* on lines
    and areas), lighting the swatch drawn (`Chart::drawn_swatch`): a stored *Line* off lines lights
    *Square*.
  - A Sankey has a *Nodes* block in their place: *Node labels* (*Name* / *Both* / *Off*).
  - *Text*: the family (the Type card's family dropdown, `family_dropdown`; empty is the
    document's default family and shows its name), *Text colour* (the ink, a series row's swatch
    field on `ChartColour::Ink`, bindable the same way, its tooltip on a missing family the Type
    card's), the four sizes (scrubbed in whole numbers) and the weight, a dropdown of the
    family's upright faces as the Type card's variant dropdown is (*Custom* when the weight
    matches none; a family whose faces cannot be read keeps a number field). Undo steps *Chart
    font* and *Chart text colour*. Then a *By role* eyebrow over four rows, *Tick labels*,
    *Values*, *Legend* and *Axis titles*: each the role's colour row (`ChartColour::Role`, its
    swatch faint while it takes the chart's ink, a reset button while set, tooltip *Use the
    chart's colour*) and a weight dropdown of the family's faces with *Chart's* first. Undo
    steps *‹Role› colour* and *‹Role› weight* (`ROLE_STEPS`).
- **References** — an eyebrow, *Lines and bands · n*, shown only once the chart holds one. Each row:
  the reference's swatch, its label, where it stands right-aligned in the muted ink (a band's
  *from–to*), then an eye (steps *Hide reference* / *Show reference*) and a × (*Remove reference*). After the rows, *Add
  reference* (`ui::action_button`, `PLUS`, one card column wide) adds a line at the rounded
  middle of the drawn value extent (step *Add reference*), under the smallest id from 1 the chart
  holds none under (`fresh_reference_id`), disabled with its reason: *A radar
  takes no references*, *Only a chart with axes takes references*, *Edit references one chart at
  a time* or *At most 16 references*; all but the last stand instead as the tab's note in
  place of its rows and the button. The row opens the reference's popover
  (`chart_reference_card`): an `Area` in the inspector's popover lane, `POPOVER_W` wide at
  `popover_anchor` level with the row, as the effect popover sits, so a colour picker it opens
  takes the lane to its left. Its *Line* / *Band* strip heads it with the `ui::close_button`
  beside it, as the colour picker's tabs have; the ×, a click away or `Escape` closes it. Its state is
  `InspectorPopovers::reference`, one of the lane's popovers (`InspectorPopovers::any`,
  `close_all`), and opening a context menu or the palette closes it (R4,
  `context-menus.md`). In it: *Line* / *Band*, *Value* / *Category* axis, the *At* dropdown (a band's
  *From*) listing *Value*, *Average*, *Median*, *Minimum*, *Maximum* on the value axis, the
  categories on the category axis (a scatter's X takes *Value*), and *Start* / *End* for a
  band's ends, with a place the chart no longer offers (after a kind switch, or a category the
  data lost) listed last and lit as *‹place› (not drawn)* (`reference_places`); the *To*
  dropdown, shown for a band only; a *Value* field, live under a typed value where the axis takes
  one and scrubbed in whole numbers, or an *Of* dropdown (*Every series shown*, then each series)
  under a statistic; *Label* (`{value}` writes where it stands); *Colour* and *Width*; the
  dash; the label place; and *Take into the range*, disabled for a computed or category
  reference: live when a value-axis line, or either end of a band, is a typed value
  (`Reference::typed_values`, which the Auto range reads too). The popover's height follows the kind, placed by `ui::settle_size`.
  A switch of axis puts a band at the axis's start to end; a switch of axis or kind that would
  leave a line at an axis end moves it to a place with a number to type: on the value axis the
  rounded middle of the drawn extent, on the category axis the first category (a scatter's X,
  its rounded middle). Each field is one step named for it (*Reference kind*, *Reference
  value*, *Reference label*, *Reference width*, …). Rows are not reordered.

The chart's own colours are colour rows (`chart_slot_row`, *Text colour*'s row): in Axes, the
*Value* / *Category axis colour* under *Line and ticks* and the *Value* / *Category gridline
colour* under *Gridlines*; in Marks, *Neutral colour* after *Flow colour* while a Sankey's flows
are Neutral, and *Track colour* on a pie drawn as a progress ring (`ChartCardCache::track`, read
off the generated parts). Undo steps *Chart axis colour*, *Chart gridline colour*, *Neutral flow
colour* and *Track colour*. While unset such a row reads *From the theme* (tooltip *Derived from
the theme and the background; pick a colour to set it*). The *Muted colour*, the Steps colours
and *Text colour* are such rows too.

**Restorable colours.** A colour row with a way back wears the restore button beside it
(`ui::reset_button`, through `chart_restorable_row`) at all times, disabled while there is
nothing to restore, with a live tooltip and a dead one; a live one says *Reset to …*, as the
app's resets do. A `chart_slot_row`'s unsets it (tooltip *Reset to the theme's colour*, undo
step the slot's name; dead, *Already the theme's colour*); the *Background*, *Plot background*,
*Stem colour* and mark stroke *Colour* rows have their own words, above. The picker's Solid list
has no unset row: the restore button is the way back. Text › *By role* rows, two to a line, show
theirs always, dimmed with *Already the chart's colour* while the role follows the chart, so the
colour row keeps one width.

**The Chart card is a style card** (`styles-variables.md`, *Styles*), the chart slot's: its
head's `⋯` is the slots' menu (*Apply style…*, *Create style…*, *Detach style*). The head — type,
picture, presets, tabs — leads, live, above the capsule (`style_card_parts`' `head`). Styled, a
look tab's rows (Marks, Axes, Labels) go into the capsule, read-only as on any styled card; after
it, that tab's own rows stay live under a *This chart* eyebrow, being what sits among the look's
rows but is the chart's own (`chart::Options::look` leaves them out): on Marks the *Background*
row (the frame's fill, never the style's), a column or bar chart's bar shape and *Bar order*,
and a pie's *Slice order* and *Group small slices*; on Axes the open axis's typed range and
title. Data and References are wholly live after the capsule, then *Flatten chart*. While a
chart style the card is not editing holds the look, what the look holds outside the capsule is
shown disabled with *From the style · Detach to edit*: the theme cells, the presets, the
palette dropdown, and a type variant that would change the look (a line's curve, a donut, a
filled radar), while stacking and a waterfall's direction stay live. The series' own swatches
stay live. Under the browser's
*Edit* of the style the card is live and writes the style.

A multi-selection of charts shows the Chart card when every chart is the same kind
(`selected_charts`), drawn from the first and writing each in one step. A kind change carries the
kind and every option it changed (`chart::Options::carried`, a `json_tree` patch: a changed enum
variant lands whole, never mixed into the other chart's); every other edit is applied to
each chart's own description (`chart_each`), so a value read off the data lands as each chart's
own (*Auto range* off starts each at its own extent), a *Min* keeps each chart's *Max*, a preset
lands whole on a chart already on part of it, and picking the row, family or number already
shown on the first chart still writes the others to it. A chart-wide colour's `%` changed keeps
each chart's own variable and leaves a chart holding a colour of its own alone
(`chart_alpha_tx`). Charts of different kinds show the Chart card with *Select charts of one kind
to edit them together* and *Flatten chart*. A chart-wide colour (text, a role's, axis, gridline, neutral, track, plot background, stroke, muted, below zero) picked
or bound in the picker writes every selected chart (`chart_slot_targets`); a series', node's or
reference's colour belongs to that chart and writes only the shown chart. The Data tab shows only
*Edit data one chart at a time*, and References *Edit references one chart at a time*. A selection of charts only drops
the frame's own cards and group colours as one chart does; a chart selected with other frames
is left out of the Container card's subjects (`container_subjects`), which edits the frames
alone. A scrub previews every chart, the
render overrides minting each chart's ghost ids past the others'.

### The data window (`data/window.rs`)

A canvas card as Clean up's (`ui::movable_canvas_card` with `CardHold::Open`, at
`ui::canvas_dialog_area`), so the canvas stays live under it and the chart redraws as cells are
committed. 820 wide (the canvas's width less 32 when narrower, never under 320); the grid is a
fixed 384 tall, fifteen rows under the header, and scrolls inside, so the card keeps one size
(egui popups shrink but never grow back). On a canvas too short for that the grid is the canvas's
height less 124, never under 240 (`grid_h`). Rows inset `CANVAS_CARD_PAD`, 10 apart. One at a time, on one chart: it stays on its chart
when the selection is cleared or moves to anything but a chart, so a click on the board leaves it
open, and selecting another chart alone moves it there, at its first cell
(`the_window_stays_open_when_the_selection_moves_off`). It closes on its ✕, on
`Escape` and when its chart is deleted. It is one card over the canvas's top among Find, Colour
review, System health, batch rename, Clean up and Fill with content: opening it closes them, and opening any of
them closes it. Leaving the document (a tab switch) closes it, the import box and a pending chart
read, since they name this document's node ids. The window has three ways in: over a chart (this
section), over a list's data set (`lists.md`, *The data window over a data set*) and with nothing
behind it as *Data tables* (`lists.md`, *Data tables*); `ChartData.chart` names the chart or list,
`None` for *Data tables*. What the headers say follows who opened it (`Heads`: a chart's role
marks, a list's fills, or plain). The import box serves *Make a list* and *Data tables* too
(`lists.md`, *Doors* and *Data tables*).

**Over a chart reading a data set** the window stays the chart's: its head note is *‹set name› ·
‹chart name›*, the set's name renamed in place as a list's window renames it
(`ui::card_head_renamable`, undo step *Rename table*), the grid is the chart's table with
its role marks, *Use as category* and *Show as series*, and the linked line and read-only rule
follow the set's link. A table edit writes the set (`commit_data_table`, a `SetDataSet`, undo
step *Edit table*), every list over it is made again and the chart follows in the same step; a
mapping-only edit is the chart's own `SetChart`.

**Save as table** makes a chart's own table one of the document's, for other charts and lists to
read (`save_chart_table`): a toolbar button after *Import…* (`icon::FLOPPY_DISK`, tooltip *Keep
this chart's data as a table that other charts and lists can read*) while the chart reads no set
the document has, and the same row in the Chart card's Data dropdown. One step, *Save as table*:
a `SetDataSet` holding the chart's table with its column ids, so the mapping and series styles
stay where they are, and the chart moved onto it (`Chart::reading`). A linked chart's file goes
with the table, which holds the link from then on. The set is named for the chart
(`list::free_name` numbering a taken name), status *Saved the chart's data as ‹name›*, and in the
window the name opens for typing, the next thing to write.

- **Head**: `ui::card_head_noted` — *Chart data*, the chart's layer name as the note (over
  a data set, the renamable head above), the shared ✕. Under it the toolbar of
  `ui::action_button`s at `CONTROL_H`, each as wide as `ui::action_button_w` makes it: *Add row*
  (`icon::ROWS_PLUS_BOTTOM`) and *Add column* (`icon::COLUMNS_PLUS_RIGHT`) on the left, disabled
  at the table's limits with *At most N rows* / *columns*, and *Import…* (`icon::IMPORT`) on the
  right, then *Save as table* on an own table, or *Rename table* over a data set (the shared
  rename button, `lists.md`, *Data tables*). Each add adds at the end, moves the
  cursor onto the new row or column, and carries a cell being typed into in the same step. A
  linked chart hides the adds and shows its source line under the toolbar.
- **The grid** is one focusable region that locks the arrows, `Tab` and `Escape` while it has
  the keyboard, so the canvas keymap stays quiet (undo, redo and save still reach the
  document); it keeps `Tab` from the card's focus ring (`ui::keep_tab`, each frame it has the focus). A header row of column names, each with its type tag (`Aa` text, `#` number), a
  series' swatch, the name (dim when unmapped) and, against the right edge, its role's mark: the
  category's `icon::KEY` (11 pt, faint; tooltip *The chart's categories*, a scatter's *The chart's
  X values*) or a Sankey's *From*, *To* or *Value* in words. The name is cut with an ellipsis
  short of the mark, its whole name the tooltip when cut. The header and a row-number gutter are
  held at the scrolled view's edges over the cells; cells on the field ground with its hairline
  at `ui::MENU_ROW_H`, neighbours sharing one line (`cell_lines`: each cell its right and bottom
  edge, the first row and column their top and left), so inner lines are as thin as the outer, numbers right-aligned, the selected range in the accent's tint and the
  cursor a square 1.5 px accent edge. Past the table's last row and column a dim grid fills the
  view (the cells' lines in `color::card_border()` on the card's ground, no gutter numbers); it
  neither scrolls nor takes a click, so only real rows and columns make the grid scroll. The
  scroll bars are hidden, as Settings' are; the wheel and the cursor still scroll it. A column
  is a number column while every non-empty cell in it parses as one; the type is read, never set.
- **Keyboard**, the spreadsheet's: arrows and `Tab` move, scrolling the cursor into view; typing
  starts an edit replacing the cell with every character the frame brought, `F2` or
  `Enter` edits it in place (`ui::label_edit_set`, with no ground or edge of its own, so the
  cell's ground and the cursor's edge stay and the text stays where it was drawn, right-aligned
  in a number column; a header renames the same way at `SMALL_PT`, over a field-ground cell
  with the cursor's edge); `Enter` commits and moves down, `Tab` commits and moves right,
  `Shift` the other way; `Escape` abandons an edit, and with none closes the window (the focused
  grid answers it; with nothing holding the keyboard it reaches the window through
  `MastikApp::escape`). An edit in the window (a cell, a header, the table's name, a menu) keeps
  that press from closing it (`ChartData::busy`): egui drops a field's focus on `Escape` before
  `MastikApp::escape` runs, so focus alone cannot say the press was the edit's; `Delete` and `Backspace` clear the selected cells; `Shift`+arrows, a
  `Shift`-click and a drag select a range, a header click its column. `Ctrl+C` / `Ctrl+X` /
  `Ctrl+V` read and write tab-separated text, quoted as a spreadsheet quotes a cell holding a
  tab, a line break or a quote, so a range pasted from a spreadsheet lands as cells from the
  range's corner, growing the table to fit (`chart_data::pasted`); what the table's limits left
  out is said on the status line (*Pasted what fits · 2,000 rows left out*). A double-click edits
  a cell or renames a header. A cell or header being typed into takes the keyboard once; a press
  elsewhere commits it, as a layer's rename does, so the canvas keymap is live again. An open
  header or row menu holds the keyboard: `Escape` closes only it.
- **Commits**: each committed cell, paste, clear, insert, sort or delete is one `SetChart`, undo
  step *Edit chart data* (the set's `SetDataSet` on a chart reading one, above). A cell being typed into is the window's own, kept by its row and
  column and the table it began on: a menu edit commits it into its own cell first, a table
  changed from outside (an undo, an import, an agent's edit) drops it, and so do closing the
  window and moving it to another chart.
- **Header menu** (on `ui::menu_frame`, opened by a right-click on the header at the pointer;
  a click selects the column): *Rename*, *Use as category* / *Use as X* (`icon::KEY`, dimmed on
  the column that already is, its tooltip saying so),
  *Show as series* (ticked), *Insert column left* / *right*, *Sort ascending* / *descending*
  (numbers by value, dates by date, text ignoring case, empty cells last: `list::sort_order`,
  a list's sort order; the sorted header wears that row's `ARROW_UP` / `ARROW_DOWN` after its
  name, tooltip *Sorted ascending* / *descending*, until an edit takes the rows out of that
  order, `chart_data::sort_holds`), *Delete column*, which leaves the
  mapping and the series styles with it. **Row menu** on the gutter: *Insert row above* /
  *below*, *Delete row*. Both are placed by `ui::menu_place`. A header menu and a rename hold
  their column by id, so a table changed from outside never moves them onto another column; a
  row menu holds its row by place and cells (the window's own typing committed into the row
  carried over), and closes once that place holds other cells. A
  menu or rename whose column is gone closes. An insert at the table's limit is disabled with *At most 64
  columns* / *At most 10000 rows*, as the toolbar's adds are.
- **While the import box is up** the window gives up the keyboard and is not drawn; it takes the
  keyboard back after.
- **Linked**, the grid is read-only and says so in the line under the toolbar (*Edited in
  sales.csv — unlink to edit here*): the menus' rows that write the table, *Rename* among them, are disabled with that line as their tooltip, and a
  double-click on a header does nothing. The mapping (the menu's *Use as category* and *Show as
  series* too), series and options stay editable.

### Import and the linked file

- **Doors**: *Import…* on the data window's toolbar; the context menu's and the palette's *Import
  chart data…* (the palette's dim with *Select a chart* without one); a `.csv`, `.tsv` or `.json`
  dropped onto a chart (`chart_import::drop_chart_data`). A `.csv` or `.tsv` dropped on bare
  canvas makes a chart there from it, linked (*Making one*); a `.json` dropped anywhere but on a
  chart, or an array onto an instance a list can be made from (`lists.md`), stays the tokens
  import's door.
- **On a chart reading a data set** the doors write the set, not the chart (`chart_set`):
  *Import…* and *Import chart data…* relink the set (`relink_data_set`, `lists.md`, *The linked
  file*), and a file dropped on the chart reads into the set under the set's header choice
  (`Then::DataSet { relink: true }`), with no import box. A browser drop brings bytes and no
  path, which a set's link cannot name, so it is refused: *Cannot import ‹name›: the chart reads a
  data table; import into it from Edit data…*. Such a chart's file is watched through its set
  (`lists.md`, *Watching*).
- **The readers** are core's (`data::read`), each holding the table's limits and noting what
  it cut, and naming no more columns or rows than a table holds, so a small file of many keys or
  one long line never builds a cell for each. **CSV** (RFC 4180): the delimiter is detected among
  comma, semicolon and tab, counted outside quotes as the reader reads them (a quote opens only at
  a field's start, so an inch mark quotes nothing); the first row is
  the header unless it parses as numbers. **TSV** the same with tab. **JSON** is an array of
  objects; the first 64 keys seen become columns, in first-seen order (each object read in its own
  key order, which `serde_json`'s sorted map would lose, a repeated key keeping its last value);
  numbers are numbers, written into the cell without an exponent, which `parse_number` refuses,
  except one too long for a cell that way (`1e300`), which keeps the file's spelling as text and
  is named in the note; strings are
  text, `true`/`false` are text, `null` is empty, and a nested object or array leaves its cell
  empty and is named in the note. Anything else is refused: *Not an array of objects*. Numbers
  written with a thousands separator (`1,234.5`) parse; a decimal comma does not. The chart
  draws a cell only up to `MAX_AXIS_VALUE` in size (`chart::drawn_number`), so its sums, spans
  and ticks stay finite; a larger cell is left out and said as one that is not a number.
- **The import box**, the tokens review's modal canvas card (`ui::canvas_card`; a modal to
  `modal_is_up`, so the keymap is held off under it): *Import
  chart data*, the file name and its two parent folders; the first 20 rows as they will land,
  each column's type tag; *First row is the header* (a switch, CSV and TSV); an info note for
  anything left out; foot *Keep this file linked* (absent for a browser drop, which has no
  path), *Cancel*, *Replace data*; `Enter` replaces. Replacing keeps the mapping and series
  colours for every column whose name the new table also has (`Chart::with_table`). Undo step
  *Import chart data*; the status line says *Imported sales.csv · 12 rows, 3 series*.
- **A linked chart** stores `DataLink { path, size, modified, header }` in its own description:
  the stat the worker took when it read the file, so a change while the import box is open reads
  as *Changed*, and the box's *First row is the header* choice, which *Update* reads the file
  with (`header` absent from the file when `None`: a canvas drop, guessed on each read). The table is always the document's own copy, so a chart whose file is gone still
  draws. **The path is the document's, so untrusted**: the tokens link's rules hold
  (`styles-variables.md`, *A linked file*; `data::link::read_linked`) — absolute, on a local
  drive, a regular file of at most 16 MB. The file is read and parsed on a worker
  (`chart_import::ChartRead`, one at a time, a later read replacing the pending one, which stops
  before its next parse) for every door: *Import…*, a file dropped on a chart or on bare canvas,
  *Update*, and a browser drop's bytes, refused past 16 MB before they are copied. The status
  line says *Reading sales.csv…* meanwhile, and a door asked again for the read already pending
  reads nothing more. The stat is taken before the read, so a write landing during it leaves the
  link *Changed*. Bytes are text as UTF-8, UTF-16 by its byte-order mark, else Windows-1252 (the
  code page Excel writes *CSV (Comma delimited)* in); a refusal names what failed (*file not
  found*, *access denied*, *larger than 16 MB*). What the read was for lands when it answers
  (`poll_chart_read`), held while a gesture is live or a modal is up, as an import's is: the
  import box, the replaced tables, or the new chart; a refusal goes to the status line. The
  watch's `stat`s stay on the UI thread.
- **Watching**, as the tokens link (`watch_chart_links`): every `WATCH_EVERY` (45 s), when the
  window regains focus, and when a new path is linked, each linked path is `stat`ed. A change
  shows the pill *sales.csv changed · Update chart* (*Update 2 charts* when several link it) after
  the tokens pill, and the Data tab's source line says *Changed on disk* with *Update*.
  Updating reads the file once, parsed under each header choice its linking charts made, and
  replaces each linked chart's table with the one its own choice gives, in one undo step,
  *Update chart data*. **A file's contents enter the
  document only on the user's click**, never on its own: an opened document's link can name any
  file on the machine, and the next save would carry what it read.
- **A missing file** shows *File not found* on the source line with *Relink…* and *Unlink*.
  *Unlink* drops the link and makes the grid editable; undo step *Unlink data file*.
- **Copying a chart drops its link.** The clipboard carries the description and table but not the
  path, written and read through `Chart::copied`, the variables' detached twins included, for the
  reason the clipboard refuses linked images: pasted content must not make the
  receiving document read a file the copy chose. It keeps `data`, as a list keeps its own: the
  clipboard carries no data sets, so in another document the chart draws its copy of the table.

### Flatten

- **`chart::flatten_ops`**: the frame keeps everything it is, its parts stay where they are, and
  the description goes (`chart::flatten`, one `SetChart { chart: None }`), undo step *Flatten
  chart*. In the same transaction every part binding its variable's scope refuses — a line's
  stroke drawing a colour scoped to fills, which `variable::check` excuses only on a chart's parts
  — detaches to the colour it drew (`variable::out_of_scope_ops`); the drop comes first, so the
  detaches no longer write a part. A chart style the chart is bound to is unbound beside the
  drop (`SetChartStyle { style: None }`), since a frame with no chart has no look to style.
  `chart::flatten` alone is refused at the commit when such a
  binding exists, so every door goes through `flatten_ops`
  (`flatten_chart_detaches_a_line_drawing_a_fill_scoped_colour`). What was on screen is what
  remains; the labels are text layers that can be edited, restyled or converted to paths.
  The frame then behaves as any frame: its tree opens, the Frame cards return, and *Frame* /
  *Group* converts it. Until then a chart stays a frame, since a group could not hold what its
  description regenerates: `build::convert_container_refusal` refuses the conversion with *A
  chart stays a frame: flatten it first*, so the identity card's dropdown is disabled with that
  reason and every other door refuses it (`tests/all/charts.rs · a_chart_stays_a_frame`).
- **Doors**: the Chart card's foot; `Ctrl+E`, which flattens a selected chart as it flattens a
  boolean (`app-booleans.md`); the context menu; the palette's *Flatten chart*. Over a selection
  of several layers that are all charts, the context menu and the palette offer it too
  (`menu::Context::all_charts`); a selection of charts flattens each, one undo step
  (`flatten_charts`).

### Context menu

On a chart (`context-menus.md`, `menu::head_rows`): *Highlight ‹category›* and *Highlight
‹series›* for the mark under the pointer (`panels::chart::mark_names`, through
`category_order`; a one-series chart's bar names its category only), and *Clear highlight*
(dimmed with *Nothing is highlighted*); then *Edit data…*, *Import chart data…*, *Update
chart data* (while its file changed), *Unlink data file* (while linked), and *Flatten chart* in
the structure group, then the frame's usual rows. Over several charts its one chart row is
*Flatten chart*. The palette lists the same rows for a selected
chart, and *Edit data…*, *Import chart data…* and *Flatten chart* dim with *Select a chart*
without one (`menu::KIND_VERBS`); its *Clear highlight* dims with *Needs a chart with a
highlight*, and its *Highlight category* and *Highlight series* with *Right-click a mark on a
chart*.

## Elsewhere

- **Save format**: `chart` on the frame's DTO, the table as a column list and an array of rows,
  with `parts`, the `generated` stamp and the `minted` mark beside the description, in v15 (`io.md`, the ladder). v15 had not shipped, so no bump of its own: a v14 reader already
  refuses the file by its version rather than loading the parts as plain shapes and dropping the
  description on its next save. The derived colours are v22 (`migrate_21_to_22`): a saved
  chart's `dark` becomes its theme (*Dark*, else *Light*), each colour still at that theme's
  starting value is unset (`chart::unset_starting`) and `inside_ink` is *Text*, so every saved
  chart draws as it did; `outline: w` becomes an *Outline* mark stroke `w` wide and a pie's
  `sort` becomes *Largest first* (`migrate::renamed_chart_options`). `highlight`, `references`,
  `by_category` and `below_zero` are saved skipped at their defaults. The `grounded` stamp is saved beside `generated`.
- **MCP snapshot** (`export.md`, *Snapshot*): a chart frame carries `chart` (kind, variant
  (`Chart::variant`), the table's header with each column's id and type and its row count, the
  mapping by column id, each series' name, visibility, own colour and, when its own, dash and
  point shape as `set_chart`'s `series` writes them, the data set it reads by
  name and id, and whether it is linked)
  beside its parts, each part with its `role`. Version 17; the waterfall and radar kinds and
  the roles added since are version 30.
- **Verbs** (`mastik_core::verbs`, MCP's Phase 2, `mcp.md`): `insert_chart` makes a 480 × 280
  frame named *Chart*, filled as the chart tool's (`chart::starting_ground`), of any of the
  nine kinds (`verbs::CHART_KINDS`, *waterfall* and *radar* among them), on the kind's sample table, or on a table given, its mapping read off the
  column types unless one is given (`Mapping::guess`: a Sankey's first two text columns and first
  number column, a scatter's first number column as X and the rest as Y, else the first text
  column as the category and the number columns as series); `set_chart` changes the kind
  (`Chart::with_kind`, re-reading the mapping across a Sankey) and then merge-patches the
  mapping and options, a null setting a key back to its value in the whole
  struct's default (`Options::default()`, not a nested struct's own), and an enum variant
  written over another (a bound colour `{"var": …}` over `{"Solid": …}`) replacing it rather
  than merging into an object holding both, a variant told from a struct's field by being a
  single capitalised key; a changed `palette` goes through `chart::with_palette`, so the
  colours move with it as on the card, keeping a `palette_group` the same patch names, and the old names are
  still read: `dark` as `theme` *Dark* or *Light* unless the patch names `theme`, `outline` and a
  pie's `sort` as the migration reads them (`verbs::dark_as_theme`); an
  unknown option is refused listing the options' fields
  (`verbs::settle`, `verbs::model_fields`). `set_chart`'s `colours` colours the series and marks
  by name (`verbs::chart_colour`): each key a series column's name or id, or on a chart coloured
  by name (`chart::named_marks`) a slice's, group's or node's name, each value `"#rrggbb"`, a
  colour variable by id or name, which binds, a brush in the model's shape (a bound one binding
  a colour variable), or null, which puts the mark back on the palette, written through `chart::with_series_fill` or
  `with_node_fill`, so an agent brands a chart without flattening it and losing its live data. A
  name the chart draws nothing under is refused listing the ones it does, so a typo is not kept
  as a style nothing reads, and a variable that is no colour is refused. `set_chart`'s
  `series`, applied after `colours`, patches each series' style by the same series names
  (`verbs::chart_series_style`): `dash` (Solid, Dashed, Dotted), `point` (Circle, Square,
  Diamond, Triangle, or null for the chart's own shape: a scatter's `Points::shape`, a line's
  circle) and `visible`, words in any case and a field left out kept, so an agent dashes, marks or
  hides a series without the Chart card. A series with no style yet takes one only when the patch
  leaves it other than the default, so writing the defaults adds nothing; an unknown series
  (refused listing the series), field or word is refused as `series`' fault. `set_chart`'s
  `highlight` replaces the highlight whole (null clears it), each name checked against the
  chart's categories or series (a grouped scatter's groups among them) and a missing one refused
  listing them, but a name the chart's highlight already holds is kept, so a `chart` value
  written back is not refused for a name the data lost; a target the kind does not light
  (`ChartKind::highlights`: a pie's series, a scatter's categories, anything on a Sankey) is
  refused as `highlight`'s fault; its `references` replace
  the whole list. The options, the highlight, the references and a chart style's value
  (`add_style`'s `{"chart": …}`) read every colour field as `"#rrggbb"` and enum words in any
  case, at run time as the check does (`verbs::chart_hex`, `verbs::settle`); a chart style's
  `padding` and `text` are the chart's own, not a frame's or a text style's. `set_chart_data` has
  three forms. `data` points the chart at another table of the document's, as the Data dropdown
  does (`Chart::reading`). `table` on a chart with a table of its own replaces it by *Import*'s
  rule (`Chart::with_table`; a mapping of which nothing survives is guessed). `table` on a chart
  reading a data set writes the cells into the set, its columns keeping their ids by name, so
  every reader follows (*Edit table*, as the data window writes it); with `write = "chart"` it
  gives the chart its own copy instead, dropping the link and `data`. When another list or chart
  reads the set too, `table` without `write` is refused (*This chart reads People, which 1 list
  also read. Pass write = "table" to change People for all of them, or write = "chart" to give
  this chart its own copy.*). `flatten_chart` is `chart::flatten_ops` for each chart. Any other
  verb writing a part is refused at the commit by `chart::guard`.
- **Code export** (`export.md`, *Code export*) writes a chart as the frames it is: its flex and
  grid containers as CSS, its marks positioned by their percentage insets, its labels and pie
  centred on their points, its paths as stretching inline `<svg>`s (*Laid out, not placed*), so
  the exported chart resizes in a browser as it does on the canvas. The chart frame gets
  `role="img"` and an `aria-label` of its name, and its parts are `aria-hidden`.
- **Compare** (`app-compare.md`) marks the chart frame, not its parts, as changed, with *Chart
  data changed* or *Chart options changed* in the changes card.
- **SVG, PDF, PNG, Penpot and Sketch** need nothing: the parts are ordinary layers.

## Icons

New glyphs, on the *Drawing rules* (`app-chrome.md`): `CHART` (three ascending columns on a
baseline; the slot, the layers row, the palette), and one per kind — `CHART_COLUMN`, `CHART_BAR`,
`CHART_LINE`, `CHART_AREA`, `CHART_DONUT`, `CHART_SCATTER`, `CHART_SANKEY` (one node bar whose
two flows part to two bars), `CHART_WATERFALL` (U+F097: a tall start, a floating step down and
a solid total on the baseline; the rail, the card's kind dropdown, tooltip *Waterfall chart (J)*),
`CHART_RADAR` (U+F098, *Radar chart (J)*) — plus `TABLE` for *Edit data…* and the window's undo step. In
the data window, `ROWS_PLUS_BOTTOM` (U+E59E, `COLUMNS_PLUS_RIGHT` transposed) is *Add row*,
`COLUMNS_PLUS_RIGHT` (the browser's *New mode*: a column added to a table) *Add column*, and
`KEY` (U+E2D6, a ring with a shaft and two teeth) the category column, its header mark and *Use
as category*. `CHART_PIE_SLICE` already means an arc's sweep and is not reused for the Pie kind;
`CHART_DONUT` is a ring with a gap, drawn to read apart from it. Column and `CHART` differ: the kind
is three columns of mixed height, the tool three ascending.

## Words

*Chart*, never *graph*, in every string; *Chart data* for the table; *series*, *category*,
*value*; *Flatten chart*; *Update chart data*, *Unlink data file*. Status line: *Imported
sales.csv · 12 rows, 3 series*; *Updated 2 charts from sales.csv*; refusals in the shared refused
look with their sentence.
