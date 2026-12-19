---
name: mcp-dogfood
description: Mastik's MCP self-improvement loop — a headless Opus tester designs a realistic page through the MCP of a fresh build, reports where the tools got in its way, and this session validates each finding, fixes what holds, rebuilds and runs again. Takes the number of runs ("/mcp-dogfood 5 runs"; default 3, at most 10) and stops early after a run with no meaningful findings; "prototypes" or "motion" runs the loop on prototyping or on animation instead, on a surface a setup pass builds first. Use when the user asks to dogfood, exercise, stress or improve the MCP tools by using them, or to "run the MCP loop". Not for reviewing MCP code without using it (that's /code-review) or for one tool's bug the user already named.
---

# The MCP dogfood loop

Each run: **build → serve → tester → validate → fix → gates → commit**, then the next run on the
new build.

The tester is a separate `claude -p` process, not an `Agent` subagent. A subagent shares this
session's MCP connection, and with it a tool list read from an older build. A fresh process reads
the tools of the build it was started on.

`scripts/run_tester.py` does one run's mechanics, the same on macOS, Windows and Linux: run it
with `uv run .claude/skills/mcp-dogfood/scripts/run_tester.py`, written `run_tester.py` below.
This session does the judging. `mastik` below is the fresh build, `target/release/mastik`
(`mastik.exe` on Windows).

## Arguments

- **Runs:** the number written with "runs" ("5 runs"), else a bare number outside quotes. With
  none, 3; never more than 10.
- **"no commits":** leave every fix in the tree instead of committing it.
- **"all tools":** the tester's proxy lists every tool (`--tools all`), not the core set. By
  default it sees what a person's agent sees.
- **A brief** in quotes is used for every run instead of the pool. Write it to a file in the
  scratchpad and pass `--brief-file`. Under "prototypes" it needs both halves, the surface then
  `Prototype:` and the prototype, as the pool's entries have, and under "motion" the surface
  then `Motion:`; the script refuses one without.
- **"brief N":** the pool's entry numbered *N* in its briefs file, for every run, as
  `--brief-index <N - 1>`. It replaces the start offset of Phase 0.
- **"prototypes":** the runs dogfood prototyping instead of page design, on a surface built
  first. Follow *Prototypes* below; everything else in this file holds.
- **"motion":** the runs dogfood keyframe motion, on a surface built first. Follow *Motion*
  below; everything else in this file holds.

Without "no commits", invoking this skill is the ask to commit. A run's fixes are committed
through the `commit` skill before the next run starts, so a later run never tests a
half-finished change.

## Phase 0: the ground (once)

1. **Check the tree with `git status --short`.** It must be clean apart from this skill's own
   folder. Other uncommitted work means someone has something in flight: stop and ask.
2. **List the hosts** with `run_tester.py --check`. If a Mastik window is listed, ask the person
   to close it, and never close it yourself. The proxy prefers the window, so the tester would
   edit their open window, running whatever build the window was started from.
3. **Don't call this session's own `mastik` MCP tools while the loop runs.** Where this
   session has them, that proxy is a stale copy (`%LOCALAPPDATA%\Mastik-mcp` on Windows, or
   the folder `MASTIK_MCP_COPY` names), whose serves the script may stop.
4. **The `claude` CLI needs a sign-in of its own.** A session in the desktop app signs in
   through the app, which the tester's `claude -p` does not share, so the script refuses (exit
   1) until `claude auth login` has been run in a terminal. Signing in is the person's to do.
5. **Read `rejected.md`.** Its findings were judged and declined. A run that reports one again
   does not count it as new.
6. **Pick a start offset**, unless "brief N" was given: a random number from 0 to one less than
   the pool's size (8 entries in `briefs.md`, 5 in `briefs-prototype.md` and in
   `briefs-motion.md`), kept for this
   invocation. Run *n* uses brief `offset + n - 1`, so runs rotate and a second invocation does
   not replay the first. The script wraps an index past the pool's end, so a larger offset
   repeats an entry rather than reaching a new one.

## Phase 1: one run

Start the run in the background with `run_in_background`, and wait for the notification:

```bash
uv run .claude/skills/mcp-dogfood/scripts/run_tester.py --run <n> --brief-index <offset + n - 1> --out <scratchpad>/dogfood/run<n> [--all-tools] [--brief-file <path>] [--photos <folder>]
```

**What the script does.** It:
- stops the serves from the fresh build or from the MCP copy. It refuses with exit 4 if a serve
  from any other install is running, because that is someone's work;
- builds `target/release`;
- seeds `page.mastik` with an empty Luau script through `mastik run`;
- copies in photos from `--photos`, else `MASTIK_DOGFOOD_PHOTOS`, and names them in the
  prompt. With none, pass 2 has nothing to place, and the script warns;
- starts a `serve` from the fresh build for the tester's proxy to find;
- runs the tester on `tester.md`, from the run folder, with:
  - no user or project settings and no skills;
  - only the MCP tools and ToolSearch;
  - the model alias `opus`;
  - a $20 budget (`--budget-usd`).

**Exit codes:**

