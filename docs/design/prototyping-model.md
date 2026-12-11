# Prototyping: the saved model

What a prototype is made of in the document: a layer's reactions and play settings, a page's
flows and play settings, and the document's HTML-export settings. Everything here is authored,
goes through the commit door, is undoable, saved and copied with its layers. The engine that
plays it and holds play state is `play.md`, the export `prototyping-export.md`; the in-app
player `prototyping-player.md`. Code: `mastik-core/src/prototype.rs` and `prototype/expr.rs`.

## Where it lives

| Field | Type | Holds |
| --- | --- | --- |
| `Node::reactions` | `Vec<Keyed<Reaction>>` | The layer's triggers and the actions each runs, in order |
| `Node::play` | `LayerPlay` | A frame's scroll axis and snap (`Snap`, `SnapAlign`); a child's pin; an input binding; how the layer follows a drag (`Follow`); properties that follow a scroll (`ScrollEffect`) |
| `Page::flows` | `Vec<Keyed<Flow>>` | Named ways into the page's prototype |
| `Page::play` | `PagePlay` | Device preset name (sized by `presets::device_size`, which also knows retired presets' names, since a page saves its device by name; a device sets the screen's size under every scaling), whether it is turned, scaling (fits the screen to the room; with no device, *Responsive* lays the screen out at the room's size), the default transition for a new link |
| `Document::play_export` | `PlayExport` | Which flows the HTML export takes, which it opens on, device frame, player bar, hotspot hints, a scaling override, and what a *Responsive* page does on a phone (`OnPhone`: follow its turn, or keep the page's device; skipped at *Follow*) |

- **The type is a *reaction*, not an *interaction*.** `variant::Interaction` already names a
  variant value's tied browser state.
- **A reaction** is a `Trigger` and an ordered `Vec<Keyed<Action>>`. Each action has its own item
  id, nested ones under a `Conditional` too.
- **Triggers**: `Click`, `DoubleClick`, `HoverEnter`, `HoverWhile`, `HoverLeave`, `Press`,
  `PressWhile`, `LongPress { ms }`, `Drag`, `Swipe { side }` (left, right, up, down), `Drop { at
  }` (a layer that follows the drag come to rest: `DropAt::Anywhere`, `Drawn`, or a `Point` by
  its item id, which may dangle), `ScrollPast
  { frame, at, going }` (a scrolling frame's offset crossing `at`, going forward, back or either;
  forward is down, or right on a sideways frame), `Key` (plain or Shift-ed), `After { ms }`,
  `VariableChanges { var }`, `FrameOpens`, `TableChanges { table }` (a row action changed the
  table, whichever layer ran it). A scroll trigger's frame is a layer target like an
  action's: `Trigger::layer_target` names it, `Trigger::map_layers` (through
  `prototype::map_layers`) carries it through the copy remaps, and it may dangle.
- **Actions**: `Navigate` (with `keep_scroll`, off by default), `Back`, `OpenOverlay`,
  `CloseOverlay`, `SwapOverlay`, `ScrollTo`, `ChangeState` (an instance and the variant main it
  switches to), `SetVariable` (`Set`, `Increment`, `Toggle`), `SetMode` (a mode, and a
  `ModeScope`: `Everywhere` by default, or `Screen`), `Conditional` (branches, then `otherwise`),
  `OpenUrl`, `RunScript`, and the row actions `AddRow { table, at, cells }` (`RowEnd`: `End`
  by default, or `Start`), `EditRow { table, row, cells }` and `DeleteRow { table, row }`.
  `SetMode` stores only the mode: its collection is the one the mode
  belongs to, the document's or a kit's. Every
  action that moves the screen carries a `Transition`: a kind, a direction read by the
  directional kinds and smart animate (a side, or `None`, which is smart animate's alone and
  which the others read as left; the default is `None`, and a smart animate written without a
  direction through the MCP takes `None` too), and a `Timing` (an easing curve over a duration, or a spring).
- **An overlay is shown as its action says, not as its frame does.** `OpenOverlay` and
  `SwapOverlay` carry `OverlaySettings`: a position (the centre, a top or bottom third's left,
  centre or right, or `Manual`), whether a click outside closes it, and a backdrop colour or
  none. One frame opened from two places may sit by each, a menu by its button and a sheet at
  the foot. `Manual { x, y }` is the overlay's top-left measured from the top-left of the layer
  holding the action, so a menu stays by its button wherever the button sits, an instance's
  included.
- **`LayerPlay`'s frame fields are inert on any other kind**, and its pin is read only inside a
  scrolling frame. `snap` is `None`, `Children` or `Pages`; `snap_align` (`Start`, `Centre`,
  `End`) is read under `Children` only. An `Input` binds a variable; on an instance it names the boolean variant
  property that shows it, on a text layer none (it binds a string).
- **A layer that follows the drag is a `LayerPlay` setting, not a reaction**: `follow:
  Option<Follow>`. `axis` reuses `ScrollAxis` (`Both` by default; `None` reads as both); `range`
  is `FollowRange::Free`, `Parent` or `Points`; `release` is `Release::Stays`, `Returns` or
  `Snaps`; `settle` is a `Timing`, by default a spring of mass 1, stiffness 300, damping 30;
  `points` is a keyed list of `DragPoint`s, each a name and an offset from where the layer is
  drawn. The drawn place is always the first point and is never listed, so it cannot be removed;
  its name is `drawn` (`Follow::drawn_name`), `None` reading as `DRAWN_POINT` (*Start*). What
  play does with it is `play.md`.
- **A scroll effect is a `LayerPlay` setting, not a reaction**: `scroll_effect:
  Option<ScrollEffect>`, a `frame` it follows, a range `from..to` on that frame's offset (in
  units, down, or across for a frame that scrolls sideways only) and `props`, a
  list of `EffectEnds`: a `ScrollProp` with its `start` and `end` value. The properties are
  `Opacity` (0–1, in place of the layer's own), `MoveX` and `MoveY` (units from where it is
  drawn), `Scale` (a factor about its centre) and `Rotation` (degrees about its centre). The
  scroll is the timing, so there is no curve and no keyframe past the two ends. `frame: None`
  follows the nearest scrolling frame above the layer; a named frame is a layer target like a
  scroll trigger's, read through `resolve_target` (an instance follows its own copy), named by
  `LayerPlay::layer_target` and carried by `LayerPlay::map_layers` through every remap a
  reaction's target goes through, and it may dangle. What play does with it is `play.md`.
