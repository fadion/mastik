/// The operand others are measured against: a boolean's base, the key layer,
/// the subtract base's badge in the layers tree.
pub const DIAMOND: &str = "\u{e1ec}";
pub const CARET_DOWN: &str = "\u{e136}";
pub const CARET_RIGHT: &str = "\u{e13a}";
/// The unused third of the caret trio: `CARET_DOWN` and `CARET_RIGHT` are the
/// pair every disclosure draws, and nothing points a caret up yet.
#[allow(dead_code)]
pub const CARET_UP: &str = "\u{e13c}";
pub const CARET_LEFT: &str = "\u{e138}";
/// The layers header's *Expand all*: two carets pointing apart, the tree
/// opening out, so it reads as an act on every row rather than one row's
/// open state. Not the vertical gap arrows, which mean the row gap.
pub const CARETS_OUT: &str = "\u{f041}";
/// *Collapse all*: [`CARETS_OUT`]'s carets each flipped, pointing together.
pub const CARETS_IN: &str = "\u{f042}";
/// A check that passed: the contrast check's passing count, the combs' smooth
/// joins, an import's fetched line.
pub const CHECK_CIRCLE: &str = "\u{e184}";
/// A layer the contrast check could not measure.
pub const PROHIBIT: &str = "\u{e3de}";
/// Loading: the app-wide spinner, and a contrast badge waiting on a remeasure.
pub const CIRCLE_NOTCH: &str = "\u{eb44}";
/// Shapes as a kind of thing: the contrast check's non-text finding, the
/// Credits card's *Icons*, the assets panel's empty state.
pub const SHAPES: &str = "\u{ec5e}";
pub const MAGNIFYING_GLASS: &str = "\u{e30c}";
pub const MAGNIFYING_GLASS_PLUS: &str = "\u{e310}";
pub const FRAME: &str = "\u{e626}";
/// A gathering of layers: a group's and the root's kind, *Zoom to selection*,
/// *Select inverse* and the *In selection* filter. Grouping itself is
/// [`SELECTION_PLUS`].
pub const SELECTION: &str = "\u{e69a}";
/// Contrast, wherever it is checked: View's *Check contrast*, the contrast
/// bar, *Fix contrast*.
pub const CIRCLE_HALF: &str = "\u{e18c}";
/// A mask — *Use as mask*, the identity row's toggle, its mode, its badge in
/// the layers tree: a circle with a horizon across it.
pub const MASK: &str = "\u{f038}";
/// *Even-odd fill*: a ring, its overlap left empty.
pub const EVEN_ODD: &str = "\u{f039}";
// The identity row's actions, beside the boolean dropdown (§9.4).
pub const SELECTION_PLUS: &str = "\u{e69c}"; // group
pub const SELECTION_SLASH: &str = "\u{e69e}"; // ungroup
/// A `Path`'s kind glyph in the layers tree, and the *Outline shape* row's,
/// because that row produces a path.
pub const POLYGON: &str = "\u{e6d0}";
pub const LIST: &str = "\u{e2f0}";
pub const TEXT_T: &str = "\u{e48a}";
pub const IMAGE: &str = "\u{e2ca}";
pub const CIRCLE: &str = "\u{e18a}";
pub const SQUARE: &str = "\u{e45e}";
/// View's *Outline*: a box drawn as a hairline with its four handles.
pub const OUTLINE_VIEW: &str = "\u{f040}";
pub const TRIANGLE: &str = "\u{e4b0}"; // the polygon tool — it starts as one
pub const STAR: &str = "\u{e46a}";
/// Playing: present mode, *Play prototype*, a flow (its canvas chip and the
/// export card's rows) and a table edited in play.
pub const PLAY: &str = "\u{e3d0}";
/// View's *Pause animations*: moving pictures stopped at their posters.
pub const PAUSE: &str = "\u{e39e}";
pub const ASTERISK: &str = "\u{e0aa}"; // a star's point count
pub const ANGLE: &str = "\u{e7bc}"; // a stroke's mitre limit
/// A star's inner ratio: a star with its inner radius drawn to a dot.
pub const STAR_RATIO: &str = "\u{f03b}";
/// Skew, field and steps: a box leaning over, its top corners marked.
pub const SKEW: &str = "\u{f03a}";
pub const EYE: &str = "\u{e220}";
pub const EYE_SLASH: &str = "\u{e224}";
pub const LOCK_SIMPLE: &str = "\u{e308}";
/// A locked layer: [`LOCK_SIMPLE`] with its body filled, since fill marks the
/// state.
pub const LOCK_SIMPLE_FILL: &str = "\u{f001}";
pub const LOCK_SIMPLE_OPEN: &str = "\u{e30a}"; // an unlocked layer
pub const CURSOR: &str = "\u{e1dc}";
pub const HAND: &str = "\u{e298}";
/// The Line tool and layer, and a line's own *Length* field: the line, measured.
pub const LINE_SEGMENT: &str = "\u{e6d2}";
/// A stroke's paint, wherever a *Stroke* step is named: a box drawn only as
/// its edge, the hollow twin of [`SQUARE_FILL`] and the partner of
/// [`PAINT_BUCKET`]'s *Fill*.
pub const STROKE: &str = "\u{f045}";
pub const PEN_NIB: &str = "\u{e3ac}";
pub const BEZIER_CURVE: &str = "\u{eb00}"; // the node tool: a curve with its handles
/// *Make corner*, on the path bar and in the menu: a point where two straight
/// segments meet at an angle. [`NODE_SMOOTH`] is its pair.
pub const NODE_CORNER: &str = "\u{f026}";
/// *Make smooth*: a point on a curve, its handle line drawn through it.
pub const NODE_SMOOTH: &str = "\u{f027}";
pub const EYEDROPPER: &str = "\u{e568}";
/// Unused: a comment tool is a non-goal. Kept because dropping it means
/// rebuilding the font (`assets/icons/build_font.py`).
#[allow(dead_code)]
pub const CHAT: &str = "\u{e15c}";
pub const ALIGN_LEFT: &str = "\u{e50e}";
pub const ALIGN_CENTER_HORIZONTAL: &str = "\u{e50a}";
pub const ALIGN_RIGHT: &str = "\u{e510}";
pub const ALIGN_TOP: &str = "\u{e512}";
pub const ALIGN_CENTER_VERTICAL: &str = "\u{e50c}";
pub const ALIGN_BOTTOM: &str = "\u{e506}";
/// *Rotate 90° clockwise*: an open arc with its arrowhead turning right.
/// [`ROTATE_LEFT`] is the same drawing mirrored.
pub const ROTATE_RIGHT: &str = "\u{f028}";
/// A rotation set freely — the rotation fields, a gradient's angle, the
/// *Rotate* steps: a 300° arc around a pivot dot, with [`ROTATE_RIGHT`]'s
/// head. The dot keeps it apart from reset's mirrored arc on the same field.
pub const ROTATION: &str = "\u{f044}";
/// *Rotate 90° counter-clockwise*: [`ROTATE_RIGHT`] mirrored.
pub const ROTATE_LEFT: &str = "\u{f029}";
/// An ellipse's arc Start: a circle with its start radius and a dot where it
/// meets the rim.
pub const ARC_START: &str = "\u{f02b}";
/// An ellipse's Sweep.
pub const CHART_PIE_SLICE: &str = "\u{e15a}";
/// An ellipse's Ratio, the hole.
pub const CIRCLE_DASHED: &str = "\u{e602}";
pub const CORNERS_OUT: &str = "\u{e1d0}"; // corner radius
/// Zoom to fit, wherever it is offered: corner brackets around a magnifier.
pub const ZOOM_FIT: &str = "\u{f022}";
pub const CORNERS_IN: &str = "\u{e1ce}"; // fit a frame to its content
pub const NUMBER_SQUARE_ONE: &str = "\u{e36c}"; // actual size (1:1 / 100%)
pub const PLUS: &str = "\u{e3d4}";
pub const DOTS_THREE: &str = "\u{e1fe}";
/// A row's own overflow menu: a Library file's, a kit's in *Kits used…*.
///
/// Vertical where a head's overflow ([`DOTS_THREE`]) is horizontal: a row's
/// own menu reads as belonging to the row.
pub const DOTS_THREE_VERTICAL: &str = "\u{e208}";
/// The dashboard's *Recent*, and the picker's recent-colours row.
pub const CLOCK_COUNTER_CLOCKWISE: &str = "\u{e1a0}";
/// A page: its identity, *Go to* / *Move to page*, a version's page groups,
/// *Add page*, and *Draft*, which marks a page.
pub const FILE: &str = "\u{e230}";
/// The dashboard's *All files*, and the placeholder on a card with no
/// thumbnail yet.
pub const FILES: &str = "\u{e710}";
/// A document, apart from a page ([`FILE`]): a sheet with lines of text. A
/// Library search's file result, a file picked for import.
pub const DOCUMENT: &str = "\u{f01e}";
/// A description, wherever one is written — a variable's, a main's: a card
/// with lines of writing on it.
pub const NOTE: &str = "\u{f023}";
/// The Library: its grid-view toggle (against `ROWS` for the list) and Ctrl+K's
/// *Go to the library*.
pub const SQUARES_FOUR: &str = "\u{e464}";
/// The Pencil tool, its cursor and its *Add path* / *Edit path*; the dashboard's *Edit
/// project*; a History step with no glyph of its own.
pub const PENCIL_SIMPLE: &str = "\u{e3b4}";
/// A slice's glyph.
pub const KNIFE: &str = "\u{e636}";
/// The Select button's glyph while the marquee is a lasso.
pub const LASSO: &str = "\u{edc6}";
pub const ARROW_COUNTER_CLOCKWISE: &str = "\u{e038}"; // reset, restore, reopen
/// A folder opened or revealed: the library folder, *Show in library*, *Show
/// last export folder*, a project, History's *Opened*.
pub const FOLDER_OPEN: &str = "\u{e256}";
pub const FLOPPY_DISK: &str = "\u{e248}"; // save, and a saved export preset
pub const MAGNIFYING_GLASS_MINUS: &str = "\u{e30e}";
pub const X: &str = "\u{e4f6}"; // close / remove a paint row
pub const INFO: &str = "\u{e2ce}";
/// Mirror in x (and a gradient's stops).
///
/// Two triangles about a dotted axis, one of them filled; [`FLIP_VERTICAL`] is
/// the same drawing turned, so the two are a matched pair.
pub const FLIP_HORIZONTAL: &str = "\u{ed6a}";
/// Mirror in y. See [`FLIP_HORIZONTAL`].
pub const FLIP_VERTICAL: &str = "\u{ed6c}";
pub const ARROWS_CLOCKWISE: &str = "\u{e094}"; // reverse: a path's direction, a gradient's stops
/// The dashboard's sort control, which is one button carrying whichever order
/// is in force.
///
/// Not [`ARROWS_CLOCKWISE`], which means *reverse*: the button steps to the
/// next key, and arrows passing each other read as "ordered by".
pub const ARROWS_DOWN_UP: &str = "\u{e098}";
/// A list's sort direction: bars growing downward with an arrow up, low to
/// high. [`SORT_DESCENDING`] is the same drawing mirrored.
pub const SORT_ASCENDING: &str = "\u{e444}";
/// A list's sort direction, high to low.
pub const SORT_DESCENDING: &str = "\u{e446}";
/// The **inner shadow**'s row glyph. It is the same droplet as
/// [`DROP_HALF_BOTTOM`], split vertically rather than horizontally, so the
/// inner and drop shadow read as two states of one picture.
pub const DROP_HALF: &str = "\u{e566}";
/// The **drop shadow**'s row glyph.
/// See [`DROP_HALF`], which is its pair.
pub const DROP_HALF_BOTTOM: &str = "\u{eb40}";
/// The **Filters** row's glyph.
pub const SUN: &str = "\u{e472}";
/// The **layer blur**'s row glyph: a disc of soft dots.
pub const LAYER_BLUR: &str = "\u{f037}";
pub const SQUARE_HALF: &str = "\u{e462}"; // stroke alignment
// Per-corner radius: a box drawn in dots with the one corner it sets rounded
// and solid, one drawing turned into each corner.
pub const CORNER_TOP_LEFT: &str = "\u{f004}";
pub const CORNER_TOP_RIGHT: &str = "\u{f005}";
pub const CORNER_BOTTOM_LEFT: &str = "\u{f006}";
pub const CORNER_BOTTOM_RIGHT: &str = "\u{f007}";
/// Radii set per corner: the toggle that opens the four corner fields, and
/// the point editor's per-corner button. Four tiles, each with its outer
/// corner rounded, so it does not repeat the radius field's brackets.
pub const CORNERS_SEPARATE: &str = "\u{f009}";
/// Corner smoothing: a squircle, the shape smoothing turns a rounded box into.
pub const SQUIRCLE: &str = "\u{f008}";
/// The **background blur**'s row glyph: a pane, frosted.
pub const SQUARE_DOTS: &str = "\u{f00a}";
/// The **Private mode** pill's glyph: a hat and glasses, a browser's private
/// window.
pub const INCOGNITO: &str = "\u{f00b}";
// Per-side stroke: a box drawn in dots with the one side it sets solid, one
// drawing turned onto each side.
pub const SIDE_TOP: &str = "\u{f00d}";
pub const SIDE_RIGHT: &str = "\u{f00e}";
pub const SIDE_BOTTOM: &str = "\u{f00f}";
pub const SIDE_LEFT: &str = "\u{f010}";
/// Anything set per side (a stroke's sides, a container's padding): a square's
/// sides apart, the top one heavy, as one side set differently.
pub const SIDES_SEPARATE: &str = "\u{f011}";
/// Left and right padding as one value: the [`SIDE_LEFT`] box with both
/// upright sides solid. [`SIDES_TOP_BOTTOM`] is it turned.
pub const SIDES_LEFT_RIGHT: &str = "\u{f095}";
/// Top and bottom padding as one value: [`SIDES_LEFT_RIGHT`] turned a
/// quarter.
pub const SIDES_TOP_BOTTOM: &str = "\u{f096}";
/// *Pad out to a square*: a picture centred in a square drawn in dots.
pub const PAD_SQUARE: &str = "\u{f012}";
/// Transparency, in both its places: a layer's opacity (the field, its badge
/// and its steps) and an export's transparent background. The checkerboard
/// that stands for no colour.
pub const CHECKERBOARD: &str = "\u{f013}";
/// A colour chip in a dropdown's face, where a painter cannot reach: the
/// outline [`SQUARE`]'s solid twin.
pub const SQUARE_FILL: &str = "\u{f014}";
/// A variable collection, wherever one is named: the picker, its menu, a
/// search's and a list's collection headers, *Move to ▸*.
pub const DATABASE: &str = "\u{f015}";
/// A variable's scope — the fields it may bind: *Scope…* and the door to it.
pub const TARGET: &str = "\u{f016}";
/// An interaction state — a set's property tied to the browser's hover,
/// press, focus and disabled — wherever one is marked: a hand, its index
/// finger raised.
pub const HAND_POINTING: &str = "\u{f017}";
/// A breakpoint — a mode a frame picks from its width — wherever one is
/// named: a monitor with a phone before it.
pub const DEVICES: &str = "\u{f018}";
/// A variable mode's *Inherit*: an arrow turning up to the level above.
pub const ARROW_ELBOW_LEFT_UP: &str = "\u{e04c}";
// Z-order: one step vs all the way.
pub const ARROW_UP: &str = "\u{e08e}";
pub const ARROW_DOWN: &str = "\u{e03e}";
/// *Bring to front*; [`ARROW_LINE_DOWN`] is *Send to back* (§15 D761). The
/// arrow-to-a-bar pair is the *all the way* family against the plain
/// `ARROW_UP`/`ARROW_DOWN` one-step pair, and `ARROW_LINE_LEFT`/`ARROW_LINE_RIGHT`
/// carry the same *against a wall* reading. Not [`STACK`] / [`STACK_SIMPLE`]:
/// `STACK` is *Arrange ▸*, which holds these rows, and `STACK_SIMPLE` is *Flatten*.
pub const ARROW_LINE_UP: &str = "\u{e066}";
/// *Send to back*; see [`ARROW_LINE_UP`].
pub const ARROW_LINE_DOWN: &str = "\u{e05c}";
/// A gap along an axis: the column and row gap fields, their badges and steps,
/// the canvas padding drag, and a dash's spacing. *Auto width* / *Auto height*
/// and the flex *Grow* / *Shrink* steps share it, since they size a box along
/// that axis.
pub const ARROWS_OUT_LINE_HORIZONTAL: &str = "\u{e534}";
pub const ARROWS_OUT_LINE_VERTICAL: &str = "\u{e536}";
/// *Distribute horizontally*, on the Align card and in the menu: two boxes
/// spaced evenly between two walls. [`DISTRIBUTE_V`] is the same drawing turned.
pub const DISTRIBUTE_H: &str = "\u{f030}";
/// *Distribute vertically*: [`DISTRIBUTE_H`] turned.
pub const DISTRIBUTE_V: &str = "\u{f031}";
/// A flex layout, added or switched to: three boxes in a row.
pub const FLEX_LAYOUT: &str = "\u{f032}";
/// A layout removed: three boxes left where they fall, the Layout card's
/// *None* cell drawn in outline.
pub const NO_LAYOUT: &str = "\u{f043}";
/// *Tidy up*: a row of three boxes over a rule with an arrowhead at each end.
pub const TIDY_UP: &str = "\u{f02c}";
pub const COLUMNS: &str = "\u{e546}";
pub const ROWS: &str = "\u{e5a2}";
pub const RULER: &str = "\u{e6b8}"; // a guide, named for where it comes from
/// The library's trash: its sidebar row and its empty state. The guide
/// cursor's bin is not this glyph but path data in `cursor.rs`.
pub const TRASH_SIMPLE: &str = "\u{e4a8}";
pub const CHECK: &str = "\u{e182}"; // a checked row in the View/Snap menus
/// A binding, wherever one is made: *Bind to variable…*, *Bind property*, a
/// linked tokens file. [`LINK_BREAK`] undoes it.
pub const LINK_SIMPLE: &str = "\u{e2e6}";
/// The Transform panel's proportion lock, locked or not: a box with two
/// opposite corners held.
pub const ASPECT_RATIO: &str = "\u{f034}";
/// A web address — a main's documentation link, a Figma link: a globe.
pub const GLOBE: &str = "\u{f035}";
pub const MAGNET: &str = "\u{e680}"; // the Snap menu
/// The transform origin, in two states. `CROSSHAIR_SIMPLE` is the read-only
/// marker, the Transform panel's toggle, *Move origin* and *Reset origin*; `CROSSHAIR`, the same reticle with
/// a filled centre, is the marker while it can be dragged. One glyph in the
/// panel and on the canvas, so the button names the thing it arms rather than
/// describing it, and the fill says whether it is live.
pub const CROSSHAIR_SIMPLE: &str = "\u{e1d8}";
pub const CROSSHAIR: &str = "\u{e1d6}";
/// Absolute position: a layer pinned out of its parent's layout, *Pin* /
/// *Unpin* and the Position steps. A box held to its frame's edges by two
/// pins.
pub const PIN: &str = "\u{f024}";
/// A drag grip: on a reorderable row (Fill's and Stroke's paint rows) and on a
/// before-and-after split's divider (`ui::split_handle`).
pub const DOTS_SIX_VERTICAL: &str = "\u{eae2}";
/// The rest of a stroke's properties, behind one button: dash, cap and join.
pub const SLIDERS_HORIZONTAL: &str = "\u{e434}";
/// The Settings modal, from the top bar (`crate::settings`).
///
/// The upright sliders, deliberately paired with `SLIDERS_HORIZONTAL`, which
/// opens the rest of one control's properties where this opens the app's own.
/// Not a `GEAR`: nothing else in the app wears one.
pub const SLIDERS: &str = "\u{e432}";
// Undo/redo, wherever offered: the U-turn arrows rather than
// the circular ones (`ARROW_COUNTER_CLOCKWISE`), which read as "rotate".
pub const ARROW_U_UP_LEFT: &str = "\u{e08a}";
pub const ARROW_U_UP_RIGHT: &str = "\u{e08c}";
/// Wrapping: `flex-wrap: wrap`, and a text's *Wrap* step. A line running into a
/// wall and turning back under itself. [`WRAP_REVERSE`] is the same drawing
/// flipped.
pub const WRAP: &str = "\u{f01a}";
/// `flex-wrap: wrap-reverse`: [`WRAP`] flipped, the line turning back over.
pub const WRAP_REVERSE: &str = "\u{f019}";
/// The Scale tool, in the rail and — rasterized by `cursor.rs` — as its
/// cursor, so the button and the pointer are the same drawing.
pub const RESIZE: &str = "\u{ed6e}";
/// Select what matches: *Select same…*, *Select matching layers*, every layer
/// using one Group Colors row's colour. A reticle rather than a cursor or a
/// checkbox: the button *finds* things.
pub const SCAN: &str = "\u{ebb6}";
// The four boolean operations, in the order the dropdown lists them.
pub const UNITE_SQUARE: &str = "\u{e878}";
pub const SUBTRACT_SQUARE: &str = "\u{ebd4}";
pub const INTERSECT_SQUARE: &str = "\u{e87a}";
/// A blend-mode step's History glyph.
pub const INTERSECT_THREE: &str = "\u{ecc4}";
pub const EXCLUDE_SQUARE: &str = "\u{e880}";
/// Colour review's merge: the target row the others fold into, and the *Merge
/// colours* step.
pub const ARROWS_MERGE: &str = "\u{ed3e}";
/// Swap the two ends of a line, the stroke popover's Ends group. Not a split's
/// grip, which wears [`DOTS_SIX_VERTICAL`], nor a gap,
/// [`ARROWS_OUT_LINE_HORIZONTAL`].
pub const ARROWS_LEFT_RIGHT: &str = "\u{e0a0}";
/// A box around several things: a multi-selection's identity, Compare's
/// Overlay, a text's *Fixed size*, fitting the dash pattern to the shape's
/// corners, and *Show dimension badge*, the selection box's size.
pub const BOUNDING_BOX: &str = "\u{e6ce}";
/// A custom dash pattern, typed as a list.
pub const LIST_DASHES: &str = "\u{e2f4}";
/// A dash's length: a span between two ticks, a dot past each end.
pub const DASH_LENGTH: &str = "\u{f03d}";
/// Where the dash pattern starts along the path: a row of dashes over an
/// arrow sliding it along.
pub const DASH_OFFSET: &str = "\u{f03e}";
// A step one way along a row: *Move left* / *Move right*, *Move earlier* /
// *Move later*, a flex direction, batch rename's order.
pub const ARROW_LEFT: &str = "\u{e058}";
pub const ARROW_RIGHT: &str = "\u{e06c}";
// --- typography ------------------------------------------------------
// Paragraph alignment: a separate set from `ALIGN_*`, which aligns layers.
pub const TEXT_ALIGN_LEFT: &str = "\u{e484}";
pub const TEXT_ALIGN_CENTER: &str = "\u{e480}";
pub const TEXT_ALIGN_RIGHT: &str = "\u{e486}";
pub const TEXT_ALIGN_JUSTIFY: &str = "\u{e482}";
/// A font family — the `Aa` glyph: the family face, *Replace font*, a missing
/// font, the default font. `Aa` is also the common picture of letter case, so it
/// marks the *Case* step, Find's match-case mark and, with nothing closer, the
/// *OpenType* step.
pub const TEXT_AA: &str = "\u{e6ee}";
/// A font size, wherever it is set: the size field and its badge, *Larger* /
/// *Smaller text*. A small `A` beside a large one.
pub const TEXT_SIZE: &str = "\u{f033}";
/// Line height: the vertical arrow pair. [`ARROWS_HORIZONTAL`] is its twin.
pub const ARROWS_VERTICAL: &str = "\u{eb04}";
/// Letter spacing, the horizontal twin of [`ARROWS_VERTICAL`] (line height).
pub const ARROWS_HORIZONTAL: &str = "\u{eb06}";
/// The **B** toggle and its chord, against [`STROKE_WEIGHT`]'s weight picker.
pub const TEXT_BOLD: &str = "\u{e5be}";
/// A weight, wherever it is set or bound: a stroke's and a font's. Three
/// rules, each heavier than the one above.
pub const STROKE_WEIGHT: &str = "\u{f025}";
pub const TEXT_ITALIC: &str = "\u{e5c0}";
pub const TEXT_UNDERLINE: &str = "\u{e5c4}";
pub const TEXT_STRIKETHROUGH: &str = "\u{e5c2}";
/// Baseline shift, in both directions — the two glyphs a designer knows the
/// operation by.
pub const TEXT_SUPERSCRIPT: &str = "\u{ec9a}";
/// First-line indent, and its inverse for the hanging toggle.
pub const TEXT_INDENT: &str = "\u{ea1e}";
pub const TEXT_OUTDENT: &str = "\u{ea1c}";
/// The paragraph's own start and end edges — the two **block** indents, which
/// hold every line where `TEXT_INDENT` holds one.
///
/// Arrows rather than text glyphs, so the two kinds of indent do not look like
/// four states of one control. Each glyph is a bar against one edge with the
/// arrow pointing **at** it: the bar is the margin the number is measured
/// from (`ARROW_LINE_LEFT` for the start inset), and swapping the pair would
/// put each number on the opposite margin.
///
/// `ARROW_LINE_RIGHT` also carries [`ARROW_LINE_UP`]'s *all the way* reading
/// for flex *No wrap*: a line run into the wall, against [`WRAP`]'s turning
/// back.
pub const ARROW_LINE_LEFT: &str = "\u{e062}";
pub const ARROW_LINE_RIGHT: &str = "\u{e064}";
/// Paragraph spacing — the pilcrow, which is the thing being spaced.
pub const PARAGRAPH: &str = "\u{e960}";
/// The language a run is shaped for.
pub const TRANSLATE: &str = "\u{e4a2}";
/// A line limit — a count, not a size.
pub const LIST_NUMBERS: &str = "\u{e2f6}";
/// Two overlapping right angles: cutting to a box. Box trim (the box cropped
/// to the type), *Clip content*, and the crop tool on the rail.
pub const CROP: &str = "\u{e1d4}";
/// A swap, one thing put in another's place: *Replace text* and its step, an
/// instance swap property, *Use suggestion*, and the Text direction step.
pub const SWAP: &str = "\u{e83c}";
/// A swap property's filter on the Properties card (§15 D1000).
pub const FUNNEL: &str = "\u{e266}";
/// A decoration's thickness — a single stroke, seen end on.
pub const LINE_VERTICAL: &str = "\u{ed70}";
/// Where a word may be broken.
pub const SCISSORS: &str = "\u{eae0}";
/// "No decoration" — the empty cell of the decoration track. A bare rule,
/// which is what an underline and a strikethrough both reduce to when there
/// is no text under or through it.
pub const MINUS: &str = "\u{e32a}";
/// Word spacing — the gap between two words being squeezed.
pub const ARROWS_IN_LINE_HORIZONTAL: &str = "\u{e530}";
/// *Copy* — the context menu's clipboard group (`docs/context-menus.md` §4).
pub const COPY: &str = "\u{e1ca}";
/// *Duplicate*, against [`COPY`]'s two full sheets: one sheet and its echo,
/// which is what a duplicate leaves behind on the canvas.
pub const COPY_SIMPLE: &str = "\u{e1cc}";
/// *Paste*.
pub const CLIPBOARD: &str = "\u{e196}";
/// The outline hexagon §15 D981 gives components — an instance's mark.
/// [`HEXAGON_FILL`] is a main's.
pub const HEXAGON: &str = "\u{e2ae}";
/// A main component's mark, and the *Create component* and *Duplicate as
/// component* rows': [`HEXAGON`] filled, since fill marks the state.
pub const HEXAGON_FILL: &str = "\u{f000}";
/// A layer local to an instance, not in its main: [`HEXAGON`] with a plus
/// beside it.
pub const INSTANCE_LOCAL: &str = "\u{f036}";
/// A variant set, a component set's mains taken as one: [`HEXAGON_FILL`]
/// inside corner brackets.
pub const VARIANT_SET: &str = "\u{f021}";
/// A **kit** (§5.3e, §15 D1011): the top bar's *Kit* tag, the document menu's
/// kit rows, and the insert and swap pickers' kit headings.
pub const PACKAGE: &str = "\u{e390}";
/// A document open in a tab: the library card's *Open* chip.
pub const BROWSERS: &str = "\u{e0f6}";
/// A pinned tab, in the place of its ×, and the tab menu's *Pin tab*.
pub const PUSH_PIN: &str = "\u{e3e2}";
/// The tab menu's *Unpin tab*.
pub const PUSH_PIN_SLASH: &str = "\u{e3e4}";
/// The styles and variables browser's button (§5.3f).
pub const SWATCHES: &str = "\u{e5b8}";
/// A style card's *Create style…* (§15 D1063).
pub const PLUS_SQUARE: &str = "\u{ed4a}";
/// Colours as a set: the browser's `+` menu's *Colour variable* and *Number
/// variable*, Group colors, the picker's row of this document's colours, and
/// Tools' *Colour review…*.
pub const PALETTE: &str = "\u{e6c8}";
/// A ramp of one colour, light to dark: three swatches, the first filled —
/// a variable's *Generate scale…*.
pub const SCALE: &str = "\u{f07c}";
pub const HASH: &str = "\u{e2a2}";
/// A boolean variable: a switch, its knob on.
pub const TOGGLE: &str = "\u{f01f}";
/// A column added to a table: the browser's *New mode*, the chart data
/// window's *Add column*.
pub const COLUMNS_PLUS_RIGHT: &str = "\u{e542}";
/// A row added to a table: the chart data window's *Add row*.
pub const ROWS_PLUS_BOTTOM: &str = "\u{e59e}";
/// A chart's key column, its categories (a scatter's X): the data window's
/// header mark and *Use as category*.
pub const KEY: &str = "\u{e2d6}";
/// A variable mode, wherever a frame picks one: two sheets, one behind the
/// other.
pub const MODE: &str = "\u{f02d}";
/// *Make default*: [`MODE`] with its front sheet filled, the mode every unset
/// frame reads.
pub const MODE_DEFAULT: &str = "\u{f046}";
/// *Publish* (§5.3e).
pub const UPLOAD_SIMPLE: &str = "\u{e4c0}";
/// An update waiting to be taken: a kit's (§5.3e) — waiting, *Accept kit
/// updates* and the *Update kit* step — and the app's *Restart to update*.
pub const ARROW_CIRCLE_DOWN: &str = "\u{e028}";
/// Every detach, row and step — *Detach instance*, a variable or a style
/// detached, *Detach from path*, *Make local*, *Unlink tokens file*, *Unlink
/// data file*: "no
/// longer from" what it was tied to.
pub const LINK_BREAK: &str = "\u{e2e4}";
/// *Go to main component*, everywhere it is offered — the menu row, the
/// Component card's main link and its *Go to main* button, *Go to main in*
/// a kit (§15 D981).
pub const ARROW_UP_RIGHT: &str = "\u{e092}";
/// Open elsewhere: a main's documentation link in the browser, from the main's
/// field and from an instance's card alike, and *Open kit*.
pub const ARROW_SQUARE_OUT: &str = "\u{e5de}";
/// Unused: a documentation link is [`GLOBE`] and opening it
/// [`ARROW_SQUARE_OUT`]. Kept because dropping it means rebuilding the font.
#[allow(dead_code)]
pub const BOOK_OPEN: &str = "\u{e0e6}";
/// Comparing with a version: two states, each arrow carrying one into the other.
pub const GIT_DIFF: &str = "\u{f00c}";
/// Select a known set of layers: *Select all*, *Select all instances*, every
/// *Select N layers*, a variant clash's *Select it*.
pub const SELECTION_ALL: &str = "\u{e746}";
/// Something wrong that is left standing: a variant clash (two variants on
/// one combination), in neutral ink, and a prototype target that is gone.
pub const WARNING: &str = "\u{e4e0}";
/// A variable made or set — *Extract into variable…*, *New variable*, a
/// variable's value — and code: *Copy as CSS*, the code exports.
pub const BRACKETS_CURLY: &str = "\u{e860}";
/// A layer a component property binds, its badge in the layers tree: the
/// instance's hexagon with a dot inside and a line out to the property.
pub const PROPERTY_BOUND: &str = "\u{f03f}";
/// A component set's root element, the tag it is written out as: angle
/// brackets and a slash.
pub const CODE: &str = "\u{f01b}";
/// A stack seen from the side: the context menu's *Arrange ▸*.
pub const STACK: &str = "\u{e466}";
/// *Flatten*, in the context menu and at the foot of the boolean dropdown —
/// the same stack pressed into one sheet.
pub const STACK_SIMPLE: &str = "\u{e468}";
/// *Divide*, beside *Flatten*: the two overlapping squares of the boolean
/// family cut into their three faces, each outlined apart.
pub const DIVIDE: &str = "\u{f048}";
/// The shape builder tool: a small circle and a large one overlapping on the
/// rail's rising diagonal, the face they share filled.
pub const SHAPE_BUILDER: &str = "\u{f047}";
/// *Transform again*: a bent arrow with a second head behind its first, the
/// step taken once more.
pub const TRANSFORM_AGAIN: &str = "\u{f049}";
/// *Repeat around origin…*: eight ticks turned about a pivot dot.
pub const REPEAT_AROUND: &str = "\u{f04a}";
/// *Blend shapes…*: a small circle growing into a square through a rounded
/// step between them. Not a gradient: *Blend* already means blend mode.
pub const BLEND_SHAPES: &str = "\u{f04b}";
/// The Spiral tool: two turns of a spiral wound out from the middle.
pub const SPIRAL: &str = "\u{f04c}";
/// The Arc tool: a quarter circle between two end dots, the line segment's
/// drawing bent. Not `CIRCLE_NOTCH`, which is the loading spinner.
pub const ARC: &str = "\u{f04d}";
/// *Warp…* and its undo step: an arched envelope with its mesh lines.
pub const WARP: &str = "\u{f04e}";
/// The warp bar's *Free distort*: a quadrilateral pulled out of square.
pub const WARP_FREE: &str = "\u{f04f}";
/// The warp bar's *Arc*: a band bent into an arch.
pub const WARP_ARC: &str = "\u{f050}";
/// The warp bar's *Flag*: a band with one wave through it.
pub const WARP_FLAG: &str = "\u{f051}";
/// The warp bar's *Bulge*: a box whose top and bottom swell outward.
pub const WARP_BULGE: &str = "\u{f052}";
/// *Trace image…* and its undo step: a curve with its two anchors inside a
/// picture's corner marks.
pub const TRACE: &str = "\u{f053}";
/// *Split at point*: a path broken at a point, its two new ends pulled apart.
/// Not [`SCISSORS`], which means *Cut*.
pub const SPLIT_POINT: &str = "\u{f054}";
/// The Knife tool and its step: a disc cut across, its halves slid apart along
/// the cut. Not [`KNIFE`], which means *Slice*.
pub const KNIFE_CUT: &str = "\u{f055}";
/// *Pixel-fit*: an arrow pushing a square's corner onto the grid. Not
/// [`GRID_FOUR`], which means the View menu's grid.
pub const PIXEL_FIT: &str = "\u{f056}";
/// *Distort*: a box whose top edge zig-zags, the outline roughened. Not a
/// warp glyph, which bends the whole shape.
pub const DISTORT: &str = "\u{f077}";
/// The top bar's Tools menu: a toolbox, its handle up and its lid's band
/// latched. Not [`MAGIC_WAND`], which means clean-up.
pub const TOOLBOX: &str = "\u{f057}";
/// Drawing new values: *Fill with content*'s *Shuffle* and a row's *Draw
/// another*. A die showing three.
pub const DICE: &str = "\u{f058}";
/// *Fill with content…* and its undo step: lines of text with a small die
/// beside the last. Not [`MAGIC_WAND`], which means clean-up.
pub const FILL_CONTENT: &str = "\u{f059}";
/// The assets browser — the rail's button, *Assets…*, *Insert icon*: two
/// pictures stacked. Not [`IMAGE`], which is *Place image…*.
pub const ASSETS: &str = "\u{f05a}";
/// A service the network cannot reach: the signal's arcs struck through.
pub const WIFI_SLASH: &str = "\u{f05b}";
/// A credit — the inspector's *Credit* and *Credits…*: two quotation marks.
pub const QUOTES: &str = "\u{f05c}";
/// *Push to main*, an instance's differences written into its main: an arrow
/// rising into a hexagon outline. Not [`ARROW_UP_RIGHT`] (go to the main) nor
/// [`UPLOAD_SIMPLE`] (publish).
pub const PUSH_TO_MAIN: &str = "\u{f05d}";
/// A chart — the rail's Chart slot, a chart's layers row, the palette: three
/// ascending columns on a baseline. [`CHART_COLUMN`]'s columns are of mixed
/// height, so the tool and the kind read apart.
pub const CHART: &str = "\u{f05e}";
/// The Column chart kind: three columns of mixed height on a baseline.
pub const CHART_COLUMN: &str = "\u{f05f}";
/// The Bar chart kind: three bars off a vertical baseline.
pub const CHART_BAR: &str = "\u{f060}";
/// The Line chart kind: a polyline over two axes.
pub const CHART_LINE: &str = "\u{f061}";
/// The Area chart kind: the line closed down to the baseline.
pub const CHART_AREA: &str = "\u{f062}";
/// The Pie chart kind: a ring with a gap. Not [`CHART_PIE_SLICE`], which
/// means an arc's sweep.
pub const CHART_DONUT: &str = "\u{f063}";
/// The Scatter chart kind: dots over two axes.
pub const CHART_SCATTER: &str = "\u{f064}";
/// The Sankey chart kind: one node bar whose two flows part to two bars.
pub const CHART_SANKEY: &str = "\u{f065}";
/// The Waterfall chart kind: a tall start, a floating step down and a
/// solid total on the baseline.
pub const CHART_WATERFALL: &str = "\u{f097}";
/// The Radar chart kind: a pentagon grid with an uneven shape inside (a
/// plain polygon means the Polygon tool).
pub const CHART_RADAR: &str = "\u{f098}";
/// A chart's data: a table with a header row — the data window and *Edit
/// data…*.
pub const TABLE: &str = "\u{f066}";
/// The Align card's visual-centre toggle, its palette row and its undo step:
/// a weight on a stand, a triangle balanced over a post on its base.
pub const VISUAL_CENTRE: &str = "\u{f067}";
/// The size preview, its View row, palette row and card head: three squares
/// nested in one corner.
pub const SIZE_PREVIEW: &str = "\u{f068}";
/// *Delete*, in [`super::color::danger()`]. The lidded bin rather than
/// [`TRASH_SIMPLE`], which the library's Trash already spends.
pub const TRASH: &str = "\u{e4a6}";
/// *Show grid*, the pixel grid. A layout grid is [`COLUMNS`] / [`ROWS`] and a
/// CSS grid [`GRID_LAYOUT`].
pub const GRID_FOUR: &str = "\u{e296}";
/// A container laid out as a CSS grid (`display: grid`): a box split into one
/// tall cell and two short ones.
pub const GRID_LAYOUT: &str = "\u{f02e}";
/// An image fill's Tile scale: four tiles, the first one filled.
pub const IMAGE_TILE: &str = "\u{f02f}";
/// *Pixel preview*: a square whose one corner is stepped into pixels.
pub const PIXEL_PREVIEW: &str = "\u{f020}";
/// *Enter group* / *Enter boolean* — the one-level-in verbs (§5.2, §5.3).
pub const SIGN_IN: &str = "\u{e428}";
/// *Export original…* — the Asset row that writes a picture's stored bytes back
/// out to a file (§15 D225).
///
/// `export` rather than `download` or `download-simple`: all three are a tray
/// with an arrow, but the downloads point *into* it and read as
/// [`ARROW_LINE_DOWN`] with side walls, which at 15pt is the whole difference.
/// `export` points up and out, so it contrasts by direction, and `download`
/// adds a mark that is noise at icon size.
pub const EXPORT: &str = "\u{eaf0}";
/// Every import, row and step — *Import SVG*, *Import PDF*, *Import tokens…*,
/// the Library's *Import files*: an arrow down into a tray, [`EXPORT`]'s
/// opposite.
pub const IMPORT: &str = "\u{f01d}";
/// The Export panel's format dropdown — a picture in a sheet, saying "this row
/// makes a file" (§7).
///
/// One glyph for all three formats: the word beside it already names the
/// format, and a format written into the glyph is illegible at 15pt.
pub const FILE_IMAGE: &str = "\u{ea24}";
/// *Copy as SVG*: a sheet with a curve on it, [`FILE_IMAGE`]'s vector twin.
pub const FILE_SVG: &str = "\u{f01c}";
/// *Export as Zip* — the one button that produces an archive rather than
/// files.
pub const FILE_ZIP: &str = "\u{e958}";
/// *JPEG quality* — a dial, for the one export setting that is a trade rather
/// than a fact (§7).
pub const GAUGE: &str = "\u{e628}";
/// The resource meter's CPU readout.
pub const CPU: &str = "\u{e610}";
/// The resource meter's memory readout.
pub const MEMORY: &str = "\u{e9c4}";
/// *Slashes in names make folders* — the Export menu's switch.
///
/// Not [`FOLDER_OPEN`], which is the same menu's *Show last export folder*:
/// that folder is being entered, this one is being made. One glyph for two
/// verbs is the failure §15 D225 names.
pub const FOLDER_SIMPLE: &str = "\u{e25a}";
/// *Re-export on save* — the Export menu's switch: a tray with a turning arrow
/// over it. Not `FLOPPY_DISK`, which is the same menu's *Save as a preset*.
pub const EXPORT_SYNC: &str = "\u{f02a}";
/// *Replace and reset* — the Asset row that swaps the picture and throws the
/// framing away (§15 D225).
///
/// A broom, because every ring was taken: `ARROW_COUNTER_CLOCKWISE` is *Reset
/// crop*, `ARROWS_CLOCKWISE` is *reverse*, `ROTATE_RIGHT` is rotation. A
/// fourth ring would be two verbs with one picture.
pub const BROOM: &str = "\u{ec54}";
/// *Join*, on the path bar and in the context menu — two ends plugged together.
pub const PLUGS_CONNECTED: &str = "\u{eb5a}";
/// Clean-up: *Clean up…* and its step, and the path bar's and the Clean up
/// card's *Simplify*.
pub const MAGIC_WAND: &str = "\u{e6b6}";
/// Moving out along every side: a layer moved (*Move*, *Nudge*, *Move layer*,
/// the X and Y fields), and the path bar's *Offset*, the outline pushed out on
/// every side. Not [`ZOOM_FIT`].
pub const ARROWS_OUT_CARDINAL: &str = "\u{e0a4}";
/// A box grown to a size: a History row's *Resize*, the type card's *Sizing*,
/// and the player's *Fullscreen*.
pub const ARROWS_OUT: &str = "\u{e0a2}";
/// A History row's *Fill*.
pub const PAINT_BUCKET: &str = "\u{e392}";
/// *Rename*, wherever a name is edited — a layer, a page, a variable, a style,
/// a version, batch rename — and its step: a text cursor.
pub const CURSOR_TEXT: &str = "\u{e7d8}";
/// An agent acting: a History row's mark for a step made over MCP, and the
/// assistant everywhere it shows.
pub const SPARKLE: &str = "\u{e6a2}";
/// *Stop* a running turn: the assistant's send button while it runs.
pub const STOP: &str = "\u{e46c}";
/// *Regenerate*: ask the last question again.
pub const ARROW_CLOCKWISE: &str = "\u{e036}";
/// *Pick layers*: the command bar's Pick, which labels what a click could
/// reach. What it draws on the canvas: a layer's outline with its label on
/// the top-left corner.
pub const LEAP_LABEL: &str = "\u{f069}";
/// Command Mode's bar: its lines in the log, the verbs it completes, and the
/// undo steps it makes. A window with a prompt.
pub const TERMINAL_WINDOW: &str = "\u{f06a}";
/// A script: Tools ▸ *Scripts…*, a run's undo step and log line, the editor's
/// head. A page with angle brackets on it, [`CODE`] being a tag.
pub const FILE_CODE: &str = "\u{f06b}";
/// The frame the assistant is scoped to: its scope button, the composer's
/// scope pill, the menu row and a question's scope line. [`ZOOM_FIT`]'s
/// corner brackets around a small [`SPARKLE`]; not [`TARGET`], which is a
/// variable's scope.
pub const SCOPE_FRAME: &str = "\u{f06c}";
/// Remove every one of a kind at once: the guide card's *Remove all guides*.
/// [`TRASH`] with three sweep lines beside it, so it stays in the delete
/// family and is not read as removing the one selected.
pub const TRASH_ALL: &str = "\u{f06d}";
/// The **sharpen** effect's row glyph: a cut gem, crisp facets, so it does
/// not borrow [`LAYER_BLUR`]'s soft dots for their opposite or read as
/// [`DIAMOND`]'s plain rhombus.
pub const SHARPEN: &str = "\u{f06e}";
/// *Invert* in the Mask card: [`MASK`]'s fill swapped, a solid square with a
/// round window, so what shows is what lies outside the mask.
pub const MASK_INVERT: &str = "\u{f074}";
/// The warp bar's *Wave*: a band with two waves through it, where *Flag*
/// has one.
pub const WARP_WAVE: &str = "\u{f06f}";
/// The warp bar's *Rise*: a band whose far end lifts on a curve.
pub const WARP_RISE: &str = "\u{f070}";
/// The warp bar's *Squeeze*: a box whose sides pinch in at mid-height.
pub const WARP_SQUEEZE: &str = "\u{f071}";
/// The warp bar's *Fisheye*: a box whose four edges swell only in their
/// middles.
pub const WARP_FISHEYE: &str = "\u{f072}";
/// The warp bar's *Twist*: a box turned more at its middle than its corners.
pub const WARP_TWIST: &str = "\u{f073}";
/// *Repeat in a line…*: three cards in a row, the first filled as the
/// original.
pub const REPEAT_LINE: &str = "\u{f075}";
/// *Repeat in a grid…*: four tiles in two rows, the top-left filled as the
/// original.
pub const REPEAT_GRID: &str = "\u{f076}";
/// *Around a centre* while drawing, and a radial path's badge: three petals
/// turned about the centre. Not [`REPEAT_AROUND`]'s ticks about a pivot.
pub const RADIAL_SYMMETRY: &str = "\u{f078}";
/// How far a distorted edge moves, Roughen's and Zig-zag's *Size*: a
/// zig-zag beside a bar measuring its height.
pub const AMPLITUDE: &str = "\u{f079}";
/// How many points a distort adds, Roughen's *Detail*: three anchors along a
/// segment.
pub const POINTS_ALONG: &str = "\u{f07a}";
/// How many ridges Zig-zag draws on a segment: a run of three.
pub const RIDGES: &str = "\u{f07b}";
/// The **noise** effect's row glyph, named for its drawing: eight scattered
/// dots of two sizes, loose where [`SQUARE_DOTS`]' grid (background blur) and
/// [`LAYER_BLUR`]'s are ordered.
pub const GRAIN: &str = "\u{f088}";
/// The **texture** effect's row glyph: a square whose right and bottom edges
/// are torn, the outline the effect roughens.
pub const TEXTURE: &str = "\u{f09a}";
/// *Curvature combs*: an arch with three teeth on its normals, their tips
/// joined.
pub const COMB: &str = "\u{f09b}";
/// *Apply brush…*: a brushstroke, a swoosh pointed at both ends and full in
/// the middle. Not [`WARP`], whose arch is an envelope.
pub const BRUSH: &str = "\u{f09c}";
/// *Remove brush*: [`BRUSH`] struck through, as [`EYE_SLASH`] is [`EYE`].
pub const BRUSH_SLASH: &str = "\u{f09d}";
/// *Bake brush*: [`BRUSH`]'s outline with a path's point at each tip, as
/// [`OUTLINE_VIEW`] marks a shape seen as paths.
pub const BRUSH_BAKE: &str = "\u{f09e}";
/// The paint kinds, one each wherever a kind is shown as a glyph (the colour
/// picker's head): an outlined rounded square holding what the paint does,
/// so they read as one family and as paints, not tools. Solid is
/// [`SQUARE_FILL`]. *Linear gradient*: a block, a bar and dots fading across.
pub const PAINT_LINEAR: &str = "\u{f09f}";
/// *Radial gradient*: a dot inside a ring.
pub const PAINT_RADIAL: &str = "\u{f0a0}";
/// *Angular gradient*: a circle with one quarter filled.
pub const PAINT_ANGULAR: &str = "\u{f0a1}";
/// *Mesh gradient*: two curved rows crossing two curved columns.
pub const PAINT_MESH: &str = "\u{f0a2}";
/// *Pattern*: a grid of small diamonds. Not [`IMAGE_TILE`], which means
/// repeating a picture.
pub const PAINT_PATTERN: &str = "\u{f0a3}";
/// A pattern's *Offset*: two tiles over one slid between them, how far each
/// other row slides. Not [`ARROWS_OUT_LINE_HORIZONTAL`], the gap across.
pub const ROWS_OFFSET: &str = "\u{f0a4}";
/// *Retouch picture…* and its step: two crossed bandages, a spot fixed.
pub const BANDAIDS: &str = "\u{f0a5}";
/// *Motion mode*'s top-bar switch: a key on a timeline's lane. Not
/// [`KEYFRAME`], one key.
pub const MOTION: &str = "\u{f0b0}";
/// A key on a timeline: key undo steps, *Add key* and the Key popover. A diamond
/// with a filled one inside, so it never reads as [`DIAMOND`]'s operand.
pub const KEYFRAME: &str = "\u{f0b1}";
/// The timeline's *Loop*: two square-shouldered arrows chasing round a
/// loop, one drawing turned half round. Not [`ARROWS_CLOCKWISE`], whose
/// round arcs mean reverse, not repeat.
pub const LOOP: &str = "\u{f0b2}";
/// The timeline's *Onion skin*: a ring in front of the two it overlaps, the
/// selection at the keys before and after the playhead.
pub const ONION_SKIN: &str = "\u{f0b3}";
/// The **glass** effect's row glyph: a rounded pane with a highlight arc in
/// its top-left corner. Not [`SQUARE_DOTS`], the background blur it extends.
pub const GLASS: &str = "\u{f099}";
/// *System health*: a pulse line. Not [`GAUGE`], whose dial is JPEG quality.
pub const PULSE: &str = "\u{f089}";
/// A prototype's interactions: a pointer clicking, with the click's rays.
/// Trigger rows, *Copy/Paste interactions* and prototype mode's undo steps.
pub const INTERACTION: &str = "\u{f08a}";
/// *Change to*, an instance switched to another variant: a square turning
/// into the filled one. Not [`SWAP`], which replaces text or an instance.
pub const CHANGE_STATE: &str = "\u{f08b}";
/// *Open overlay*: a screen with a sheet over its foot and an arrow up.
pub const OVERLAY_OPEN: &str = "\u{f08c}";
/// *Close overlay*: [`OVERLAY_OPEN`] with the arrow down.
pub const OVERLAY_CLOSE: &str = "\u{f08d}";
/// *Swap overlay*: the same screen with arrows both ways.
pub const OVERLAY_SWAP: &str = "\u{f08e}";
/// A prototype's *Conditional*: a decision diamond branching two ways.
pub const CONDITIONAL: &str = "\u{f08f}";
/// Recording: the player's *Record a take* and the timeline's *Auto-key*,
/// which records each edit as a key. A ring round a filled dot.
pub const RECORD: &str = "\u{f090}";
/// A device a prototype plays on: a handset with its speaker slot. The
/// player's *Play on a phone* and the page's *Device* dropdown. Not
/// [`DEVICES`], which is picking a mode by width.
pub const PHONE: &str = "\u{f091}";
/// Turning a prototype's device on its side: an upright handset with a
/// quarter-turn arrow over its shoulder. Not [`ROTATE_RIGHT`], which turns a
/// layer, nor [`PHONE`], which plays on one.
pub const TURN_DEVICE: &str = "\u{f092}";
/// Turning a crop's aspect between portrait and landscape: an upright
/// rectangle with [`TURN_DEVICE`]'s quarter-turn arrow over its shoulder. Not
/// [`TURN_DEVICE`], whose handset is a prototype's device, nor
/// `ARROWS_CLOCKWISE`, which reverses.
pub const ASPECT_TURN: &str = "\u{f0b4}";
/// A row of a table changed: *Edit row*, a table's rows with a pencil
/// where [`ROWS_PLUS_BOTTOM`] has its plus. Not [`PENCIL_SIMPLE`], which
/// renames.
pub const ROWS_PENCIL: &str = "\u{f093}";
/// *Prototype mode*: two screens, a link dot on the first one's edge and a
/// connector into the second. Not [`INTERACTION`], whose pointer beside
/// [`PLAY`] in the top bar reads as a second play triangle.
pub const PROTOTYPE: &str = "\u{f094}";
/// Every icon this module names, paired with its name in
/// `assets/icons/glyphs.json` (lower-kebab).
///
/// Rust cannot reflect over `pub const`s, so this is the one list the tests
/// read. The name is the join key: `declared_icons` derives it from each
/// constant's identifier (`FOLDER_SIMPLE` → `"folder-simple"`), and
/// `the_catalogue_lists_every_icon_it_declares` compares names and pairs
/// glyphs by name.
// `#[cfg(test)]`, not `#[allow(dead_code)]`: an allow-listed item is a live
// root, which would give every constant it names a reader and restore the
// blanket shield. Compiled out of the bin build, `dead_code` fires on the next
// unused icon in the plain build, but not under `--all-targets`.
#[cfg(test)]
pub const ALL: &[(&str, &str)] = &[
    ("diamond", DIAMOND),
    ("caret-down", CARET_DOWN),
    ("caret-right", CARET_RIGHT),
    ("caret-up", CARET_UP),
    ("caret-left", CARET_LEFT),
    ("carets-out", CARETS_OUT),
    ("carets-in", CARETS_IN),
    ("check-circle", CHECK_CIRCLE),
    ("prohibit", PROHIBIT),
    ("circle-notch", CIRCLE_NOTCH),
    ("shapes", SHAPES),
    ("magnifying-glass", MAGNIFYING_GLASS),
    ("magnifying-glass-plus", MAGNIFYING_GLASS_PLUS),
    ("frame", FRAME),
    ("selection", SELECTION),
    ("circle-half", CIRCLE_HALF),
    ("mask", MASK),
    ("even-odd", EVEN_ODD),
    ("selection-plus", SELECTION_PLUS),
    ("selection-slash", SELECTION_SLASH),
    ("polygon", POLYGON),
    ("list", LIST),
    ("text-t", TEXT_T),
    ("image", IMAGE),
    ("circle", CIRCLE),
    ("square", SQUARE),
    ("outline-view", OUTLINE_VIEW),
    ("triangle", TRIANGLE),
    ("star", STAR),
    ("play", PLAY),
    ("pause", PAUSE),
    ("asterisk", ASTERISK),
    ("angle", ANGLE),
    ("star-ratio", STAR_RATIO),
    ("skew", SKEW),
    ("eye", EYE),
    ("eye-slash", EYE_SLASH),
    ("lock-simple", LOCK_SIMPLE),
    ("lock-simple-fill", LOCK_SIMPLE_FILL),
    ("lock-simple-open", LOCK_SIMPLE_OPEN),
    ("cursor", CURSOR),
    ("hand", HAND),
    ("line-segment", LINE_SEGMENT),
    ("stroke", STROKE),
    ("pen-nib", PEN_NIB),
    ("bezier-curve", BEZIER_CURVE),
    ("node-corner", NODE_CORNER),
    ("node-smooth", NODE_SMOOTH),
    ("eyedropper", EYEDROPPER),
    ("chat", CHAT),
    ("align-left", ALIGN_LEFT),
    ("align-center-horizontal", ALIGN_CENTER_HORIZONTAL),
    ("align-right", ALIGN_RIGHT),
    ("align-top", ALIGN_TOP),
    ("align-center-vertical", ALIGN_CENTER_VERTICAL),
    ("align-bottom", ALIGN_BOTTOM),
    ("rotate-right", ROTATE_RIGHT),
    ("rotate-left", ROTATE_LEFT),
    ("rotation", ROTATION),
    ("arc-start", ARC_START),
    ("chart-pie-slice", CHART_PIE_SLICE),
    ("circle-dashed", CIRCLE_DASHED),
    ("corners-out", CORNERS_OUT),
    ("zoom-fit", ZOOM_FIT),
    ("corners-in", CORNERS_IN),
    ("number-square-one", NUMBER_SQUARE_ONE),
    ("plus", PLUS),
    ("dots-three", DOTS_THREE),
    ("arrow-counter-clockwise", ARROW_COUNTER_CLOCKWISE),
    ("folder-open", FOLDER_OPEN),
    ("floppy-disk", FLOPPY_DISK),
    ("magnifying-glass-minus", MAGNIFYING_GLASS_MINUS),
    ("x", X),
    ("info", INFO),
    ("flip-horizontal", FLIP_HORIZONTAL),
    ("flip-vertical", FLIP_VERTICAL),
    ("arrows-clockwise", ARROWS_CLOCKWISE),
    ("arrows-down-up", ARROWS_DOWN_UP),
    ("sort-ascending", SORT_ASCENDING),
    ("sort-descending", SORT_DESCENDING),
    ("drop-half", DROP_HALF),
    ("drop-half-bottom", DROP_HALF_BOTTOM),
    ("sun", SUN),
    ("layer-blur", LAYER_BLUR),
    ("square-half", SQUARE_HALF),
    ("corner-top-left", CORNER_TOP_LEFT),
    ("corner-top-right", CORNER_TOP_RIGHT),
    ("corner-bottom-left", CORNER_BOTTOM_LEFT),
    ("corner-bottom-right", CORNER_BOTTOM_RIGHT),
    ("corners-separate", CORNERS_SEPARATE),
    ("squircle", SQUIRCLE),
    ("square-dots", SQUARE_DOTS),
    ("incognito", INCOGNITO),
    ("side-top", SIDE_TOP),
    ("side-right", SIDE_RIGHT),
    ("side-bottom", SIDE_BOTTOM),
    ("side-left", SIDE_LEFT),
    ("sides-separate", SIDES_SEPARATE),
    ("sides-left-right", SIDES_LEFT_RIGHT),
    ("sides-top-bottom", SIDES_TOP_BOTTOM),
    ("pad-square", PAD_SQUARE),
    ("checkerboard", CHECKERBOARD),
    ("square-fill", SQUARE_FILL),
    ("database", DATABASE),
    ("target", TARGET),
    ("hand-pointing", HAND_POINTING),
    ("devices", DEVICES),
    ("book-open", BOOK_OPEN),
    ("git-diff", GIT_DIFF),
    ("arrow-elbow-left-up", ARROW_ELBOW_LEFT_UP),
    ("arrow-up", ARROW_UP),
    ("arrow-down", ARROW_DOWN),
    ("arrow-line-up", ARROW_LINE_UP),
    ("arrow-line-down", ARROW_LINE_DOWN),
    ("arrows-out-line-horizontal", ARROWS_OUT_LINE_HORIZONTAL),
    ("arrows-out-line-vertical", ARROWS_OUT_LINE_VERTICAL),
    ("tidy-up", TIDY_UP),
    ("distribute-h", DISTRIBUTE_H),
    ("distribute-v", DISTRIBUTE_V),
    ("flex-layout", FLEX_LAYOUT),
    ("no-layout", NO_LAYOUT),
    ("columns", COLUMNS),
    ("rows", ROWS),
    ("ruler", RULER),
    ("trash-simple", TRASH_SIMPLE),
    ("check", CHECK),
    ("link-simple", LINK_SIMPLE),
    ("aspect-ratio", ASPECT_RATIO),
    ("globe", GLOBE),
    ("magnet", MAGNET),
    ("crosshair-simple", CROSSHAIR_SIMPLE),
    ("crosshair", CROSSHAIR),
    ("pin", PIN),
    ("dots-six-vertical", DOTS_SIX_VERTICAL),
    ("sliders-horizontal", SLIDERS_HORIZONTAL),
    ("sliders", SLIDERS),
    ("dots-three-vertical", DOTS_THREE_VERTICAL),
    ("clock-counter-clockwise", CLOCK_COUNTER_CLOCKWISE),
    ("file", FILE),
    ("files", FILES),
    ("document", DOCUMENT),
    ("note", NOTE),
    ("squares-four", SQUARES_FOUR),
    ("pencil-simple", PENCIL_SIMPLE),
    ("knife", KNIFE),
    ("lasso", LASSO),
    ("arrow-u-up-left", ARROW_U_UP_LEFT),
    ("arrow-u-up-right", ARROW_U_UP_RIGHT),
    ("wrap", WRAP),
    ("wrap-reverse", WRAP_REVERSE),
    ("resize", RESIZE),
    ("scan", SCAN),
    ("unite-square", UNITE_SQUARE),
    ("subtract-square", SUBTRACT_SQUARE),
    ("intersect-square", INTERSECT_SQUARE),
    ("intersect-three", INTERSECT_THREE),
    ("exclude-square", EXCLUDE_SQUARE),
    ("arrows-merge", ARROWS_MERGE),
    ("arrows-left-right", ARROWS_LEFT_RIGHT),
    ("bounding-box", BOUNDING_BOX),
    ("list-dashes", LIST_DASHES),
    ("dash-length", DASH_LENGTH),
    ("dash-offset", DASH_OFFSET),
    ("arrow-left", ARROW_LEFT),
    ("arrow-right", ARROW_RIGHT),
    ("text-align-left", TEXT_ALIGN_LEFT),
    ("text-align-center", TEXT_ALIGN_CENTER),
    ("text-align-right", TEXT_ALIGN_RIGHT),
    ("text-align-justify", TEXT_ALIGN_JUSTIFY),
    ("text-aa", TEXT_AA),
    ("text-size", TEXT_SIZE),
    ("arrows-vertical", ARROWS_VERTICAL),
    ("arrows-horizontal", ARROWS_HORIZONTAL),
    ("text-bold", TEXT_BOLD),
    ("stroke-weight", STROKE_WEIGHT),
    ("text-italic", TEXT_ITALIC),
    ("text-underline", TEXT_UNDERLINE),
    ("text-strikethrough", TEXT_STRIKETHROUGH),
    ("text-superscript", TEXT_SUPERSCRIPT),
    ("text-indent", TEXT_INDENT),
    ("text-outdent", TEXT_OUTDENT),
    ("paragraph", PARAGRAPH),
    ("translate", TRANSLATE),
    ("list-numbers", LIST_NUMBERS),
    ("crop", CROP),
    ("swap", SWAP),
    ("funnel", FUNNEL),
    ("line-vertical", LINE_VERTICAL),
    ("scissors", SCISSORS),
    ("minus", MINUS),
    ("arrows-in-line-horizontal", ARROWS_IN_LINE_HORIZONTAL),
    ("arrow-line-left", ARROW_LINE_LEFT),
    ("arrow-line-right", ARROW_LINE_RIGHT),
    ("copy", COPY),
    ("copy-simple", COPY_SIMPLE),
    ("clipboard", CLIPBOARD),
    ("hexagon", HEXAGON),
    ("hexagon-fill", HEXAGON_FILL),
    ("instance-local", INSTANCE_LOCAL),
    ("variant-set", VARIANT_SET),
    ("package", PACKAGE),
    ("browsers", BROWSERS),
    ("push-pin", PUSH_PIN),
    ("push-pin-slash", PUSH_PIN_SLASH),
    ("swatches", SWATCHES),
    ("plus-square", PLUS_SQUARE),
    ("palette", PALETTE),
    ("scale", SCALE),
    ("hash", HASH),
    ("toggle", TOGGLE),
    ("columns-plus-right", COLUMNS_PLUS_RIGHT),
    ("rows-plus-bottom", ROWS_PLUS_BOTTOM),
    ("key", KEY),
    ("mode", MODE),
    ("mode-default", MODE_DEFAULT),
    ("upload-simple", UPLOAD_SIMPLE),
    ("arrow-circle-down", ARROW_CIRCLE_DOWN),
    ("link-break", LINK_BREAK),
    ("arrow-up-right", ARROW_UP_RIGHT),
    ("arrow-square-out", ARROW_SQUARE_OUT),
    ("selection-all", SELECTION_ALL),
    ("warning", WARNING),
    ("brackets-curly", BRACKETS_CURLY),
    ("property-bound", PROPERTY_BOUND),
    ("code", CODE),
    ("stack", STACK),
    ("stack-simple", STACK_SIMPLE),
    ("divide", DIVIDE),
    ("shape-builder", SHAPE_BUILDER),
    ("transform-again", TRANSFORM_AGAIN),
    ("repeat-around", REPEAT_AROUND),
    ("blend-shapes", BLEND_SHAPES),
    ("spiral", SPIRAL),
    ("arc", ARC),
    ("warp", WARP),
    ("warp-free", WARP_FREE),
    ("warp-arc", WARP_ARC),
    ("warp-flag", WARP_FLAG),
    ("warp-bulge", WARP_BULGE),
    ("trace", TRACE),
    ("split-point", SPLIT_POINT),
    ("knife-cut", KNIFE_CUT),
    ("pixel-fit", PIXEL_FIT),
    ("distort", DISTORT),
    ("toolbox", TOOLBOX),
    ("dice", DICE),
    ("fill-content", FILL_CONTENT),
    ("assets", ASSETS),
    ("wifi-slash", WIFI_SLASH),
    ("quotes", QUOTES),
    ("push-to-main", PUSH_TO_MAIN),
    ("chart", CHART),
    ("chart-column", CHART_COLUMN),
    ("chart-bar", CHART_BAR),
    ("chart-line", CHART_LINE),
    ("chart-area", CHART_AREA),
    ("chart-donut", CHART_DONUT),
    ("chart-scatter", CHART_SCATTER),
    ("chart-sankey", CHART_SANKEY),
    ("chart-waterfall", CHART_WATERFALL),
    ("chart-radar", CHART_RADAR),
    ("texture", TEXTURE),
    ("glass", GLASS),
    ("comb", COMB),
    ("brush", BRUSH),
    ("brush-slash", BRUSH_SLASH),
    ("brush-bake", BRUSH_BAKE),
    ("paint-linear", PAINT_LINEAR),
    ("paint-radial", PAINT_RADIAL),
    ("paint-angular", PAINT_ANGULAR),
    ("paint-mesh", PAINT_MESH),
    ("paint-pattern", PAINT_PATTERN),
    ("rows-offset", ROWS_OFFSET),
    ("bandaids", BANDAIDS),
    ("motion", MOTION),
    ("keyframe", KEYFRAME),
    ("loop", LOOP),
    ("onion-skin", ONION_SKIN),
    ("table", TABLE),
    ("visual-centre", VISUAL_CENTRE),
    ("size-preview", SIZE_PREVIEW),
    ("trash", TRASH),
    ("grid-four", GRID_FOUR),
    ("grid-layout", GRID_LAYOUT),
    ("image-tile", IMAGE_TILE),
    ("pixel-preview", PIXEL_PREVIEW),
    ("sign-in", SIGN_IN),
    ("export", EXPORT),
    ("import", IMPORT),
    ("file-image", FILE_IMAGE),
    ("file-svg", FILE_SVG),
    ("gauge", GAUGE),
    ("cpu", CPU),
    ("memory", MEMORY),
    ("file-zip", FILE_ZIP),
    ("folder-simple", FOLDER_SIMPLE),
    ("export-sync", EXPORT_SYNC),
    ("broom", BROOM),
    ("plugs-connected", PLUGS_CONNECTED),
    ("magic-wand", MAGIC_WAND),
    ("arrows-out-cardinal", ARROWS_OUT_CARDINAL),
    ("arrows-out", ARROWS_OUT),
    ("paint-bucket", PAINT_BUCKET),
    ("cursor-text", CURSOR_TEXT),
    ("sparkle", SPARKLE),
    ("stop", STOP),
    ("arrow-clockwise", ARROW_CLOCKWISE),
    ("leap-label", LEAP_LABEL),
    ("terminal-window", TERMINAL_WINDOW),
    ("file-code", FILE_CODE),
    ("scope-frame", SCOPE_FRAME),
    ("trash-all", TRASH_ALL),
    ("sharpen", SHARPEN),
    ("mask-invert", MASK_INVERT),
    ("warp-wave", WARP_WAVE),
    ("warp-rise", WARP_RISE),
    ("warp-squeeze", WARP_SQUEEZE),
    ("warp-fisheye", WARP_FISHEYE),
    ("warp-twist", WARP_TWIST),
    ("repeat-line", REPEAT_LINE),
    ("repeat-grid", REPEAT_GRID),
    ("radial-symmetry", RADIAL_SYMMETRY),
    ("amplitude", AMPLITUDE),
    ("points-along", POINTS_ALONG),
    ("ridges", RIDGES),
    ("grain", GRAIN),
    ("pulse", PULSE),
    ("interaction", INTERACTION),
    ("change-state", CHANGE_STATE),
    ("overlay-open", OVERLAY_OPEN),
    ("overlay-close", OVERLAY_CLOSE),
    ("overlay-swap", OVERLAY_SWAP),
    ("conditional", CONDITIONAL),
    ("record", RECORD),
    ("phone", PHONE),
    ("turn-device", TURN_DEVICE),
    ("aspect-turn", ASPECT_TURN),
    ("rows-pencil", ROWS_PENCIL),
    ("prototype", PROTOTYPE),
];
