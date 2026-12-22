# App data flow: the one-way valve (§9.3)

How an interaction becomes a document edit: gestures preview, one commit makes one undo step, and the panels read the in-progress value back through the preview. The rules below are the contract.

## 9.3 Data flow

```
input event (winit/egui)
  -> tool updates PREVIEW state (no Document change)          # during gesture
  -> renderer draws Document + RenderOverrides(preview)
  -> on gesture end: tool builds ONE Transaction (ids minted via session IdSource)
  -> op queue -> Document::apply -> ApplyOutcome{inverse, dirty}
  -> History.push(inverse + step note); Resolved.update(dirty)
  -> next frame renders committed state, preview cleared
```

### One gesture, one undo step

- One gesture = one transaction = one undo step (invariant 5). A drag never floods history.
- **Commit loops are not allowed.** A command that touches several things builds one transaction against a document advanced as each part is built (`app::ungroup_selection`, `app::drop_images_at`), because both read structure back from the tree. `commit_run` cannot fix this: a run merges only if every operation `overwrites()`, which is `None` for `Reparent`, `DeleteNode`, `CreateNode` (§5.8). Folding belongs in the builder.
- **An interaction that changed nothing is no undo step.** `commit_inner` drops an empty transaction and a no-op one (`Transaction::changes_nothing`, §5.7), asked once here rather than at the many doors. A no-op commit still clears the gesture preview (it ends a gesture).
- **Three things a per-operation guard cannot see**, each guarded where it happens:
  - *A press and release with no travel* (`canvas::gesture_travelled`, measured in world space from a stored `grab_world`; gates the commit, never the preview). Stored by `Drag::PointBox`'s `grab` and `CropPan`/`CropResize`'s `grab_world`. The crop drag genuinely sets `fit = Crop`, so `changes_nothing` is right to pass it.
  - *A transaction never built*: a zero nudge on the multi Transform card would cost a whole `edit::resize_selection` recursion; `build::local_for_world` may not return bit-identical for a zero move.
  - *A composition that returns to the start*: `layers::plan_layer_move` compares simulated child lists after the loop and clears the ops only when nothing was reparented.
