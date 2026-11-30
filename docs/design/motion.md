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

## Save format

Schema v23 adds `NodeDto::tracks` and `NodeDto::timeline`, both absent when empty. The bump is a
number only, applied to a kit's published document too: a v22 file holds none.
