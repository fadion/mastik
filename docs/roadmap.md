# Mastik — Roadmap

Open work only. **Now** is in the order it is taken up; **Next** is decided and follows it;
**Later** waits on a stated trigger;
**Considerations** are ideas not yet decided. Decided non-goals are in `non-goals.md`; built
work is described in `architecture.md`. Refs are file + function name, never line numbers. Read
the code before picking an item up — an item's premise can go stale while its ask still reads
true.

## Next · Editing parity

Mastik as a standalone tool: the effects, paints, media and path tools that would otherwise send
someone to another app or a plugin. Not in order.

- **Image editing for quick fixes.** Not a retouching suite: no adjustment layers, painted masks or
  brushes.
  - *Levels*: a midtone gamma and output levels beside black point, white point and fade, in
    `ImageAdjust::tone_table`. Small.
  - *Curves per channel* and *Colour balance*: the one tone table becomes three
    (`ImageAdjust::pipeline`), which SVG's `feFuncR/G/B` express, so the canvas, PNG and SVG still
    agree. Small.
  - *Clone* and *Spot heal*, baked into the picture. A retouch mode on the picture whose dabs are
    previews with the mode's own undo; *Done* commits one rewritten picture through
    `MastikApp::rewrite_tx`, as *Reduce picture* and *Apply crop* do, the old entry dropped once
    nothing names it. It edits the original pixels, under the adjustments, mapping the brush
    through crop and orientation, and re-encodes in the picture's own format (a JPEG as JPEG).
    Spot heal is a Poisson blend of a small area, tens of milliseconds on the CPU. Medium.

## Next · Animations

Keyframe timelines for motion *within* a screen or a state: a screen settling in, a loader, a
hovered icon nudging. Prototyping keeps the motion *between* them. The bound that decides
everything below: **only what CSS `@keyframes` can play is keyable**. The player, the canvas
and code export play the same numbers, and code export never needs a script. The rules go into a
new `design/motion.md` as slice 1 lands. Taken in slice order.

**The model**, decided:
- **Owners.** A timeline belongs to a top-level frame or a main: a plain component, or each variant
  of a set. Never a set, never a nested frame. A layer belongs to one timeline, its nearest owner;
  a nested instance's inside belongs to its main.
- **Clocks.** An instance plays its main's timeline on its own clock (Flash's movie clip, never the
  graphic symbol synced to its parent's frame), so tweens nest as components do.
- **Tracks.** A track is one property of one layer: keys of time in ms (60 fps snap), value, and
  the ease to the next key. It is stored on the layer (`Node::tracks`); the timeline's settings are
  stored on the owner, and an instance's clock on the instance.
- **Values.** Decomposed, never the `Affine`. Position, rotation (degrees, turns kept) and scale
  are offsets from the design value; opacity and colours are absolute. Skew and flip are never
  keyed. Transforms compose in CSS's order (translate, rotate, scale about the pivot, then the static
  skew and flip), and the player follows it.
