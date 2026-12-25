# Motion

Keyframe timelines animate what happens *within* one screen or one variant once it is shown: a
screen settling in, a loader, a hovered icon nudging. Prototyping keeps the motion *between*
them (`prototyping-model.md`). **Only what CSS `@keyframes` can play is keyable**, so the canvas,
the player and code export play the same numbers and code export never needs a script. Core:
`mastik_core::motion` (the data) and `motion::eval` (evaluation at a time, re-exported as
`mastik_play::motion`), `mastik_core::keying` (owners, what may be keyed, settling a layer, the
every-door pass); the app's `motion/` and `panels/clock.rs` (the editor). An agent writes motion through the MCP
verbs `set_timeline`, `set_track` and `set_instance_motion` (core `verbs/motion.rs`) and reads
it back in words through `get_motion` (`mastik_core::motion::read`; `mcp.md`, *Motion*).

## Model

### Owners and timelines

- **A timeline belongs to an owner**: a top-level frame, or a main (a plain component, or each
  variant of a set). Never a set, never a nested frame: a nested frame is never shown on its own,
  so it has no moment to start.
- **A layer belongs to one timeline, its nearest owner** (`keying::owner`). The inside of a nested
  instance belongs to that instance's main, never to the timeline around it; the instance root
  itself is keyed from the timeline around it (`keying::by_parent`).
- **The owner stores the timeline's settings**, `Node::timeline: Option<Timeline>`, written by
  `SetTimeline`: `length_ms` (1 ms to 10 minutes, `motion::MAX_LENGTH_MS`), `design_ms` (within
  the length), the frame grid `snap` (60 fps, 30 fps or off), `repeat` (once, *n* times, forever),
  `direction` (CSS's four), `start` (after the transition, the default, with it, or on
  entering the view, *Starting on entering the view*) and `drive`
  (what its time follows, *Scroll-driven timelines*). `Timeline::check` is the door's predicate; *Hold* is an instance's clock only. An owner with
  tracks under it and no timeline plays `Timeline::default()`: one second, designed at 0.
- **A copy never keeps a timeline** (`Node::make_copy_of`): an instance plays its main's through
  its link, and `SetTimeline` is `Mode::Skip` in propagation. Duplicate and paste keep it, as they
  keep every field of a copied owner, and a kit sync writes a main's.
- **An instance plays its main's timeline on its own clock** (Flash's movie clip, never the
  graphic symbol synced to its parent's frame), so tweens nest as components do. The clock is
  `Node::clock: InstanceClock`, written by `SetClock` and never drawn: `start`, `delay_ms`
  (negative starts part-way in; under *Hold*, the frame shown), `repeat` (*Hold* allowed here
  only), `direction`, `speed` (within `motion::SPEED_RANGE`, 0.1–10) and `ends`. Each is an
  `Option`, `None` following the timeline's own, as each `var(--m-*, …)` falls back in CSS;
  `over(&Timeline)` gives the `Clock` it plays and `start_over` its start. `InstanceClock::check`
  is the door's predicate (`BadClock`, `BadRepeat`). Inert on a layer that is not an instance root.
- **One clock per instance, not one per variant**: it applies to whichever of its main's (variant)
  timelines the instance shows, since one set of `--m-*` properties on the use reaches every
  variant's rules in CSS.

### Tracks and keys

- **A track is one property of one layer**: `Node::tracks: Vec<Keyed<Track>>`, written whole by
  `SetTracks` like the other keyed lists. `Track { property, keys, by_parent }`.
- **Keys** are `Key { ms, value, ease }`, sorted by time, never two at one time. `ms` may lie past
  the timeline's length (a layer reparented into a shorter one); such a key never plays and the
  panel marks it. A key's `ease` is how the property travels to the **next** key; the last key's
  is never read.
