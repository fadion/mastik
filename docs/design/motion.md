# Motion

Keyframe timelines animate what happens *within* one screen or one variant once it is shown: a
screen settling in, a loader, a hovered icon nudging. Prototyping keeps the motion *between*
them (`prototyping-model.md`). **Only what CSS `@keyframes` can play is keyable**, so the canvas,
the player and code export play the same numbers and code export never needs a script. Core:
`mastik_core::motion` (the data); `mastik_play::motion` (evaluation at a time).

Open work, the slices still to land, is in `roadmap.md`, *Next · Animations*.

## Model

### Owners and timelines

- **A timeline belongs to an owner**: a top-level frame, or a main (a plain component, or each
  variant of a set). Never a set, never a nested frame: a nested frame is never shown on its own,
  so it has no moment to start.
- **A layer belongs to one timeline, its nearest owner.** The inside of a nested instance belongs
  to that instance's main, never to the timeline around it.
- **The owner stores the timeline's settings**, `Node::timeline: Option<Timeline>`, written by
  `SetTimeline`: `length_ms` (1 ms to 10 minutes, `motion::MAX_LENGTH_MS`), `design_ms` (within
  the length), the frame grid `snap` (60 fps, 30 fps or off), `repeat` (once, *n* times, forever),
  `direction` (CSS's four) and `start` (after the transition, the default, or with it).
  `Timeline::check` is the door's predicate; *Hold* is an instance's clock only. An owner with
  tracks under it and no timeline plays `Timeline::default()`: one second, designed at 0.
- **A copy never keeps a timeline** (`Node::make_copy_of`): an instance plays its main's through
  its link, and `SetTimeline` is `Mode::Skip` in propagation. Duplicate and paste keep it, as they
  keep every field of a copied owner, and a kit sync writes a main's.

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
  is always 1). `Opacity` (0–1) and `Fill(item)` (the solid fill with that item id on the same
  layer, a colour) are absolute. Skew and flip are never keyed.
- **Eases** are `Ease::Curve` (the prototype's `Easing` set and custom cubic), `Ease::Spring`
  (mass, stiffness, damping: its segment is its settle time, cut at the next key if that comes
  first) and `Ease::Steps { count, jump }`, CSS `steps()`, offered on keys only. *Hold* is
  `steps(1, jump-end)`, not a fourth kind. A new key takes `EaseOut`, the curve a new prototype
  link takes.
- **The door** (`motion::check`) refuses a track with no keys, keys out of time order, a
  non-finite value, a value of the wrong kind for its property, an opacity outside 0–1, an
  unusable ease, and a property keyed twice by one timeline. A fill reference is never checked: it
  may dangle, and readers skip a track whose fill is gone. The loader drops a track the door would
  refuse rather than the file, and a timeline likewise.
- **Never drawn.** `SetTracks` and `SetTimeline` answer `false` to `changes_ink`: the stored design
  is the timeline at its design time, and only the playhead's own layer draws a track.

### The design is the timeline at its design time

- **The stored design is what the timeline shows at `design_ms`** (0 unless moved), so every
  reader that knows no time — layout, SVG and PNG export, search, the snapshot's values — stays
  correct unchanged. An offset track is zero there; an absolute track equals the stored value.
- **Every door is to keep that true** (not built yet; `roadmap.md`, slice 1): a commit pass, in
  `propagate::owed`'s order, runs whenever an op changes a keyed field. It shifts a numeric
  track by the change, or sets a colour's design-time key. Offsets need nothing when the design
  moves, so moving a keyed layer outside Motion mode carries its whole track.
- **Before a timeline starts its owner shows the first key**, so an entrance whose first key is
  hidden puts its design time at the settled end, which PNG export and reduced motion show.

### Two owners on one element

An instance root can be keyed both by its main's timeline (tracks that reach it from the main's
root) and by the timeline around it (tracks written on the instance itself, `by_parent: true`).
Their transforms add, scales and opacities multiply (`Pose::combine`). Any other property may be
keyed by one of them only, which `motion::check` refuses otherwise (`MotionError::TwoOwners`).

### Instances and overrides

- **A track is one field under the override rule.** `SetTracks` propagates `Mode::Items`: a copy
  follows its main's track — keys, eases and all — while it still equals the main's old one, and
  editing any key of a track on a copy overrides that whole track. Keys have no identity of their
  own, so a per-key override would have nothing to match when the main adds or moves a key.
- A reset puts back the main's track (`reset::state_ops` writes `SetTracks`), and push carries
  an instance's track to its main track by track.

## Evaluation

`mastik_play::motion` holds the only evaluator; the canvas's playhead, the player and the export's
checks all call it, so they agree.