- **The design is the timeline at its *design time*** (0 ms unless moved; "poster" already names a
  moving picture's still). Readers that know no time stay correct.
  - Every door keeps that true: a commit pass in `propagate::owed`'s order runs whenever any op
    changes a keyed field. It shifts a numeric track by the change, or sets a colour's
    design-time key.
  - Before a timeline starts, its owner shows the first key. So an entrance whose first key is
    hidden puts its design time at the settled end, which PNG export and reduced motion show.
- **The playhead is view state.** It is a standing render layer of its own, beneath
  `session_preview` and outside `preview_holds_gesture`, built per instance clock without
  `propagate`'s follows. In Motion mode, hit tests, handles, snapping and fields read it, and one
  commit-door rewrite turns an edit of a keyed property into a key edit (projecting the inspector's
  world values onto local offsets). A scrub is never an undo step.
- **Two owners on one element.** An instance root keyed by both its parent's timeline and its
  main's adds their transforms and multiplies their opacities. Any other property may be keyed by
  one of them only.
- **Overrides.** A track is one field under the override rule; editing a keyed field on an
  instance overrides its whole track.
- **Lifecycles.**
  - Reparenting keeps tracks, with keys past the new length marked.
  - Duplicate and paste, within a document or across documents, carry tracks.
  - Detaching an instance writes its main's tracks on, retimed by delay and speed, and says what it
    dropped.
  - Kit publish carries tracks; compare reports *Motion* per layer.
  - A motion path's reference follows the prototype rules for dangling targets.
- **Not keyable**, each with its reason in the tooltip:
  - masks, and layers inside groups written as SVG or PNG;
  - chart parts, and list copies (a list frame gets *Stagger* instead);
  - fields bound to a variable;
  - path points, text, gradient stops, image framing, gap and padding, blend modes.
- **Saving** takes a number-only bump (a released version takes no new key) with the kit's
  published document; the snapshot gains `motion` under its own `snapshot_version` bump.

**When a timeline plays**, decided:
- **There is no trigger setting.** A screen's timeline plays when the screen is shown (navigate,
  overlay, a flow's start; on load in code export). A variant's plays when an instance shows it:
  hover, focus and press are interaction states, and a click goes through *Change state*.
- **It starts after the move that showed it.** *Start: with the transition* overlaps them.
- **Leaving stops it, and coming back replays it.**
- **Nothing new in prototyping.** There is no *Play timeline* action, and an overlay's timeline
  does not reverse on close. Smart animate keeps morphing stored designs; a switch mid-timeline
  morphs from the drawn pose. GIF and video fills keep their own clock.
- **The instance's *Motion* card** lists its variants' timelines, each with how it is reached, and
  holds the clock: start, delay, repeat (once, n, forever, hold), direction, speed, and before and
  after (design, first key, last key, both — the default).

**The editor**, decided:
- **Motion mode adds to design mode and replaces nothing.** It adds the timeline, the Motion cards,
  a Transform *Scale* field, and key marks on fields. It and Prototype mode exclude each other; its
  top-bar switch sits after undo and redo, ruled off from Prototype mode and Play.
- **The timeline is the app's first bottom panel**, spanning the canvas, with the inspector's area
  ending above it. It has a header (breadcrumb, play, loop, length, fps snap, design time, *After
  the transition*, *Auto-key*, *Resizing keys: Scale · Size*), rows nested as layers, keys as
  diamonds, segments showing their ease, and nested instances as clock bars.
- **Keys on fields.** On hover in Motion mode, a keyable field's prefix shows a key diamond, and a
  click with no drag on it toggles the key (`FieldMark`'s press); drag still scrubs. A keyed field
  keeps its label, tinted, with a small diamond where the override dot goes, filled at a key. In
  Motion mode an instance field's ↺ moves to the right-click menu and the track row. Fields
  without a prefix key from the right-click menu, `F6`, or the panel.
- **Resizing at the playhead keys scale.** The header switch makes it key size; `Alt` keeps
  meaning resize about the centre.
- **Eases.** `transition_fields`' timing rows split out as `timing_fields`, shared by both cards,
  with `steps(n)` on keys only. A spring exports as `linear()` sampled from `motion::progress`;
  its segment is its settle time, cut and marked at the next key or the end.
- **Keys** (Motion mode only):
  - `F6` / `Shift+F6` key and clear;
  - `,` / `.` step a frame;
  - `[` / `]` jump to the previous and next key (bare brackets are free; shifted comma and period
    become `;` and `:` on German and Nordic layouts);
  - `Shift+Space` plays, with `canvas::space_down` ignoring Space under Shift;
  - `Home` / `End`, and arrows move keys, while the panel has focus.

**Export**, decided:
- **Tracks animate registered custom properties** (`@property --m-x`), one `@keyframes` per track
  over the timeline's length, `linear` timing, and each segment's ease on its keyframe. So x and y
  keep their own keys, and nothing collides with the walk's centring `translate`.
  - A keyed element's static transform splits: rotation and scale into `rotate` and `scale`, skew
    and flip into `transform`, and the pivot into `transform-origin`.
  - Tracks sharing one CSS property (two shadows) merge, sampled.
- **The clock is custom properties on the use** (`--m-delay`, `--m-iter`, `--m-dir`, `--m-speed`,
  `--m-fill`), which reaches through React modules and Vue scoped styles. An instance root
  keyed by both owners reads `--p-*` and `--m-*`.
- **Where a variant's motion goes.** An interaction-state variant's motion goes under
  `code::states`' selectors. A *Change state* variant's plays under its prop's class in React and
  Vue, and is left out of plain HTML and reported.
  - Switches between merged elements become CSS `transition`, with discrete fades through
    `transition-behavior: allow-discrete` and `@starting-style`. Unmerged ones jump and are
    reported.
- **A layer with an opacity or visibility track is always written.** Everything sits inside
  `@media (prefers-reduced-motion: no-preference)` (an option drops it; the player previews it).
- **The fidelity check runs with `--force-prefers-reduced-motion`.** `report.txt` gains a *Motion:*
  list.
- **The player and the static writers.** The player evaluates tracks as closed functions of its
  tick, applied as patches like scrolling, so takes replay them and a live re-clone carries
  clocks by id. SVG, PDF and PNG draw the design.

**Slices**:
1. **A screen's timeline.**
   - Position, rotation, scale, opacity and fill colour.
   - The panel, key marks and Auto-key.
   - The playhead layer, tool evaluation and the commit-door rewrite.
   - The every-door pass and the lifecycles.
   - The save and snapshot bumps.
   - A renderer audit of blurs, shadows, grain and glass under scale, which the transform has never
     held.
   - The player, HTML code export, the reduced-motion wrap and the report. Large.
2. **Component timelines.**
   - Variant timelines, instance clocks and the Motion card.
   - Two-owner composition and track overrides.
   - State transitions as CSS `transition`.
   - React and Vue. Large.
3. **The rest of the keyable set.**
   - Stroke colour and width (`outline-color` / `stroke`), radii, shadows and blur.
   - Size, through *Resizing keys*.
   - Visibility on `steps(1)`.
   - Motion along a path (`offset-path`, `offset-rotate: 0deg` unless it turns with it; refused
     with rotation or scale tracks).
   - List *Stagger*. Medium.
4. **The draggable curve primitive in `ui.rs`** (from the image Curves graph and
   `motion_preview`), onion skin, and the MCP verbs `set_timeline`, `set_track` and
   `set_instance_motion` (in `mcp.md` §8.4's parsed list). Medium.

After the slices:
- trim, which needs a `Stroke` field and goes through `pathLength`, refused with dashes;
- gradient stops through `@property`;
- animated SVG;
- scroll-driven timelines through `animation-timeline`.

## Later · Player

- **Draw only the room a tall screen shows.** The player renders a screen whole, and one past the
  device's largest texture side is scaled down and drawn softer (`design/prototyping-player.md`).
  Rendering only the part of the screen the stage shows, at full density, bounds both the texture
  and the per-frame cost. Needs a GPU-attended change and a check on a device.

## Later · Platform and dependencies

- **egui 0.36** is blocked by vello requiring wgpu 29 (check — last asked 2026-09-03). Re-derive
  `ui::menu_rows`' button-style arithmetic when it moves.

## Considerations

Ideas worth weighing, not yet decided or scheduled.

- **A lighter scripts player.** A file that runs a script carries about 2.6 MB more, gzipped,
  mostly the verb layer a script reaches the document through (`Host::verb` → `verbs::call`
  by name), a table of every verb that linking cannot thin. Scripts writing typed operations
  would let the page's build drop it, at the cost of scripts no longer going through the one
  verb registry that Command Mode and MCP share — which is worth more than the 2.6 MB
  (`design/prototyping-export.md` *The browser build*).

- **A control channel into the running app.** Loopback only: read UI state, drive tools with
  synthetic pointer and key events, and screenshot the window. Agents never launch the GUI because
  the window takes the user's mouse and keyboard; a window that accepts input only through the
  channel (hidden or offscreen) would let an agent check chrome against the real app instead of
  throwaway probe tests. It could grow from the local socket the window already listens on for
  open requests (`one_window`).
- **Multiplayer without a server.** The host's app holds the session and peers join by link, peer
  to peer over QUIC with NAT traversal and an end-to-end encrypted relay when no direct path exists.
  Edits merge per property, a delete beats an edit, and each person's undo takes back only their
  own edits; optional password, approval of each joiner, view-only access. §12 locks in the ids and
  transactions such a layer needs (components bend its fourth property, §15 D978) and leaves the
  protocol and conflict rules undesigned; this shape needs no hosting and no accounts. The cost:
  the session ends when the host closes the file.
- **A tolerant pixel diff.** A compare with anti-aliasing detection and SSIM that writes an HTML
  report. The PNG golden's per-channel tolerance (`testing.md`) is enough for one fixture of
  shapes; a harness like this is what approved screenshots of the chrome would need as
  regression baselines.
- **Background removal by a model.** The feature designers expect of an image card, but it brings
  a model and a native runtime, so it is a project of its own. The model must be MIT or Apache
  licensed: BiRefNet's lite variant (about 1024 px input, good on hair) cuts out a subject in one
  step; BRIA's RMBG is non-commercial without a licence. ONNX Runtime through `ort` with
  `load-dynamic` (DirectML, CoreML, CPU); BiRefNet's deformable convolutions rule out the pure-Rust
  runtimes and are the export's known snag. It runs in the reader child process, as PDFs do
  (`reader::pdf`), so a runtime or driver crash costs the action, not the app, and the main binary
  never links the runtime. Model and runtime are downloaded once when switched on in Settings,
  pinned by SHA-256 and cached per machine, as the icon sets are; nothing ships in the installer.
  The result is a matte stored as its own image entry and named by `ImageRef` (`matte`), so it
  shares the picture's framing, rides undo and save as any picture does, folds into the
  adjusted-pixel cache, and exports as an SVG luminance `<mask>` and CSS `mask-image`. The matte is
  scaled to full size by a guided filter over the photograph, since a plain upscale softens hair,
  and the card's *Shift edge* and *Feather* edit it without running the model again.
- **Gradient stops bound to a colour variable.** A colour binds a whole solid paint, never a
  gradient stop (`design/styles-variables.md` *Variables*), so a chart's *Fade* and a Sankey's
  *Gradient* flows draw flat on a bound colour and say so (`chart::generate::faded`,
  `flow_gradient`), and Colour review's merge writes a stop the variable's default-mode value
  (`color_review::Merged::unbound`). Binding a stop app-wide means a stop that holds a
  `BrushSource`-style binding, saved with a format bump and a migration and resolved wherever a
  paint is (`Document::resolved_paint`); every reader of a bound colour checked, about 130
  matches of `BrushSource::Bound` across core, render and export; the SVG, CSS, code, Sketch
  and DTCG writers writing a stop's variable; and a way to bind one stop in the gradient editor.
  It reverses the rule above. A chart-only fix that draws a fade or flow from the bound colour's
  value at the chart, redrawing when a variable's value changes as the ground stamp does
  (`Chart::grounded`), is about a day, but its parts and exports hold plain colours.

## Parked decisions

- Rich text model migration (`runs: Vec<(Range, TextStyle)>`, `architecture.md` §5.4).
- History cap / snapshot compaction for huge delete inverses.
- Font embedding for non-Google local fonts (`architecture.md` §5.4a).
- **Justify-all** — blocked upstream in parley (`align_impl`, `pub(crate)` internals); trigger is a
  parley patch (§15 D825).
- MCP transport hardening (auth, TCP/remote).
- `vello_hybrid` as a third backend if low-end GPUs demand it.
- **`Ctrl+Alt` is `AltGr`** on many European layouts (`shortcuts.md` §12, §15 D987).
- **One font-availability question for panel and snapshot** — only worth it if the snapshot ever
  reads a live `FontService`.
