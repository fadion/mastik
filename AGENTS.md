# Mastik — working notes for coding agents

Mastik is a native 2D design tool in Rust (egui + wgpu), published at
`https://github.com/fadion/mastik`. This file holds the working rules every agent in this
repository follows. The design lives in `docs/`, open work in `docs/roadmap.md`, and history in
git.

## Documents

| File | Holds |
| --- | --- |
| `docs/architecture.md` | The index: the invariants in brief and one row per design file. Read it first. |
| `docs/design/*.md` | The design, one file per subsystem; headings keep the old § numbers. Open only the one you need. |
| `docs/decisions.md` | The key decisions, stated as they stand, under their old D-numbers. |
| `docs/archive/ledger.md` | The old §15 ledger (D1–D1100), **frozen**. Never read it whole; grep it for one number. |
| `docs/roadmap.md` | Open work and parked decisions, nothing else. |
| `docs/non-goals.md` | What is deliberately not built, one line each. |
| `docs/shortcuts.md` | The keymap. |
| `docs/context-menus.md` | The context-menu spec. |
| `docs/prototyping.md` | Prototyping: where each built part's design lives, and what is still open. |
| `todo.md` | The maintainer's private scratchpad, untracked. Never record anything there. |

### Keeping the record

- **Docs state what is true now.** Write the current rule and the reason for it. No session
  narratives, no "found in session N", no amendment trails, no counts that go stale. Git is
  the history.
- **When code and docs disagree, find out which is wrong** — it has often been the doc. If a
  fix changes a rule, change the sentence that states it; never leave it standing.
- **Edit the passage in place.** A change to the design rewrites the section it touches. A
  pixel nudge or a fix that restores documented behaviour needs no doc edit.
- **D-numbers are frozen.** Code comments cite `§15 D<n>` thousands of times; those resolve
  in `docs/decisions.md` for the key ones and in `docs/archive/ledger.md` for the rest
  (`grep -n '^\*\*D123 —' docs/archive/ledger.md`). **No new D-number is minted** and no
  ledger entry is written. A new decision that matters goes into `docs/decisions.md` as a
  line.
- **The roadmap holds open work only.** When something lands, delete its entry. A decided
  non-goal goes to `docs/non-goals.md` as one line so it is not re-argued.
- Name the subject in a sentence rather than "that function" — an insertion above it
  orphans the pronoun.

## Code comments

Comments are read by every agent that reads the code, so they cost on every read. The same
rule as the docs: state what is true now.

- A doc comment says what the item does and, when it is not obvious, why — **one to five
  lines**.
- A non-obvious constraint keeps one sentence: two defences that each look removable, an
  ordering that matters, a trap the next editor would "simplify" away.
- A test's doc says in one line what it pins. Add `flip: <mutation> → fails at <assertion>`
  only when the flip is what proves the test.
- **No history**: no session stories, no "found by", no ledger trails, no measurements kept
  only as history, no counts. Don't cite a D-number in a new comment; give the reason.
- **No references outside git.** A comment or doc never points at a mockup, a design file or
  any document the repository does not track: the reader cannot open it, and it may not exist
  next year. State the value or rule itself.
- When you edit an item whose comment breaks this rule, trim it in the same change.

## Building UI

Every surface should look and behave as if one person built the whole app. This holds whether
a feature comes with a design handoff or only a paragraph of directions: the handoff says
*what* goes on screen, and the codebase says *how* it is built. When the two disagree on a
control's look, the codebase wins unless the handoff is deliberately changing that control
everywhere. Then say so and change it everywhere.

- **Look before you build.** Before adding any control, row, list, menu, popover, dialog,
  tooltip or empty state, find how the app already does that thing: grep `ui.rs` for a
  primitive, find the nearest surface that shows the same kind of thing, and read
  `docs/design/app-chrome.md` (*Shared rules*, *Value fields*). Mention what you found.
