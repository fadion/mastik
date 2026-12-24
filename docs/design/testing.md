# 11. Testing strategy

How each layer is tested, what the golden files do and do not cover, the driver that runs the whole app without a window, how foreign formats are held to other tools, and the isolation rules that keep tests off the developer's machine. (Original §11.)

## Layers

- **`mastik-core`**: exhaustive unit and property tests, zero GPU. Random op sequences preserve tree invariants (acyclic, parent/child consistency, id uniqueness); undo/redo is exact, but for a chart's generated parts, which no undo step holds and which may come back under new ids (`charts.md`, *Regeneration*); `update ≡ rebuild`; serialization is deterministic (save∘load∘save = save).
- **`mastik-export` and CPU render**: golden files, byte-exact, runnable on any CI box with the bundled font only.
- **GPU**: feature-gated smoke tests with perceptual tolerance; not in the default CI gate.
- **Colour choke point**: per-backend pixel verification, re-run on every renderer version bump (invariant 7).
- **Round-trip gates**: Document → SVG and Document → snapshot cover every NodeKind. `the_fixture_holds_one_node_of_every_kind` walks the golden document and checks the set against `kind_name`'s own arms; the exhaustive `match` makes a new variant a compile error whose repair grows the set.
- **Foreign formats**: held to the other tool's published schema or to another renderer's picture, never only to our own reader (*Foreign formats*, below).

## Goldens

`crates/mastik-export/tests/all/goldens.rs` compares `tests/goldens/every-kind.svg` and `every-kind.json` byte for byte against a fixture holding one node of every `NodeKind` (every effect kind, every `Brush` kind, a `Normalized` pivot, a progressive blur, a stroke with a width profile and two caps, a live-brushed path and an adjusted picture). Regenerate with `MASTIK_UPDATE_GOLDENS=1 cargo test -p mastik-export --test all goldens::`; read the diff before committing. The fixture is that file's own, not the shared `common::fixture()` (eight kinds, two dozen substring assertions). Every other export test asserts on substrings and in-process measurements; the goldens complement them by catching a value that merely changed.

- **Coverage sets are read off the code.** `every_kind`, `every_effect` and `every_paint` are read from the arms of the exhaustive `kind_name`, `effect_name` and `paint_name` matches, so a new variant is in neither golden until the fixture grows. Hand-kept lists let a one-arm repair pass with the fixture unchanged.
- **Cross-platform byte stability** requires that no file carries a full-precision float from transcendental arithmetic. The JSON snapshot writes paths through the SVG writer's four-place `path_d`, and rounds `world_bounds` and the transforms to four places. `pivot` is not rounded and is exact in the fixture's one pivot (D968, D972).
- **Line endings.** `.gitattributes` marks the golden directory `-text`, so a `core.autocrlf=true` checkout does not rewrite the files the comparison reads (D967). `arm_names` reads `goldens.rs`'s own source and ends a function at `"\n}"`, not `"\n}\n"`, so it holds under either line ending.
- **Standing gaps.** No golden holds a `<radialGradient>` or a `<textPath>`.
- **The PNG golden is compared within a tolerance, not byte for byte.** `every-kind.png` is the fixture through `png::raster_of`; `png_is_within_tolerance_of_its_golden` premultiplies both sides and passes when no channel moved more than 2 and at most 0.1% of pixels moved at all. One file serves every architecture. Regenerating rewrites it only when the render is outside the tolerance, so a run on another machine leaves it alone.
- **A failed picture test leaves a page of its pictures.** `report.rs` writes `target/tmp/failures/<test>/index.html`: each failed case's expected and actual pictures and the actual again with every differing pixel red, by the test's own rule for differing. The PNG golden, the import corpora and `independent_render.rs` use it, and CI uploads the folder from a red run.
- **Why the tolerance.** `vello_cpu` accuracy varies with SIMD level, and only on strokes; export pins `Level::baseline()`, which is target-derived (the scalar fallback on x86_64, NEON on aarch64) (D304). On x86_64, AVX2 against scalar moves a stroked curve's edge pixels by up to 2 premultiplied, 9 straight-alpha — hence the premultiplied compare. On aarch64 (Apple M1), NEON against the scalar fallback on the fixture moves one pixel of 128,000 by 1, from the open `Arc`'s 2-px centred stroke. The golden was made on aarch64; CI's x86_64 runners are the first comparison across architectures. If they need more than the tolerance outside strokes, the answer is one file per architecture, not a wider tolerance.
- **A `vello_cpu` bump moves strokes too.** The `=0.0.9` → `=0.2.0` bump moved 78 pixels of 571,200 by 1, all from one mitered outside stroke, which the tolerance absorbs; a bump that fails the PNG golden moved more than stroke rounding and is the finding. `cpu.rs` `raster_settings` spells out all four rasterizer settings and `export_settings` both render settings (`num_threads: 0`, as `multithreading` is off), because the bump moved `RenderMode` to another struct and `..Default::default()` kept compiling while changing meaning (D414).
- A byte comparison cannot see a value that did not change (an optimisation like linear-time def collection changes no bytes) or its own fixture's blind spot (a field elided by `skip_serializing_if` that the fixture never sets, such as `effects` and `pivot` once were).

