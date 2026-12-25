# Pen and node tools

Drawing paths with the pen and the pencil, mirrored or not, resuming them, editing their points with
the node tool (`A`), joining two path layers, per-anchor corner radii, and *Pixel-fit*. Part of §9.4.

## 9.4 The pen

- Press plants an anchor; dragging before release pulls mirrored handles. **`Alt` while dragging breaks
  the pair** (incoming handle stays), read live every frame.
- `edit::PenAnchor { at, out, back }`; a corner when both handles are zero. A segment is a line
  when the two handles it uses are zero (`PenAnchor::straight_to`), else a cubic — clicked corners
  stay a polyline in the file.
- The rubber band is drawn from `edit::pen_outline` (the commit's function), in the commit's ink
  (`PEN_STROKE_COLOR`/`PEN_STROKE_WIDTH`, black, 2 units). Anchors and handles are chrome in the
  selection colour.
- **A readout beside the pointer** quotes a segment as *angle · length* (`canvas::segment_readout`;
  the angle as a Line's Rotation field shows it, world start to end): the pending segment to where a
  press would land, or, while a handle is dragged out, the segment that placed that anchor
  (`canvas::pen_segment`). It is the gradient handles' label (`overlays::paint::paint_label`).
- **`Ctrl` held moves points instead of placing them** (`canvas::pen_holds_points`). With a run in
  flight a press takes one of its anchors or drawn handles within `PEN_PICK_PX`, handles first
  (`pen_run_grab`), as `Drag::PenPoint`: an anchor lands where a pen press would snap, itself not a
  target (`pen_point_except`), and carries its handles, a handle pulls as the node tool's does,
  mirrored unless `Alt` (`pen_point_drag`). A right-click puts the run back as the press found it. While
  held every anchor shows its handles, and the pending segment, its readout and the close and join
  rings go; the cursor is the node tool's arrow. A press on nothing does nothing, and the drag runs
  to its release whatever `Ctrl` does meanwhile; nothing is committed, as with the rest of the run.
  Inside a path edit with the pen bias armed and no run in flight, `Ctrl` is the node tool's point
  editing on the edited path instead (`node_input`), with the pen's verbs and `Ctrl`'s own node
  meanings (pull handles out, bend a segment) off while it is held.
- **Backspace removes the last anchor mid-draw** (`canvas::pen_backspace`), cancelling the path when
  the first goes; intercepted in `app::dispatch` as `Action::Delete if self.pen.is_some()` (keyboard
  actions dispatch before `pen_input`). Undo cannot help — nothing is committed yet. On a resumed
  run it takes back only the anchors placed in that run; once none are left it cancels the run and
  the path keeps its own anchors.
- **Closing**: pressing the first anchor within `PEN_PICK_PX` (7 screen pt — the one radius for pen
  anchors and handles). Inside that radius the pending segment snaps onto the first anchor and it gets
  a ring (`edit::pen_close_snap`, used by both `canvas::pen_press` and the overlay). The closing press
  swallows its own release (`gesture_cancelled`).

### Round-tripping and resuming

- `edit::pen_anchors`: `BezPath` → `Vec<PenSubpath>` (anchors + closed flag). Quads elevated to
  cubics, several subpaths kept, the duplicate point a `ClosePath` leaves folded onto the first anchor.
  `edit::pen_path` writes back, `map_subpaths` transforms one, `rewrite_path` commits one
  `SetGeometry`/`GeometryPatch::Path` **without touching the node's transform**.
- The round trip can **add** a segment: `pen_outline` draws the closing segment and emits `ClosePath`,
  so `M0,0 L80,0 L80,60 Z` comes back with an explicit `LineTo(0,0)`. `rewrite_path`'s no-op guard
  therefore compares **canonical forms** (both sides through `pen_anchors` → `pen_path`/`pen_radii`,
  whose trailing-zero trim makes `[0,0,0]` equal `[]`). What is stored is not changed.
- Pressing an open endpoint with the pen resumes it (`canvas::pen_resume`, `pen_resume_target`),
  `PEN_PICK_PX` radius, ringed on hover. Resuming at a subpath's start reverses a working copy and
  `finish_pen` turns it back, so the start is extended by prepending; a resume that changed nothing is
  skipped.

## 9.4 The pencil (`Shift+P`)

`Tool::Pencil` (`crate::pencil`) draws a path freehand. It makes geometry, not ink: what lands is an
ordinary stroked `Path` the node tool edits like a pen path.

- **The trail.** Press and drag leave a trail of samples (one per screen pt of movement, read from
  every pointer move the OS reported in a frame, so the frame rate does not thin it), drawn as a
  1 pt line in the selection blue, not as the final stroke, so nothing looks fitted before it is. A
  stroke in flight keeps the pencil's input while Space is held, so its release still commits it.
  The same holds for every gesture whose own input commits its release: a pen handle being
  pulled, a node-tool point drag or marquee, a crop drag and a guide drag. Space then arms a pan
  for the next press only.
- **The fit.** On release `build::freehand_outline` fits the trail as *Simplify* does (`fit::fit_open`
  or `fit_closed`, then `straightened`), within 1.5 screen pt, so zoomed in you draw finer. The fit
  holds the curve within that of every sample and of the trail between two, and splits a cubic that
  ties a loop wider than it (`fit::max_error`): a hand shaking past the accuracy over close samples
  doubles the trail back, which a cubic would otherwise follow in a loop. A run whose splits stop
  converging, each peeling a point or two off an end, is drawn as lines through the samples it needs
  to hold the rest within the accuracy (`fit::kept_corners`). `straightened` writes a cubic as a line
  only when its handles lie on the chord between its ends: one reaching back past an end draws a
  spike where the trail doubled back, whose tip a line would drop. Its corner
  angle is `build::FREEHAND_CORNER_DEG` (45°), wider than `SIMPLIFY_CORNER_DEG`: at the pencil's
  coarser reach a hand's jitter on a small loop turns by more than 15°, and 15° left a hand-drawn
  circle in far more segments. A drag that never gets 3 screen pt from its press is a click and draws
  a dot: a run a hundredth of the stroke's width long from the press, which the round caps draw round
  at any zoom. On the end of a
  path it would carry on, a click draws nothing.
- **What lands.** One stroke, no fill, round caps and joins, in the frame under the press
  (`draw_target`). Colour and width are the last pencil path's as it stands now
  (`MastikApp::pencil_last`), so a width changed on it in the Stroke card carries to the next stroke;
  before any, the pen's (`PEN_STROKE_COLOR`, `PEN_STROKE_WIDTH`). `edit::create_paths` takes the whole
  `Stroke`. The new path is selected; one stroke is one undo step, *Add path*, or *Edit path* when it
  extends an end, as the pen names them.
- **The tool stays on** after a stroke, unlike the pen: freehand comes in runs. Arming it keeps the
  selection, since a stroke can carry on the selected path.
- **Closing.** Letting go within 8 screen pt of the start, having been more than 16 pt away, closes
  the path, fitted as a loop with no seam; the start wears the pen's close ring while in range. Still
  no fill.
- **Shift mid-stroke** runs the trail straight from where Shift went down, in 45° steps
  (`axial_corner`); releasing Shift carries on freehand. Both ends of the straight run are kept as
  corner anchors through the fit.
- **Carrying a path on.** A stroke started on an end anchor (within `PEN_PICK_PX`) of the single
  selected, unlocked open path extends that path's subpath instead of making a new one, reversed back
  when grabbed at the start, as pen resume does; the end is ringed on hover. Ending within 8 pt of
  that subpath's other end closes it.
- **Ways out.** Escape or a right-click mid-drag drops the stroke and records nothing
  (`cancel_gesture`); Escape with nothing in flight falls through the ladder to Select. A tool
  switch, an undo or redo that moves the document (`document_rewound`) and a page switch drop a
  stroke in flight; a document switch also forgets `pencil_last`.

## Mirror while drawing

The pen and the pencil draw the other half of a new path as they go, reflected across a vertical
axis, a horizontal one or both, or its copies turned about a centre (`crate::mirror`). One symmetry
at a time: `mirror::Axes` is *Off*, *Vertical*, *Horizontal*, *Both* or *Centre*.

- **State.** `EditorSession::mirror` (`mirror::Mirror { axes, at, copies }`), per document,
  in memory only. `copies` (3–12, 6 to start) is the centre's and is kept while another choice is
  ticked. The switch has no reflection: a centre drawn with it repeats its copies by turning only.
  Reflected copies are a property of a saved path's own frame (`Frame::reflect`, from its
  `PathMirror`; *Mirrored paths*, below).
  `at` is where the axes cross, or the centre, once dragged. `None` is the default: the middle of the
  frame the run lands in (`run_frame`: a pen run's parent fixed at its first press, which a Ctrl-moved
  first anchor does not change; under the pointer while nothing is drawn), on open canvas the middle
  of the canvas past the rulers (`view_middle`).
  `MastikApp::mirror_axes` resolves it. A new run on open canvas fixes `at` there as it starts
  (`pin_mirror_axes`, a run minted in a path edit included), so a pan or zoom mid-run does not move the axes under anchors already placed;
  *Reset axis* lets them follow the view again. Leaving the pen and the pencil for another tool
  puts `at` back to `None`, so a placed axis does not carry into the next
  spell of drawing; the eyedropper's round trip keeps it, and the axes choice itself stays.
- **The joining rule** (`mirror::mirrored`). An end of the run within `ON_AXIS_PT` (8 screen pt) of
  an axis is pulled onto it, and the halves join there:

  | Ends on the axis | What lands |
  | --- | --- |
  | both | one closed symmetric path: the run, then its image backwards, the shared anchors once |
  | one | one open path, joined there |
  | neither | two subpaths in the one layer |

  An already-closed run gets its image as a second subpath, run backwards so the two wind alike and
  a fill covers their overlap (an open run's image with neither end on the axis too); a closed run
  that is already exactly its own image, anchor for anchor with its handles (*Both axes* after the
  vertical rule closed it), gets none; one only within the snapping reach of its image still gets
  it. At a join the anchor keeps the drawn
  handle on one side and takes its mirror on the other, so the path is as smooth across the axis as
  it was drawn. *Both axes* applies the vertical rule, then the horizontal one over what that made,
  so a quarter drawn from axis to axis closes into a whole.
- **Around a centre** (`mirror::radial`). The run is turned about the centre `copies` times, a slice
  of 360°/copies apart from the frame's phase (`slice_lines`; straight up for the switch). In a
  frame with `reflect` (a saved path's own, below) it is also mirrored across the line halfway
  through the first slice, the image run backwards to wind with it, and that is turned too. An open
  run's end within `ON_AXIS_PT` of the centre, a slice line or (under `reflect`) a mirror line is
  pulled onto it (`snap_radial`). Then the copies are welded
  (core's `edit::mirror::Radial::turned`): a copy whose ends meet closes, and two copies whose ends meet where no other end
  does join into one run, again closing when its ends meet. So a petal drawn out from the centre and
  back closes as copies petals, and a run from one slice line to the next at one radius comes round
  as one ring.
  Copies where ends meet at the centre are never joined there, any pairing being a guess. Copies are
  not clipped to their slice.
- **New runs mirror; extending an end does not.** A run that mirrors offers no join to another
  open end (`pen_join_target`): the join would land the drawn half alone, so a press there places an
  anchor. The pen's and the pencil's new-path finishes go
  through `MastikApp::mirror_run` and `edit::create_paths` (several subpaths in one `Path` node), one
  undo step under its usual name, *Add path*, and mark the path with the axes they
  mirrored across, as the parent's own axes (`mirror::local_mirror`, `mark_mirrored`), so it is
  saved mirrored (*Mirrored paths*, below). In a frame turned a quarter turn the world vertical is
  saved as the path's horizontal; in one turned any other way no axis holds, the path lands plain,
  and the status says so (`mirror::SAVED_PLAIN`). A centre's copies are saved
  (`PathMirror::around`) in any parent that keeps angles, turned, mirrored or scaled evenly, and
  dropped, said the same way, in one stretched or skewed. A new run inside the edited path (the node tool's pen on bare canvas, `PenEdit::minted`)
  mirrors too: across that path's own axes when it is mirrored, otherwise across the edit's own
  switch when it is on, which leaves a plain path plain. The edit's switch (`MastikApp::edit_mirror`,
  read and written through `MastikApp::mirror` / `mirror_mut`, as the drawing switch is outside an
  edit) starts off in every edit, whatever the drawing switch says, and ends with the edit. `MastikApp::mirror_frame` makes that choice for the commit,
  the snapping and the chrome. Extending an open end (pen resume, a pencil stroke carried on) does
  not mirror.
- **Pen snapping.** An anchor within `ON_AXIS_PT` of an axis lands on it unless it already sits on
  geometry (`snap_to_axis`, in `canvas::pen_point`), in a new run and in a run inside a mirrored path
  alike, so a run can start and end exactly on it and lands where the *On axis* ring shows. It is
  measured in the space the axes are straight in: a mirrored path's own, the world for the switch.
  Under a centre an anchor lands on the centre, its ring and pill reading *On centre*, or on a slice
  or mirror line, reading *On axis* (`snap_radial`).
- **On the canvas** (`mirror_chrome`). While the pen or the pencil is armed and mirroring, or the
  node tool's pen is, and the run in flight is not extending a path, each axis
  is a dashed `accent_400` line through the frame the run began in or the pointer is over, when the
  axes cross inside it; otherwise down the whole canvas past the rulers (`axis_frame`). A 16×10
  accent pill at its top end (left end for the horizontal axis) is its grab handle: a drag moves
  that axis, a right-click mid-drag puts it back where the drag began (`Grips::from`, in
  `cancel_gesture`), a double-click puts the axes back to the default. Only the primary button
  moves it, as it moves a layer (`mirror::primary_grab`); a right-button drag moves nothing, and a
  middle-button drag (or a right-button one where that pans) pans the view as it would off the
  pill. The pill claims its pointer
  (`mirror::Grips`, `MastikApp::mirror_grip`): a press or drag on it places no point, shows no
  *On axis* mark and wears the resize cursor, under the pen, the pencil and the node tool. While the pen
  draws, the mirrored run shows at 45% of the pen stroke; while the pencil draws, its trail's image
  shows as it goes, the trail's own line at 45%, joined where the commit will join it. Where the next point would land on an
  axis (`lands_on_axis`: the pen's next anchor as its press would snap it, or the pencil's pointer,
  whose end the commit pulls on) a snap ring and an *On axis* `ui::canvas_pill` show, both in
  `color::MEASURE`, the snaps' red; not while `Ctrl` holds the run's points, when no press places
  one. The pen's opening status reads
  *Mirroring across the vertical axis · start and end on the axis to close the shape* (the
  horizontal axis likewise; under both axes, *draw from one axis to the other to close the shape*;
  under a centre, *Repeating 6 copies around the centre · draw from one line to the next to close
  the shape*) instead of its usual hint.
- **A centre on the canvas** (`centre_chrome`). In place of the axes, a dashed `accent_400` slice
  line (6 on, 4 off) from the centre to the edge of the frame drawn in, or of the view, one per copy.
  Its grip, in place of the
  pills, is a 14 pt accent disc ringed and dotted in the handle white (`color::POINT`), tooltip *Drag
  to move the centre · double-click to put it back*, wearing the move cursor (`mirror::Grip::Centre`);
  it claims its pointer, moves, puts back on a right-click and resets on a double-click as a pill
  does. Under the pen (the node tool's armed pen included, whose first click there starts a new
  subpath of the edited path), a click on it (no drag) puts the next anchor exactly on the centre
  (`pen_press_exact`), the grip shows *On centre* on itself while hovered, and its double-click
  finishes the run on the centre, the first click having put the point there; its tooltip then reads *Click to put a point on the centre · drag
  to move the centre*. The run's copies show at 45% as the mirrored half does. While the node tool edits a radial
  path, its own lines run from its centre to a little past its box's farthest corner, from one of
  its mirror lines (`symmetry::reflection_axis`) or else from its first anchor off the centre, with
  no grip; a path saved with `reflect` adds a dotted mirror line (1 on, 4 off) halfway between each
  pair.
- **The switch** is the path bar's symmetry button (*The path bar*, below).

### Mirrored paths

A path drawn mirrored is saved mirrored (`NodeKind::Path::mirror`, `core-model.md`): its axes run
through the centre of its control box and are kept only while the path is symmetric about them.
Point editing keeps it symmetric. It wears the mirror switch's `flip-horizontal` glyph twice: at the
head of its size badge while it is the lone selection (`canvas::size_badge_marks`), and as its layer
row's resting badge (`BADGE_MIRROR`, tooltip *Mirrored path*), which the eye and lock cover on hover.

A path drawn around a centre is saved the same way (`PathMirror { copies, reflect }`, `reflect`
false from the switch; true only from a document or the MCP): every copy is real points, so renderers, writers (SVG, code export, Figma, Penpot, Sketch), hit-testing and bounds
see the whole outline and nothing outside sees the rule. Its centre is its anchors' mean
(`symmetry::radial_centre`), exact for any set that turns onto itself, and the rule is kept only
while the set turns onto itself by 360°/copies and, under `reflect`, is mirrored across some line
through the centre (`symmetry::reflection_axis`). It wears `RADIAL_SYMMETRY` where a mirrored path
wears `flip-horizontal` (`BADGE_RADIAL`, tooltip *Path repeated around a centre*). Point editing
keeps it so (`symmetry::radial_edit`): each orbit of anchors under the turns and reflections
(`partners_by` per map) takes the first changed anchor in path order, turned or mirrored onto the
rest; an anchor on the centre is held there, and one on a mirror line slides along it. The same
exceptions as the mirror's leave an edit as it is.

- **Every point edit that keeps the anchor count is made symmetric before it is written**
  (`edit::rewrite_points`, `symmetry::symmetric_edit`, in core so a verb, `set_point`, writes paths the same way;
  reached through `canvas::rewrite_edit` and
  `rewrite_scrub`): drag, nudge, handle drag and fields, corner radius, align, distribute and
  spacing, point-box scale and rotate, segment move and bend. In the path's own space, where an
  anchor changed its image takes its reflection; where both changed, the first in path order wins.
  Under both axes the winner decides its whole orbit at once, held to any axis it is on before its
  images across each axis and across both are taken. An anchor on an axis is held to it and slides
  along it: where the run crosses the axis its two handles are each other's image, where the run
  lies along the axis both handles stay on it.
  An edit that changed every anchor (a nudge, drag, scale or turn of the whole set) is written as
  it is, as is one that changes more than one anchor and maps every anchor and handle by one affine
  map over anchors spanning both directions (`symmetry::one_map`: a point-box side scale holds its
  edge's anchors still; a lone anchor's drag is a drag, whatever shear fits it), and so
  is one that moved each pair together into a shape symmetric about its own centre:
  the axis follows a symmetric result and drops from any other, rather than the edit being forced
  back onto the old axis.
- **Images pair one to one**: among anchors coincident at an image's place (the two ends *Split
  at point* leaves, or two partners dragged onto the axis), an anchor pairs with the one whose
  neighbours are its own neighbours' images, and where two do (the centre points of a figure eight
  drawn from the centre), with the one whose two segments, handles and all, are its own segments'
  images. Still tied, it pairs with itself where the run crosses the axis and with another anchor
  where the run lies along it, so two partners dragged onto the axis come apart again.
- **An anchor on the centre of both axes** that the run passes straight through is its own image
  under the half turn the axes make: it is held there, its two handles opposite. The same holds
  under an even count of copies about a centre.
- **The base is what the edit started from**: the committed path for a drag
  (`edited_subpaths`), last frame's preview for a scrub's increment (`preview_subpaths`).
- **Images pair by position** (`symmetry::partners`), and which way round the run passes an image is
  read from the anchors' neighbours, not their handles: a corner has none to tell by.
- **Delete** takes each point's images too (`with_mirrored_points`). **Add point** inserts the
  images too (`mirrored_inserts`), under each map that carries the path onto itself
  (`symmetry::self_maps`: an axis's reflection, or a centre's turns and reflections); on a segment that is its own image, one crossing an axis, a point
  within 0.02 of the middle goes in once, at the middle, and so does each of its images. An image
  goes on the segment its image point lies on, which tells apart the two segments a closed run of
  two anchors has between them. The point asked for is selected.
- **Other path writes are not adjusted**: cutting a segment, *Join*, *Reverse* and the rest go
  straight through `edit::rewrite_path`, and the model drops an axis they break.
- **The axes on the canvas** (`own_axes_chrome`). While the node tool edits a mirrored path, its
  own axes are dashed `accent_400` lines through its control box, `OWN_AXIS_OVERHANG` (16 screen pt)
  past each end, turned with the layer, with no grab pill: the points put them there. A new run
  inside it shows its mirrored half and the *On axis* mark as a new path's does.
- **Flatten** makes a lone mirrored or radial path plain: the same outline, its rule cleared, one
  step (`app-booleans.md`).

## The node tool (`A`)

- A tool, not a mode. Subject: the layer selection when it is a single `Path`. Ways in: `A` with one
  selected, a click with the tool armed, a double-click or `Enter` (on a primitive, through a trial
  *Outline shape*; `app-selection.md`, *Double-click*), or the context menu's *Edit points*. The
  double-click and `Enter` share `MastikApp::edit_points_of`, which refuses a locked layer.
  It has no button on the tool rail: like image editing it is entered on a subject, and the path bar
  is its chrome.
- Anchors draw as markers (square = corner, round = smooth); the selection box is hidden while they
  are up (`canvas::chrome_hidden`, also covering a pen gesture). While the edit's pen draws, the
  run it holds wears the pen's circles and every other run of the path keeps its plain markers.
- Click selects an anchor, `Shift` adds, a drag from empty canvas marquees points, live, as a box or
  a lasso (`Shift` toggles, `Alt` removes; `app-selection.md`, *The marquee and the lasso*), dragging moves all
  selected anchors. Handles drag from their dots, or are pulled out of an anchor with `Ctrl`+drag;
  `Alt` breaks the pair. `Shift` steps the handle to an eighth of a turn measured on the canvas
  (`canvas::handle_step`, the pen's `axial_corner`), its length free, and draws a dashed line
  through the anchor along it with the angle on a pill (`draw_handle_step`); the soft pull onto the
  axes and the partner handle is off meanwhile, and both keys can be held. Dragging a handle back
  onto its anchor within `PEN_PICK_PX` retracts it.
  `Delete` removes points and heals. `Enter` steps in and out; `Escape` unwinds a rung. Every grab goes
  through `canvas::node_grab`, which offers only drawn handles.
- Point editing also covers adding a point on a segment, bending a segment directly, keyboard anchor
  navigation and numeric handle fields.
- **An undo or redo that moves the document clears the point selection and any live pen run**
  (`MastikApp::document_rewound`, only when `EditorSession::undo` reports a change). `PointSet` holds
  `(subpath, anchor)` indices that stay in range but stop naming the clicked points; `PenEdit::subpaths`
  is a snapshot that `finish_pen` writes back whole.
- **The pen from inside the edit**: `P` arms `app::pen_bias` without switching tool. `canvas::pen_verb`
  picks by target — an open end of the edited path continues it, its ink inserts an anchor, bare canvas
  begins a **new subpath in the same node**; handles, middle anchors and the point box keep their
  meanings; another layer switches subject. Confined to the edited node (`canvas::pen_scope`). Escape
  disarms the bias one rung above the points.
- `Shift+D` (`canvas::reverse_subpaths`) reverses the runs the selected points are on, or every run;
  also works on a selected path outside point editing (non-zero fill makes winding matter). On a
  one-run path it swaps each stroke's start and end markers and caps in the same step
  (`Stroke::swapped_ends`) and mirrors its width profile (`WidthProfile::reversed`), so an arrow
  still points where it did and a taper stays at its end.
- **Join paths** (layer menu, `canvas::join_layers`; subject `join_layers_subject`) joins two path
  layers: exactly two `NodeKind::Path` selected, both unlocked, each with an open subpath of two or
  more anchors (a line-tool `Line` is not offered). The key layer, else the first selected, is kept
  with its paint and name; the other's subpaths move into it in world space, re-expressed in the kept
  layer's space by `edit::rewrite_path`; the nearest pair of open ends between the two (world
  distance) splice through `edit::join_ends`, the point-level *Join*'s splice; the other layer is
  deleted (with `component::relink_for_delete`). One undo step.
- **A locked path is not a subject**: `canvas::edited_path` refuses it (the tool still arms, finds
  nothing); `enter_action`'s `Path` arm refuses with a sentence; `reverse_subpaths`' fallback arm asks
  `query::is_effectively_locked` itself.
- Inspector (`inspector_points`): **Edit Path** identity card with every action dead; Transform = X/Y
  of the selected points; Appearance = opacity; Fill and Stroke still the whole path's. Align buttons
  act on points (two to align, three to distribute); spacing row via `edit::space_points` (two needed,
  first point held). Arrows nudge points.

## The path bar

A short rail floats beside the tool rail, centred on its Pen slot (`MastikApp::pen_button`, whichever
of Pen and Pencil it shows) and free to overlap the ruler (`crate::path_bar`; every bar is drawn by
`show_bar`). It shows nothing the canvas does not already offer except *Clean up*, *Offset*,
*Distort*, *Pixel-fit* on selected points, the mirror and the curvature combs' card.

- **While a path's points are edited** (`canvas::edited_path`) it holds the node tool's verbs: select
  points (`A`), the pen bias (`P`) and Mirror, the edit's own switch with the drawing bar's flyout,
  dimmed until the pen bias is picked (*Pick the pen to mirror what it draws*) and on a mirrored
  path, whose runs follow its own axes; *Make corner*, *Make smooth* and *Join*, dimmed until the
  point selection allows them; *Reverse* (`Shift+D`); *Split at point*; *Clean up* (the wand);
  *Offset*; *Distort* (`icon::DISTORT`, a box whose top edge zig-zags); *Pixel-fit* (`pixel_fit_points`: the selected points, or the whole path with none
  selected; *Pixel-fit*, below); *Curvature combs* (`icon::COMB`, an arch with three teeth whose
  tips are joined; lit while on), in a group of its own; and *Done* (`Enter`).
- **Split at point** (`canvas::split_points`, `edit::split_at_points`) cuts the edited path at its
  selected anchors: a closed run opens there and an open run becomes two subpaths of the same layer.
  The anchor stays on both new ends, which coincide until one is dragged away; the finishing end
  keeps the arriving handle and the starting end the leaving one, so the outline draws as before. Of
  the two ends, the one whose run leaves toward the pointer stays selected (the menu's open position;
  the bar has none and keeps the starting end), so the next drag pulls them apart. A mirrored path is
  split at each point's image too. A rounded corner is not split (`edit::splittable`): an open end
  cannot carry a fillet, so the outline would lose its rounding. It dims with *Select a point to
  split at* and, when no selected anchor can be cut, *A rounded corner can't be split* if one of
  them is rounded, else *An open end has nothing to split* (`canvas::split_subject`,
  `edit::split_refusal`). Its
  glyph is `icon::SPLIT_POINT`; `SCISSORS` means *Cut*. One undo step. *Delete segment* already opens
  a path at a segment, and *Delete points* heals.
- **While the pen or the pencil is armed** (`path_bar::drawing_bar`) it holds the symmetry button;
  for the pen only, the *Curvature combs* switch (`icon::COMB`, *Curvature combs (Alt+C)*), since
  the pencil's strokes are fitted on release and have no curve to comb until then; a rule; and
  *Done*, which finishes a pen run and drops to Select. The symmetry button (tooltip
  *Symmetry while drawing*, `MastikApp::symmetry_glyph`: `icon::FLIP_HORIZONTAL` for the mirrors,
  `RADIAL_SYMMETRY` under a centre; lit while drawing with symmetry or while its flyout is open)
  opens a `ui::flyout` in the `Foreground` order (`MastikApp::mirror_open`): one symmetry at a time,
  *Off*, *Vertical axis*, *Horizontal axis*, *Both axes* and *Around a centre* as bare rows, the
  current one lit (`MenuRow::selected`); under them, `ui::SECTION_LABEL_GAP` below and indented to
  the rows' labels (`ui::MENU_ROW_INSET`), a
  `ui::labelled` *Copies* field (3–12, scrubbed or stepped with the arrows) stopping
  `ui::MENU_ROW_INSET` short of the card's right edge, disabled under any other choice so the
  flyout keeps one height; a rule; and *Reset axis*, read *Reset centre* under a centre, dimmed
  until it has been dragged (*The axis is where it starts*, *The centre is where it starts*). A
  pick or a press elsewhere closes it, and so does `Escape`, a rung of the ladder; leaving the pen
  and the pencil drops it. A right-click mid-scrub of *Copies* puts the count back
  (`InFlight::mirror_copies_scrub`, in `cancel_gesture`) and is spent on that, so it leaves the
  flyout open. In `control_audit`'s list, around a centre.
- **While a warp envelope is open** the warp bar stands in its place, ahead of both, and the mirror
  flyout and the three cards close, and the combs neither draw nor show their card
  (`path_bar::warp_bar`, `tools.md` *Warp*).

- **The Clean up card** (`crate::cleanup`) hangs beside the bar, its top on the wand's, as the
  Offset and Distort cards do, and the three replace each other; opening it closes the *Clean up* and *Fill with
  content* boxes, which close it. It is a popover (`ui::menu_frame`,
  `popover_head` *Clean up* with its ×) of four `ui::labelled` rows, each a field and a word button
  of one width: *Simplify* (accuracy in px, from `SIMPLIFY_MIN_ACCURACY` to 20, *Apply*, with
  *64 points → 9* under it, which keeps the last count while a refit is in flight and says
  *Fitting…* only after `FIT_PATIENCE`), *Remove redundant points* (*9 points can go* or *Nothing to
  remove*, *Remove*), *Add points* (a bare count, 2–16, its tooltip saying it is the pieces each segment is
  cut into, *Add*) and *Smooth selected* (an amount in percent,
  *Smooth*, with *Acts on the 4 selected points* under it). A row's result shows on the canvas
  through the gesture preview while its button is hovered or focused or its field scrubbed or
  typed in, never as the pointer merely crosses the card, and the points it would take away are
  dotted in the snaps' red. Its button commits it as one step: *Simplify*, *Remove points*,
  *Add points* or *Smooth*. *Remove* dims when every point shapes the path, and *Smooth* and its
  amount field with *Select points to smooth them*. It opens with *Apply* focused, so the wand and then `Enter`
  simplifies in one go. It stays open while points are picked for *Smooth*; the wand, its ×,
  `Escape` (a rung, under the Offset card's) and the end of the edit close it. A right-click mid-scrub
  puts the number back (`InFlight::cleanup_scrub`), as every card's does; the Offset card's
  distance too (`offset_scrub`). Its numbers are kept while it is closed (`cleanup_numbers`).
  - *Remove redundant points* (`edit::redundant_points`) takes out an anchor twinned on the one
    before it, one in the middle of a straight run, and one splitting what is a single cubic in
    two, its handles in line and the curves either side that cubic's halves to within 0.001 units;
    never a rounded corner, an anchor beside one, or an open end. *Add points*
    (`edit::split_segments`) cuts each segment into pieces of equal length, exactly, so the outline
    draws as before, a rounded corner's legs too; the two undo each other away from rounded
    corners. A point judged redundant within the tolerance may still turn a hair, which would end a
    fillet's leg there (*Path corner radii*), so the removal keeps a rounded corner's neighbours.
    *Smooth selected* (`edit::smooth_points`) moves each selected anchor's handles that far toward
    fresh smooth ones, along the line between its neighbours, a third of the shorter leg long.
- **The Distort card** (`crate::distort`, `mastik_core::distort`) is its own card rather than
  Clean up rows, since Clean up makes a path tidier and these make it rougher. Built as Clean up's
  and hung the same way: `popover_head` *Distort*; *Roughen* (Size, Detail %), *Zig-zag* (Size,
  Ridges) and *Pucker / Bloat* (Amount −100 to +100 % on a signed metered field), each with
  *Apply*; a rule; *New points* (*Corner* · *Smooth*); and a caption, *Acts on the whole path.
  Select points to distort only between them* or *Acts between the 4 selected points*. Size is a
  bare number under `icon::AMPLITUDE`, Detail wears `icon::POINTS_ALONG` and Ridges `icon::RIDGES`;
  each tooltip leads with the field's name (*Size: …*). A row
  previews as Clean up's do, the points it would add drawn as hollow dots in the selection blue
  (`distort_adding`). Each *Apply* is one undo step: *Roughen*, *Zig-zag*, or *Pucker* below zero
  and *Bloat* otherwise. Its numbers are kept while it is closed (`distort_numbers`), a
  right-click puts a scrub back (`InFlight::distort_scrub`), and `Escape` closes it (a rung under
  Clean up's). It runs on the UI thread: nothing in it refits.
  - The filters move the editor's anchors in world space, so sizes are world units, and answer
    ordinary anchors, so nothing stays live. With anchors selected only segments with both ends
    selected change; with none, every segment. An *Apply* that added points drops the point
    selection, since the anchors renumber; one that added none keeps it. *Roughen* adds points evenly by arc length
    (`ROUGHEN_DENSITY` per unit at full detail, at most `MAX_ADDED_PER_SEGMENT` a segment), then
    moves each of them and each anchor in scope up to the size, evenly over a disc, from
    `content_fill`'s splitmix stream seeded by the card's seed: the preview shows the seed *Apply*
    bakes, and each *Apply* moves to the next, so pressing it again roughens differently.
    *Zig-zag* adds `2·ridges − 1` points a segment, alternately half the size either side along the
    normal, the anchors fixed. *Pucker / Bloat* moves both control points of each segment by
    ⁴⁄₃ · amount · (the segment's middle − the centre of the drawing's anchors), so −100 % brings
    the middle to the centre; the anchors stay and none is added.
  - *Smooth* gives each anchor between two changed segments a Catmull-Rom tangent, (next −
    previous) / 6, and one at the edge of the scope a handle a sixth of the way toward its changed
    neighbour; *Corner* leaves them corners and those segments straight. Either way such an anchor loses its
    corner radius.
- **Simplify** (`build::simplify_outline_within`) flattens the drawn outline and refits it
  with `fit`'s cubics, within the card's accuracy (`SIMPLIFY_ACCURACY`, 0.5 px in the layer's
  units, at first), as *Offset path*'s refit does. Turns sharper than `SIMPLIFY_CORNER_DEG` (15°), read over a few accuracies rather than
  between neighbouring points, stay corners, so a drawn polyline loses its jitter and a real corner
  survives; a run its chord already passes within the accuracy of becomes a line. kurbo's simplifier,
  which an earlier version used, wants a smooth source: on a drawn polyline it looped and strayed tens
  of units. A refit with no fewer segments commits nothing. `mastik-core`'s
  `tests/all/simplify_suite.rs` holds it to that over drawn polylines and the catalogue's curves.
- **Offset** (`build::offset_outline`) is the shape grown by the distance, or shrunk for a negative
  one: everything within the distance of the outline, with corners mitred and the mitre clipped
  square at `OFFSET_MITER_LIMIT` (4) times the distance from the corner (SVG 2's `miter-clip`), so a
  sharp tip keeps more of itself than a bevel would leave. It is polygon arithmetic, not curve
  booleans: the outline is flattened (`polyline`, chords within `OFFSET_FLATTEN` or an eighth of the
  distance if less, no vertex turning more than `OFFSET_MAX_TURN_DEG` except on a curve tighter than
  the distance, whose inner side the offset swallows), read with the node's fill rule, offset by
  i_overlay with round joins, which are true to the curves however coarsely they are cut, and then
  each real corner's clipped mitre is added as a wedge outside the shape, or cut from inside it on a
  shrink. The offset runs in steps (`offset_stages`: a first of `OFFSET_STAGE` or an eighth of the
  distance, each after it as long as all before): growing by two distances is growing by one and then
  the other, and the short first step swallows the dense detail that, offset in one long step, has
  every vertex's join overlap thousands of others. The result is
  refitted with curves (`fit::fit_closed`, Schneider's algorithm: corners where the polygon turns by
  more than `OFFSET_REFIT_CORNER_DEG`, every point within `OFFSET_REFIT_ACCURACY`, or a quarter of
  the distance or a two-hundredth of the contour if less, a fitted cubic that lies along its chord
  written as a line). A grow keeps every contour, its smallest dot included, and drops only a hole it
  nearly closed; a shrink drops the crumbs it erodes to, under a hundredth of the shape's size
  squared. flo_curves, which an earlier version used, drops or inverts operands that share an edge,
  and an offset built from band pieces is all shared edges. An open subpath grows into a
  round-capped stroke around it, a dot into a disc, and has no inside to shrink.
  `mastik-core`'s `tests/all/offset_suite.rs` checks the shapes of `tests/all/common` at sixteen
  distances, and even-odd and crossing shapes, tiny shapes and distances, open paths and dots, against an
  independent point-by-point oracle (the shape and its mitred stroke) whose blind band narrows with
  the distance, and for specks, stray edges and runaway segment counts; the areas of a square and a
  circle at every distance hold the distance and the mitres exactly. A shape that misbehaves
  belongs in that catalogue. The bar's *Offset* opens a card with one scrubbable distance field through the
  edit valve; every distance is measured from the outline the card opened on, and zero writes the
  stored path back, radii included. Every distance asks for the mirror the card opened with
  (`OffsetCard::mirror`), so going back to zero restores an axis a lopsided offset dropped. A primary press outside the card, `Escape`, or the edit ending closes it;
  a right-click does not, since mid-scrub it is the scrub's cancel.
- Both write a new path with no corner radii, the radii baked into the curves, and clear the point
  selection, whose anchors are gone.
- Both run on a worker thread (`crate::job::Job`), so the frame loop never waits on the arithmetic.
  Each card keeps one in flight; the preview shows the newest that has landed, and a scrub that
  moved on asks again when it does. Only the commit waits, for the number the field shows. The
  Clean up card reads its path again whenever the stored path changes (`CleanupCard::basis`), its
  own commits included, dropping the refits of the old one; leaving the document closes it.
- The Offset card writes only over the path it opened on or last committed (`OffsetCard::owns`):
  an undo, a redo, a clean-up or any other edit of the path closes it, committing nothing.
  Closed by a press elsewhere while its field still holds a typed distance, it commits that
  distance, as any field does on losing focus; Escape closes it committing nothing.

### Curvature combs

Teeth on the normals of the path whose points are edited or that the pen draws, each as long as
the curvature there, so a smooth point whose curvature jumps shows (`crate::combs`). Canvas chrome
only: nothing reaches the document and nothing is an undo step.

- **The switch** is `ViewSwitch::Combs` (*Curvature combs*, `Alt+C`), the path bar's button and the
  pen's drawing bar's (tooltip *Curvature combs (Alt+C)*), the palette and the cheatsheet, beside *Lasso select*; on
  no menu. It is a preference (`prefs::CombPrefs`, with the mode and the teeth), not a View mode:
  it is a way of working a person keeps. The status line says *Curvature combs on · Alt+C* or
  *… off*.
- **Drawn** on the path whose points are edited, or, while a pen run is in hand, on the whole path
  the run will make (`comb_subpaths`): the mirror's half too and, when the pen adds to an existing
  path, that path with the run spliced in as `finish_pen` splices it. Never while a warp envelope
  is open; always under the points and handles. Each segment has teeth at `t = i/n`, `n` the
  card's *Teeth* (`TEETH_MIN`–`TEETH_MAX`, 8–64, `TEETH_DEFAULT` 24). A tooth points away from the
  centre of curvature, so the teeth swap sides at an inflection, and is |κ| × the scale long; a
  kink's is clipped at `CLIP` (2) times the longest tooth that is not a kink, as drawn. Teeth are
  `color::SELECT_DIM`; their tips are joined per segment by a 1 pt `SELECT` line. Where the curvature is undefined (an end whose handle is retracted, an
  exact cusp) the tooth is left out and the tip line breaks. A segment small on screen draws at
  most one tooth every `TOOTH_PX` (3 pt) across its box, its ends and kinks always, so a
  zoomed-out path of thousands of segments stays cheap.
- **Scale.** *Fitted* makes the longest tooth that is not a kink `FIT_SHARE` (10 %) of the path's
  size (the diagonal of the box round its anchors and handles), so the comb belongs to the path and
  zooms with it, but never longer than `FIT_PT` (60 pt) on screen, so a path zoomed to fill the
  window does not wear teeth as long as itself. *Fixed* holds a world-space scale times the card's
  *Scale* percentage, so teeth grow with the zoom and two curves are drawn against one scale. The base is the fitted scale when Fixed is
  chosen, or on the first frame a session that starts in Fixed edits a path with combs on
  (`settle_comb_base`); base and percentage are per session, the mode a preference.
- **Joins** are judged at every anchor that is not a corner and has a segment on both sides
  (`judge`):
  - A tangent turning by more than `BROKEN_DEG` (10°) is a pair broken on purpose and is not
    judged: an `Alt`-broken pair is a corner in all but its handles. Between `SMOOTH_DEG` (0.5°)
    and that it is red *Not quite smooth*.
  - Otherwise the curvature at the end of the incoming segment and the start of the outgoing one
    are compared. A side whose |κ| × the path's size (the diagonal of its anchors' and handles'
    box) is under `STRAIGHT` (0.05) is near-straight: two such sides are fine. Opposite signs with
    both sides past that floor are red *Curvature flips*. Else the jump, (|κout| − |κin|) over the
    larger, is amber (`color::warn`) past 15 % and red (`color::danger`) past 50 %, its pill
    *Curvature +35%*, positive where curvature grows along the path.
  - A flagged join colours the teeth and tip line within a quarter of each adjacent segment and
    rings the point (`RING_PT` 9, 1.5 pt), clear of the point's marker and a snap ring. Its pill
    shows under the ring only while that point is selected: a traced path can have dozens of joins.
    A pen run has no selected points, so its joins wear the ring and no pill.
- **A kink** is an interior tooth whose |κ| × its segment's control-polygon length exceeds `KINK`
  (25), where the curve all but folds. It is drawn red and kept out of Fitted's fit. It is
  measured against the segment, not the path: a tight
  round corner on a big path is drawn on purpose.
- **The Combs card** (`comb_card_ui`, 176 wide, the Offset card's width) is a `ui::menu_frame`
  with `popover_head` *Combs* and its ×, beside the bar with its top on the comb button: *Fitted* ·
  *Fixed* (`ui::segmented`), *Scale* % (disabled in Fitted, *Fitted sizes the teeth to the path*),
  *Teeth*, a readout and *Next*. The readout is a `ui::note_line`: `icon::WARNING` in
  warn ink and *N rough joins*, or `icon::CHECK_CIRCLE` in faint ink and *Every join is smooth*,
  one line either way so the card keeps its height. It shows beside the pen's drawing bar too;
  there *Next* is disabled while a run is in hand (*Finish the path to pick its rough joins*), since
  a run has no points to pick. *Next* (disabled with none) selects the next flagged join after
  the last selected point in path order, wrapping, and pans it into view (`reveal`). *Teeth* is
  saved once the field lets go, since a save rewrites the whole preferences file.
- **The card and the other cards.** Turning combs on shows the card and closes the Offset, Clean up
  and Distort cards and the mirror's flyout, which hang in the same place; opening one of those hides the Combs card and
  the combs stay drawn. Its × or `Escape` (a rung under the Distort card's) hides the card and
  leaves combs on; the bar's button turns them off, and turning them on again brings the card
  back.

## Path corner radii

`NodeKind::Path` carries a radius per anchor, resolved by `geometry::local_path` like a `Rect`'s four —
never baked, except by *Simplify* and *Offset*, which replace the anchors; *Roughen* and *Zig-zag* drop it from the anchors they touch. The Appearance field writes the selected corner points, or every corner when the path is
selected without the node tool. Every corner rounds; a radius on a smooth anchor draws nothing.
Each fillet is clamped to half of each leg (`geometry::round_corners`). A leg is the one line or
curve beside the corner, whole however many points were added along it: *Add point* and *Add
points* change no fillet, the trim cutting past the new anchor when the fillet reaches beyond it.
A smooth join into a different segment ends the leg, so an over-large radius never eats round a
drawn curve into the far side of the shape. A curve that comes back to its own corner is both
legs, and the fillet takes at most a quarter of it at each end.

## Pixel-fit

A command, not a mode (`mastik_core::pixel_fit`, its status line in the app's `pixel_fit`): it
moves a layer's edges onto the pixel grid once, so a 16–24px icon renders crisp at 1×. The grid is
world units: `pixel_fit::fit` is `fit_on` with the identity, and `fit_on` fits onto the grid a
scale and a translation map whole units of. An icon export fits a copy onto each size's pixels
through `fit_copy_on`, which fits locked layers too: a lock keeps the person's edits off a layer,
and the copy is no one's edit (`export.md`, *Icon files*). Its doors are the layer menu's Structure row (`MastikApp::pixel_fit`, over the
selection; `context-menus.md` §4), the palette, the path bar's button (`pixel_fit_points`, above)
and the `pixel_fit` verb; no chord. Its glyph is `icon::PIXEL_FIT`, an arrow
pushing a square's corner, not `GRID_FOUR`, which is the View menu's grid.

- **Anchors** (`fit_anchors`): a corner moves to the nearest grid line on both axes; a smooth anchor
  moves only across a level or upright tangent, and one with a diagonal tangent stays. Handles ride
  along, so curves keep their shape. A subpath fitting would collapse (a closed one losing its area,
  an open one shrinking to a point) is left as it was.
- **A mirrored path** keeps its axis: fitting the whole path first moves the axis to the nearest
  half unit, then fits the anchors and mirrors each pair from its first anchor, so images land on
  whole units too and a second fit moves nothing. An anchor on an odd-width axis stays on the half
  unit. Fitting selected points mirrors them about the axis where it is. A radial path keeps its
  centre, which a grid does not move; the first anchor of each orbit that may move is fitted and
  turned onto the rest, which land off the grid, and the same anchor decides on every press. A
  leader on a slanted mirror line slides from its grid point back onto the line, where a second
  press could snap it elsewhere: an orbit a second fit would move again is left as it was, so a
  second fit moves nothing. Points are counted from what is written.
- **Box shapes** (rectangle, ellipse, polygon, star, spiral) keep their kind: their world box is
  rounded (`fit_rect`), a tie growing outward, and no side with any length ends shorter than one
  unit: a sub-unit side takes the unit its middle is in. A line or an arc snaps both ends; one
  that would collapse to a point keeps a unit's length along its longer side.
- **The grid** is whole units for every layer, so a box's X, Y, W and H all land on integers. A stroke
  one unit wide and centred then straddles two pixel rows; aligned inside or outside it is crisp.
  No half-unit grid centres such a stroke on a pixel, since that would leave X and Y on halves. An
  anchor's tie goes down, so a whole shape moves as one and keeps its size.
- **What it walks**: groups, frames and booleans are walked into (a frame's own box is not moved);
  hidden layers are passed over. Text, and any layer not square to the page (turned other than by a
  quarter turn, or sheared, `square_to_the_page`), is skipped and counted, since no move of its points
  lines it up with the pixels. A locked layer, one inside a selected group included, is skipped and
  counted (`query::is_effectively_locked`), as *Fill with content* and *Clean up* skip it. A slice,
  which draws nothing, is left alone uncounted. A layer an auto layout places
  (`build::is_flex_item`) is skipped and counted, *N layers placed by a layout*: the commit door
  drops its move, so a fit would only grow it, press after press.
- One undo step, *Pixel-fit*. The status line (the app's `pixel_fit::message`) says what moved and
  what was skipped: *Moved 7 points onto the pixel grid; skipped 1 text layer and 1 rotated layer*,
  *Already on the pixel grid*, *Pixel-fit skipped 2 text layers*, *…skipped 1 text layer, 2 rotated
  layers and 1 locked layer*.

## Traps

- Comparing raw paths in `rewrite_path` makes a bare click into the radius field commit and grow the
  outline by a zero-length segment.
- `PointSet` index truncation is no guard against an undo: the stale indices stay valid.
- A verb with a second door (`reverse_subpaths`' fallback) owes the lock check on that door too.
- A mirrored path's image is told which way round by its neighbours, never its handles: a handle
  pulled out of a corner would land on the wrong side
  (`a_handle_pulled_from_a_corner_mirrors_onto_the_right_side`).
- `GeometryPatch::Path`'s inverse must carry `Some(old)` for the mirror, not `None`: `None` would
  keep only what holds after the edit, and undo would leave a dropped axis dropped
  (`a_lopsided_edit_drops_the_axis_and_undo_restores_it`).
- `comb_scale` falls back to the fitted scale while Fixed has no base, which makes
  `settle_comb_base` look removable; without it a session that starts in Fixed refits at every zoom
  and Fixed means nothing. No test pins it.