- **Values are decomposed, never the `Affine`.** `Property::X` and `Y` are offsets in the parent's
  space in px, `Rotation` an offset in degrees with turns kept (0 → 720 is two turns, which a
  matrix cannot say), `ScaleX` and `ScaleY` factors (1 is the design, since a layer's design scale
  is always 1). Every other property but a path's is **absolute**, equal to the stored field at
  the design time:

  | Property | Value |
  | --- | --- |
  | `Opacity` | 0–1 |
  | `Fill(item)`, `StrokeColor(item)` | the colour of the solid fill or stroke with that item id |
  | `StopColor { fill, stop }` | the colour, alpha included, of stop `stop` (its place along the ramp, from 0) of the gradient fill `fill`; a stop added or removed before it moves the place it names. A stop's offset and the gradient's geometry are never keyed: CSS cannot move a stop or turn a gradient |
  | `StrokeWidth(item)` | that stroke's width, 0 to `MAX_STROKE_WIDTH` |
  | `TrimStart(item)`, `TrimEnd(item)` | that stroke's `trim.start` and `trim.end`, 0–1, shown as % |
  | `Radius` | a frame's or rectangle's corner radius, its four corners linked, 0 to `GEOMETRY_LIMIT` |
  | `ShadowX`, `ShadowY`, `ShadowBlur`, `ShadowSpread`, `ShadowColor` (item) | that drop or inner shadow's offset, blur (0 to `effect::MAX_BLUR`), spread and colour |
  | `Blur(item)` | that even layer or background blur's radius, 0 to `effect::MAX_BLUR` |
  | `Width`, `Height` | the layer's box size, 0 to `GEOMETRY_LIMIT` |
  | `Visible` | 1 or 0, always held: `sample` jumps at each key whatever its ease says |
  | `Path { layer, turn }` | how far along `layer`'s outline, 0–1, shown as %; no field stores it (*Motion along a path*) |

  `Property::range` gives a number's bounds, `word` its name in a sentence, `item` the item it
  names, `is_colour` whether its keys are colours and `is_held` whether it only holds;
  `keying::track_name` names its row (*stroke 2 width*, *stroke 2 trim start*, *fill 2 stop 3*,
  a stop's place counted from 1, *shadow blur*). Skew and flip are never keyed.
- **Eases** are `Ease::Curve` (the prototype's `Easing` set and custom cubic), `Ease::Spring`
  (mass, stiffness, damping: its segment is its settle time, cut at the next key if that comes
  first) and `Ease::Steps { count, jump }`, CSS `steps()`, offered on keys only. *Hold* is
  `steps(1, jump-end)`, not a fourth kind. A new key takes `EaseOut`, the curve a new prototype
  link takes.
- **The door** (`motion::check`) refuses a track with no keys, keys out of time order, a
  non-finite value, a value of the wrong kind for its property, a number outside its property's
  range (`OpacityRange`, `Range`), a visibility other than 1 or 0 (`NotOnOff`), an unusable ease,
  a property keyed twice by one timeline (`Property::slot`: one path track whatever its layer and
  turn), and a path track beside a rotation or scale track on either side (`PathTurns`). An item
  reference or a path's layer is never checked: it may dangle, and readers skip a track whose
  fill, stroke, effect or path is gone. The loader drops a track the
  door would refuse rather than the file, and a timeline likewise.
- **Never drawn.** `SetTracks` and `SetTimeline` answer `false` to `changes_ink`: the stored design
  is the timeline at its design time, and only the playhead's own layer draws a track.
- **Compare reports motion per layer, in its own words** (`diff::motion_changes`), never as saved
  keys: a track by its row's name with its keys as the inspector shows them, the timeline's
  settings by name, and an instance's clock setting by setting, one that follows the timeline
  reading *the timeline's* (`motion clock delay: the timeline's → -400 ms`). `mastik diff` and the app's version compare both read it (`export.md`,
  `mastik diff`).

### What may be keyed

`keying::keyable(doc, id, property)` answers the scope the key goes on (`keying::scope_of`), or a
`Refusal` whose `reason()` is the tooltip's text after *Not keyable:*. The layer is refused for
having no owner, being a mask, a chart part or a list copy (a list staggers its rows instead,
*A list's stagger*); the field, per property:

| Refusal | When |
| --- | --- |
| `Bound` | the field is bound to a variable: opacity, visibility, a stroke's width, any corner, the shadow's or blur's effect slot, the size axis, or a fill's or stroke's paint |
| `NotSolid` | a fill's or stroke's paint is not a solid colour (*only a solid colour can be keyed*) |
| `NoGradient` | a stop colour, on a fill that is not a literal linear, radial or sweep gradient (*only a gradient fill has stops to key*) |
| `NoStop` | a stop colour, past the gradient's last stop (*the stop is gone*) |
| `NoFill`, `NoStroke`, `NoShadow`, `NoBlur` | the item is gone, or the effect is not that kind |
| `Ramp` | the blur is progressive; CSS blurs evenly |
| `Dashed` | a trim, on a dashed stroke: CSS trims a stroke with its dash pattern |
| `PerSide` | a trim, on a stroke laid side by side (`geometry::effective_sides`), which has no one outline to trim |
| `OwnSides` | a stroke's width, on a stroke drawn with a width per side (`build::draws_own_sides`), which draws none of `width` |
| `NoCorners`, `SplitCorners` | not a frame or rectangle; its corners are not linked |
| `NoSize` | the kind has no box of its own (`NodeKind::box_size`) |
| `Turned` | a path, on a layer whose rotation or scale is keyed |
| `OnPath` | rotation or scale, on a layer with a path track |
| `NoPath` | the path's layer is gone, is the layer itself, or has no outline (`keying::is_route`: `geometry::local_path` is some) |

`Refusal::lets_go` says whether a removal of the track still passes: every field refusal does,
since the field changed after it was keyed; the layer refusals do not. A track whose field was
bound after it was keyed writes nothing over the binding when its layer is settled
(`keying::bound`, in `settle_node`). The scope is the layer's
owner, else the instance whose inside it is (`keying::inside_of`), which
plays its main's timeline: a layer inside an instance keys an override of its main's track. The
editor
adds code export's own refusal, `motion_blocker` (a layer inside a group written as one picture),
asked once per revision for the selection and the scope's keyed layers (`Motion::blocked`), so
the key marks and a track row's key button refuse alike; Auto-key makes no track on such a layer,
the *Motion path* card's path rows and *Turn with the path* are disabled with the reason, on the
combo too, which stays open for *None* (`MastikApp::path_card`), and an agent's `set_track` adding a track
there is refused with it (`mcp::writes::refuse_unexported_keys`). Fields that no layer may key carry
their reason the same way (`MastikApp::not_keyable`): gap and padding (*a layout's gap and
padding move every layer in it; key those layers instead*) and path points (*CSS cannot animate
a path's points everywhere*). A card no track can reach is drawn inside `ui::refusing`
(`MastikApp::refusal`, Motion mode only), so every control on it says why, not only its value
fields:

| Controls | Reason (`panels/inspector/`) |
| --- | --- |
| The Type card | `TYPE_NOT_KEYABLE`: *type settings reflow the text on every frame; key the layer's scale instead* |
| An image fill's editing card | `FRAMING_NOT_KEYABLE`: *a fill keys only its solid colour, never an image's framing* |
| A gradient's geometry, stop bar and stop handles in the picker | `STOPS_NOT_KEYABLE`: *only a stop's colour is keyed; CSS cannot move a gradient's stops or its geometry* |
| A mesh's or a pattern's face in the picker | `PAINT_NOT_KEYABLE`: *only a solid fill's colour or a gradient stop's can be keyed* |
| The Appearance header's blend mode | `BLEND_NOT_KEYABLE`: *CSS switches a blend mode at once, never between two* |
| A sharpen's, noise's, texture's, glass's or colour filter's numbers in the effect popover | `EFFECT_NOT_KEYABLE`: *CSS has no filter for this effect, so code export draws the layer as a picture* |
| The Item card's *Min / max* rows (`panels/layout.rs`) | `LIMITS_NOT_KEYABLE`: *a min or max size lays the layout out again on every frame; key the layer's size instead* |

### The design is the timeline at its design time

- **The stored design is what the timeline shows at `design_ms`** (0 unless moved), so every
  reader that knows no time — layout, SVG and PNG export, search, the snapshot's values — stays
  correct unchanged. An offset track is zero there; an absolute track equals the stored value
  (`keying::design_value`, read off a layer's `Fields`; `Fields::with` folds in an edit in
  flight).
- **Settling a layer** (`keying::settle_node`) is what every write of tracks commits: the editor's
  key edits, a design-time move and the MCP verbs. Empty tracks are dropped, the offsets are
  re-zeroed at the design time with the design moved by what they said there (`normalize`), and
  the absolute fields are set to what their tracks show there (`value_ops`). Only one side's
  tracks are settled, the side (`by_parent`) whose timeline the design time is of: an instance
  root's other side plays on another timeline with its own design time.
- **Every door keeps that true.** `keying::settle` takes any `SetOpacity`, `SetVisible`,
  `SetFills`, `SetStrokes`, `SetEffects` or `SetGeometry` on a keyed layer and compares each
  absolute property's design value before and after: a number's track shifts by the change,
  clamped to its range; a colour's or visibility's takes the new value as its key at the design
  time, added if none is there. Offsets need nothing when the design moves, so moving a keyed
  layer outside Motion mode carries its whole track. A layer inside an instance settles against
  its main's timeline (`keying::timeline_of` of an instance root is its shown main's), so an edit
  of a copy's keyed field shifts the copy's own track, overriding it. A transaction that writes
  the layer's tracks or its owner's timeline itself is skipped: it is the editor's key edit or
  re-derivation, which states both sides already.
- **`propagate::owed` settles twice**: `keying::settle` before the follows, so a main's settled
  track reaches the copies that follow it, and `keying::settle_follows` over the follows, so a
  copy whose track is its own shifts with the main's field edit that reached it by a follow. Both
  run `settle_tracks`; the pass over the follows skips a copy's track still equal to its source's
  (`reset::source_of`, same `by_parent` and value). That copy follows the main, whose field moved
  because its track says so (`set_timeline` moving the design time writes the main's field, not
  its tracks), so shifting the copy's track would override it with the main's change counted twice.
- **Before a timeline starts its owner shows the first key**, so an entrance whose first key is
  hidden puts its design time at the settled end, which PNG export and reduced motion show.

### Two owners on one element

An instance root can be keyed both by its main's timeline (tracks that reach it from the main's
root) and by the timeline around it (tracks written on the instance itself, `by_parent: true`).
Their transforms add, scales and opacities multiply (`Pose::combine`). Any other property may be
keyed by one of them only, which `motion::check` refuses otherwise (`MotionError::TwoOwners`).
The player, the playhead, the commit-door rewrite, a gesture's preview and code export all
compose both, but for a React or Vue use (*Two owners in code*).

### Instances and overrides

- **A track is one field under the override rule.** `SetTracks` propagates `Mode::Items`: a copy
  follows its main's track — keys, eases and all — while it still equals the main's old one, and
  editing any key of a track on a copy overrides that whole track. Keys have no identity of their
  own, so a per-key override would have nothing to match when the main adds or moves a key. A
  main's new track that would leave a copy's list one `motion::check` refuses (the copy's own
  track of that property, its own path beside a rotation) stays off that copy, which reads as an
  override (`propagate::track_items`), so a main's key never fails for a use far away.
- **An overridden track still follows the field it keys**: a main's edit of a keyed field reaches
  the copy by a follow, and the copy's own track shifts with it as the main's did
  (`keying::settle_follows`, *The design is the timeline at its design time*). A track that still
  follows the main's is left as it is.
- A reset puts back the main's track (`reset::state_ops` writes `SetTracks`), and push carries
  an instance's track to its main track by track.
- **An instance root's `by_parent` tracks are its use, not an override**, as its placement is:
  only the main-side tracks compare with the main's (`reset::overrides`), a reset puts the main's
  back beside them, and a push leaves them on the root (`reset::pushed_side`). A main's track
  `motion::check` refuses beside them stays off the root and is no override either: the root's
  own track wins, so a reset leaves the main's off and a push leaves it on the main
  (`reset::held_beside`).
- **A clock follows field by field**: `SetClock` propagates `Mode::Fields`, as `SetPlay` does, so
  a copy keeps the settings it changed and follows the rest. `reset::state_ops` resets and pushes
  it too; the inspector names its override *Motion* (`card_of`).
- **Detaching an instance writes its main's motion on** (`component::detach` through
  `keying::detach_tracks`), and so does any edit that cuts an instance root loose and keeps it, a
  main deleted or ungrouped (`keying::stranded`, a commit pass after `settle_links`). A root is
  cut loose when the last link the edit writes it is none, so a kit update that clears a nested
  instance's link and points it again once its set is synced keeps it. The main's tracks that played on the instance's clock move onto the
  timeline around it, each key at `delay + ms / speed`; the root's own `by_parent` tracks keep
  their times and stop being by_parent; the clock is cleared. A nested instance's main side is
  untouched, since it still plays its own main's timeline. A main whose timeline follows a scroll
  or the view never read the clock, so its keys keep their times and the drive is what goes. What
  cannot be carried is named on the status line (*Detached; its motion plays without …*, and a
  delete's or ungroup's *… detached, playing without …*) and in the answer of MCP
  `detach_instance`, `delete_node` and `ungroup` (`component::Detached::said`, and
  `keying::stranded_dropped` before a delete or ungroup commits): the drive, its repeat, its
  direction, its start, its ends, a negative delay (taken as 0), keys the speed puts at one time
  (merged), keys moved past the end of the timeline around (kept, never played), a root
  property both owners key, whose main's track goes, and a track no design holds at the new
  design time (*Dot's scale at the design time*: a scale off 100% or a laid-out offset, which
  `keying::design_breaks` refuses at every other door and a detach cannot). Each layer is
  then settled (`settle_node`) at the design time of the timeline it lands on, since its main's
  design time no longer applies: an offset re-zeroed there with the design moved by it, an
  absolute field set to its track's value there. A nested root settles its own side only.

### A list's stagger

- **A list row plays its motion late by its place times the list's stagger**
  (`list::stagger_of`, `List::stagger_ms` in `lists.md`): the template is place 0, so it starts on
  time, and each copy follows the one before by the stagger. Late are the `by_parent` tracks the
  row takes from the timeline around it, and everything on the row's own clock: the layers inside
  it and the `by_parent` tracks of the instances directly inside. A nested instance's own clock is
  not staggered.
- **A held clock is unmoved**: *Hold* shows the frame its negative delay picks, whatever the
  elapsed time, so the stagger never shifts it.
- **Rows that start on entering the view stagger from their own entrance**: each waits its place
  times the stagger after it enters, so rows entering together follow one another, and a row far
  down a long list, entering alone, still waits its whole place. CSS has no count of what entered
  together, so neither does the player.
- **The player, the playhead and code export apply it alike** (*Play*, *The playhead*, *The
  clock* under *Export*). Under a scroll-driven timeline there is no stagger: the player ignores
  it, code export leaves it out and reports it, and the List card's *Stagger* is disabled when the
  template's main's timeline is not over time (`lists.md`).

### Motion along a path

- **A path track moves a layer along another layer's outline**: `Property::Path { layer, turn }`,
  CSS `offset-distance`, turning with the outline's tangent when `turn` (`offset-rotate`). The
  field is `layer`, not `path`, since the MCP's short forms read any `"path"` as path data.
- **The layer travels the outline's shape from where it stands at the design time**, on a route
  parallel to the path rather than on it: its pivot moves by the route's point at the distance
  less its point at the design distance, and with `turn` it turns by the difference of their
  tangents (`Pose::follow`). So the stored design stays the timeline at its design time with no
  field for the distance, and `Fields::design_value` answers `None` for it. Putting the layer on
  the path is the act of writing a path track where the layer had none for that path on that
  side: the editor's *Motion path* card (`set_path`) and the MCP's `set_track`
  (`verbs::motion::onto_path`) move it so its pivot sits on the route at the design distance.
  A layer its container lays out stays where the layout puts it, the move being one the commit
  door drops (`set_track` skips it, `build::is_flex_item`).
- **The route** (`motion::Route`) is the outline's first subpath, which is all code export
  writes, measured by arc length (`profile::Measured`). `keying::route` puts it in the layer's
  parent space through the resolved world transforms, where layout drew both.
- **Never beside rotation or scale**, on either side: CSS applies `rotate` and `scale` outside
  the offset, so they would turn the path. The door refuses both together (`PathTurns`) and
  `keyable` whichever comes second (`Turned`, `OnPath`).
- **The layer reference dangles as a prototype target does but is never remapped.** Neither the
  door nor the loader checks it, and readers skip a path that is gone or has no outline, leaving
  the layer where it stands. A copy keeps the reference, where a reaction's target inside the copied
  layers follows the copy (`remap_subtree`): what is travelled is the shape, not its place, so a duplicate, or an instance
  following its main's path layer, moves the same. Vendoring a kit main is the exception, since
  the published id names nothing in the consumer: `kit::vendor` and `kit::sync` point it at the
  vendored copy of the outline (`Property::map_layers`).
- **Every pose folds it in**: `keying::along` gives the path's share of a pose, reading the design
  distance from the track at its own side's design time (`keying::design_ms_of`), and
  `keying::follow` adds it. `keying::pose_ops` (the playhead), the player's `pose_now` and the
  commit-door rewrite all go through it.

### Scroll-driven timelines

- **What a timeline's time follows is the timeline's**: `Timeline::drive: Drive`, skipped at
  `Time`.

  | `Drive` | Time follows |
  | --- | --- |
  | `Time` (default) | the clock, from when its owner is shown |
  | `Scroll { frame, from, to }` | a scroller's offset from `from` to `to` px, down, or across for a frame that scrolls only sideways. `frame` is one of the screen's scrolling frames, and a copy or a vendored main names its own copy of it (`Drive::map_layers`); `None` is the screen's own scroll, or on a main the nearest scrolling frame above each use |
  | `View(ViewRange)` | each use of a main as it crosses its scroller's view; a main's timeline only, each use its own subject |

- **`ViewRange` is CSS's view timeline ranges**: `Enter`, `Cover`, `Exit`, `Contain`, whose
  `css()` is `entry`, `cover`, `exit`, `contain` and `label()` *As it enters*, *While it
  crosses*, *As it leaves*, *While fully in view*. `progress(top, height, view)` measures a block
  view timeline as CSS does: the subject's top down from the view's top, each range on how far
  that top has risen from the view's bottom (enter 0..min(h,v), cover 0..v+h, exit
  max(v,h)..v+h, contain min(h,v)..max(v,h)).
- **Keys keep their milliseconds**: the range is laid over the length as CSS lays keyframe
  percentages over `animation-range`, so the evaluator, the doors and the tracks' format are
  those of time, and a range change stretches the keys.
- **`start` is read only over time**, and stays its own field because an instance's clock shares
  `Start`.
- **The doors**: `Timeline::check` refuses a scroll range that is not two finite numbers with
  `to > from` (`MotionError::BadRange`); `op_set_timeline` and `set_timeline` refuse `View` on a
  layer that is not a main (`MotionError::ViewOnScreen`). The loader drops a timeline `check`
  refuses but does not ask whether an in-view one's owner is a main; the player holds such a
  timeline at the design.
- **In view is a main's only.** A plain layer's reveal is a component; revisit if dogfooding finds
  the component step is the friction. The scroll effect stays the prototype's per-layer setting.
- **The editor reads a key's time as its place** (`panel::place`): seconds over time,
  `from + ms / length × (to − from)` rounded to a whole px under a scroll, a whole percent of the
  range in view. The panel's header picks the drive and its range, and what has no meaning under
  a scroll is disabled with its reason, never removed (*The timeline panel*, *The instance's
  Motion card*). The canvas never scrolls the frame: the playhead poses the layers as at any time,
  and in Motion mode a dashed box in the playhead's accent on the scroller shows the view at the
  playhead's offset, with *View at 240 px* on a pill (`motion::scroll_view`,
  `draw_scroll_view`): as tall as the page's device on the screen's own scroll (turned under
  landscape; the screen's height with no device), the frame's own size on a scrolling frame. A
  main's nearest scroller is each use's own, so a main shows none.
- **Code export plays it with no script**, through `animation-timeline` (*Export*, *Scroll-driven
  timelines in code*); an animated SVG holds it at the design.
- **Compare** says what plays as one line, *motion plays*: over time the start's words, under
  scroll *with Feed's scroll* (the frame by name) or *with the scroll*, with *, 0–600 px* when
  what plays changes, in view *in view, as it enters*. A range changed alone reads *motion range:
  0–600 px → 0–400 px*.

### Starting on entering the view

- **`Start::InView` plays over time, once, from when a use enters its scroller's view**, wherever
  it scrolls after. It is a start, not a drive: the clock runs, so a use's delay, speed, repeat
  and stagger all apply, which is what a card that comes in as it scrolls into view needs and a
  `View` drive, scrubbed by the use's place, cannot give. It is named *On entering the view*
  (`Start::label`), apart from the drive's *In view*.
- **A main's timeline, or any instance's own `start`**, so one use may wait where its main's
  others do not. A screen has no use to enter: `Timeline::check_owner` refuses it at both doors
  (`MotionError::EntersOnScreen`), and a frame a file left holding it plays after its transition.
- **It enters once 1 px of its box shows** (`motion::shows`, `SHOWS_PX`), measured as `View`
  measures it: the box laid out, never the pose, against the nearest scrolling frame above, else
  the screen's scroll. Not at 0, since a box flush with the fold, as each of a page's screen-tall
  sections is, would play before anyone sees it.
- **Until then it stands at the start of its clock**, elapsed time 0, as CSS pauses an untriggered
  animation: its delay is still ahead, so *Before and after* says what shows, and a negative delay
  shows its frame part-way in. The transition or morph that shows it ends first, as for *After the
  transition*.
- **Never under *Hold* or a scroll** (`InstanceClock::waits_for_view`): a held use shows its one
  frame from the first, and a drive reads no start.

## Evaluation

`mastik_core::motion::eval` holds the only evaluator, with the transitions' easing curves and
springs; `mastik_play::motion` re-exports it. It lives in core because core's doors (the MCP
verbs, `keying`'s settling) need a value at a time; the canvas's playhead, the player and the
export's checks call the same functions, so they all agree.

- **`sample(track, ms)`**: the first key's value before it, the last key's after it, and between two
  keys the earlier key's ease; a held property (visibility) jumps at each key whatever the ease.
  Colours mix in sRGB premultiplied, as smart animate's do, and never overshoot; a spring's number
  may.
- **`timeline_at(clock, length, elapsed)`**: CSS's `animation-*` arithmetic — delay (negative
  starts part-way in), speed, iterations, direction and fill mode (`Ends`: design, first key,
  last key, both) — answering a time on the timeline or `At::Design`. *Hold* is CSS's paused
  animation at its start: the negative delay is its active time, read through the direction and
  the ends like any other, so it shows the frame the exported `paused` animation shows.
  `Timeline::clock()` gives a screen's clock, `InstanceClock::over` an
  instance's.
- **`pose(tracks, by_parent, ms)`** gathers one owner's tracks into a `Pose`: the offsets, the
  opacity, and every other absolute property in `Pose::values`, each bounded number clamped to its
  range, since a spring may overshoot. `keying::pose_ops` draws it as operations: the transform
  from `motion::compose` with a path's share folded in (`keying::follow`), the values landed on
  the layer's `Fields` (`value_ops`).
- **`motion::compose(design, pivot, pose)`** gives the layer's local transform in CSS's order:
  `translate`, then `rotate` and `scale` about the pivot, then the static skew and flip. The
  design's own rotation joins the pose's, so a neutral pose returns the design unchanged.

## Export

PDF, PNG and a still SVG draw the stored design; tracks change none of their bytes
(`code_motion.rs`, `the_static_writers_draw_the_design`). Code export (HTML, React and Vue)
plays each screen's timeline, and each instance's main's on the instance's clock, in CSS
(`code::motion`, from `Walk::animate`); an animated SVG plays the same CSS inside the file
(*Animated SVG* below). What both writers share (which tracks play, the custom properties,
keyframes, clocks and the stylesheet) is `css_motion`; `code::motion` keeps what only the walk
needs (transform splits, variant transitions, the rules an element tree gives the sheet).

- **Which tracks play** (`css_motion::scope`). A layer inside an instance on a screen plays the
  timeline of the main the instance shows (`component::main_of`) on the instance's clock. Other
  tracks play on their nearest top-level frame (`query::is_page_frame`), and an instance root's
  `by_parent` tracks on the timeline around it; a root keyed by both plays both (*Two owners in
  code* below). Tracks under a main on the page play nowhere (*its keys play on its component's
  timeline, which shows only through an instance on a screen*), but for the main written as a
  React or Vue component. A track whose fill is gone is skipped, and a layer's fill tracks past
  eight, and its stop colour tracks past eight, are left out. Each of these is reported. A timeline failing `check` plays
  `Timeline::default()`.
- **`motion_blocker`** (`mastik_export::motion_blocker`) says why code export cannot give a
  layer an element of its own to animate: it is a mask, or an ancestor is written as one picture
  (the walk's own `css_blocker`). A layer drawn as a picture of its own is not blocked. Its
  sentence follows "Not keyable: ", for the editor's keyable predicate.
- **One track, one registered custom property, one `@keyframes`**, named by the element's class
  and the property's suffix (`card-x`, `card-op`, `card-color-2`). Each property is registered
  (`@property`, `inherits: false`), so it interpolates, x and y keep their own keys, and nothing
  collides with the static rule. The trim's two are the only ones registered `inherits: true`,
  since the stroke inside the picture's `<svg>` reads them.

  | Track | Property | Syntax | Value |
  | --- | --- | --- | --- |
  | X, Y | `--m-x`, `--m-y` | `<length>` | px offset in the parent's space |
  | Rotation | `--m-r` | `<angle>` | degrees, turns kept |
  | ScaleX, ScaleY | `--m-sx`, `--m-sy` | `<number>` | factor |
  | Opacity | `--m-op` | `<number>` | absolute, 0–1 |
  | Fill | `--m-color`, `--m-color-2`, … | `<color>` | absolute sRGB, one per fill track |
  | StopColor | `--m-stop-color`, `--m-stop-color-2`, … up to eight (`STOP_PROPS`) | `<color>` | absolute sRGB, one per stop colour track in track order, read at that stop in the CSS gradient |
  | StrokeColor, StrokeWidth | `--m-stroke-color`, `--m-stroke-width` | `<color>`, `<length>` | the first drawn stroke's, read by its `outline` or `border`s |
  | Radius | `--m-radius` | `<length>` | read by `border-radius` |
  | ShadowX, ShadowY, ShadowBlur, ShadowColor | `--m-shadow-x`, `-y`, `-blur`, `--m-shadow-color` | `<length>`, `<color>` | the one drop shadow's, read inside `filter: drop-shadow()` |
  | Blur | `--m-blur`, `--m-blur-2`, … up to four | `<length>` | read by `filter: blur()` or `backdrop-filter: blur()` |
  | Width, Height | `--m-w`, `--m-h` | `<length>` | read by `width` and `height` |
  | Visible | `--m-vis` | `visible \| hidden` | read by `visibility` |
  | Path | `--m-path` | `<percentage>` | read by `offset-distance` |
  | TrimStart, TrimEnd | `--m-trim-start`, `--m-trim-end` | `<number>` (initial 0 and 1) | the first drawn stroke's, set on the picture's element and read by that stroke's dash pattern inside its `<svg>` |

  Colours are not `--m-fill`, which is the clock's fill mode. **Every value composes inside its
  CSS property**, so no tracks are merged or sampled: two fill tracks feed their own properties in
  the shared `background` stack, a shadow's four theirs in one `drop-shadow()`. CSS chains
  `drop-shadow()`s, each casting the last one's shadow too, so it writes at most one and a layer
  with more is drawn as a picture. A blur's radius, of a blur or of a shadow, is halved into CSS's
  deviation in `calc()`. A stroke drawn over a frame's children sits on a child element, which
  takes the frame's values by `--m-stroke-*: inherit`.
- **Keys.** A key's selector is its time over the length; the first key holds from 0%, the last
  to 100%. The animation's timing is `linear`, and each segment's ease sits on the keyframe it
  starts from: `ease`, `ease-in`, `ease-out`, `ease-in-out`, `cubic-bezier()`, `steps(n, jump-*)`;
  Linear writes none. A spring is a `linear()` sampled every 60 fps frame (at most 120 stops)
  from `segment_progress` over its settle time: settling before the next key, a keyframe at the
  settle time carries the next value; cut by the next key, its `linear()` ends short of 1. A
  spring's stops are clamped where the evaluator clamps: 0–1 for a colour, which it mixes, and at
  a bounded number's bound. A cubic curve whose overshoot would cross that bound is written as a
  clamped `linear()` the same way, since CSS would extrapolate a value it voids (a negative
  size) or wraps (a closed path's distance). Visibility's keyframes step at their end (`steps(1, jump-end)`)
  whatever the eases say. Keys past the length never play, as the player leaves them out: the
  last key within it holds to 100%, and a track with none within it writes no stop, so the
  design shows. `get_motion` samples the same.
- **The static rule draws the design.** Every `var()` carries the design as its fallback, so
  *Copy as CSS* and reduced motion draw it.
  - Offsets go in `translate`, summed with the walk's own (`calc(-50% + var(--m-x, 0px))`).
  - Only when rotation or scale is keyed does the transform split, in `motion::compose`'s order:
    `transform-origin` at the layer's pivot (`geometry::pivot_point` over `query::local_box`),
    `rotate: calc(<design>deg + var(--m-r, 0deg))`, `scale: var(--m-sx, 1) var(--m-sy, 1)`, skew
    and flip left in `transform`, and a constant shift in `translate` so moving the origin to the
    pivot leaves the design in place. `split_box` and `split_picture`'s unit tests pin both
    against `compose`.
  - A turned box whose size is keyed but whose turn is not gets `transform-origin` at its design
    centre in px: CSS's default origin is the centre of the box as it animates, while the player
    and the playhead turn about the design box, so the box grows from its own top-left.
  - A path track writes `offset-path: path("…")` (`Walk::offset_path`, `motion::css_path`): the
    route in px from the element's own top-left, where browsers measure `path()`, shifted so its
    point at the design distance is the `offset-anchor`, the layer's pivot as drawn. The design
    then stands where it is, and every other distance moves it as `Pose::follow` does. A closed
    route is written open, its close a line back to the start, since CSS wraps a closed path's
    100% to 0% where the player ends on the closing segment's tangent. `offset-rotate` is `0deg`, or with `turn` `auto` less the design tangent (`auto -30deg`);
    `offset-distance: var(--m-path, <design>%)`. A layer drawn as a picture (`Placed::Picture`)
    leaves it out, and one whose path is gone or has no outline skips it, each reported.
    `code_motion_path.rs` pins it in a browser against the evaluator's pose.
  - Absolute properties set their design value on the element: `--m-op: 0.5; opacity:
    var(--m-op, 0.5)`, `--m-color: #ff0000; background: var(--m-color, #ff0000)`.
  - A layer with an opacity or visibility track is always written: the walk elides only hidden
    layers, and one a visibility track plays is written hidden at its design time. Its
    visibility track is left out instead, and reported, when it is hidden there and sits in a
    layout's flow (CSS would keep its room), is a component's use (which keeps the component's own
    visibility) or is drawn as a picture (which draws nothing while hidden).
- **Pictures.** A layer drawn as a picture takes transform tracks, its matrix split the same way,
  an opacity track only when its drawn opacity is 1, since the picture draws its opacity in, a
  visibility track and, as inline SVG, a trim track; every other track is left out. Keyed layers
  inside a picture are never walked, so their keys are left out. Each is reported.
- **A trim plays as a dash pattern.** A stroke with a trim or a trim track is a CSS blocker (*a
  trimmed stroke*, `Walk::stroke_blocker`), so its layer is written as a picture. For a keyed
  trim, `Walk::picture` hands the stroke to `svg::svg_at_zero` (`Defs::trims`), which lays it
  along the whole outline with `pathLength="1"` and
  `stroke-dasharray: calc(var(--m-trim-end, E) - var(--m-trim-start, S)) 2;
  stroke-dashoffset: calc(var(--m-trim-start, S) * -1)`, the design values as fallbacks; the
  picture's element sets both ends' design values, whichever is keyed, and animates the two. A
  registered property never takes a `var()` fallback, so with one end keyed on another layer the
  unkeyed end would otherwise read its initial value or a keyed ancestor's. The animated SVG's
  group does the same.
  `code_motion.rs`'s `a_trimmed_ring_at_rest_is_the_design` checks it in Chrome. Only the first
  drawn stroke's trim plays; `motion::trim_blocker` leaves out and reports a trim on any other
  stroke, a dashed one, one laid per side, one wearing heads (they would stay where the design
  puts them) and one on an outline of several subpaths (CSS restarts a dash pattern on each), and
  a trim on a layer written as a PNG.
- **A stop colour plays inside its CSS gradient.** `Walk::paint` writes a gradient fill with keyed
  stops through `css::gradient_through`, each keyed stop as `var(--m-stop-color, <colour>)` at
  every place the CSS ramp repeats it (a repeating ramp's pinned ends, a reflected ramp's mirrored
  half), and sets its design value on the element. Left out and reported: a gradient under its
  own opacity (the stop's value would not be the colour drawn), a gradient not drawn as a CSS
  gradient (its layer written as SVG or a picture), and a gone fill. `code_motion.rs`'s
  `a_keyed_stop_colour_plays_through_its_property` pins the CSS, and
  `a_keyed_stop_at_rest_is_the_design` checks the design at rest in a browser.
- **Left out and reported** besides: a fill track whose fill is not written as a plain colour; a
  shadow's spread, since `drop-shadow()` has none; a stroke, shadow or blur not drawn as a plain
  outline or border, a `drop-shadow()` or an even blur; corners not written as one radius; a size
  not written in px.
- **A visibility track is folded with its ancestors'.** CSS draws a visible element inside a
  hidden one, so a child's `--m-vis` keyframes are its own track and every ancestor's on the same
  timeline at the same delay folded into one, shown only where all of them show
  (`Walk::visibility_within`, `motion::all_shown`); its design value is folded the same way. The
  instance root whose clock the child plays on folds in by its main-side track whatever its
  list row's stagger, which that clock carries. An ancestor keying visibility on another clock
  (an instance's timeline around its inside, another row's stagger) cannot be folded in, and is
  reported.
- **The clock** is custom properties with the timeline's own (`Timeline::clock()`) as fallbacks:
  `animation-duration: calc(<length>ms / var(--m-speed, 1))`, `animation-delay: var(--m-delay,
  …)`, `animation-iteration-count: var(--m-iter, …)`, `animation-direction: var(--m-dir, …)`,
  `animation-fill-mode: var(--m-fill, …)`, and inside an instance `animation-play-state:
  var(--m-play, running)` (`Reads::Instance`). Nothing sets them on a screen, so a screen's
  timeline plays on load. **An instance root sets every one**, resolved from its clock over its
  main's timeline (`instance_clock`: `--m-delay`, `--m-iter`, `--m-dir`, `--m-speed`, `--m-fill`,
  and `--m-play: paused` for *Hold*), whenever anything inside it plays, so a nested instance
  never inherits an outer one's. A list row's `--m-delay` adds its stagger, except under *Hold*,
  and its `by_parent` animations wait the stagger in their `animation-delay` (`Motion::wait_ms`;
  *A list's stagger*). An instance root that sets them and is itself animated by the
  timeline around it never reads its own `--m-*`: animated by a screen, it writes that clock as
  fixed values (`Reads::Fixed`); animated by an instance's timeline, it reads `--p-delay`,
  `--p-iter`, `--p-dir`, `--p-speed`, `--p-fill` and `--p-play` (`Reads::Parent`), which its
  parent element sets as `var(--m-*, <the timeline's own>)` (`parent_clock`). A root held by two
  instances reads `--q-*` instead, alternating deeper (`passed_set`): a root that reads one set
  and holds such a root directly writes the other on its own element, so it never shadows the
  clock it reads.
- **A start on entering the view is CSS's `animation-trigger`** (`Motion::enters`). A main any use
  of which starts so (`trigger_name`: one of its set's timelines, or a use's own clock) has its
  root name a trigger, `timeline-trigger: --m-enter-<slug>-<id> view(block) entry 1px exit 100%`,
  in scope for its own layers alone (`trigger-scope`), and its rules read
  `animation-trigger: var(--m-start, <the timeline's own>)`. Each use sets `--m-start` with the rest of its
  clock, `<name> play-once` or `none`, passed on as `--p-start` or `--q-start` where the clock is.
  The name is the one variant's, which may hold a use of a sibling but never of itself, so no root
  inside takes over what the layers around it wait on. A component's file has each variant name its
  set's trigger beside its own, for a use whose own start is on entering the view, since that use may
  show any variant. A document with no such start
  writes none of it. A browser without triggers drops the declarations and plays
  as the page loads, so nothing stays hidden; the report says so. The delay counts from the
  trigger, a variant switched to after it fired plays at once, and a scroller with nothing to
  scroll fires as the page loads. `the_browser_starts_a_use_as_it_enters_the_view` checks a feed,
  the page and a feed that holds all of its content in Chrome, which has had triggers since 146.
- **Reduced motion.** The `animation-*` rules sit inside `@media (prefers-reduced-motion:
  no-preference)`, after the `@property` rules and before the `@keyframes`.
  `code::Options::reduced_motion_wrap` (on by default; `Target::export_with`) drops the wrap when
  off; Settings › General › *Code export* › *Respect reduced motion* sets it
  (`Prefs::code_motion_wrap`, on). The fidelity check runs Chrome with `--force-prefers-reduced-motion`, so its shot
  is the design at rest.
- **The report**: `report.txt`'s *Motion:* list (`CodeExport::motion`) opens with one line per
  screen (*frame “Landing”: 1 track, 1 instance clock, written as 1 @keyframes, played on load*)
  and per main written as a component (*main “Liked”: 1 track, written as 1 @keyframes, played on
  each use's clock*), then each layer's sampled, cut, approximated or left-out tracks and why.

### Scroll-driven timelines in code

- **A scrolling frame is a scroll container** (`Walk::scroll_container`): a frame whose
  `LayerPlay::scroll` is not `None` writes `overflow: hidden auto` (vertical), `auto hidden`
  (horizontal) or `auto` (both), and `scrollbar-width: none`, since the canvas draws no
  scrollbar. When a timeline follows it, a use's main's among them, it names
  `scroll-timeline: <name> block|inline`, the
  name `--m-<slug of its name>-<its id>` (`scroll_timeline_name`; the id keeps two frames of one
  name apart), and the screen's page root brings every such name into scope (`timeline-scope`)
  so layers outside the frame read it.
- **A clipping frame is `overflow: clip`, never `hidden`**: a hidden box is a scroll container,
  and a use's `view()` or `scroll(nearest)` follows the nearest one, so a clipping list inside a
  feed would hold every use at its first key.
- **What a timeline follows** (`css_motion::Follows`, on each `Motion` and its `beside`;
  `Follows::of`, in `code::motion`):

  | Drive | `animation-timeline` | `animation-range` |
  | --- | --- | --- |
  | Scroll, the screen's own | `scroll(root block)`: a code export page is one screen, so its scroll is the page's | `<from>px <to>px`, units on both ends |
  | Scroll, on a main | `var(--m-scroll, scroll(nearest block))`: the scroller its use names | the same |
  | Scroll, a named frame | the frame's scroll timeline | the same |
  | View, on a main | the main's view timeline, `--m-view-<slug of its name>-<its id>` (`view_timeline_name`) | `<range> 0% <range> 100%` (`entry 0% entry 100%`) |

  A use of a main following the scroll sets `--m-scroll` to the scroller the player picks for it
  (`use_scroller`): the nearest scrolling frame above the use, whose scroll timeline it then
  names on that frame's axis, or `scroll(root block)` for the page. Read from the layers' own
  elements, `scroll(nearest)` would find a scrolling frame inside the main, or a sideways
  carousel's empty block axis. A use nested in a main with no scroller between sets nothing and
  inherits its enclosing use's, so a use of a main holding such a use sets `--m-scroll` too,
  whether or not its own main follows the scroll.

  An in-view main's root names `view-timeline: <its name> block`: an instance root written inline,
  or the main written as its component, so a use sets nothing. Each main names its own, so an
  in-view root nested in another in-view use names its main's timeline while the tracks it takes
  from the use around it (`by_parent`) read that use's, as the player poses them with the outer
  use.
- **Held at the design and reported**: a timeline following a frame that is gone or no longer
  scrolls, and one in view on anything but a main. A main's timeline naming a frame is written to
  follow each use's nearest scroller, and reported. A list row under a scroll keeps no stagger
  (*Stagger left out: the rows follow the scroll*).
- **A layer's scroll effect plays the same way** (`Walk::scroll_child`): one animation,
  `<class>-scroll`, from its start values to its end values on its frame's scroll over
  `<from>px <to>px` (a range run backwards swaps its ends), the frame named as a scroll timeline
  when the effect names one (`effect_frame`), else `scroll(nearest block|inline)`. It animates
  CSS's own `opacity`, `translate`, `rotate` and `scale`, which compose outside `transform` about
  the box's centre as the player's patch does, and over the layer's opacity as the patch replaces
  it. On a layer that also plays a timeline it joins that rule's lists (`Motion::beside`); when
  the timeline already sets `translate`, `rotate`, `scale` or the origin, a moving effect is left
  out and reported. Reduced motion keeps it, as the player's *Reduce motion* holds timelines
  only: like a pin it is `Motion::layout`, written outside the wrap.
- **A pin undoes the scroll on the frame's own timeline** (`Walk::pin`): a *Fixed* or *Sticky*
  child of a scrolling frame animates `translate` from 0 to the content's reach (a bound past the
  furthest the frame scrolls, so one px per px of scroll is exact) on `scroll(nearest block)`
  (`inline` across), over that reach from 0 for *Fixed* and from where the child is placed for
  *Sticky*, as the player's `scroll_shift`. The walk places children absolutely, where `position:
  sticky` does nothing, so the scroll timeline is the one way to write it. A pin is layout, not
  motion (`Motion::layout`): the sheet writes its part of a rule alone in its own `@supports`
  outside the reduced-motion wrap, before the wrapped whole, so reduced motion keeps it, with the
  `timeline-scope` of any named timeline it follows. Beside the child's scroll effect the pin
  is the later animation in the rule and composites by adding (`animation-composition: replace,
  add`, in `all_decls`), so the effect's move and the pin sum over both ranges as the player's
  patch adds them; two `translate` animations would otherwise replace. Reported and written as
  scrolling: a frame scrolling both ways, a child whose timeline already sets `translate`, and
  one playing both a timeline and a scroll effect (a rule holds two lists at most).
- **The scroll is the clock** (`clock_decls`): `animation-duration: auto`,
  `animation-timing-function: linear`, `animation-fill-mode: both`, the timeline and the range;
  no delay or repeat. A use of a main whose timeline follows the scroll or the view sets no
  clock (`instance_clock`), and its tracks count toward the main's report line, not the
  screen's. The keyframes are those a timeline over time writes. The sheet writes
  longhands, never the `animation` shorthand, so nothing resets the timeline after it; in a rule
  played by two owners, a longhand one leaves out takes its initial value in that owner's place
  in the list (`all_decls`).
- **Only where the browser can** (`css_motion::sheet`): every rule whose motion or `beside` follows a
  scroll sits inside `@supports (animation-timeline: scroll())`, the `timeline-scope` rules first,
  itself inside the reduced-motion wrap when that is on. Elsewhere the static rule draws the
  design.
- **The report's lead line** says what drives it: *played with Feed's scroll from 0 to 600 px*,
  *with the page's scroll*, on a main *with each use's nearest scroll*, or *as each use enters
  view* (*while each use crosses the view*, *as each use leaves view*, *while each use is fully in
  view*). A frame scrolling both ways that a timeline or effect follows gets *Feed scrolls
  sideways and down; what follows its scroll follows it down*, and the motion list ends with
  *Browsers without scroll-driven animations, and reduced motion, show the design* whenever a
  timeline follows a scroll or a view, and *Browsers without scroll-driven animations show the
  design* where only scroll effects do.
- **Checked in Chrome**: `code_motion_scroll.rs`'s `the_browser_plays_the_scroll_as_the_evaluator_does`
  scrolls a feed to 0, 150 and 300 px and compares the header's opacity with `motion::pose` at
  the matching time, and `the_browser_plays_a_use_entering_view_as_the_evaluator_does` scrolls a
  use a quarter, half and three quarters of its way in and compares with `ViewRange::progress`.
  Firefox 161 supports `timeline-scope`, `animation-range` and `view()`, and plays the same three
  cases (a named feed's scroll, the page's, a use entering view) at the evaluator's numbers.

### Animated SVG

An SVG whose spec asks `ExportSpec::motion: SvgMotion::Animated` plays its layers' timelines in
CSS inside the file, so it moves with no script wherever it is shown, `<img>` included
(`svg/motion.rs`, which plans what the file plays). Only `svg::svg_spec` and the CLI's
`svg::svg_moving` animate; *Copy as SVG*, the PDF's SVG and code export's inline pictures stay
still. `svg::animates` says whether anything under a spec's subject moves.

- **The CSS is code export's.** The `<style>`, inside CDATA (`@property`'s `syntax: '<length>'`
  is markup to XML), is `css_motion::sheet(rules, wrap: true, inherit_all: true)`, one rule per
  keyed layer's class: the registrations, the rules under the reduced-motion wrap (always on
  here), and code export's keyframes, clock (`Reads::Fixed`) and property names. Every custom
  property is registered `inherits: true`, since a layer's group sets them and the painted
  elements inside read them. Which tracks play is `css_motion::scope`, as for code export, and a main's own timeline plays when
  the file is drawn from inside it.
- **Each keyed layer is wrapped, outermost, in `<g class="m<id>" style="…">`**: outside its blend
  and filter wrappers, so the pose carries its shadow. The class, from the node id, names the
  rule and the keyframes (`m<id>-x`), so two files inlined in one page agree.
- **The pose is a CSS `transform`** on the group (`transform-box: view-box; transform-origin: 0
  0`): translate by the offsets, then about the pivot (`design * pivot`, in the parent's space)
  rotate, and scale along the layer's own axes wrapped in the design turn — `motion::compose`
  laid over the design. A parent transform that is not identity conjugates it with `matrix()`.
  Its numbers are written at four places (a matrix at seven significant digits) whatever the
  file's precision, since the pivot and the turn are undone inside the same transform. On an
  instance root with two owners `--p-*` and `--m-*` add in `calc` and scales multiply, as
  `Pose::combine`.
- **Opacity and visibility ride the group.** A keyed layer's markup is drawn opaque and the group
  carries `opacity: var(--m-op)` (two owners multiply, the design on the one around), with an
  `opacity` attribute as fallback; a blended layer's sits on its blend wrapper instead, since a
  group below opacity 1 isolates what blends inside it. Visibility is `visibility: var(--m-vis)`, folded with the
  ancestors' visibility tracks in the file on the same timeline (`motion::all_shown`), its design
  too, so a keyed child of a menu hidden at its design is hidden with it at rest; a layer a
  visibility track hides at its design is written, `visibility="hidden"`. It follows the code
  export's rule: an instance root keyed by both owners folds no ancestor into its main-side track,
  which plays on its own clock, and an ancestor keying visibility on another clock is reported in
  `held`.
- **Every variable's design value is set on the group**, so at rest and under reduced motion the
  file draws the still picture; the attributes stay for a reader that takes no CSS.
- **Paints.** A keyed solid fill's or first stroke's colour adds `fill: var(--m-color);
  fill-opacity: 1` (the alpha rides the colour); a keyed width `stroke-width:
  var(--m-stroke-width)`, times the factor an aligned stroke is written at; a keyed trim is the
  dash pattern (`Defs::trims`, *A trim plays as a dash pattern*). Several styles on one element
  merge into one attribute (`svg::one_style`). A keyed gradient stop's `<stop>` sits in `<defs>`
  outside the group, so it wears the layer's class itself and reads `--m-stop-color`; only a
  ramp written stop for stop plays (sRGB mixing, not a sweep).
- **Held at the design**, each in `svg::Export::held` as `Layer: property`: size, radius,
  shadows, blurs and paths; a colour under `currentColor`; a width or trim under outlined
  strokes, or on a stroke the file writes as filled ink (two caps, a width profile); a trim
  code export would not write as a dash pattern (`motion::trim_blocker`: heads, several
  subpaths, dashes, per-side strokes); a fill that is not a visible solid; a stroke past the first; a layer whose keys play
  on no timeline, or on one that follows a scroll or a view, since a picture has no scroll. One
  that starts on entering the view plays as the picture is drawn.
  Nothing inside a pattern's tiles moves.
- **Browsers.** Checked in Chrome, Safari and Firefox, as `<img>` and inline: at a frozen moment
  the offsets, an interpolated colour and opacity, a stop's colour and a visibility key match the
  expected values in all three, so `@property` interpolates inside `<img>`.

### React and Vue

- **Each component's CSS module or scoped style holds its own** `@property` rules, animation rules
  (inside the reduced-motion wrap) and `@keyframes` (`react_of_with` and `vue_of_with` take
  `Options`). The main written as a component plays its own timeline on its use's clock
  (`Reads::Instance`). Keyframe names are unique in the file.
- **A use sets the clock whenever any variant of its set has tracks**, since it may show any of
  them. A setting the instance leaves to the timeline is written `initial`: each variant's `var()`
  falls back to its own timeline's, and an outer use's value is still shut out. A use's placement
  rule carries the `--m-x` and `--m-y` its root animates in its `translate`.
- **An instance with only its own clock and `by_parent` tracks stays a component use**:
  `why_inline` does not count either as an override. Nor does it count a reaction, an export
  setting or a layer play other than its scroll, pin and scroll effect, which code export never
  writes, so an instance holding the *Change state* that switches it is still a use. An instance
  whose own scroll, pin or scroll effect differs from its main's is its layers, as the
  component's file would leave them out.

### Variants and states

- **A merged set collects each variant's motion per element** (`Element::motion_alts`). A
  variant's timeline plays under `.<variant root class> .<element>`; a variant playing nothing
  where another does writes `animation-name: none`. `motion::split_roots` gives a variant its own
  root class when it shares one with a variant that plays differently. The default's motion is
  written under every class an element wears for a variant with no motion of its own, so a
  variant that differs only in its rules still plays it.
- **An interaction state's timeline plays under the selectors `code::states` writes**, live and
  forced (`Element::state_rules` the one source), reading the use's clock, inside the wrap.
  `states::diff` records an element whose motion differs from rest's.
- **Plain HTML has no script to switch a variant**: a variant with a timeline reached only by
  *Change state* is left out and reported (*Like button: Liked is reached only by Change state;
  its timeline is left out of plain HTML*, `motion::unswitched`).

### State transitions

- **A set's timing is the first non-instant *Change state* into one of its variants**, by holder
  id (`motion::state_transition`); others with other timing are reported. With no such *Change
  state* there is no transition. Interaction states get none, as the player switches them at once.
- **`transition` lists the properties its variants set differently**, never custom properties,
  `animation*`, `display` or a property a timeline drives. A spring is its settle time and a
  sampled `linear()`. It also animates a hover change to the same property, a known
  approximation.
- **A layer only some variants draw fades in** from `@starting-style { opacity: 0 }` with
  `transition-behavior: allow-discrete`. There is no exit fade: React and Vue unmount it. A switch
  to a variant keeping a tree of its own jumps and is reported.
- **The switched-to variant's timeline waits** `calc(var(--m-switched-<component>, 0) *
  <transition>ms + var(--m-delay, 0ms))` unless its start is *with the transition*. The default
  variant and interaction-state variants never wait. The component's root sets
  `--m-switched-<component>: 1` once one of its variant props has changed since it mounted (a
  `useRef` in React, a `watch` in Vue), so a use showing the variant from the start plays at once,
  as the player waits only on a switch. The property is named per component so a nested
  component never reads its outer one's.

### Two owners in code

- **The timeline around an instance root animates registered `--p-x`, `--p-y`, `--p-r`,
  `--p-sx`, `--p-sy` and `--p-op`; its main's animates `--m-*` on the root's clock.** Both go in
  one rule with parallel `animation-*` lists. `--p-*` exists only for a property that combines
  (`Property::combines()`); any other has one owner and animates its `--m-*` from either side.
  Offsets and turns add in `calc`, scales multiply;
  with both keying opacity and D the design's,
  `--p-op: D; --m-op: 1; opacity: calc(var(--p-op, D) * var(--m-op, 1))`.
- **Left out and reported**: two owners on a React or Vue use (the use is one DOM element), a
  `by_parent` fill track on a use, and a use wrapped in a mode element (only its clock is set).
- **Known approximations**: with both owners keying opacity, while only the main's plays the
  element shows D × its value; a rotation track on a main's root composes approximately on a
  rotated use.

## Play

`mastik_play::timeline` plays screen and instance timelines in the prototype player, and so in
the exported page and a take's video (`play.md`).

- **A pose is drawn, never committed.** Each frame evaluates every shown owner's tracks as a
  closed function of play's clock (`timeline_at` → `pose` → `motion::compose` about the pivot,
  over where layout placed the layer) and draws them as `Scene` patches: transform, opacity, and
  every other keyed field written by `keying::value_ops` over the layer's resolved paint and
  effects and laid-out size and radii, the same writer the editor settles with (`Player::posed`):
  fills, strokes, shadows, blurs, radius, size and visibility; a path's share goes into the
  transform (`pose_now`, `keying::follow`). They go down first, so smart animate, scroll and drag patches draw over
  them. The copy keeps the design, so a take replays a timeline as it replays everything else.
- **Owners in play are top-level frames and instance roots** (`find_tracks`, run again by
  `prepare` after a live edit). A layer's owner is the nearest instance root at or above it, else
  its top-level frame (a screen or an overlay). An instance root plays the timeline of the main it
  shows (`component::main_of`) on its own clock (`InstanceClock::over`). Its `by_parent` tracks
  belong to the owner around it, and a root keyed by both takes both poses combined
  (`Pose::combine`). A main's own layers on the page draw their design. A list row's stagger is
  taken off its owner clock's elapsed time (`timeline_ms`'s `late`): the owner's own, plus the
  row's for its `by_parent` tracks (*A list's stagger*).
- **Clocks are kept by owner id** (`Timelines::clocks`), so a re-clone after a refused live edit,
  or a `rebase`, keeps them running. The re-clone cuts every move short, so a clock still waiting
  for one starts then. An owner an edit removed loses its clock. `timelines_due`
  reads each owner's clock (delay, speed, passes) and keeps play ticking past its run by the
  largest stagger among the layers it poses, so a list's last row finishes. A held one redraws
  once, as its delay runs out, and never over a stagger, which leaves it unmoved; a
  scroll-driven one asks for no frames, since time moves nothing.
- **A scroll-driven owner's time is its scroller's** (*Scroll-driven timelines*): `length ×
  clamp((offset − from) / (to − from), 0, 1)` (`Player::scrolled_share`), in view
  `ViewRange::progress` of the use's drawn root, its box in world space with strokes left out
  (CSS's border box), against its scroller's view, measured by its box too
  (`Player::in_view`): the nearest scrolling frame above the use (`scroller_above`), else the
  stage. The clock is not read, though the owner still holds a clock entry to be shown, and a
  list's stagger is ignored. A named frame gone or not scrolling holds the design, as a scroll
  effect's does; a frame named on a main is resolved to the use's own through
  `prototype::resolve_target`. The screen's own scroll is the stage's: the window gives
  `Player::set_stage_scroll(offset, view)` every frame from `Playing::stage_y`, in the screen's
  units with the room's height, so under *Fit* it holds at 0, at *From*. The exported page does
  the same from its stage's `scrollTop`, passed to `frame` and read against the last frame's
  placement, once a frame has placed the screen shown (`placed_screen`), and its stage's `scroll`
  event wakes a frame. A take records the stage's scroll as an
  input, so its replay, GIF and MP4 included, draws the same poses (`play.md`, *Takes*). A screen shown again
  reads the offset it opens at, held to what it can scroll the moment it is shown (`show`), so
  smart animate lands on the poses the shell's next frame draws.
- **A use that starts on entering the view waits** (`Clock::Waiting`) and is looked for whenever
  time, an input or the stage moves (`start_shown`), so a take replays the moment. One that shows
  at the first look starts from when it could have, the end of the move that showed it; one that
  did not starts when it is seen, and until then asks for no frames, since only a scroll brings it
  in. Against the stage it is not looked for until the window has told the stage since the screen
  was shown (`Timelines::stage_told`): both shells tick before they tell it, and the numbers left
  are the last screen's. Until told it asks for a frame. In an overlay, outside a scrolling frame,
  it shows at once, since the stage never scrolls an overlay. A list made again in play takes a
  row that already shows as having entered with the frame, so an edited table never replays what is
  on screen (`take_up_timelines`).
- **Showing a frame starts its timeline from 0, and every instance's in it**: a navigation, an
  overlay opening, a flow's or the run's start, a fall-back to the start. There is no trigger
  setting and no *Play timeline* action, and GIF and video fills keep their own clock. Each owner
  starts when the transition showing the frame ends (`motion::duration` of its timing), or at
  once under its own *with the transition* (an instance's through its clock) or an instant
  transition. Until then a screen shows the first key; after the run it holds the last key
  (`Timeline::clock`, `Ends::Both`); an instance's *Before and after* says its own.
- **An instance switching variant restarts its clock and those inside it** (`restart_instance`):
  at once from `switch_to`; after the morph from a *Change state* with a transition, unless the
  start is *with the transition*. Hover, focus and press reach their variants through the same
  switch.
- **Leaving a frame stops its timeline and its instances'.** Each clock freezes (`Clock::Left`),
  holding its pose while a transition still draws the frame leaving, and is dropped once its
  top-level frame is no longer drawn; showing the frame again replays from 0. An overlay's
  timeline does not reverse when it closes.
- **Smart animate never reads a track.** The end's paired layers drop their poses and morph
  between stored designs, but each starts where the frame left drew it, pose included
  (`look_drawn`, which `capture_state` also reads for a change of state), so a screen left
  mid-timeline morphs from what was on screen. Its end is taken once the shown frame's clocks have
  started (`Smart::land_on_poses`, for a navigation and a change of state alike), so a timeline
  waiting for the move is morphed to its first key rather than to the design it would jump from.
  Unpaired layers fade or slide from their posed opacity and transform.
- Keys past the timeline's length are left out before sampling (`eval::played`), by the player,
  the canvas's playhead and the design-time settle alike, so a shortened timeline is drawn and
  stored as it plays; a track whose item (fill, stroke, effect) is gone is skipped.
- **Hit testing follows the pose** (`motion_delta`, taken back in `walk`), as it follows a
  scroll effect (about the centre the pose moved), its size (`size_now`, read by `hits`), and its
  visibility (`shown_now`): a layer its track shows is hit, one it hides is not, and one a width
  track grows is hit over the grown part. A scroll effect and a scrolling frame's offset move
  along the parent's axes, as the renderer draws them, so under a scaled or turned ancestor
  `walk` carries both into the world through the parent's world transform
  (`child_offset_world`).
- **Reduced motion** (`Input::ReduceMotion`) holds every timeline at its design: no patches,
  nothing animating, scroll-driven ones too. A take records it at its start and whenever it is
  given, and `restart` keeps it. `Player::has_timelines` answers whether there is anything for it
  to hold, scroll-driven owners counted. The app's
  player bar and the exported page's bar each carry a *Reduce motion* switch, starting from the
  system's setting (`prototyping-player.md`, `prototyping-export.md`).

## Editor

### Motion mode

- **Motion mode adds to design mode and replaces nothing**: the timeline panel and its Key
  popover, the instance's *Motion* card, the *Motion path* card, Transform's *Scale* keying at the playhead and key marks on
  fields. Its top-bar switch
  (`icon::MOTION`) sits after undo and redo with a rule each side, before Prototype mode and
  *Play*; it and Prototype mode exclude each other, since Prototype mode swaps the inspector's
  cards. Turning one on while the other is on says both in one status sentence (*Motion mode on,
  Prototype mode off*, *Prototype mode on, Motion mode off*).
- **Its state is the session's, never saved** (`motion::Motion`, and whether it is on in
  `EditorSession::workspace`): the scope, the playhead in
  ms, playing, *Auto-key* (off at first), *Onion skin* (off at first), what a resize keys, the
  picked keys, the panel's focus and the opened rows.
- **The scope follows the selection**: the scope of the first selected layer that has one
  (`keying::scope_of`, `is_scope`), kept while the selection has none, dropped once it stops being
  one. For a layer inside an instance it is that instance, and the panel shows the instance's view
  of its main's timeline (`keying::timeline_of` answers the main's settings).
- **Onion skin** draws each selected layer on the scope's timeline again, whole and faded, where
  the timeline draws it at its nearest two key times before the playhead and after it, over every
  track of its side: 30% for the nearest key's copy and 15% for the next
  (`motion::onion_times`, `motion::onion_ghosts`, `motion::ONION_ALPHA`). A copy is the layer
  posed by the playhead at that time, children, size, fill and opacity included
  (`mastik_render::ghost_posed`), its root placed as `motion::local_at` places it, path and other
  owner included. It hangs under the parent as drawn now, just below the layer, the farthest copy
  lowest. A key at the playhead is the layer as drawn, so it gets no copy. The copies are view
  artwork like the chrome ghost (`RenderOverrides::set_onion`): installed every frame by
  `MastikApp::draw_canvas`, built again only when the document, scope, playhead or selection
  moved, and never in an export.

### The playhead

- **The playhead is view state.** `motion::playhead_ops` poses every member of the scope at the
  playhead, and each nested instance's inside on its own clock as if shown that many ms ago
  (`instance_ms`), recursively, an instance root's two poses combined; a use of a main that plays
  as it scrolls or comes into view is held where the player has it on an unscrolled screen,
  whatever the playhead (`unscrolled_share`); a list row's own clock and
  its `by_parent` tracks run its stagger behind the playhead. Each pose is laid over where layout
  places the layer (`Resolved::used_local`), as the player's is, and a layer it leaves alone is
  measured there too (`playhead_world`), never at its stored transform. It is built without the
  follows a commit owes and never committed; a scrub is never an undo step. `EditorSession::refresh_playhead` rebuilds it when the playhead, the scope or the document
  moves. Every layer it gives a transform is passed as posed
  (`RenderOverrides::from_transaction_posed`, `playhead_posed`), so the preview's flex pass never
  re-lays it in its slot: an in-flow item the playhead moves and turns or scales is drawn as the
  player draws it, its offset kept and its turn about its pivot. The onion skins pass theirs too.
- **It is a standing preview under every gesture's.** `set_preview` and `set_session_preview`
  lay their transaction over it (`under_playhead`), and `clear_preview` falls back to it
  (`playhead_overrides`), so ending a gesture never drops the pose. `clear_preview` poses the
  scope again first (`playhead_now`): a commit clears the preview, and the old layer would draw
  the new design under the old tracks for a frame. A gesture's preview is drawn
  as its commit will key it (`motion::preview_ops`: the rewrite below with throwaway ids, each
  layer it keys drawn at the playhead under its new tracks); a text session's is drawn as it
  stands.
- **Hits follow the pose**: `canvas::hits_at` runs `query::hit_test_posed`, which tests each
  layer, and each frame clipping it and mask cutting it, with the pointer carried back by the
  pose of its nearest moved ancestor (or itself), and reads visibility as the playhead shows it
  (`EditorSession::shown_at_playhead`). So children are picked where they are drawn and
  `hit_test`'s rules hold on the drawn page: a locked layer, or one the playhead hides, takes no
  click; a clipping frame cuts what it draws outside it; a copy answers as its list. A width or height
  pose is tested at the stored size. The inspector reads the layer as drawn, several layers' box and
  shared angle too (`EditorSession::on_drawn`), and `place_at` carries a
  placement onto the committed layer in its parent's space, past any posed group between it and the
  frame (`EditorSession::world_of_placed`). A layer drawn flattened, keyed to scale 0 there, has no
  such space to come back from, and takes the move alone. A resize handle carries
  the pointer back the same way (`unposed_point`), and Align, Flip and Distribute are worked out
  on the document as drawn, each move carried back onto the committed layer as the same change
  (`EditorSession::as_drawn`), so they act on the boxes the person sees. What they measure is
  read there too: the align target, the visual centres, a set's placed origin (kept on the drawn
  box after a Flip), and a multi-selection's resize box, whose handles stand on the drawn set.
  A marquee and a lasso take layers where they are drawn too: each box and its clip as the
  playhead places them (`playhead_bounds`, `playhead_clip_box`), a lasso's loop carried onto the
  committed layer (`unposing`), visibility as the playhead shows it, and a frame held whole by its
  drawn box.
- **Snapping follows the pose too** (`EditorSession::playhead_bounds`): a layer the playhead
  poses, and everything under it, is a snap target where it is drawn (`canvas::shape_targets`),
  and a move's own box starts from where the playhead draws the selection (`snapped_move`). The
  frame a move lands in is judged from there too (`move_destination`), or a layer keyed far
  from its design would leave its frame when its stored place moved out of it.
  Point snapping, outlines and baselines still read the stored geometry.

### The commit-door rewrite

`motion::rewrite` runs first in `commit_inner` while Motion mode has a scope, so every pass after
it reads the design it really changes. It takes the layers on the scope's timeline that the edit
transforms or resizes, or whose absolute fields it writes (opacity, visibility, fills, strokes,
effects, size, corners), if they have tracks or *Auto-key* is on. An agent's edit
over MCP (`Origin::Mcp`, or any commit made while an MCP call is answered, `run_script`'s
included) is never rewritten: it names its keys itself (`set_track`), and the person's playhead
is not its. Nor is a reset or a push, which puts stated values back: every door that commits one
goes through `MastikApp::past_rewrite` (the Component card's reset, the context menu's *Reset
instance*, *Reset <property>* and *Restore children*, a fill's, stroke's or effect's ↺ and ghost
row, and *Push to main*). Nor is a layer whose tracks the transaction writes, or any layer when it writes the scope's
timeline: that is the panel's own key edit or re-derivation (a key drag, *Clear keys*, *Move
design time*, a track reset), which states the tracks and the design both, as `keying::settle`
already assumes.

- **An edit at the playhead is read as a change to the committed layer laid on the drawn one**:
  the canvas's tools edit the committed layer. The result is decomposed into offset, rotation
  (turns kept, the nearest turn to the track's) and scale about the pivot.
- **A component with a track takes a key at the playhead**; one without changes the design, as
  outside Motion mode, unless *Auto-key* is on, the playhead is off the design time and the
  property is keyable. A new track's first key is the design's own at the design time.
- **An absolute field is compared with what the playhead draws.** Each property the edit writes
  is keyed where it differs from what is drawn, if it has a track or *Auto-key* may make one, and
  the design keeps its design-time value. A fill edit reaches each of a gradient's stop colours
  too (`written_properties`), so the picker's edit of a keyed stop at the playhead keys it. A
  property that does not combine and that the other owner keys is left alone.
- **A resize keys what the header's resize toggle says.** Under *Scale* it keys scale off the design time,
  on a layer with a scale track or under *Auto-key*, and the box keeps its design size; what a
  photographic resize (the canvas's Scale tool) scales with the box (strokes, effects, the
  radius, type, layout and guides, `scales_with_box`, and an icon frame's art,
  `Out::art_of_scaled_icon`) keeps its design values and takes no key,
  since the scale key draws it scaled. Under
  *Size* it keys the width and height it changes, and off the design time the box keeps its design size and
  pivot; a move that holds an edge, or an `Alt` resize about the centre, keys the matching X or Y
  offset. A width or height that already has a track takes a key from any resize not turned to
  scale.
- **An instance root keyed by both owners is drawn with its main's pose on its clock**
  (`other_pose`, as the playhead draws it), in the rewrite and in a gesture's preview alike. The
  edit is read off what is drawn and keys only the scope's side: offsets and turns less the
  other's, scales and opacity divided by the other's. In the instance's own view the other is
  the timeline around it, drawn at that timeline's design time, where the rest of the canvas
  stands; the playhead draws the root the same way.
- **A layer on a path is read the same way**: the path's share (`keying::along`) joins the other
  part the edit is read against, so a move at the playhead keys X and Y offsets on top of the
  path.
- **Then the offsets are re-zeroed at the design time**, the design moved by what they said there
  (`keying::normalize`, `keying::settle_node`), so at the design time a key and the design move together.
- The step is *Key Card x*, *Key Card* for several properties of one layer, or *Key 3 layers*,
  under `icon::KEYFRAME`.

### Key edits

Each is one step, every layer it touches settled by `settle_node`. Every key edit below, the Key
popover's *Value* and ease, and MCP `set_track` and `set_timeline` settle through `keying::settle_checked` (the app's `motion::settled`), which does two things
beside it. It refuses, by `set_timeline`'s rule (`keying::design_breaks`), a track the edit
changes that no design could hold at the design time: a scale off 100%, or an x or y off 0 on a
layer its layout places. The status line says why and names the layer. And on a main root it
moves each instance by what the re-zeroing moved into the main root, counting only the offset
and rotation tracks that instance follows, or gains as a new track of the main's where it has
none of that property of its own, in its own parent's space and about its own pivot
(`keying::carried_to_instances`): a root's placement never follows, so every instance plays
where it did. A nested copy is not moved, since its place follows its source's.

| Edit | Door | What it does |
| --- | --- | --- |
| `toggle_key` | a field's key, a track row's key, a colour's or the eye's field menu | No track: one keyed at the design time and the playhead with what shows now. A key at the playhead: removed. Otherwise one added there with the track's value |
| `key_tracks` | `F6` | A key at the playhead on every track the selection has; with none, the status line says to key a field first |
| `clear_keys` | `Shift+F6`, `Delete` in the focused panel | The picked keys, or else the selection's keys at the playhead |
| `move_keys` | a drag in the lanes, the arrows | The picked keys moved as a group by one delta, which stops where the earliest would pass 0 or the latest the length, so the group keeps its spacing; a key landing on an unpicked one replaces it; `Alt` copies |
| `set_key_times` | the Key popover's *Time* | Every picked key taken to one time; two picked keys of one track land as one, the last winning. Shares `move_keys`' body (`shift_keys`) |
| `retime_design` | the header's design time | Every keyed value in the scope re-derived in the same step, so the stored design becomes what the timeline shows there, a main's instances carried as above |
| `scale_keys` | Transform's *Scale* | Scale x and y keyed together at the playhead |

### The timeline panel

- **The app's first bottom panel**, `egui::Panel::bottom("timeline")`, drawn after the side panels
  so it spans the canvas only, under the inspector's floating cards. Resizable, at least
  `panel::MIN_H` (160), 220 at first. Not drawn in focus mode or a compare. Its top edge lights as the layers panel's does, after the same dwell
  (`ui::panel_edge`). Its content takes the whole dragged height, or a panel with little
  in it would store its content's height and spring back on release. It covers the canvas
  rather than pushing it: when only the canvas's bottom edge moves, `canvas_ui` shifts the
  centred camera by half the change, so the world at the canvas's top stays put.
- **The pointer decides whether the cards or the timeline are in front** where the cards cover
  the panel's right end (`MastikApp::timeline_front`, read by `inspector_panel` against the
  `timeline_rect` that `timeline_panel` sets). In the panel where no card covers it, the timeline
  is in front: the inspector's column stops at the panel's top. Outside the panel the cards are
  whole again. Over a card that covers the panel nothing changes, so a pointer coming down the
  cards into the part over the panel keeps them whole. Nothing swaps while a pointer button is
  down.
- **The header** (`timeline_header`) is one row centred in a band `ui::CONTROL_H` + 12 tall
  (`HEADER_H`), with no item spacing down to the rule under it, so the row has 6 pt above and
  below. Left to right:
  - *The crumb*, in the names column at the names' own inset (`CARD_MARGIN_X` + `NAME_LEAD`): a
    `ui::crumb` of the owner and the selected layer in `text::muted()`, or *No scope* with no scope,
    the body's empty note saying what to select.
  - *The controls*: play / pause, *Loop* (the timeline's repeat, once or forever; its tooltip
    names the repeat, an *n times* one included, and what a click makes it: *Plays 3 times — click
    to play forever*, *Plays forever — click to play once*), the playhead's
    place, the length menu, a `ui::rule`, then three toggles: *Auto-key* (`ui::field_button` with
    `icon::RECORD`, the Danger face while on), *Onion skin* (`icon::ONION_SKIN`, On while on) and
    what a resize keys, a two-glyph `ui::segmented` of `icon::RESIZE` (scale) and
    `icon::ARROWS_OUT` (size), the glyphs the canvas names its Scale and Resize steps by.
  - *The settings*, against the right edge: the scroller (under a scroll only),
    the fps snap (*60 fps*, *30 fps*, *No snap*), the design time (its face *Design at the start*,
    *at the end* or *at* a place; its rows *At the start*, *At the end*, *At the playhead, <place>*)
    and *Plays*. Each is a text-and-caret menu (`header_menu`: `ui::menu_head`, the top bar's zoom
    and view head, opening an `egui::Popup::menu`), not a `ComboBox`.
- **The length is a menu** (`length_menu`) whose face is the length (*1.00 s*): a *Length* field in
  seconds over the presets 1, 5, 10 and 25 s (`LENGTH_PRESETS`), as the zoom menu holds a field
  over rows. A length short of the design time takes the design time to its end, re-deriving
  every keyed value there in the same step as moving the design time does, and refused in its
  words where a track could not be held there.
- **In an instance's scope the timeline's settings** (loop, the length menu, the scroller, fps,
  design time, *Plays*) are disabled, *The timeline's settings are <Main>'s; set how this instance
  plays it on its Motion card*. There, on a main that plays in view, a use with no scrolling frame
  above it and on a screen no taller than its device stands at its first key, and the crumb's tail
  is *No frame above it scrolls* (`scrolls_above`).
- ***Plays*** (`plays_menu`) says what the timeline follows: under an *Over time* eyebrow
  (`ui::menu_eyebrow`) *After the transition*, *With the transition* and *On entering the view*
  (noted *a main's*, and disabled on a screen, *Each use of a component starts as it scrolls into
  view. Make this a component to use it*), then after a separator
  *With the scroll* and *In view* (noted *a main's*). *With the scroll* is disabled, *Nothing on
  this screen scrolls*, on a screen with no scrolling frame inside that does not overflow its
  page's device; a main may always. *In view* is disabled on a screen, *In view follows each use
  of a component as it scrolls past. Make this a component to use it*. A new scroll drive takes
  the screen's own scroll from 0 to how far it overflows its device (`screen_overflow`), else the
  first scrolling frame inside from 0 to 600; a main's takes the nearest scroller. A new in-view
  drive plays *As it enters*. Steps *Timeline plays with the scroll*, *Timeline plays in view*,
  *Timeline plays over time*, and *Change timeline* for a start.
- **Under a scroll the range stands where the length does** (the length is kept, not shown): the
  playhead's offset in px, then the range menu, its face *0 – 1200 px*, holding *From* and *To*
  fields in whole px, applied only when *To* is past *From*. The scroller is its own settings menu
  (`scroller_menu`): the screen, or *Nearest scroller* on a main, then the scrolling frames inside
  the owner in layer order (`keying::scrolling_frames_in`, the list MCP `set_timeline` takes). In view the playhead reads in percent beside
  the menu of view ranges (`ViewRange`'s labels). Steps *Timeline scroller* and *Timeline range*.
  Play and *Loop* are disabled, *This timeline follows the scroll. Scroll in the player to play it*, and the fps snap, *Keys snap to
  whole pixels while the timeline follows the scroll* (in view *… to whole percent while the
  timeline plays in view*).
- **Rows nest as the layers pane's** (`motion::members`: the scope's subtree, short of nested
  owners and an instance's inside), beside a 200-wide names column under a ruler. The rows
  scroll under the ruler by the wheel, with no bar and `ui::scroll_fade_top` under the ruler;
  the lanes end short of the right edge by the last mark's label. A row's name selects its
  layer, as the layers tree does, Shift or the command key adding or taking it out; with no
  scope the panel says *Select a layer in a top-level frame or a main component to see its
  timeline* at the names' inset. A layer row
  shows a diamond at each time any of its tracks keys, standing for every key there (*The
  lanes*), and opens into one row per keyable
  property (`row_properties`): x, y, rotation, scale x and y, width, height, opacity, visibility,
  radius, each fill and, under a gradient fill, each stop's colour (`panel::stop_properties`),
  each stroke's colour, width, trim start and trim end, each shadow's x, y, blur, spread and
  colour, and each blur, and *path* once its track exists. A track whose field is gone still has its row,
  so it can be cleared. A tracked
  row's name is in the accent and an untracked one muted (faint in an instance's scope); each has
  a key button (hollow adds at the playhead, filled removes) and its value at the playhead; a
  position reads as the Transform card's X and Y do, the place drawn there (`drawn_corner`), the
  design's and the offset's sum.
- **A track on a copy says what it is to its main's** (`motion::track_state`). Following the
  main's, its name is muted. Overridden, it is in the accent with the shared item slot after its
  name (`component::item_slot_menu_tipped`): the override dot, ↺ under the pointer or in focus
  (*Track overridden — reset to main*), a tab stop; a click resets it and a right-click offers
  *Reset to main* and *Push to main* (`ui::reset_push_menu`). The reset,
  `motion::reset_track`, puts back the main's track (`reset::reset_item`) settled by `settle_node`,
  so the fields it keys show the main's design. In an instance's scope the instance's own track
  wears `icon::INSTANCE_LOCAL`, *This instance's own — not in the main*. Editing any key of a
  copy's track overrides the whole track.
- **An overridden instance field's ↺ is in its track row too**, when the track has no override
  mark of its own, so the timeline resets what it shows without a trip to the card: an x, y, rotation, width,
  height, radius or opacity row whose field an instance overrides shows the override dot, ↺ with
  the field's tooltip, and the same click and menu (`MastikApp::track_reset`, `commit_reset`). A
  fill's, stop colour's, stroke's, shadow's or blur's row reads its item in the list as the card's
  row does, and its ↺ resets that one item (*Reset to main*), a stop colour's its whole fill.
- **Segments draw their ease**: a curve solid, steps as a lower line, a spring dashed over its
  settle time with a warn tick where the next key cuts it. A key past the length is drawn hollow
  at the end in the warn ink, on its layer's row too; dragged, it goes where the pointer is, and
  a shortened timeline takes the playhead to its new end. On a variant main's timeline a track's first key that differs from
  the layer's design is drawn in the warn ink: a switch to the variant morphs onto its design,
  which the timeline then starts away from. The design time is a faint line; the playhead an accent line with a
  diamond head.
- **The lanes**: a click or drag scrubs, snapping to a key within 6 px, else to the fps grid, or
  under a scroll or in view to `panel::grid_ms`'s whole px or percent. Play's keys do nothing
  while the timeline follows the scroll, as the disabled play button says.
  - *A key is taken by a press* within `KEY_REACH` (9 pt) either side of its centre, the row's
    full height; where reaches overlap the nearest key wins (`panel::key_hit`). A drag's start is
    read at the press point (*Traps*).
  - *A press picks the key* (`Shift` adds or takes it out); dragging picked keys moves them.
  - *A layer row's diamond is every key its tracks have at that time* (`KeyHit` with `summary`):
    a click picks them all, `Shift` adds or takes them out as a group, a drag moves them together
    (W and H at once), and `Delete` or `Shift+F6` clears them as any picked keys. It is in the
    accent while all of them are picked.
  - *A box*: a drag on empty lane under the command key draws one that replaces the picked keys,
    under `Shift` one that adds to them. Under the command key a press on a key boxes too, rather
    than dragging it. A box over a layer row's diamond takes its tracks' keys.
- **The grid** (`panel::grid_ms`) is a frame over time, one px of the range under a scroll and one
  percent in view: a key drag, the arrows' nudge and the playhead's `,` / `.` step by it. The
  ruler marks round places, at most 12: seconds, px from 10, 25, 50, 100, 200, 250, 500, 1000
  upward, or every 10 %.
- **A nested instance whose main has keys shows a read-only bar drawn from its clock**
  (`instance_bar`): from its delay, each pass at its speed with a tick where the next begins,
  labelled *plays Main · 1.60 s · forever · +270 ms · 2×*. A negative delay starts it part-way
  in, so the bar starts at 0 and its first pass ends early. In a list row the bar starts later
  by the row's stagger (`list::stagger_of`), as the row plays it. A held clock shows one frame
  throughout, stagger or none: its bar spans the lane with no ticks, *… · held at 0.27 s*. A double-click on it
  goes to its main.
  A use of a main that follows the scroll or the view plays as it scrolls, not on this clock: its
  bar spans the lane with no ticks, *plays Main · in view · as it enters* or *plays Main · with
  the scroll*.
- **Play** runs the playhead in real time, as many passes as the timeline repeats (forever,
  *n*, or once), each in the timeline's direction as the player runs it, then stops at the
  last pass's end (`panel::played_at`). A pause rests the playhead on a whole ms.
- **The keys** are in `shortcuts.md` §8e. They are read and spent before the keymap, so
  `Delete`, the arrows and the brackets never also act on the layers.
- In Motion mode a layers row whose layer the shown timeline animates wears `icon::KEYFRAME`,
  *Animated on this timeline*.

### Keys on fields

- **A keyable field is `ui::value_field_keyed`** (`app-chrome.md`, *Shared rules*), given its
  `KeyMark` by `MastikApp::key_mark`: none outside Motion mode or off the scope's timeline. Its key's
  click reaches `MastikApp::motion_field_act`.
  These key: Transform's X, Y, rotation, W and H, opacity, a stroke's weight, the stroke
  popover's *Trim* Start and End on a layer's own stroke, the linked radius,
  a shadow's X, Y, Blur and Spread, a blur's radius and Transform's *Scale*. Linked scale x and
  y key together.
- **A refused field carries its reason**: gap, padding and path points (`not_keyable`), a
  per-corner field, a polygon's or star's radius, a progressive blur's ends, and the weight of a
  stroke with a width per side (`key_mark`'s `keying::Refusal::OwnSides`: *the stroke has a width
  per side; give every side one width to key it*).
- **A field with no prefix keys from its field menu's first row**, *Add key at 1.00 s* or *Remove
  key at 1.00 s*, the playhead read as a place (*Add key at 240 px*) (`MastikApp::colour_key_row`,
  `key_row`): a fill's, a stroke's and a shadow's
  colour, and the visibility eye, whose tooltip gives its refusal. On a gradient fill the row keys
  the stop the picker has selected, else the first.
- **Transform's *Scale*** (the third of the angle row) is, off the design time and for a layer on
  the scope's timeline, the layer's scale at the playhead, x and y together
  (`motion_scale_field`): it reads x, and keys both axes by the factor the typed or scrubbed
  percentage puts on x, so a track whose axes differ keeps its proportion (`scaled_axes`). At the design time it scales the selection as outside Motion mode,
  since there a layer's scale is its size (`inspector.md`, *Transform*). Over several layers off
  the design time it stays a percentage back at 100 once applied, and keys each outermost layer's
  scale at the playhead to its scale there times that percentage, about its own origin, in one
  *Key scale* step (`several_scale_keys`). It is disabled with the reason while a layer refuses
  the key (*Not keyable on Dot: …*) or sits off the timeline beside layers on it; with none on
  the timeline it resizes the designs as outside Motion mode.

### The Key popover

The picked keys' rows, hung over a key in the timeline (`motion/key_popover.rs`, `key_popover`, drawn
by `timeline_panel` after the lanes). Only a plain click on a track's key opens it
(`Motion::popover`, the layer and track it hangs from); a drag's start leaves it as it is. The
inspector shows no key rows.

- **Placed on its key**: an `egui::Area` on `ui::menu_frame(ui::POPOVER_PAD)`, `app::POPOVER_W`
  wide, its foot centred `ui::MENU_GAP` over the key and kept on screen (`constrain_to`). Each
  frame the lanes set `Motion::popover_at` to that track's picked key, else the first picked key
  drawn, so it follows the key when *Time* or the arrows move it; with no picked key drawn
  (scrolled away, or the keys just dragged) it closes, and so it does when the timeline is
  hidden (focus mode, a compare: a gap in `Motion::drawn_pass`). Its height follows the ease's rows
  (`ui::settle_size`), and it holds `Tab` (`ui::hold_tab`).
- **It closes** on its ×, on `Escape` (`ui::keep_popover_escape`, `ui::popover_escaped`) and on a
  click away (`panels::dismissed_by_click`, the key counting as its head); the keys stay picked.
  A click on empty lane clears the picked keys and so closes it too. A `Shift`+click on a key
  (adding or taking out), a click on a layer row's diamond and a box put it away.
- **The head** is `ui::popover_head_glyph` with `icon::KEYFRAME` and *Key*. Under it a muted line
  names one key (*Card x · 0.20 s → 1.00 s*, its times read as places: px under a scroll, percent
  in view) or counts several (*3 keys*).

- ***Time*** reads and types in ms over time, in whole px of the scroller's offset under a scroll
  and in whole percent of the range in view, writing the ms that lands on that whole one; a place
  that rounds back to itself moves nothing.
- ***Time*** and ***Value*** (px, °, %) show what the picked keys share and *Mixed*
  (`ui::MIXED_WORD`) where they differ, as the inspector does for several layers
  (`key_time_value`). A time takes every picked key there (`set_key_times`, step *Move key* /
  *Move keys*); a value gives every picked key that value (step *Key value*).
- ***Value* takes the picked keys' kind**: a number while they share one unit and range, clamped
  to that range (opacity shares scale's `%` but not its 0–1 clamp, so the two never mix; a path's
  distance shares both of opacity's); an
  editable colour field while all are colours; *Shown · Hidden* while all are visibility.
- ***Ease to next key***: *Curve · Spring · Steps* (`ui::segmented_tipped`). Curve and Spring take
  the transition's timing rows (`timing_fields` with `keys: true`, which skips its own head and
  the duration); a spring adds *Settles in N ms · locked*, its segment being its settle time;
  Steps is a count and a jump over a read-only graph. A new spring takes
  `panels::prototype::default_spring`.
- **The curve** is picked from a menu of the presets and *Custom curve*, each row and the face
  showing its curve's thumbnail, and shaped on `ui::ease_graph`: dragging a handle writes that cubic to every
  picked key as one *Change ease* step, so a dragged preset becomes *Custom curve*. A key's
  segment lasts until the next key, which the graph does not know, so its curve plays over a
  nominal 600 ms (`EASE_PLAY_MS`).
- **The ease shows *Mixed*** when the picked keys differ, a pick giving every key the same. The
  last key notes it has no ease.

### The instance's Motion card

Over one selected instance root in Motion mode (`panels/clock.rs`,
`clock_card`, from `inspector_ui`). Every setting shows what plays, the instance's own or the
timeline's, and an edit writes the instance's own (`SetClock`; steps *Change start*, *Change
delay*, …).

- **The head's ↺** (*Play as the timeline does*) clears the clock, step *Reset motion*. Under the
  head, the set's or the main's name and its variant count.
- ***Timelines***: one row per variant, the default first, or the plain main alone
  (`clock::played_by`). Each says how it is reached (*shown*, *hover*, *focus*, *press*,
  *disabled*, *change state* when a *Change state* names it, *not reached*) and its length, or
  *none* with nothing keyed. The one the instance shows is lit. A click goes to that main
  (`select_main`), so the panel opens its timeline: the list opens a timeline, it never switches
  clocks, since there is one.
- **The clock**: *Start* (After the transition, With the transition, On entering the view), *Repeat* (Once, 2, 3 or 5
  times, Forever, Hold) and *Direction* (Forward, Reverse, Back and forth, Back and forth,
  reversed) combos; *Delay* (ms) and *Speed* (×) fields; *Before and after* segmented (Design,
  First key, Last key, Both).
- **No clock under a scroll**: when the main's timeline follows the scroll or plays in view, a note
  line says so (*<Main> plays with the scroll: each use runs it as its scroller moves, so there is
  no clock to set*; in view *… plays in view: each use runs it as it scrolls past, …*) and the
  clock's fields are disabled under it, their edits ignored.

### The Motion path card

Over one selected layer on the scope's timeline, never the scope itself, after the instance's
Motion card (`motion/path.rs`, `motion_path_card`, from `inspector_ui`).

- ***Path*** is a `ui::fitted_combo` of *None* and the scope's members with an outline, short of
  the layer, the layers under it and those it sits in (`motion::path_choices`). Once a path is
  set, ***Turn with the path*** (`ui::switch_row`) follows.
- **Disabled with its reason** while no path is set: *Not keyable: …* for a refusal of the layer (asked with the layer
  as its own path, so only `NoPath` passes), and *Draw a path or a shape on this timeline to move
  along it* when there is nothing to pick. A path that is gone or has no outline notes *Its path
  is gone, so it stands still*.
- **`motion::set_path`** writes it. A new track keys 0% at 0 ms and 100% at the timeline's
  length. Picking a path, or another, moves the design so the layer's pivot sits on the route at
  the design distance; changing only the turn keeps the keys and the place; *None* removes the
  track. Steps *Move along path*, *Turn with path* and *Remove path*, under `icon::KEYFRAME`.
- **Its keys** are edited in the timeline panel's *path* row and in the Key popover, in %.

## Traps

- **A navigation sets its transition before it closes the frame left** (`show`: `anims.screen`,
  then `on_close`, then `on_open`). `stop_timeline` drops a clock no transition draws, so the
  other order drops the leaving frame's pose at once, and `on_open` reads the transition to time
  the new frame's start. Pinned by `a_screen_left_by_a_transition_holds_its_pose`.
- **`clear_preview` falls back to the playhead's overrides, never to none**: every gesture ends in
  it, so the plain reset would drop the pose until the playhead next moved. Pinned by
  `the_playhead_draws_the_scope_and_leaving_drops_it`.
- **`keying::settle` skips a layer whose tracks or owner's timeline the transaction writes.** The
  editor's key edits and `retime_design` already set the design and the tracks together; settling
  them again would shift an opacity track twice. `a_fill_edit_sets_the_design_time_key` pins the
  skip.
- **`keying::settle_follows` has two skips for a copy that follows its main's track**: the
  written-tracks skip, when the follow carries the track, and the equal-to-source skip, when only
  the field follows (a moved design time). Each looks covered by the other; dropping the pass lets
  a copy's overridden track drift from its field, pinned by
  `a_copys_own_track_moves_with_its_mains_field_edit`, and dropping the equal-to-source skip
  overrides a following copy when its main's design time moves, pinned by the app's
  `a_main_design_time_moved_keeps_its_instances_following`.
- **An instance root writes every `--m-*`, even those at the timeline's own (a React or Vue use
  as `initial`), and its own animation on the timeline around it reads none.** Custom properties
  inherit, so a nested
  instance left to its fallbacks would play an outer instance's clock, and a root reading its
  `--m-*` would play its inside's. No test pins either.
- **`keying::keyable` asks `field_keyable` before the path's own check.** The *Motion path* card
  probes with the layer as its own path, which always fails `NoPath`, and reads any other refusal
  as the layer's; with the path checked first, a turned layer's `Turned` would never show and the
  card would offer picks that `set_path` drops. `the_door_refuses_a_path_that_would_turn` pins
  the order.
- **An animated SVG's group transform keeps four places whatever the file's precision**
  (`svg::motion::exact`). The pivot and the design turn are undone inside the same transform, so
  rounding them to the file's precision leaves the pose off its pivot. The composition is pinned
  by `the_group_transform_is_the_composed_pose`; the places are not, since that test never goes
  through a file's precision.
- **A browser test of a scroll timeline reads a screenshot, never a `--dump-dom` on its own.** A
  scroll timeline moves only at a rendered frame, which `--dump-dom` never runs, so a DOM probe
  always reads the timeline's start whatever the offset.
  `the_browser_plays_the_scroll_as_the_evaluator_does` reads the header's ink from a screenshot.
- **A browser test of a trigger needs real frames over real time.** A trigger fires only at a
  rendered frame, and `--virtual-time-budget` draws about two however long the budget, so a
  waiting animation never starts, in a screenshot either. `face_over_time` leaves out the budget
  and holds the page's load with an open document in an `<iframe>` until its script has read the
  values. A page in a hidden pane or tab draws no frames and reads the same way.
- **A key drag starts at `press_origin`, not at the pointer.** By the time egui calls a press a
  drag the pointer can be off a small key, and reading it there turns the key drag into a scrub.
  Pinned by `a_drag_pressed_beside_a_key_moves_it`.

## Save format

Schema v23 adds `NodeDto::tracks` and `NodeDto::timeline`, v24 `NodeDto::clock`, each absent when
empty, v25 the track properties past opacity and fill (stroke, radius, shadow, blur, size,
visibility), v26 the path track (`{"Path": {"layer": <wire id>, "turn": true}}`, `turn`
skipped when false), v27 the trim tracks (`{"TrimStart": <item>}`, `{"TrimEnd": <item>}`) and
v28 the stop colour track (`{"StopColor": {"fill": <item>, "stop": <place>}}`), v29 an
export spec's `motion` (skipped at `Still`) and v30 `Timeline::drive` (skipped at `Time`, so an
older build plays those keys over time), each of which an older build would drop on
load, and v31 the `InView` start of a timeline or a clock, a word an older build cannot read; the
loader drops a clock the door would refuse. Each bump is a number only, applied to a
kit's published document too: the older file holds none.