| Code | Meaning | Do |
| --- | --- | --- |
| 0 | A report was collected. | Validate it. |
| 3 | A window is running. | Ask the person to close it. |
| 4 | A serve from another build is running. | Ask the person about it. |
| 5 | A window or another host appeared during the run (`invalid.txt`). | Discard the run and run it again. |
| 6 | The tester ended without a report: a crash, the budget, or no JSON block. | Read `answer.json`, then fix the cause or run it again. It is **not** a clean run. |

A run past an hour is hung: stop it and treat it as exit 6.

**The run folder holds:**
- `prompt.md`;
- `answer.json`, `claude`'s JSON result;
- `report.md` and `findings.json`;
- `transcript.jsonl`;
- `calls.jsonl`: one line per tool call, holding its number, tool, arguments, whether it failed,
  and the start of its answer;
- `page.mastik` and `page.png`.

**Look at `page.png`.** A page that is not a realistic, finished design means the run did not
test what it should. Say why, from the transcript.

## Phase 2: validate

Validate every finding in `findings.json`:

1. **Find its call in `calls.jsonl`.** The tester's account can be wrong, so read the exact
   arguments and answer. If no call matches, the finding is rejected.
2. **Reproduce it on the fresh build.** The normal route is a test: the call's arguments put
   through the verb or handler in `mastik-core/tests/all/verbs.rs` or `mastik-app`'s `mcp` tests,
   asserting the answer the tester saw. Once flip-checked it is the fix's test as well. Keep a
   small headless run, with `--brief-file` holding two or three lines that make only that call,
   for a finding that needs a live session: the tool list, the proxy, short ids, a host's
   state. This session's MCP is stale, and the transcript's ids are short ids (`n48c_36`),
   which only the proxy's connection reads.

   For a batch write there is an offline route: `mastik run <steps.json> --in
   <copy of page.mastik> -o out.mastik`. It needs full ids from `mastik inspect <file> outline`.
   It also starts from the finished page, not from the state the call saw.
3. **Judge it.**

   A finding **holds** when a typical agent would make the same mistake, or would need the
   missing piece for real work.

   It is **rejected** when any of these is true:
   - the tester misread a description that is clear;
   - it contradicts the design: what `docs/design/mcp.md` and the subsystem's design file say
     the tools do or leave out, a line of `docs/non-goals.md` or `docs/decisions.md`. Ask
     `design-oracle` rather than judging from `non-goals.md` alone: most of what the tools
     deliberately leave out is stated in the design files, not there;
   - it is one sentence of wording with no failure behind it.

   Before agreeing to a merge or a rename, read `docs/design/mcp.md` *Core*: a rename breaks
   every agent's memory of the old name.

   An error that comes from the client and not from Mastik (such as "No such tool available")
   holds only when Mastik's own descriptions or instructions could have prevented it.
4. **Record a rejection** in `rejected.md` as one line. Name the capability, not the tool, so
   the line survives a rename, and say why the finding does not hold. A rejection that is a
   design decision goes to `docs/non-goals.md` or `docs/decisions.md` instead, as `AGENTS.md`
   says.

**A finding is meaningful** when it holds and is none of these: cosmetic wording, a `Keep:`
note, or a repeat of `rejected.md`.

**A run is clean** only when all three are true: the script exited 0, `page.png` shows a
finished page, and no finding is meaningful.

## Phase 3: fix

For each finding that holds, most damaging first:

1. **Fix it where the design puts it:**
   - the verb or its parameters: `mastik-core::verbs`, `mastik-mcp::schema`;
   - the handler: `mastik-app::mcp`;
   - the instructions every agent reads: `mastik_mcp::wire::INSTRUCTIONS`.

   Follow `AGENTS.md`: exact-match edits, a test per behaviour with a flip-check, no history in
   comments.
2. **Update the design docs** when a fix changes a rule that `docs/design/mcp.md` states. Brief
   `arch-scribe` with what changed and why.
3. **Run the gates once per run**, with `rust-verify`, after the run's fixes are all in. A red
   gate sends you back to the fix it names, then the gates run again.
4. **Re-test a fix that needed a headless reproduction** on a build that has it.
   `run_tester.py --no-build` skips the build when you have just built. A fix whose
   reproduction is its test was re-tested by the gates.
5. **Commit the run's fixes** with the `commit` skill, unless "no commits" was given: grouped
   into two or three logical commits (one per tool or subsystem the fixes touch), each
   `fix(mcp): …` or `feat(mcp): …`, not one commit per finding. A `rejected.md` change goes in
   the run's last commit, or in a `chore(claude): …` commit of its own if nothing else was
   committed.

A finding too large for the loop goes to `docs/roadmap.md` as open work, not into a rushed fix.

## Phase 4: next or stop

- **Stop** after a clean run, or after the last run.
- **Stop or switch the brief** when most of a run's meaningful findings repeat what earlier runs
  of this invocation fixed or deferred: the brief has stopped reaching new ground. Without
  "brief N", the next run moves the offset on to an entry not yet run; with it, stop and say
  so.
- **Otherwise**, go back to Phase 1 with *n + 1*. The script rebuilds, so the next tester sees
  this run's fixes.

