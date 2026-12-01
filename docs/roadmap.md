# Mastik — Roadmap

Open work only. **Now** is in the order it is taken up; **Next** is decided and follows it;
**Later** waits on a stated trigger;
**Considerations** are ideas not yet decided. Decided non-goals are in `non-goals.md`; built
work is described in `architecture.md`. Refs are file + function name, never line numbers. Read
the code before picking an item up — an item's premise can go stale while its ask still reads
true.

## Next · Animations

Keyframe timelines for motion *within* a screen or a state: a screen settling in, a loader, a
hovered icon nudging. Prototyping keeps the motion *between* them. The bound that decides
everything below: **only what CSS `@keyframes` can play is keyable**. The player, the canvas
and code export play the same numbers, and code export never needs a script. The model, its save
format, the shared evaluator, a screen's timeline in the player and in HTML code export, the
every-door pass, the snapshot's `motion`, compare's *motion* lines, the editor for a screen's
timeline (Motion mode, the playhead and snapping to it, the commit-door rewrite, the timeline
panel with an override's ↺ in its rows, keys on fields, the not-keyable reason on every control,
the Key card across several keys), instance clocks (the instance's *Motion* card, an instance's
main's timeline in the player, the playhead and plain HTML), component timelines (an instance's
view of its main's timeline with track overrides in the panel, two owners composed everywhere,
detaching an instance, variant motion and state transitions in code, React and Vue) and the MCP
verbs are built (`design/motion.md`); the rules below go there as each part lands. Taken in
slice order.

**The model**, decided:
- **A motion path's reference** follows the prototype rules for dangling targets (slice 3).
- **A detached design is re-settled at the new timeline's design time.** Detaching writes the
  main's tracks on, retimed (`keying::detach_tracks`), but core has no evaluator to move the design
  to what they show there, so the stored design can differ from its timeline at the design time.
- **A list frame gets *Stagger*** in place of keying its copies (slice 3).

**When a timeline plays** (built in the player, `design/motion.md`, *Play*), open to decide:
- Smart animate into a screen with a timeline morphs its paired layers to the stored design, then
  they jump to the first key as the timeline starts: an entrance whose first key is hidden morphs
  in visible, blinks out and animates in.
- A clock waiting for its transition still waits the transition's full length after a re-clone
  cuts the move short.

**The editor**, decided and still open:
- **Resizing keys size** through the header's *Scale · Size* switch, once size has a track
  (slice 3); `Alt` keeps meaning resize about the centre.

**Export**, decided (screen and component timelines in HTML, React and Vue are built,
`design/motion.md`, *Export*):
- **Tracks sharing one CSS property** (two shadows) merge, sampled; lands with shadows in slice 3,
  since each of a layer's fill tracks feeds its own property.
- **A layer with a visibility track is always written**, as one with an opacity track is.
- **A use carrying its own reactions is inlined in React and Vue.** `Walk::why_inline` counts any
  override outside its short list as a reason to inline, and a reaction, a layer play or an
  export setting on an instance is one (`reset::state_ops`), though code export writes none of
  them, so an instance holding the *Change state* that switches it is written inline rather than
  as a use of its component. Outside motion, but a set with state transitions is where it bites.

**Gaps in what is built**, found while building slice 2:
- **A copy's overridden track drifts from a main's field edit.** The main's edit reaches the copy's
  field by propagation, but `keying::settle` runs before the follows, so the copy's own track is
  not shifted with it.
- **In an instance's own view the root's around-side is not composed**: the rewrite keys the
  main's side as if the timeline around it showed nothing, since that timeline's time is unknown
  there.
- **The track row's override slot is painted by hand** (`motion/panel.rs`), beside
  `component::item_slot`'s, and its ↺ is no tab stop. Bring it onto the shared slot, as
  `app-chrome.md` *Shared rules* asks.
- **Core has no evaluator** (`sample` lives in `mastik_play::motion`), so core doors (MCP verbs,
  detach) refuse or skip what needs a value at a time. Moving `sample` and `segment_progress`
  into core would let them settle as the editor does.

**Slices** (slices 1 and 2, a screen's timeline and component timelines, are built):
3. **The rest of the keyable set.** Taken model-first: new `Property` variants (stroke colour and
   width per stroke item, a linked radius, each shadow's x, y, blur, spread and colour, a blur's
   radius, width and height, visibility as 0/1 held), their kinds and ranges in `motion::check`,
   their refusals in `keying::keyable` (a bound field, a gradient stroke, split corners, a blur with
   a ramp), the absolute ones in `keying::settle`, and a `Pose` that carries them. Then the
   player, code export and the editor can go as separate lanes on their own crates.
   - Stroke colour and width (`outline-color` / `stroke`), radii, shadows and blur.
   - Size, through *Resizing keys*.
   - Visibility on `steps(1)`.
   - Motion along a path (`offset-path`, `offset-rotate: 0deg` unless it turns with it; refused
     with rotation or scale tracks).
   - List *Stagger*. Medium.
4. **The draggable curve primitive in `ui.rs`** (from the image Curves graph and
   `motion_preview`) and onion skin. Medium.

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

## Later · Effects

- **A shadow's offset handle on the canvas** while its effect popover is open, as a progressive
  blur's ramp ends are (`tools.md`, `edited_ramp`). The popover's tile throws the shadow today
  (`effect_tile`). Trigger: a shadow is asked to be set against the page it sits on, where the
  tile's grounds are not enough; at low zoom the handle would cover the offset it sets.
- **A shadow cast from past the drawing limit under a turned, unevenly scaled layer.**
  `effect::grow_to_escape` grows the buffer by column norms, which there can cut the shadow's far
  tail. Reachable through a timeline's pose in play.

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