## Chrome pictures

`mastik-app`'s `chrome_pictures.rs` holds five surfaces, in both themes, to approved pictures in `crates/mastik-app/tests/chrome/`: the panes, two inspectors, the stroke popover and *Batch rename*. It covers what `control_audit` cannot measure: a wrong glyph, a crooked row, a clipped label.

- **On trial.** The test is `#[ignore]`d and CI runs it on Windows as a step that never fails the job, until a runner's WARP is known to draw what the approving machine's does. Run it with `cargo test -p mastik-app --bin mastik -- chrome_pictures --ignored`.
- **Windows only, on WARP.** `egui_kittest` draws the headless app offscreen, through the `driver/picture.rs` the driver's pictures share, and prefers a software adapter, which every Windows machine has; the test asserts it got one. Its compare is per pixel with antialiasing recognised, at its default threshold, and no pixel may fail. There is no whole-picture score such as SSIM: one wrong glyph is some two dozen pixels.
- **Approving a change.** A failure leaves `<name>.new.png` and `<name>.diff.png` beside the approved picture, both untracked. `UPDATE_SNAPSHOTS=1` approves what is drawn; look at the pictures before committing them.
- **Each picture is cropped close to its surface**, so a change to one surface re-approves one pair. A new surface is a row in `surfaces`.
- **Pixels nothing painted take `App::clear_color`**, as in the window. The artwork is absent: a headless app has no device to draw it with.

## The driver

`mastik-app`'s `driver/` (`#[cfg(test)]`) runs the whole headless app as a person does: pointer and key events through `eframe::App::ui`, on a clock of its own. A control is found by what is painted on it, its text or its icon as `icon:trash` (the names in `theme::icon::ALL`), and only where the pointer can reach it. Each `Driver` has its own library folder in temp, removed with it, and autosave off, since autosave runs on the machine's clock. The player's window runs as a second window, as on a desktop. `close_window` asks the window to close; `crash` drops the app and launches it again over the same library.

- **`driver::agent`** is how a coding agent looks at the app: an ignored test that reads commands, one a line, from the file `MASTIK_DRIVE` names. Run it with `MASTIK_DRIVE=<file> cargo test -p mastik-app --bin mastik -- driver::agent::drive --ignored --nocapture`; the command `help` lists the rest.
  - It stops at the first command that fails. With `MASTIK_DRIVE_FOLLOW` set it reports the failure and follows the file as it grows, until `quit` or ten minutes with nothing new, because a run holds the test binary the next build replaces.
  - `open` works on a copy, so the caller's file is never written.
  - `shot` saves a picture, on Windows only. It draws on the machine's GPU so the artwork shows; the canvas's renderer crashes on WARP, so with a software adapter alone the canvas stays empty.