- **Use the primitive, never a lookalike.** Fields are `ui::value_field*`, `ui::text_field`
  and `ui::search_box`. Buttons are `ui::field_button*`, `ui::toggle_row`, `ui::switch_row*`
  and `ui::segmented`. Dropdowns are a `ComboBox` with `ui::combo_chevron` and
  `ui::menu_rows`. Popups use `ui::menu_frame`, `ui::menu_place` / `ui::dropdown_place` and
  `ui::PopupGap` (a list under a field hangs `Dropdown`, a menu under a button `Menu`). Labels are `ui::labelled` and `ui::eyebrow`. Every control and row must
  come from these, not be painted by hand to resemble them. `clippy.toml` refuses egui's raw
  controls outside `ui.rs` for this reason. An `#[expect]` past it needs a reason that no
  primitive fits.
- **When nothing fits, extend what exists.** Add a variant, a parameter or a new primitive
  in `ui.rs` built from the existing parts: the same grounds, hairlines, states, heights,
  type sizes and hover. Then use it from every caller that needs it. Never write a
  one-off at the call site, and never write a second version of something that exists.
  If two places have drifted apart, bring them back to one.
- **Take numbers from the system.** Colours come from `theme::color` and `theme::text`,
  never literals. Sizes come from `ui::CONTROL_H`, `ui::MENU_ROW_H`, `ui::CONTROL_PT`,
  `ui::CONTROL_GLYPH_PT`, `ui::CARD_COL_GAP` / `ui::CARD_ROW_GAP` and their neighbours. A new
  constant needs a reason the existing one does not serve, written in its doc.
- **Icons come from the icon font.** Reuse a glyph that already means the thing: the
  same concept wears the same glyph everywhere, and one glyph never means two things. A new
  glyph follows the *Drawing rules* in `app-chrome.md` and should be legible at the size it
  is drawn. Then rebuild the font: `uv run crates/mastik-app/assets/icons/build_font.py`,
  the same on every platform.
- **Behave like the neighbours, too.** Match the existing hover and disabled states, the
  cursors, the tooltips' wording, the focus and keyboard behaviour (Escape, Enter, arrows,
  Tab), the undo step names, the status-line messages and the empty-state text. A control
  that does not apply is shown disabled with its reason, not removed.
- **Words follow the app's voice.** Write sentence case and the same verb for the same act.
  Name a thing the way the rest of the UI already names it.
- **Check it as a whole.** Compare the new surface with the closest existing one: heights,
  insets, gaps, alignment of text across neighbouring controls, and how it looks at both
  themes. A popup whose height changes with its content calls `ui::settle_size` after its
  `Area`. If the surface has interactive grounds, it joins `control_audit`'s list.
- **Record a new rule where the others live.** A new shared primitive or convention gets a
  line in `app-chrome.md` *Shared rules*, so the next feature finds it.

## Editing files

- **Edit with an exact-match editing tool. Never rewrite a source file with a script** — no
  `sed -i`, `perl -pi`, in-place `awk`, heredoc or Python regenerating an existing file,
  including a throwaway flip-check. A stream editor once left a 3,900-line file at zero
  bytes. Reading with `cat`, `grep`, `sed -n` is fine.
- On Windows a script rewrite also flips LF to CRLF (`core.autocrlf` is false here). A
  one-line change that `git diff --stat` reports as thousands is that.
- **Anchor an insertion on the line above, never on the item below.** Anchoring on a `fn`,
  `#[test]` or `#[derive]` line puts the new item between that item and its doc comment, and
  every gate stays green. After inserting, read the result: does the item below still have
  its doc, and does the run above your new item describe *it*?
- To revert a flip, use the inverse edit, then `git diff` the file against `HEAD`.
- Copy a file to a scratch location before an experiment you expect to revert. `git checkout
  <file>` throws away uncommitted work along with the mistake.
- After deleting or renaming anything, grep the old name: `cargo doc` cannot see
  `#[cfg(test)]` modules, where much of the prose lives.

## Git

- **Commit only when asked.** Finishing a task is not the ask; leave the work in the tree and
  say it is ready.
- One logical change per commit, Conventional Commits (`type(scope): subject`). No
  attribution trailer.