- **`sample(track, ms)`**: the first key's value before it, the last key's after it, and between two
  keys the earlier key's ease. Colours mix in sRGB premultiplied, as smart animate's do, and never
  overshoot; a spring's number may.
- **`timeline_at(clock, length, elapsed)`**: CSS's `animation-*` arithmetic — delay (negative
  starts part-way in), speed, iterations, direction and fill mode (`Ends`: design, first key,
  last key, both) — answering a time on the timeline or `At::Design`. *Hold* shows the frame its
  negative delay picks. `Timeline::clock()` gives a screen's clock; an instance's adds its own
  settings.
- **`pose(tracks, by_parent, ms)`** gathers one owner's tracks into a `Pose`, and
  `motion::compose(design, pivot, pose)` turns it into the layer's local transform in CSS's
  order: `translate`, then `rotate` and `scale` about the pivot, then the static skew and flip.
  The design's own rotation joins the pose's, so a neutral pose returns the design unchanged.

## Export

SVG, PDF and PNG draw the stored design; tracks change none of their bytes
(`code_motion.rs`, `the_static_writers_draw_the_design`). HTML code export plays each screen's
timeline in CSS (`code::motion`, from `Walk::animate`).

- **Which tracks play.** A layer's tracks play on its nearest top-level frame
  (`query::is_page_frame`), an instance root's `by_parent` tracks likewise from its parent. Tracks
  inside an instance or under a main belong to a main's timeline, which is not written yet: left
  out and reported. A track whose fill is gone is skipped, and a layer's fill tracks past eight
  are left out; both are reported. A timeline failing `check` plays `Timeline::default()`.
- **`motion_blocker`** (`mastik_export::motion_blocker`) says why code export cannot give a
  layer an element of its own to animate: it is a mask, or an ancestor is written as one picture
  (the walk's own `css_blocker`). A layer drawn as a picture of its own is not blocked. Its
  sentence follows "Not keyable: ", for the editor's keyable predicate.
- **One track, one registered custom property, one `@keyframes`**, named by the element's class
  and the property's suffix (`card-x`, `card-op`, `card-color-2`). Each property is registered
  (`@property`, `inherits: false`), so it interpolates, x and y keep their own keys, and nothing
  collides with the static rule.

  | Track | Property | Syntax | Value |
  | --- | --- | --- | --- |
  | X, Y | `--m-x`, `--m-y` | `<length>` | px offset in the parent's space |
  | Rotation | `--m-r` | `<angle>` | degrees, turns kept |
  | ScaleX, ScaleY | `--m-sx`, `--m-sy` | `<number>` | factor |
  | Opacity | `--m-op` | `<number>` | absolute, 0–1 |
  | Fill | `--m-color`, `--m-color-2`, … | `<color>` | absolute sRGB, one per fill track |

  Colours are not `--m-fill`, which is the clock's fill mode. Two fill tracks on one layer each
  feed their own property inside the shared `background` stack, so they stay exact; only tracks
  that must share one CSS value (shadows) need merging by sampling.
- **Keys.** A key's selector is its time over the length; the first key holds from 0%, the last
  to 100%. The animation's timing is `linear`, and each segment's ease sits on the keyframe it
  starts from: `ease`, `ease-in`, `ease-out`, `ease-in-out`, `cubic-bezier()`, `steps(n, jump-*)`;
  Linear writes none. A spring is a `linear()` sampled every 60 fps frame (at most 120 stops)
  from `segment_progress` over its settle time: settling before the next key, a keyframe at the
  settle time carries the next value; cut by the next key, its `linear()` ends short of 1. A
  colour spring's stops are clamped to 0–1, as the evaluator mixes colours. A segment running past
  the end is sampled from `sample` every frame up to 100%, and keys past it never play.
- **The static rule draws the design.** Every `var()` carries the design as its fallback, so
  *Copy as CSS* and reduced motion draw it.
  - Offsets go in `translate`, summed with the walk's own (`calc(-50% + var(--m-x, 0px))`).
  - Only when rotation or scale is keyed does the transform split, in `motion::compose`'s order:
    `transform-origin` at the layer's pivot (`geometry::pivot_point` over `query::local_box`),
    `rotate: calc(<design>deg + var(--m-r, 0deg))`, `scale: var(--m-sx, 1) var(--m-sy, 1)`, skew
    and flip left in `transform`, and a constant shift in `translate` so moving the origin to the
    pivot leaves the design in place. `split_box` and `split_picture`'s unit tests pin both
    against `compose`.
  - Absolute properties set their design value on the element: `--m-op: 0.5; opacity:
    var(--m-op, 0.5)`, `--m-color: #ff0000; background: var(--m-color, #ff0000)`.
  - A layer with an opacity track is always written: the walk elides only hidden layers.
- **Pictures.** A layer drawn as a picture takes transform tracks, its matrix split the same way,
  and an opacity track only when its drawn opacity is 1, since the picture draws its opacity in.
  Its fill tracks are left out, as is any fill track whose fill is not written as a plain colour.
  Keyed layers inside a picture are never walked, so their keys are left out. Each is reported.
- **The clock** is custom properties with the timeline's own (`Timeline::clock()`) as fallbacks:
  `animation-duration: calc(<length>ms / var(--m-speed, 1))`, `animation-delay: var(--m-delay,
  …)`, `animation-iteration-count: var(--m-iter, …)`, `animation-direction: var(--m-dir, …)`,
  `animation-fill-mode: var(--m-fill, …)`. Nothing sets them on a screen, so it plays on load; a
  use is where an instance's clock will set them.
- **Reduced motion.** The `animation-*` rules sit inside `@media (prefers-reduced-motion:
  no-preference)`, after the `@property` rules and before the `@keyframes`.
  `code::Options::reduced_motion_wrap` (on by default; `Target::export_with`) drops the wrap; no
  UI sets it yet. The fidelity check runs Chrome with `--force-prefers-reduced-motion`, so its shot
  is the design at rest.
- **React and Vue** write no timeline yet: each layer at its design, said once in the report.
- **The report**: `report.txt`'s *Motion:* list (`CodeExport::motion`) opens with one line per
  screen (its tracks, written as `@keyframes`, played on load), then each layer's sampled, cut,
  approximated or left-out tracks and why.

## Play

`mastik_play::timeline` plays screen timelines in the prototype player, and so in the exported
page and a take's video (`play.md`).

- **A pose is drawn, never committed.** Each frame evaluates every shown owner's tracks as a
  closed function of play's clock (`timeline_at` → `pose` → `motion::compose` about the pivot,
  over where layout placed the layer) and draws them as `Scene` patches: transform, opacity and
  keyed fill colours. They go down first, so smart animate, scroll and drag patches draw over
  them. The copy keeps the design, so a take replays a timeline as it replays everything else.
