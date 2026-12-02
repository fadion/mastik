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
detaching an instance, variant motion and state transitions in code, React and Vue), the rest of
the keyable set (stroke, radius, shadows, blur, size and visibility, in the player, code export
and the editor, with *Resizing keys · Size*), a stroke's trim, a gradient stop's colour, motion
along a path, onion skin, a list's
*Stagger*, the draggable ease graph and the MCP verbs are built (`design/motion.md`); the rules
below go there as each part lands.

**Next**, in order:

- **Animated SVG.** An SVG export can play the timelines its layer holds, in CSS inside the
  file, so it needs no script and moves wherever the SVG is shown, `<img>` included.
  - **An opt-in per spec**: `ExportSpec::motion`, *Still* (the default, today's bytes) or
    *Animated*, a fourth `ui::segmented_tipped` pair in the export card's *SVG settings* after
    *viewBox*, unavailable while nothing under the subjects is keyed (*Nothing here is
    animated*). The CLI takes `--animated` with `--svg` only. *Copy as SVG*, the PDF's SVG and
    code export's inline SVG stay still. Kept, inert, under other formats, as `colour` is; a
    schema bump, since an older build would drop it.
  - **The same CSS as code export, not a mirror of it.** The SVG writer takes its keyframes,
    property names, clock and reduced-motion wrap from the code export's motion builder, and
    writes only the placement itself: a `<style>` of `@property`, `@keyframes` and rules on the
    elements' ids, each element's transform split about its pivot as code export splits it, with
    `transform-box: fill-box` where the pivot asks. Which tracks play is `motion::scope` over the
    subject: a screen's timeline on load, an instance's main's on the instance's clock.
  - **What it carries**: x, y, rotation and scale, opacity, visibility, a solid fill's and a
    stroke's colour, a stroke's width, the first stroke's trim (`Defs::trims`, already the SVG
    writer's) and a gradient stop's colour. Size, radius, shadows, blurs and a path are left out
    and reported in `svg::Export`'s lists, as `STILLED` is, and the card names them under the
    pair. A scroll-driven timeline is left out: a picture has no scroll.
  - Checked in Chrome, Safari and Firefox both inline and as `<img>`, where `@property` is the
    piece to prove; at rest the file draws the still file's picture.
- **Scroll-driven timelines through `animation-timeline`.** A timeline can follow the scroll
  instead of time, and code export plays it with no script.
  - **The drive is the timeline's**: `Timeline::drive`, `Time` (the default),
    `Scroll { frame: Option<LayerId>, from, to }` (the screen's own scroll or one of its scrolling
    frames; `None` on a main is the nearest scrolling frame above each use) or `View(ViewRange)`
    (a main's timeline only, each use its own subject; *As it enters*, *While it crosses*, *As it
    leaves*, *While fully in view*: CSS's `entry`, `cover`, `exit`, `contain`). `start` is read
    only over time, and stays its own field because an instance's clock shares `Start`.
    `Timeline::check` refuses `to ≤ from`, a non-finite number and `View` on a screen's timeline.
    A named frame gone or no longer scrolling holds the design, as a scroll effect's does. Schema
    v29, `drive` skipped at `Time`; the snapshot carries it, additive.
  - **Keys keep their milliseconds**; the range is laid over the length, as CSS lays keyframe
    percentages over `animation-range`, so the evaluator, the doors and the tracks' format do
    not change, and a range change stretches the keys.
  - **The header**: one *Plays* dropdown replaces the start dropdown, its time starts under an
    *Over time* eyebrow, then *With the scroll* and *In view* (dimmed on a screen, *In view
    follows each use of a component as it scrolls past. Make this a component to use it*;
    *With the scroll* dimmed with *Nothing on this screen scrolls*). Under scroll the playhead
    and length slot hold the scroller (`layer_combo`, the screen then its scrolling frames) and
    *From* and *To* in px; a new drive starts at 0 to the screen's height less the device's, else
    0 to 600. Steps: *Timeline plays with the scroll*, *Timeline range*, *Timeline scroller*.
  - **Disabled with their reason, not removed**: play and loop (*This timeline follows the
    scroll. Scroll in the player to play it*), the fps snap (keys snap to whole px, in view to
    whole percent), the instance's *Motion* card's clock (*<Main> plays in view: each use runs it
    as it scrolls past, so there is no clock to set*), and a list's *Stagger* (*The rows follow
    the scroll, so there is nothing to wait*), which code export leaves out and reports.
  - **The panel** reads in px of the scroller's offset (in view, percent of the range); a key
    sits at `from + ms / length × (to − from)` and a drag or the Key card writes the ms landing on
    a whole px. The canvas never scrolls the frame: the playhead poses, and a dashed box on the
    scroller shows the view at that offset. A nested use of an in-view main shows its bar as
    *plays <Main> · in view · as it enters*, unticked.
  - **In view is a main's only.** A plain layer's reveal is a component; revisit if dogfooding
    finds the component step is the friction. The scroll effect stays as the prototype's
    per-layer setting; writing it to code export the same way is a later slice.
  - **The player**: an owner's time is `length × clamp((offset − from) / (to − from), 0, 1)`, in
    view the share of its range the use's drawn root has crossed; poses still go down before the
    scroll's patches. The screen's own offset is `Playing::stage_y`, so under *Fit* it holds at
    *From*. A screen shown again reads the offset it opens at; *Reduce motion* holds the design;
    `Player::has_timelines` counts these owners.
  - **Code export** first writes a scrolling frame as a scroll container (`overflow` on its axis;
    today it is a clipped box). Then the same keyframes with `animation-duration: auto`,
    `animation-timeline` and `animation-range` written after the `animation` shorthand, which
    resets them: `scroll(root block)` for the screen's own scroll, a named `scroll-timeline`
    (`--m-<class>`) on a frame with `timeline-scope` on the screen when a keyed layer sits
    outside it, `scroll(nearest block)` on a main, and on an in-view main a `view-timeline` its
    root names (the nearest name wins, so nested uses keep their own). All of it inside
    `@supports (animation-timeline: scroll())` and the reduced-motion wrap. *Sticky* and *Fixed*
    pins are reported, not written, until a later slice. A `code_motion_scroll` test scrolls
    Chrome to three offsets and compares each with the player's pose. If Firefox lacks
    `timeline-scope`, report it rather than hoist the timeline.
  - **MCP, diff**: `set_timeline` takes `drive` (`"time"`, `{"scroll": {"frame", "from",
    "to"}}`, `{"view": "enter"}`); `set_track` keys stay in ms and its result echoes each key's
    px. Diff lines: *motion plays: after the transition → with Feed's scroll, 0–600 px*, *motion
    range: …*.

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