- **Stage specific files. Never `git add -A` while another agent is working in the tree** —
  it picks up that agent's half-finished work.
- Several agents in one tree on disjoint files is fine. When two touched one file, stage
  exact content (`git apply --cached --recount` of a hunk-filtered patch, written as bytes),
  then build and test the staged tree from `git checkout-index -a --prefix=…` with its own
  `CARGO_TARGET_DIR`. Check free disk first: such a build is ~11 GB, and `cargo check
  --all-targets` (~1 GB) is usually enough.
- Version bumps and tags are explicit-only. **A tag is a release**: CI builds it and every
  installed copy offers to update to it. A dry run is the Release workflow's
  `workflow_dispatch`.
- Identity values are permanent: Velopack `--packId Mastik`, the channels
  `win-x64`/`linux-x64`/`osx-arm64`, and `platform::chrome::APP_ID`
  (`io.github.fadion.Mastik`). Add a channel; never rename one.

## Running the app

**Never launch the GUI as a check** — the window grabs the user's mouse and keyboard. Drive
the app without a window (below), or ask the user to look and say what to look for.

- **Rendering:** `cargo run -p mastik-app -- export doc.mastik --svg -o out.svg` (`--png`
  through the CPU backend, `--json` for the MCP snapshot). To compare an SVG import against a
  browser, serve it over HTTP, not `file://`.
- **The app itself, driven and looked at:** put commands in a file, one a line, and run
  `MASTIK_DRIVE=<file> cargo test -p mastik-app --bin mastik -- driver::agent::drive --ignored
  --nocapture`. `help` lists them: click a control by its text or `icon:name`, drag, type,
  list the controls or layers, `shot <png>` for a picture with the artwork in it (Windows).
  Use it to see UI you build or change, before asking the user to. The same driver runs in
  tests (`docs/design/testing.md`, *The driver*): a flow across features gets a journey.
- **Chrome, in numbers:** a throwaway `#[test]` printing pixels or vertices, run with `--nocapture`.
  `egui::Context::default()`, `theme::install(&ctx)`, one `ctx.run_ui(…)` for fonts.
  `MastikApp::headless(&ctx)` builds the whole app without GPU, font threads or prefs.
- egui probe traps:
  - Interaction state is last frame's — pump several frames, and prefer a state you can set
    (`selected`) over one you drive the pointer into.
  - A tooltip's ink never reaches `.shapes`; assert on the `Response` it hangs from.
    `Ui::scope`'s response is never hovered — use `ui.interact(rect, id, Sense::hover())`.
  - The app counts its own double-clicks (`ui::double_clicked`). Move the pointer onto the
    widget before the first press. Plain egui widgets need ~40 idle frames between clicks.
  - **Never nest two `Context` accessors** (`ctx.data_mut(|d| … ctx.cumulative_pass_nr())`)
    — it deadlocks. Read into a local first.
  - `UiBuilder::scope_id` stabilises ids; `id_salt` does not.
- **Flip-check every new test**: break the fix the plausible way, predict which assertion
  fails, run it, put it back. A flip that does not bite is a coverage finding — say so in
  the test's doc. Name the mutation by function, not by the text removed (identical lines
  exist). Assert the fixture reached the state you think it did.
- A test whose assertion depends on work finishing must wait (`settle`), not sleep. Tests
  touching the OS clipboard must not run concurrently. Run a filtered set ~20 times before
  calling it stable.

## Build / test

```bash
cargo build -p mastik-app                  # target/debug/mastik.exe
cargo test                                # workspace; app tests: cargo test -p mastik-app
cargo clippy --workspace --all-targets    # --all-targets or the tests go unlinted
cargo fmt --all
cargo check --release -p mastik-app        # the only gate without debug_assertions
cargo doc --workspace --no-deps --document-private-items
```

Once at the close of a session, not in the edit loop:

```bash
cargo test --workspace --release 2>&1 | tee /tmp/release-run.log
```

Keep the whole log; a red run here cannot be asked for again.