- **`driver::journeys`** are a person's steps across features (save and reopen, close over unsaved work, recover after a crash, take a kit's update, play a prototype). A rule of one feature is tested beside that feature. They cost milliseconds each and run with every test run. `Driver::autosave` draws the frame an autosave falls due on, so a journey says when one happens. What a worker fills in (a version's summary, a kit's tiles) is pressed with `click_when_there`, never `click`: on a busy machine it comes frames later.
- **`driver::sweep`** clicks and right-clicks every enabled control on a few editor screens: nothing panics, `Escape` puts away whatever came up, and the document saves and reads back the same.
- **`driver::monkey`** plays seeded random `driver::agent` commands, checking the document after each. Every 25th is `unwind`: undoing everything must give the first document and redoing it the last. The comparison leaves out what no undo step holds by design: the document's `meta`, and a chart's part ids and `minted`. A failure is shrunk and printed as a script `driver::agent` replays. A few short runs go with every test run; `MASTIK_MONKEY=<first>..<last>` (the last left out) with `driver::monkey --ignored` searches at length.
- **What it cannot see:** the real clipboard, native dialogs, drags to or from other programs, the system's side of the window (moving, resizing, maximising), IME input, and differences between graphics drivers.

## Foreign formats

A reader and a writer of one format can share a misreading, and then every round trip passes. So each foreign format is also held to something the other tool published or drew.

- **Published schemas.** `mastik-core/tests/all/common/json_schema.rs` checks JSON against a schema, knowing only the keywords Sketch's draft-07 schema and Figma's OpenAPI 3.1 spec use; `oneOf` is read as `anyOf`, since both pick a branch by its tag. `required` and refusing unknown keys are switches (`Rules`). Each schema is vendored beside its tests (`tests/schemas/`) with a README giving its source, how to refresh it and its licence.
  - Every Sketch file a `mastik-export` test writes goes through `sketch_schema::export`, held to `@sketch-hq/sketch-file-format` 6.5.0 (the last: its repository is archived) with `required` on. `every_test_export_is_checked` refuses a test that calls `mastik_export::sketch::export` directly.
  - Every hand-written `file.json` a `figma_in.rs` test reads is held to the `GET /v1/files` response schema of Figma's REST spec, with `required` off, since a fixture names only what its test reads, and every key the spec does not name refused. `AHEAD_OF_SPEC` lists what the reader handles that the spec omits (`vectorNetwork`, the glass effect), each with its reason; `import_off_spec` is for a test that feeds off-spec input on purpose.