- A **flow** is a name, a start frame, starting modes (one per collection, of the document's or
  a kit's; one no longer there is passed over) and starting variable cells, which beat the
  modes' values.
- **A row action names its row by `WhichRow`**: `This` (the list row the reaction fired in,
  only inside a list over the action's table), `Opened` (the row an *Opened row* list over the
  table shows) or `FirstWhere { when }` (the first row whose test holds). There is no row number:
  a run deletes rows as it goes, so a number would name a different row each time. Each
  `CellWrite` is a column and an `Expr`; *Add row* leaves the columns it does not list empty,
  *Edit row* leaves them as they are.
- **Expressions** (`prototype::Expr`: a condition, *Set variable*'s value, a row action's cells
  and its *First row where…* test) are stored as source text, everything named by id so a
  rename never breaks one: a variable `{<actor-hex>:<seq>}`, and a table read (a table id is
  itself `actor:seq`) as `{<table>:rows}`, `{<table>:<row>:<column>}` (`opened`, `first`,
  `last` or a number from 1), `{<table>:<column>:<agg>}` (`sum`, `min`, `max`, `avg`) or
  `{row:<column>}`, the row a row action is on (`expr::Ref`). `prototype::map_refs` maps the
  variables inside every expression, cells and tests included. The language is in `play.md`
  *Expressions*.

## Operations

`SetReactions`, `SetPlay` (a layer), `SetFlows`, `SetPagePlay` (a page) and `SetPlayExport` (the
document, subjectless as the script ops are) each write their field whole and invert to the old
value. None changes ink, and each is a no-op in `RenderOverrides::absorb`. `AddPage` carries a
page's flows and play settings, so the inverse of a removal brings them back.

**What the door refuses** (and the loader refuses the same in a file):

- *Run script* under a trigger no person fires — `After`, `VariableChanges`, `FrameOpens`,
  `TableChanges` (`Trigger::is_a_persons_act`; `ReactionError::ScriptUnasked`). Under those a script would run
  unasked, which the document never does.
- An unusable timing (`Timing::is_usable`: finite, a spring's numbers positive, a cubic's x within
  0..=1), on an action or a page's default transition (`OpError::BadPlay`), or a non-finite
  overlay position or backdrop on an overlay action (`OverlaySettings::is_usable`;
  `ReactionError::BadOverlay`).
- A non-finite scroll trigger point (`ReactionError::BadScrollPoint`).
- Not the door but the `set_page_play` verb: a device name `presets::device_size` does not know,
  listing the offered ones. The door keeps such a name, which then plays the screen as drawn.
- A `LayerPlay` whose follow settle timing is not usable, whose snap point or scroll-effect
  number is not finite, or whose snap points repeat an id (`LayerPlay::is_usable`;
  `OpError::BadPlay`). Here the loader drops the node's follow and scroll effect instead of
  refusing the file.
- A repeated id: an action id anywhere in a layer's reactions, branches included, since the
  Prototype tab finds an action by id across all of them (`ReactionError::DuplicateAction`), a
  reaction id on a layer (`Node::check_item_ids`), a flow id on a page. `set_reactions` gives
  an action that keeps its id but moves to another reaction a fresh one
  (`prototype::moved_actions_reminted`): a copy merges each reaction's actions whole, so a copy
  that overrode the reaction it left would otherwise hold the id twice and refuse the main's edit.

**Targets dangle by design.** Neither the door nor the loader checks that an action's target, a
flow's start, a scroll effect's frame, an input's variable, a *Set mode*'s mode, a named
script, or a row action's or *When a table changes*' table or column exists. Play skips a missing one, and undo of
the delete mends it. A target has nothing to draw, so keeping it costs nothing. The review
says where one dangles (`review::dangling_targets`, *System health*'s row), as a report and
never a refusal. An input's
variable counts as a target here, not as a binding, which the loader does refuse when dangling
(§5.3f).

## Saved form

- Schema v20, the row actions and `TableChanges` in v21 (`io.md`); every field is skipped when
  empty or at its default.
- **The enums are externally tagged** (`{"Navigate":{…}}`, a unit variant as a bare string), as the
  file's other enums are: an instance follows its main field by field, and the merge
  (`json_tree::variant_changed`) recognises a change of kind only as the object's one key changing.
- Layer ids inside reactions, flows and a scroll effect's frame are saved in wire form, as every
  other saved id.

## Instances

- **Reactions are the seventh keyed list.** A main's reactions reach its copies through
  `propagate::items`, reaction by reaction, as exports do; an instance overrides a reaction by
  holding a different item under the same id, and push to main and reset work per item. Within a
  matched reaction, fields follow as `propagate::fields` merges them, so the action list follows as
  one value. `SetPlay` follows field by field.
- **A target inside the main is stored as the main's id on every copy**, so the copy's reaction
  equals the main's and is no override. `prototype::resolve_target(doc, holder, target)` maps it to
  the holder's own layer when read, following the link chain for a nested instance; a target with
  no counterpart (outside the main, or deleted) is itself. A layer whose link an edit cuts and
  keeps (a detach, a member moved out, components unmade) has its targets written as the layers
  they read as before the cut (`prototype::rehomed_cuts`, a commit pass after
  `keying::stranded`), so it still acts on its own copy. A nested instance's member that a detach
  re-links to its own main keeps its stored targets.

## Copies and clean up

- `remap_subtree` maps a target inside the copied template to its copy and keeps one outside it,
  a scroll effect's frame as a reaction's target.
- `build::insert_subtrees_as` then maps targets across templates copied together, so frame A
  linking to frame B, both duplicated, links copy to copy. It skips linked layers, whose targets
  name their main's layers.
- `page::duplicate` points the copy's flows at its own frames.
- Clean up keeps a layer with reactions or play settings (`Kept::Prototype`, *In the prototype ·
  kept*): an empty layer with a click is a hotspot.

## Traps

- **The externally tagged enums are load-bearing.** An internally tagged or untagged `Action` would
  let the copy merge mix two kinds' fields. `targets_are_saved_as_wire_ids` pins the tag and the
  wire form.
- **Two remaps, each looking removable.** `remap_subtree` sees one template; the pass in
  `insert_subtrees_as` sees across them. `a_copy_remaps_targets_inside_the_template_only` and
  `duplicating_two_frames_links_the_copies_to_each_other` pin one each.
- **A linked copy undoes the first remap.** Every door that makes an instance node runs
  `remap_subtree` and then `Node::make_copy_of`, which puts the source's reactions and `play` (a
  scroll effect's frame) back unmapped; without it a fresh instance's would all be overrides and
  stop following the main. `an_instance_holds_its_mains_targets_and_reads_its_own_layers` and
  `an_instances_scroll_effect_names_its_mains_frame` pin it. A copy holding a main and an instance
  of it does the same for the instance's layers (`component::mains_inside_to_instances`), since
  the main's copy becomes an instance too
  (`a_copied_instance_beside_its_main_keeps_the_mains_targets`).