At the end:
- report each run: its brief, its findings (held, fixed, rejected, deferred), and its commits;
- say what stopped the loop;
- show the last run's `page.png` with SendUserFile where that tool exists; otherwise give its
  path;
- confirm with `run_tester.py --check` that no serve is left running.

## Prototypes

A prototype needs a design to play, so a `prototypes` invocation builds one first and every run
starts from a copy of it. Its briefs are `briefs-prototype.md`: each entry is a **surface**
(screens, a component with interaction variants, data tables, variables) and a **prototype** to
make on it. Pass `--prototypes` to every `run_tester.py` call.

**Phase 0 adds the setup**, after picking the offset:

0. **Check the browser player** is in `target/player` (`mastik_web_bg.wasm`). The HTML export
   packs it, and a release ships it but a `cargo build` does not; without it pass 4's export
   is refused. Build it once with `bash crates/mastik-web/build.sh`, which needs the
   `wasm-bindgen` version it names: install that with `cargo install --root <scratchpad>`
   rather than over another version on the PATH.

1. **Build the surface** in the background, as a headless run like any other, never an `Agent`
   subagent: one would share this session's stale MCP (Phase 0, step 3).

   ```bash
   uv run .claude/skills/mcp-dogfood/scripts/run_tester.py --prototypes --setup --brief-index <offset> --out <scratchpad>/dogfood/setup
   ```

   It runs `setup.md`, which asks for the static design and no interactions, and leaves the
   setup agent's manifest in `surface.json`. Exit 6 means no manifest: read `answer.json` and
   run it again.
2. **Check the surface**, not the manifest's word for it, with the fresh build:
   `mastik inspect <setup>/page.mastik` with `outline` (one top-level frame
   per screen), `components` (a main or set with variants), `tables` (each table the brief
   names, with rows) and `variables`. A surface short of any of these tests nothing in the runs
   after it: run the setup again rather than start them.
3. **Look at the setup's `page.png`.** The surface's own trouble with the tools is page
   design's, which the plain loop covers: leave it out of this loop's findings.

**Each run** uses the same brief, `--brief-index <offset>`, and starts from the surface,
`--seed <setup>/page.mastik`, so a finding that goes away after a fix went away because of the
fix, not because of a different design. The script rebuilds before each run; the surface is a
saved document, which the new build reads. Switching the brief (Phase 4) means a new setup run
for the new entry, in its own folder, and the runs after it seed from that surface.

**A finished run** is judged by the prototype, which `page.png` does not show. Read it with
`mastik inspect <run>/page.mastik prototype` (`get_prototype`): every flow reaches the
screens the brief links, the interactions read as the brief asks, and `holds` is empty. A
run is clean only when that holds as well as the rest of *A run is clean*.

**What is not offered** is not a finding: agents have no play tool and no video export, by
design (`docs/design/mcp.md`). A finding that the tester could not check how its prototype
plays is a finding only where `get_prototype` or a read could have told it and did not.

## Motion

Motion runs like *Prototypes*, with these differences. Its briefs are `briefs-motion.md`: each
entry is a **surface** (screens, a component placed as several instances, a component with
variants, stroked paths, a scrolling frame) and the **motion** to give it. Pass `--motion`, not
`--prototypes`, to every `run_tester.py` call. The setup pass runs `setup-motion.md`, which asks
for the static design with no keys, timelines or interactions.

**Check the surface** with `outline` (one top-level frame per screen, the instances placed) and
`components` (each main the brief names, a set with its variants). A surface missing a part
the brief moves tests nothing in the runs after it: run the setup again.

**A finished run** is judged by its motion, which `page.png` does not show:

- **Read it** with `mastik inspect <run>/page.mastik motion --at 0,<mid>,<end>`
  (`get_motion`), the times taken from each timeline's `says`. Each timeline the brief names
  is there with its tracks, an entrance moves from somewhere at 0 and is settled by its end,
  a stagger shows growing delays in `instances`, and `notes` is empty.
- **Look at it** where the read cannot settle what it shows (an order, a path followed, a
  colour): `mastik export <run>/page.mastik --svg --animated --frames -o target/probe/motion`,
  served by `probe-static` (`probe-static-mac` on a Mac) and opened in the browser pane. There,
  `document.getAnimations()` paused at a `currentTime` gives a still at any moment.

**What is not offered** is not a finding: agents have no play tool and no video export, and
only what CSS `@keyframes` can play is keyable, so text that counts and paths that morph are
out (`docs/design/motion.md`, `docs/non-goals.md`). A finding that the tester could not tell
how its motion plays is a finding only where `get_motion` could have told it and did not.

## Keeping the skill current

- **The tester prompt names no tool.** It asks for capabilities, so tools can be merged and
  renamed without the skill going stale.
- **When a brief stops reaching an area,** change `briefs.md`, `briefs-prototype.md` for
  prototyping or `briefs-motion.md` for motion. The script reads their `## Pool` and `## The
  passes` lists, so keep those headings, and an entry's `Prototype:` or `Motion:`, where it
  splits the entry.
- **When the CLI used for reproducing changes,** edit Phase 2.