- **Owners in play are top-level frames**, a screen or an overlay (`find_tracks`, run again by
  `prepare` after a live edit). A layer inside an instance or a main draws its design: its main's
  timeline is not played yet. An instance root's own `by_parent` tracks play with the frame.
- **Clocks are kept by owner id** (`Timelines::clocks`), so a re-clone after a refused live edit,
  or a `rebase`, keeps them running. An owner an edit removed loses its clock.
- **Showing a frame starts its timeline from 0**: a navigation, an overlay opening, a flow's or
  the run's start, a fall-back to the start. There is no trigger setting and no *Play timeline*
  action, and GIF and video fills keep their own clock. It starts when the transition showing
  the frame ends (`motion::duration` of its timing), or at once under *with the transition* or an
  instant transition. Until then the owner shows the first key; after the run it holds the last key
  (`Timeline::clock`, `Ends::Both`).
- **Leaving a frame stops its timeline.** The clock freezes (`Clock::Left`), holding its pose
  while a transition still draws the frame leaving, then goes; showing the frame again replays
  from 0. An overlay's timeline does not reverse when it closes.
- **Smart animate never reads a track.** The end's paired layers drop their poses and morph
  between stored designs, but each starts where the frame left drew it, pose included
  (`look_drawn`, which `capture_state` also reads for a change of state), so a screen left
  mid-timeline morphs from what was on screen. Unpaired layers fade or slide from their posed
  opacity and transform.
- Keys past the timeline's length are left out before sampling; a fill track whose fill is gone
  is skipped.
- **Hit testing follows the pose** (`motion_delta`, taken back in `walk`), as it follows a
  scroll effect.
- **Reduced motion** (`Input::ReduceMotion`) holds every timeline at its design: no patches,
  nothing animating. A take records it at its start and whenever it is given, and `restart`
  keeps it. `Player::has_timelines` answers whether there is anything for it to hold.

## Traps

- **A navigation sets its transition before it closes the frame left** (`show`: `anims.screen`,
  then `on_close`, then `on_open`). `stop_timeline` drops a clock no transition draws, so the
  other order drops the leaving frame's pose at once, and `on_open` reads the transition to time
  the new frame's start. Pinned by `a_screen_left_by_a_transition_holds_its_pose`.

## Save format

Schema v23 adds `NodeDto::tracks` and `NodeDto::timeline`, both absent when empty. The bump is a
number only, applied to a kit's published document too: a v22 file holds none.
