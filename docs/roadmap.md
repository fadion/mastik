# Mastik — Roadmap

Open work only. **Now** is in the order it is taken up; **Next** is decided and follows it;
**Later** waits on a stated trigger;
**Considerations** are ideas not yet decided. Decided non-goals are in `non-goals.md`; built
work is described in `architecture.md`. Refs are file + function name, never line numbers. Read
the code before picking an item up — an item's premise can go stale while its ask still reads
true.

## Next

- **The ruler's cursor follows the press.** Under an open envelope or the selection's handles a
  press goes to them (`canvas/owner.rs` `pointer_owner`, the press order), but the ruler's
  cursor still shows ahead of them; the ruler's comment claiming it "takes the press from every
  tool" is wrong. Ruled: the cursor gives way as the press does (the cursor says what a press
  will do), and the comment says so. Pin it in `canvas/cursor_pick.rs`'s
  `press_agreement_tests`.

- **Five import-report rows move to the part they are about** (`foreign/mod.rs` `Row`
  constants and the readers' rows; `Part` already has `Variables` and `Components`). Ruled:
  Figma *Variables* (Enterprise plan) → Variables; Sketch *Picture overrides* → Components;
  Figma *Turned pictures* and *Turned or skewed picture crops* → Pictures; Sketch *Style
  overrides* → Components; Penpot *Library pages* → Components. `a_row_keeps_the_part_it_was_given`
  pins the mechanism; add the new parts to the readers' report tests.

- **The annotation draft is cleared with a document's other drafts.** `MastikApp::annotation_edit`
  is a typing draft like the name, description and link drafts in `app/state.rs`
  `DocTransient`, but `reset_transient_state` never clears it. Ruled: it joins `DocTransient`,
  and `reset_tests` asserts it.

- **components.md states who runs which passes.** *The commit door and pass order* says
  `EditorSession`'s commit is "the only door that writes through" the component passes, but
  `propagate::owed` has about ten callers (scripts, the player, list regeneration, push, import,
  export). Ruled: the sentence says the commit door is the only one that runs the whole
  `build::settle_edit`, the binding passes included, and that every other writer runs `owed`
  alone. Still open: whether `run_script` and the player should run the binding passes too, so
  a script writing over a bound field detaches it as the window does.

## Considerations

Ideas worth weighing, not yet decided or scheduled.

- **A lighter scripts player.** A file that runs a script carries about 2.6 MB more, gzipped,
  mostly the verb layer a script reaches the document through (`Host::verb` → `verbs::call`
  by name), a table of every verb that linking cannot thin. Scripts writing typed operations
  would let the page's build drop it, at the cost of scripts no longer going through the one
  verb registry that Command Mode and MCP share — which is worth more than the 2.6 MB
  (`design/prototyping-export.md` *The browser build*).

- **A timeline that starts over time when its use enters the view.** Agents dogfooding motion
  keep asking for cards that stagger as they come into view: a view drive scrubs each use by its
  place, so no clock is read and a per-use delay does nothing (`design/motion.md`, *Play*). A
  start on entering the view, then played over time on the use's clock, would let the delay
  apply. The tension: code export plays motion with no script, and CSS's own trigger for this
  (`animation-trigger`) is not yet in browsers, so it would need a script or wait for CSS.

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