- **Our exports in another renderer.** `independent_render.rs` draws each layer of the goldens' fixture three ways: by the CPU backend, by `resvg` from our SVG, and by `resvg` from our PDF as `hayro-svg` reads it back. Text goes out as outlines, since live text is the reader's to shape. A layer must match within the corpus tolerance (below) or its export must report it approximated. A layer with any note is excused whole, so a fault in a noted layer's other features goes unseen.
- **Import corpora** (`corpus.rs`). Each case is imported, drawn by the CPU backend and graded against another renderer's picture of it: *pass*, *noted* (differs, and the import reported a skip or an approximation), *silent* (differs with no note), *refused* or *crashed*. A pixel differs when no pixel in the other picture's 3×3 neighbourhood is within `VISIBLE` on every premultiplied channel, since two rasterizers place an antialiased edge up to a pixel apart; a case passes when at most `PASS_SHARE` (1%) of its pixels differ. A checked-in list names every case that does not pass, and a run fails when any grade moves either way, so the list only tightens. A case within half `PASS_SHARE` of the line may cross it unflagged, so another machine's rasterizer does not flip it. `MASTIK_UPDATE_GOLDENS=1` rewrites a list; read what moved.
  - `svg_suite.rs`: resvg's own test suite at v0.47.0, against resvg's reference PNGs; list `tests/svg-suite.txt`. Each case is drawn with pixel snapping off (`RenderOverrides::set_exact`): resvg places edges exactly, and the 1-unit frame round every case, moved half a pixel by snapping at the suite's 1.5× scale, would fail it on its own. A case is framed on its root viewport when that is square (`width` × `height` from the origin, else the `viewBox`), since resvg fits each case's viewport into its 300-pixel picture; any other falls back to the usual 200-unit square. The suite is fetched into `target/` by `tests/fetch-svg-suite.sh`, never committed, so the test is `#[ignore]`d. CI fetches and runs it on the Linux leg only, since the grades are the import's, not the platform's.
  - `pdf_corpus.rs`: small PDFs in `tests/pdf-corpus/` from other producers (Chrome's print to PDF, the same rewritten by `pdftocairo`, `qpdf` restructurings), each with poppler's render of its first page; list `grades.txt`. The folder's README says how to add a file; a new one is small and made by us, since the repository is public.
  - `figma_corpus.rs`: Figma files in `tests/figma-corpus/<case>/` as the REST API sends them, each top-level frame graded against Figma's own picture of it, drawn on the box Figma drew; list `grades.txt`. A frame is also noted when its file asks for a family other than Inter, the only one the core lays out with. Cases are captured by `mastik-app`'s ignored `capture_figma`, which makes the app's own requests with a personal token and keeps only the pictures the file fills with; the folder's README says how.

## Tests must not touch the machine

`MastikApp::headless` and test-only seams swap in inert versions of outside resources, so the rule holds by construction rather than discipline:

| Resource | Mechanism |
|---|---|
| wgpu device | inert |
| `FontService` background threads | not started |
| Preferences file | `Prefs::ephemeral` (`#[serde(skip)]`), set by `headless` and checked on `save`'s first line; a flag on the value because `prefs.save()` has nine call sites (D370) |
| OS clipboard | process-wide `CLIPBOARD_OFF` flag checked at the four callers (`system_clipboard_text`, `system_clipboard_has_image`, `paste_image`, `copy_as_png`); `copy_as_png` reports it in the status line. A static because the clipboard is per process; checked at the callers, not inside `app::with_clipboard`, so the lock test still opens a real handle (D796, D798). Under test `system_clipboard_text` then reads the thread-local `TEST_CLIPBOARD`, which the driver fills with what the app copies |
| System file dialogs | `platform::file_dialog::FileDialog` opens nothing under `cfg(test)`: it takes the next paths queued on the thread by `file_dialog::answer`, else reads as cancelled. `clippy.toml` refuses `rfd::FileDialog::new` elsewhere |
| Installed AI harnesses | `assistant::find` finds none under `cfg!(test)`, since looking runs the program it finds |
| Local network | phone sharing (`Sharing::begin`) listens on loopback under `cfg!(test)`; on the network's address the firewall would ask whoever runs the test |
| Per-machine library index | `library::cache::index_is_reachable()` is `!cfg!(test)`, read first in `LocalIndex::load` and `save`. A `cfg!` rather than `headless`'s flag because `Library::open` rebuilds the index and tests call it directly after building the app (D807, §9.5) |

Every `arboard` handle opened by this crate does so under one `Mutex` (`app::with_clipboard`): two threads opening the global clipboard at once corrupt the heap and kill the test binary. "This crate", not "the process": `egui-winit` keeps its own handle for `ctx.copy_text`, safe only while both are driven from the one UI thread (D859).

## Traps

- A golden that stays byte-identical may mean the change is invisible to it, not that the change is safe.
- After a `vello_cpu` bump, stroke diffs are expected; non-stroke diffs are not.
- Clipboard-touching tests collide only at certain interleavings; run a module's filter alone repeatedly.
- A fixture helper that sets a flag in a constructor is discarded by tests that call lower-level opens directly; use a `cfg!` seam there.
- `json_schema.rs` ignores a keyword it does not know, so a new or refreshed schema passes anything that keyword would refuse. Check its keywords against `check`'s arms first.