- **Every commit door names its step** as the menus and palette name the command: `EditorSession::name_step(label, glyph)` names the step the next commit makes, and that commit takes the name even if it changes nothing. `forget_step_name` drops an untaken name at the start of every frame, so one door's name never lands on another's step; an inspector field, which names on idle frames too, also forgets its name after its valve. An unnamed step reads *Edit*. `MastikApp::dispatch` names from `menu::Item::step_name(action)` (the row's label and glyph, plus *Nudge*, *Resize* and *Opacity* for chords with no row), `perform_menu_item` from the row's spec, and the canvas gestures, inspector fields (by field; a few cards by card), layers rows, pages, guides, kits, eyedropper and path bar each name their own. A forwarding door keeps the more particular name a menu row gave (`has_step_name`, `MastikApp::name_step_as`). `commit_aside(tx, label, glyph)` commits under its own name and puts back a waiting one, for a door that first finishes a live text session. `name_mcp_step(client, tool, glyph)` is the MCP door's (§8.3), not yet wired.
- **The note's subjects are the transaction as the door asked it**, read before `commit_inner` hands it to `build::settle_edit`, whose passes add what the edit owes, so a step names what the user touched and not the copies that followed. When the commit made a new step, the subject's name and page are read again after the apply: a created layer is named, a renamed one reads by its new name, a deleted one keeps the name read before.
- **Zero-travel releases are answered by four routes:** `Move` has its own epsilon, `Skew` is caught by emptiness (`edit::side_shear` returns `None` for zero), `Rotate` at its producer (`edit::rotate_node`), and `Resize`, `LineEnd`, `RailOffset` by `changes_nothing`. `canvas::drag::zero_travel_release_tests::no_committing_drag_arm_spends_an_undo_step_on_a_zero_travel_release` asserts the outcome over a hand-written table (seven rows including `Drag::Spacing`); a new committing arm must add a row, and nothing forces it.

### Preview

- The preview costs O(nodes the gesture touches): `set_preview` projects the pending transaction into `RenderOverrides` rather than cloning and re-resolving. Exceptions: while a main component's layer is edited, propagation (§5.3d) runs and clones one node per read (`Document::peek`); it also runs `keep_insets` and `keep_flex_sizes` first, and `keep_insets` clones the document where the edit places a pinned layer. An edit to no main pays one scan of links (`propagate::touches_copied`).
- The preview composes over a live text session's transaction (session ops first, gesture's after; `RenderOverrides::absorb` is last-one-wins per field).
- **A text session's preview is its own transaction** (`EditorSession::session_preview`, set by `set_session_preview`) and outlives other gestures' previews. Both places that drop previews (a commit, a right-click cancel) go through `EditorSession::clear_gesture_preview`, the single spelling of that exemption. The gesture's half is `preview_holds_gesture`; `has_gesture_preview` reads that. All four combinations are reachable. Code that wants to ignore a preview reads past it (`committed_node`).
- The session preview is built like a gesture's, plus the already-shaped layout: `RenderOverrides::from_transaction_shaped` takes an optional `(NodeId, TextLayout)` (`from_transaction` passes `None`), because `set_kind`'s "re-shape only on change" guard cannot fire for a live session (it compares against the last commit). The layout is keyed to a `NodeId`, derived from the same `parts()` as the transaction.
- **Preview-agrees-with-commit covers the render layer only.** `RenderOverrides::from_transaction` makes a rendered preview structurally match its transaction (differential test, §6.2). Egui-painted overlays that claim to show where an edit lands must derive geometry from the same function the transaction does; nothing checks this.
- Panels read through `EditorSession::display_node`, not the `Document`, so accumulating controls show the in-progress value. Its `kind()` is override, then used, then document; every `preview_*` helper falls back to used geometry the same way. So a control computing an edit from it computes from where layout put the node: `build::keep_insets` turns the placement written for a pinned layer into insets; `build::keep_flex_sizes` turns a resize of an in-flow flex item into `flex-grow`/`flex-shrink` 0 and `flex-basis` `auto` (or `align-self: start`/`end` for one drawn stretched) and keeps the item's stored translation under a `SetTransform` written in-flow; any resize of a `%` or `fit-content` dimension becomes px on the changed axis. A text's sizing mode is read from the node at drawn extents (`edit::gesture_text_sizing`). The preview carries the same holds (`build::flex_holds`). `committed_node` has no used kind (it reports what a commit overwrites). `DisplayNode::display` and `item` have overrides behind them.
- **A field reading through the preview cannot tell "edited" from "moved this frame".** On the release frame the field shows its own preview's value, so a field that builds its edit only when the number changed that frame emits an empty transaction. Layout-card number fields use `layout::edited`, which latches "moved since engaged" through the engagement's last frame; the Transform card's W/H do too (every sizing mode). Do not compare the number to the one drawn: a clamped read-back (a label's widest word) would empty a typed edit.
- **Multi-selection Transform fields carry their own drag total:** `MastikApp::multi_transform_drag: Option<(MultiField, f64)>`; every frame (release included) builds from the same committed base. The single-layer path reads back through the render override. Rotation uses a gesture latch (`inspector::AngleScrub`) because a mirrored layer relabels the reading by 180° mid-drag. `multi_valve` differs from `edit_valve` only in clearing that total.
- **`MastikApp::shown_guide` is the same valve for guides** (a guide has no scene fragment for `RenderOverrides`). It reads the committed guide with the canvas drag (`Drag::Guide`) or inspector scrub (`MastikApp::guide_previews`, a `Vec`, one entry per guide named) applied. All drawing and hit-testing of guides goes through it. An Alt-copy drag does not apply its override (the original stays). Every previewing path owes a fork into `preview_guide` beside `set_preview` (`edit_valve`, `preview_slot`); a `SetGuideColor` handed to `RenderOverrides` alone is a no-op.
- A layer's X/Y, rotation and skew are read and written **in its reference**, the frame or laid-out group round it, or the page (`edit::reference_of`, §5.7a). X/Y are the left and top of the upright box round the layer's own box there, not the transform translation (a `Boolean`, pen `Path` or `Group` has a box its origin does not describe); the edit is `translate(typed − shown) · placed`.
  - `EditorSession::placed_in_reference` reads through the preview on both sides, so a layer's numbers hold still while its frame is dragged.
  - `EditorSession::world_of_placed` turns the asked placement back into a world transform for `build::place_at_world`. At a playhead that moves the layer it lays the change on the committed layer, which the commit door's rewrite reads every transform edit against.