- **Suite time is mostly linking and launching binaries, not running tests.** An edit to
  `mastik-core` relinks every test executable, and macOS checks each freshly linked one
  before its first launch. So each crate's integration tests are **one binary**,
  `tests/all/main.rs`, with a module per subject: a new test file goes in `tests/all/` and
  gets a `mod` line there, never a new `tests/*.rs`. Shared helpers are `crate::common`.
  The tests share one process and run in parallel threads, so a test never names a temp
  path by `std::process::id()` alone, and one that needs the process to itself (a
  `#[global_allocator]`) stays a `tests/*.rs` file of its own, as `table_read_peak.rs` and
  `per_row_memory.rs` do. So:
  - **One cargo job at a time.** Parallel builds, clippy and doc runs fight over the target
    lock and queue their new executables behind the same check.
  - **In the edit loop, run only the tests of the files you touched** (`-p <crate> --test
    all <module>::`, or a narrower filter), and one workspace clippy; the full suite once,
    at the close.
  - **No second `CARGO_TARGET_DIR`** unless the Git section's case needs one (two agents
    in one file): a fresh target directory builds and launches thousands of new build
    scripts and proc macros.

- **`--workspace` and `-p` compile different code** (feature unification changes dependency
  layouts and enabled decoders). Re-run clippy and the relevant test with `-p` on the crate
  you edited, after the test build.
- **The doc gate** denies broken intra-doc links. It needs `--document-private-items` and
  cannot see `#[cfg(test)]` items, `crates/*/tests/` or `build.rs` — there, write plain
  backticks, never `` [`link`] ``. Check your own diff:
  `git diff <base> -- crates/ | grep -E '^\+ *(///|//!).*\[`'`, then ask whether each hit's
  item is `cfg(test)`.
- **Dead code blind spots:** `dead_code` never fires on a `pub` item in a lib crate, and a
  derived `PartialEq` hides an unread field. After removing a caller or reader, grep the name
  and read the struct.
- **Platform arms:** `cfg(unix)`/`target_os` code compiles only on CI here. WSL Ubuntu has
  Rust and runs the Unix arms locally (pipe output through `tr -d '\0'`):
  `wsl.exe -d Ubuntu -- bash -lc 'cd /mnt/c/<path-to-repo> && CARGO_TARGET_DIR=$HOME/mastik-wsl-target cargo test -p mastik-app --bin mastik -- <filter>'`.
  WSL also runs Docker, for throwaway Fedora containers. From Git Bash, put commands in a
  script and run it with `MSYS_NO_PATHCONV=1`.
- **Windows CI checks out with `core.autocrlf=true`** and this machine does not, so an
  `include_str!` test matching `\n` can pass here and fail there.
- `cargo test` stops at the first failing target; run `cargo test --workspace --release`
  before pushing a CI fix.
- On-device GPU tests: `cargo test -p mastik-render --release --test all -- --ignored
  --test-threads=1`, with nothing else running (timing tests fail under load).
- Two ignored suites block CI: after changing an inspector, chart, layout or Settings card run
  `cargo test -p mastik-app --bin mastik -- driver::sweep --ignored`; after changing `svg_in` run
  `sh crates/mastik-export/tests/fetch-svg-suite.sh`, then
  `cargo test -p mastik-export --test all -- svg_suite --ignored`.
- Python here is a Store stub; never pipe into `python -`.

### Gates that look like they cover something and do not

Before trusting a gate on a defect it was quiet about, read its predicate, and break the
thing it claims to cover to see it go red. Known holes:

- `clippy::duplicated_attributes` (impl blocks included) sees only code clippy compiles;
  `mastik-core`'s `tests/all/duplicated_attributes.rs` scans the rest, single-line attributes only.
- No gate catches an unused dependency.
- `valve_condition_gate` reads a 160-character window and excuses a line by a marker within
  15 lines back / 4 forward. Put the marker last in its comment block.
- A test comparing two hand-kept lists checks that they agree, not that either is complete.
- A command in a doc is a claim: when one comes with a figure, run it, with a control.