- **A frame-scoped guide's position field shows its offset from the frame**, as a layer's X does (a guide in a rotated frame has no world coordinate: `rulers::guide_world_coord` is `None`; the ruler chip quotes the same number). Guides scope to frames only, so one over a group with a layout counts from the frame round it. `inspector::guide_position_fields` has the argument. That field carries its own absolute drag total (`app::InFlight::guide_position_drag: Option<(GuideAxis, f64)>`, keyed by axis): a drag sets every guide on that axis to the number shown, ending any disagreement (unlike `multi_number`, which nudges a layer's X relatively and keeps saying `Mixed`).

### Text editing

- Placing a text node commits `CreateNode` immediately as its own undo step; each editing session (click in, type, Escape/click out) is preview state driven by `core::text::TextEdit` and commits exactly one `SetText` transaction. Undo restores pre-session content (a fresh empty node is removed instead).
- "Changed nothing" is measured against the document as it last stood: `TextSession::original` is re-based onto the **document** (not the editor, which is a commit ahead) by `restyle_session` (via `canvas::text_session_restyled`, `…_after`, `restyle_session_with`) after the Type panel commits attributes mid-session.
- **Every exit from the editor commits the session first** (a live editor holds content nothing else does; `finish_text_edit` is the sole committer). `go_to_dashboard`, `choose_tool`, the top bar's Undo/Redo/Save and the head of each kit verb that commits or saves (`accept_kit_updates`, `make_local_now`, `make_kit`, `stop_sharing_kit`, `open_publish`, `publish_now`) call `MastikApp::finish_text_first`, and so does an MCP tool that may write to the tab in front (`Documents::before_write`). Leaving a tab goes through `park_active`, which finishes it before saving; closing one, through `close_tab` and `discard_tab`. Opening a document (`open_path`, `begin_open`, `recover`) never replaces the one in front: it parks it. Seam is `dispatch`, not the keymap: finishing first is a fact about the action.

### Selection

- Selection, hover and marquee are app state derived via queries, never document state. `Selection` carries `ids: Vec<NodeId>` and `guides: Vec<GuideId>` (mutually exclusive: node mutators clear guides, `set_guide`/`toggle_guide` clear nodes), plus `key: Option<NodeId>` (a designation within the layer half). Reads: `guides()`, `has_guide(id)`, `toggle_guide(id)`, `clear_guides()` (leaves layers and key), `set_guide`.
- **Two emptiness questions:** `is_empty`/`len`/`single` answer about layers (a guide selection reads empty; use for node work); `Selection::nothing()` means no layers and no guides (use when asking if the inspector has a subject).

### The edit valve

- Inspector edits preview while a control is engaged and commit when it stops. Keyboard nudges are instant single-op transactions.
- **"Ends" is a transition.** The valve asks whether the control is *engaged* (`ui::engaged`: dragged, or holding `Memory`'s focus), previews while it is, and commits on the frame that stops being true. Not `Response::has_focus`, which is false while the window is unfocused: switching windows mid-typing would commit the half-typed number (`valve_condition_gate` refuses the old expression in either polarity, `dragged() || has_focus()` and `!dragged() && !has_focus()`). Every commit gate reads `!ui::engaged(..)`, not only the valves.
- **Only a moved edit previews or commits.** The latch also records whether the user *moved* the value since it engaged (`ui::moved_by_hand`: a drag that moved the number, or an editing keystroke while focused, even one landing on the number already there). Every number primitive marks a drag that left its number where it was (`ui::drag_moved_nothing`), and a typed-into `↑`/`↓` it consumed before the valve could see the key (`ui::arrow_stepped`). A focus, a click in and out, a `Tab` through, or a press held still past egui's click window moves nothing, so a field may hand the valve a lossy transaction every frame (seeded from one member of a mixed set, a rounded reading, a framed angle) and a bare focus writes nothing. A control whose press is already a value (the picker's planes and strips, the axis slider) counts the press as moved (`ui::valve_pressed`, `MastikApp::valve_slot_pressed`). Callers therefore call the valve every frame and never gate it on `r != seed`, which strands the preview when the number comes back to its seed. Both halves matter (a bare `Sense::click_and_drag` region never reports focus; a field being typed in is never dragged). Never commit on `drag_stopped() || lost_focus() || changed()`: a `DragValue` reports `changed()` per keystroke and `lost_focus()` on two consecutive frames.
- **`Escape` never commits** (egui hands a typed number back rather than reverting). Escape in a focused field also reaches `MastikApp::escape` and `cancel_gesture` on the same frame.
- **A cancelled frame spends the transition:** read and write the latch before the cancel bail, or the next frame commits what the cancel threw away. Both the picker's `pointer_slot` and the valve bow out after a right-click cancel (§9.4).
- **Three valves, one latch:** `edit_valve`, `inspector::multi_valve`, `typography::char_valve` all read `ui::valve` (`ui::valve_latch`, told whether it is engaged and moved, for a control that says when it is held), and all carry the `Escape` refusal and the cancel-bail ordering. A door that closes a held field from outside reads `ui::valve_held` and drops the latch with `ui::forget_valve` (the path bar's Offset card), never the key itself. All three commit through `commit_edit`, so a valved edit meets the same refusals as a click. The "changed on a never-engaged control" third arm is deleted (egui's per-frame clamp of an out-of-range stored value triggered it; both `DragValue` helpers opt out of that clamp).
- **The falling edge arrives one frame before the number does:** a valve committing from the falling edge must be handed the typed value by the field, not read it from the response.
- **Picker pointer targets** (`picker::pointer_slot`): a click on the saturation plane sets neither `dragged` nor `changed`, so it commits directly; a press previews through `preview_slot` before it travels. The press arm claims the frame only if `preview_slot` returned a non-empty transaction.
- **`edit_valve` reports whether it committed; no caller predicts it.** `paint::door::valve_slot` retargeting a Group Colors row must use the return. The `bool` is `EditorSession::commit`'s "the commit took", true even if `changes_nothing` dropped the transaction.
- **Text fields:** a `TextEdit` ends on focus loss but commits only if the key was not `Escape`. `ui::defocus_commits(resp)` (`lost_focus() && !key_pressed(Escape)`) is the one spelling, used by the colour text fields (`colour_text_field`, `paint_hex_field`, `char_hex`), the layer-name field, stroke-dash list, Export prefix/suffix; the clear of the buffer must run on every way out. Grid-card CSS fields (`layout::grid::css_field`) compare text with the seeded text, not what is shown (a `Mixed` field shows nothing).
- **A field not drawn on the frame it loses focus commits nothing**; the inspector hold cures this for every field. **A card keeping one write per frame drops the earlier row's write** when a click on another control in the same card shares the frame: the Component card commits each row's write in turn (`own_rows`; a text row's reset wins over its typed field); the Variants and Properties cards defer writes and build them once the card is drawn (`MastikApp::run_edits`), naming a property by item id (a set's property/value, which has none, by name followed through the frame's renames).
- **Type panel axes:** the variable-axis field is valved like `axis_slider`; both read `axis_coords_after` (including `clear_at_default`).
- **The `lost_focus` gate:** `app/commit.rs · valve_condition_gate::nothing_commits_on_the_expression_d316_removed` reads every `.rs` under `crates/`, blanks `//` comments, and fails on any `lost_focus()` with `changed()` within 160 characters. Exempt with a `valve-gate-not-a-commit` marker in a comment beside the line (not a path list), placed last in its comment block. It does not cover a bare `lost_focus()` commit (e.g. the picker's `colour_text_field`); an `Escape` gate would need ~8 markers across 6 files and is not built.

### Colour picker

It keeps no colour of its own: it reads its target brush through `display_node` each frame and writes each edit to the slot. A layer's gradient is edited as drawn: `MastikApp::slot_brush` maps a Fill or Stroke brush onto the box layout gives the layer (`paint_box_map`, §6.2) and `slot_transaction` maps it back (`stored_on_box`, which keeps the held transform exactly when the edit left it alone, so a colour edit leaves no rounding in it). It keeps only intent the document cannot hold: selected gradient stop, the hue behind a grey, a half-typed colour. Its window opens every time beside the inspector, `app::POPOVER_GAP` from the cards (or from an open popover, `picker_lane_right`) as a popover is, level with the field it edits (`Picker::spawn`; `placed` forces `current_pos` on the first frame; `default_size` height zero so the first-frame estimate is not clamped). A picker requested by a header `+` has no row yet: parked in `MastikApp::pending_picker` and claimed by the created row next frame. Retargeting keeps its position.

**The faces.** The head is a `ui::segmented_tipped` strip of one glyph cell per paint kind
(`PaintKind::PICKED`: Solid, Linear, Radial, Angular, Mesh, Pattern, each its `PaintKind::glyph`,
tooltips *Solid colour*, *Linear gradient*, … *Pattern*), then the *Variables* button
(`icon::DATABASE`, On while its face shows, only where the slot binds; *Back to the paint* hovered
while On) and the close button. Where the slot takes only a colour every cell but Solid is disabled,
saying *This colour can't be a gradient or a pattern*. No cell is lit over a binding. A cell converts
the paint (`paint::convert`: stops kept and geometry reframed on the box between gradients; a mesh is
`paint::mesh_from`, a 2 × 2 of what the paint draws at the box's four corners, a radial read by true
distance across its ellipse (`drawn_offset`), a solid's one colour, the mixing a gradient's own). Pattern instead starts on the last source the
picker tiled in this document (`EditorSession::last_pattern_source`) while something still tiles it
and it may be tiled here, else on a source the document tiles, or, with none, shows the Pattern face waiting for a source, its dropdown closed
(`Picker::pattern_wait`) with the paint untouched; any other cell ends the wait. Noise is no face: it is an effect (effects.md,
§5.3a), whose two colours are ordinary slots (`PaintSlot::Effect`).
Each gradient face opens with its geometry row:

| Kind | Row |
| --- | --- |
| Linear | angle field, *Flip 180°*, *Reverse the stops*, ends button |
| Radial | CX and CY fields, ends button |
| Angular (`PaintKind::Sweep`) | start-angle field, *Reverse the stops*, ends button |
| Mesh | *Columns* and *Rows* fields (`icon::COLUMNS`, `icon::ROWS`, 0–10, in the Repeat card's order), counting the lines inside the edges, so a plain mesh reads 0; ends button |

The ends button (`picker::ends_button`, `icon::SLIDERS_HORIZONTAL`, *Ends and mixing*) closes every
row, taking its width from the angle or centre fields, so the face keeps its height. It is On while
its menu is open and Set while the gradient repeats, reflects or mixes in Oklab. The menu has the
eyebrow *Beyond the ends* over three ticked rows, *Pad*, *Repeat*, *Reflect*, then a separator and
the check *Smooth (Oklab)* (§5.5a, *Gradient ends and mixing*); it stays open after a pick so the
canvas shows each one. On an angular gradient the three ends rows are disabled, *An angular
gradient goes all the way round, so it has no ends*. A mesh has no ends: its menu holds *Smooth (Oklab)* alone, the button's
tooltip is *Mixing*, and it is Set while smooth is off (a mesh mixes in Oklab by default). The undo
steps are *Gradient ends* and *Gradient mixing*.

**The Mesh face** (`panels/picker_mesh.rs`). A new count lays the lines out evenly again, colours
resampled (`MeshGradient::resized`), and unpicks the points. In the stop bar's place
(`picker::STOP_ROW_H`) is the picked-points row: a 16 px swatch of their colour (Mixed when they
differ), *2 points*, and where, *Row 2 · Columns 2–3* (a run as `2–4`, a list as `1, 3`). With
none picked it says *Pick points on the canvas* and the plane, hue and value row are disabled. That
row edits the first picked point, and `MastikApp::spread_mesh_colour`, called in
`slot_transaction`, gives its colour to every picked point. The picked points
(`Picker::mesh_points`, by index) are picker state, not the document's; they are picked on the
canvas (`tools.md`, *Mesh points*). The face keeps the one picker height (plane 102, as every
gradient face's).

**The Pattern face** (`picker_pattern.rs`) is, top to bottom, the source dropdown, a live preview,
*Layout* (`ui::segmented`, *Grid* / *Offset rows*, offset rows starting at 50%), *Gap across* and
*Gap down* (negative overlaps), then *Scale* (`icon::IMAGE_TILE`, %, `SCALE_RANGE`), the whole row on a grid
and beside *Offset* (`icon::ROWS_OFFSET`, %) under offset rows. With no source yet every row but the dropdown is disabled.

- **The dropdown** (`ComboBox`, `ui::menu_rows`) lists two groups, *Used as patterns* (sources this
  document already tiles) then *This document* (its components outside the vault), by name, with no
  search: the list is short and fixed while open, so it is sized to what it holds and scrolls past
  `SOURCE_LIST_H`. A source `pattern::refusal` refuses is listed disabled with its reason as the
  hover. Last, *Pick a layer…* (`icon::CROSSHAIR`) arms the canvas (`Picker::pattern_pick`): the
  crosshair cursor, the layer a click would select ringed in the accent (`pick_whole`: a shape is
  itself even inside a frame, a part of a group or an instance is the whole, and a frame's empty part
  or edge is the frame with everything in it), a refused one unringed with its reason on the status
  line, and *Click a layer to tile · Esc to cancel* kept up while it waits. `Escape` ends the wait (`cancel_pattern_pick`), its own rung just above the picker's. A
  source that is gone reads *Missing*.
- **The preview** is the source's thumbnail (drawn on the CPU, shown even when hidden, once per
  revision, `pattern_thumb`, without a frame's fill its exports leave out) tiled as the pattern lays
  it out, over the checkerboard. It shows the rhythm rather than the size, which the canvas already
  shows: the tiles are drawn so two rows and at least four across fill it whatever the scale, so the
  source, the gaps against the tile and the row offset read as they are edited. It takes what the other rows measured last frame leave, so the face keeps the
  picker's one height. With no source it says *Pick a layer to tile*; with one gone, *The source was
  deleted*.

Ends, centres and radii are dragged on the canvas, not in the picker (`tools.md`, gradient handles);
so are a pattern's origin and scale.
The stop bar follows the row; the selected stop (`Picker::stop`) is shared with the canvas's dots.
From the keys: a stop the focus arrives on is selected, `←`/`→` move it and `Delete` removes it (not
below two); `Enter` on the bar adds one halfway to the selected stop's next neighbour
(`picker::keyed_stop`). The plane takes the four arrows (saturation and brightness; chroma and lightness in OKLCH) and the tracks
`←`/`→`. A key step commits at once, and a run of them folds into one undo step
(`MastikApp::write_slot_step`, `EditorSession::commit_run`), as a nudge's does; a text layer's
per-character colour too (`CharWrite::Step`). The run's colour joins the recent ones once the
keyboard leaves the control (`MastikApp::key_colour`), not a shade a press. A mouse drag starting
on a focused plane, track or stop gives up its focus (`picker::pointer_takes_over`): the valve
counts a focused control as still being edited and would never see the drag end. A held focus
does not take the selection back from a stop the pointer chose.

**The value row** (`hex_row`): the pick button, the format chooser, the colour in that format, the
opacity. On a gradient the opacity is the selected stop's alpha, the only door to it (the face has
no alpha strip); the ramp's own opacity is the inspector's fill row.

- **Formats** (`picker::Format`): Hex, RGB, HSL, HSB, OKLCH (key `oklch`), one choice for the
  whole app (`Prefs::colour_format`, a string key; an unknown key reads as Hex). The chooser
  (`format_chooser`) is a button over an `egui::Popup::menu`, 190 wide, whose rows show the current
  colour in each format. The button is 52pt for the four short labels and widens by just what
  *OKLCH* needs beside its chevron (`chooser_w`, `CHOOSER_ROOM`), so the other formats keep their
  fields' room. The inspector's paint rows stay hex.
- **Hex is a text field** (`colour_text_field`), buffered and committed on defocus. **RGB, HSL,
  HSB and OKLCH are three scrub fields** (`channel_fields`: `DragValue`s through
  `ui::bare_drag_value_parsed`, `update_while_editing(false)`), previewing through `valve_slot` like
  the panel's numbers, one undo step per edit. HSB is the plane's own HSV and HSL is computed from
  it, both through the picker's `intent` (`channel_brush`), so B to 0 and back keeps the hue. A whole
  colour typed or pasted into one channel field sets the whole colour; a hash-less hex of six or
  eight digits is a colour before it is a number, one of three or four only past the channel's max.
- **OKLCH** (`mastik_core::oklch`, the one copy of the OKLab maths, which `contrast::nearest` uses
  too). The fields are L 0–100, C 0–0.37 (`oklch::MAX_CHROMA`, a little past sRGB's most, so the
  edge lies inside) to two places without the leading zero (`.19`), H 0–360. The plane is chroma
  across and lightness up at the current hue (`ui::paint_lch_plane`); the hue strip is every hue
  at L 0.7, C 0.15. Storage stays sRGB: an ask past the gamut is mapped by CSS Color 4's method,
  chroma lowered by bisection until clipping moves the colour less than ΔE OK 0.02
  (`Oklch::to_srgb_mapped`), never by clipping channels, which shifts hue and lightness. Such an
  ask keeps its ring where it was asked, with a dot on the edge for what is stored joined to it by
  a dotted line, and the C field turns `color::warn` with a tooltip giving the chroma stored.
- **The picker keeps the asked L, C and H** (`Picker::lch`), keyed by the stored colour's 8-bit
  RGB without its alpha, as `intent` is: re-derived from the stored sRGB, an out-of-gamut ask
  would hand the next hue drag the lowered chroma and the colour would drift inward. The opacity
  slider leaves it standing; a retarget or a close drops it.
- **Over a *Mixed* row** (`PaintSlot::SelectionAll`) a field format falls back to the text field,
  reading *Mixed*: layers that disagree have no one channel to show.

The pick button (`Picker::picking`) is the eyedropper's door into this one slot (§9.4). Only the
Solid and gradient faces draw the row, so `picker_body` disarms the button whenever the Variables
face or an Image brush is showing: a face with no button cannot stay armed. While it is armed the
picker takes no click, only picks (§9.4), and the hovered colour stands in for the edited stop's in
the plane, hue and value row (`Picker::preview`), for the eye only: nothing previews on the canvas,
because the next sample would read it. Hex shows a dim *was XXXXXX* beside the field; a channel
format tints its fields accent and shows the old colour as a chip in the chooser. A pick writes
through `MastikApp::write_slot_rgb`, the typed colour's door: the RGB is set and that paint's or
stop's alpha kept (a colour typed with an alpha sends it, and every paint in scope takes it); over a
*Mixed* row each paint otherwise keeps its own opacity (§15 D540). One transaction.

**Colour text** (`colour_text`: `parse`, `matches`, `refusal`, `Typed`) is the one parser behind
every colour field — the picker's text and channel fields, the inspector's paint rows
(`inspector::paint_hex_field`), the Type panel's colour field and variable cells
(`variables::parse_colour`) — so typing or pasting a colour from CSS or another tool needs no
conversion to hex first.

- It reads hex (`RGB`, `RGBA`, `RRGGBB`, `RRGGBBAA`, `#` optional), `rgb()`/`rgba()` and
  `hsl()`/`hsla()` in comma or space syntax with `/ alpha`, percentages, hue in deg/rad/grad/turn,
  and the CSS named colours plus `transparent`, in any case. Channels out of range clamp, as CSS does.
- `oklch()` reads as CSS writes it, chroma as a number or a percentage (100% = 0.4); one outside
  sRGB is mapped by lowering its chroma, as the picker's OKLCH format is.
- Bytes go through `Color::from_rgba8`'s arithmetic, so a hex stores the float it always did.
- `Typed::alpha` is `Some` only when the text spelled an alpha. A typed alpha sets the alpha; without
  one a paint keeps its own and a variable cell is opaque.
- `matches` compares as bytes, the alpha only when typed: committing an untouched field over an
  off-lattice colour writes nothing.
- Committed text that does not parse writes nothing and puts *Not a colour: <text>* in the floating
  status (`refusal`, quiet for empty text, a `--name` and *Mixed*). A variable cell refuses with its
  own sentence instead.
- `ui::COLOUR_CHAR_LIMIT` (64) is room for any pasted CSS colour: a field too short for the paste
  refuses it whole.

**Recent colours** (`Prefs::recent_colours`, `MastikApp::remember_colour`): the last six distinct
colours, RGB only, compared as bytes, most recent first. They are the person's, not the document's,
app-wide and kept across launches, so the colour just used is one click away in the next file.

- Recorded when a colour is committed, never during a drag (each call rewrites the preferences
  file), and only what changed it: a click or a drag's release on the plane or a strip
  (`write_stop_colour`, not a gradient handle's drag), a field edit, a swatch click, `write_slot_rgb` (a typed colour, a picker's eyedropper), the eyedropper's selection
  pick, the inspector's paint rows and the Type panel's colour field.
- The Solid face's swatches are two rows of six (`document_swatches`): the recent colours (clock
  glyph) above the document's own (`icon::PALETTE`, `document_palette`, most-used first). An empty place
  draws a faint outline, so the face does not grow the first time a colour is committed. A swatch
  sets the colour and the paint keeps its alpha.
- **Every face is one height**, so nothing jumps under the pointer: the gradient faces' plane is 96pt
  against the Solid face's 104, because their geometry row and stop bar take the room of the alpha
  slider and swatches; the Variables face takes the Solid face's measured height (a 226pt list
  until measured), and the Pattern face's preview takes what its rows leave. `HEIGHT_HINT` (320), roughly the tallest face, places the window clear of the
  screen edge. Changing one face's rows means re-balancing the others.

### Input routing (`input.rs`)

- Every keystroke resolves against an explicit `Mode` (normal / text-insert / navigate, the last handed in by `MastikApp::keymap_mode` while the command bar has its Pick focus, §13; the bar's Type focus needs no mode, its field owning the keyboard) and against whether a chrome widget owns the keyboard. No key handling happens elsewhere, so the keymap is one function.
- **A modal owns the keyboard and the pointer.** While Settings, *Unsaved changes* or crash recovery is up, `input::resolve` is not called (a card of buttons focuses nothing). Dropped files are filled before widgets run, so `take_dropped_images` is gated too. The shared condition is `MastikApp::modal_is_up`.
- Outside the keymap: `canvas::text_mode_input` reads raw events for a session's editing keys (chars, Escape, Enter, Backspace, arrows, `Tab`, the clipboard trio gated on Alt and Shift up).
- `TextInsert` is near-exclusive: no bare key resolves to an `Action` there, but modified chords do: `Action::TextStyle`, and `Undo`, `Redo`, `Save`, `Open`. `Tab` also resolves to `Action::StepPoint`; the modes keep them apart. Focus half of the guard still applies.
- The top bar does not consult `Mode`; its Undo/Redo/Save call `finish_text_first`.
- **Two actions from one paste:** `Event::Paste` gives `Action::Paste`; a bare `Ctrl+V` release gives `Action::PasteRelease` (acts only when the clipboard holds no text). `egui_winit` swallows a `C`/`X`/`V` press only under Ctrl alone, so the chords that add Alt or Shift (`Ctrl+Shift+V`, `Ctrl+Alt+C`/`V`/`X`, the session's `Ctrl+Shift+C`) arrive as presses and are table rows (`docs/shortcuts.md` §0).
- **egui's keyboard zoom is off** (`theme::install` sets `zoom_with_keyboard = false`): the app owns `Action::ZoomIn/Out`. Check `egui::Options` before binding any chord egui also reads.

## Traps

- Two defences recur: preview guards at both the commit door and the producer. Removing one often leaves tests green; flip them together.
- A guard on `lost_focus()` alone reads `Escape` as confirm.
- A predicate that predicts what another function will do is a copy of it; ask the function.
- Per-operation no-op guards cannot see gesture-level no-ops (see above); each is guarded where it arises.
- `changes_nothing` returning false for a transaction whose only effect is a mode change (crop click) is correct; travel decides.
