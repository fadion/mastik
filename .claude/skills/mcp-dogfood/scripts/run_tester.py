# /// script
# requires-python = ">=3.10"
# ///
"""One run of the MCP dogfood loop: rebuild, start a serve from the fresh build, seed a blank
document, run a headless tester against that serve, and collect what it left. --check only
lists the hosts. Run it with `uv run`, the same on every platform.

The tester runs from the run folder with no repository, no user or project settings, no skills
and only the MCP tools (and ToolSearch, so they reach it as they reach a real agent). Its proxy
is the fresh build's; the serve it finds is the one this script started, so a stale serve
cannot answer it. A window or a foreign serve showing up during the run makes the run invalid.

--prototypes reads briefs-prototype.md, whose entries are a surface and a prototype; --motion
reads briefs-motion.md, whose entries are a surface and its motion. With --setup the run is the
setup pass instead: it builds the entry's surface from setup.md (setup-motion.md under
--motion) and leaves its manifest in surface.json. Without --setup, --seed starts the run from
that surface (a copy of the setup run's page.mastik) instead of an empty document.

Exit codes: 0 a report was collected; 1 the script failed; 3 a window is running; 4 a serve
from another build is running; 5 a window or foreign host appeared during the run; 6 the tester
ended without a report (crash, budget, no JSON block). The last line printed is the run folder.
"""

from __future__ import annotations

import argparse
import atexit
import glob
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from datetime import datetime
from pathlib import Path

WINDOWS = os.name == "nt"
SKILL = Path(__file__).resolve().parent.parent
REPO = SKILL.parent.parent.parent
EXE = REPO / "target" / "release" / ("mastik.exe" if WINDOWS else "mastik")
# What a run leaves in its folder besides the document, cleared before each run.
RUN_OUTPUTS = (
    "prompt.md", "mcp.json", "answer.json", "report.md", "findings.json", "surface.json",
    "invalid.txt", "calls.jsonl", "transcript.jsonl", "page.png",
)


def stop_run(code: int, why: str) -> None:
    print(f"run_tester: {why}", file=sys.stderr)
    sys.exit(code)


def host_dir() -> Path:
    """Where each running host leaves `<pid>.json`: the app's `one_window::window_dir()/mcp`."""
    if WINDOWS:
        return Path(os.environ["LOCALAPPDATA"]) / "MastikData" / "mcp"
    if sys.platform == "darwin":
        return Path.home() / "Library" / "Application Support" / "mastik" / "mcp"
    runtime = os.environ.get("XDG_RUNTIME_DIR")
    local = os.environ.get("XDG_DATA_HOME") or str(Path.home() / ".local" / "share")
    return Path(runtime or local) / "mastik" / "mcp"


def mcp_copy() -> str | None:
    """The folder of the copy a person's own agents run the proxy from, whose serves this loop
    may stop: `MASTIK_MCP_COPY`, else `%LOCALAPPDATA%\\Mastik-mcp` on Windows."""
    if os.environ.get("MASTIK_MCP_COPY"):
        return os.environ["MASTIK_MCP_COPY"]
    if WINDOWS:
        return str(Path(os.environ["LOCALAPPDATA"]) / "Mastik-mcp")
    return None


def processes() -> dict[int, str]:
    """Every running process's command line, by pid."""
    if WINDOWS:
        out = subprocess.run(
            [
                "powershell", "-NoProfile", "-Command",
                "Get-CimInstance Win32_Process | Select-Object ProcessId,CommandLine | ConvertTo-Json -Compress",
            ],
            capture_output=True, text=True, encoding="utf-8",
        ).stdout
        rows = json.loads(out or "[]")
        return {r["ProcessId"]: r.get("CommandLine") or "" for r in rows}
    out = subprocess.run(["ps", "-axo", "pid=,args="], capture_output=True, text=True).stdout
    found = {}
    for line in out.splitlines():
        pid, _, args = line.strip().partition(" ")
        if pid.isdigit():
            found[int(pid)] = args.strip()
    return found


def hosts() -> list[dict]:
    """The hosts whose registration names a live process: pid, host (window or serve), command."""
    running = processes()
    found = []
    folder = host_dir()
    if not folder.is_dir():
        return found
    for f in folder.glob("*.json"):
        try:
            entry = json.loads(f.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        pid = entry.get("pid")
        if pid in running:
            found.append({"pid": pid, "host": entry.get("host"), "command": running[pid]})
    return found


def unquoted(command: str) -> str:
    return command.replace('"', "")


def serves() -> list[tuple[int, str]]:
    """Every `mastik serve` running, by pid and command line."""
    return [
        (pid, cmd)
        for pid, cmd in processes().items()
        if re.search(r"mastik(\.exe)?\"?\s+serve\s*$", cmd, re.IGNORECASE)
    ]


def kill(pid: int) -> None:
    if WINDOWS:
        subprocess.run(["taskkill", "/F", "/PID", str(pid)], capture_output=True)
        return
    try:
        os.kill(pid, signal.SIGTERM)
    except ProcessLookupError:
        pass


def end_serve(serve: subprocess.Popen) -> None:
    """Stops the serve this run started, if it still runs, and reaps it."""
    if serve.poll() is not None:
        return
    serve.terminate()
    try:
        serve.wait(10)
    except subprocess.TimeoutExpired:
        serve.kill()
        serve.wait()


def wait_gone(pids: list[int], seconds: float = 10) -> None:
    deadline = time.time() + seconds
    while time.time() < deadline:
        running = processes()
        if not any(p in running for p in pids):
            return
        time.sleep(0.2)
    if not WINDOWS:
        for p in pids:
            try:
                os.kill(p, signal.SIGKILL)
            except ProcessLookupError:
                pass


def stop_serve() -> None:
    """Stops the serves this loop owns: the fresh build's and the MCP copy's, which would
    otherwise hold the one serve lock with a stale build. A serve from any other install is
    someone's work."""
    copy = mcp_copy()
    ours = [str(EXE)] + ([copy] if copy else [])
    running = serves()

    def owned(cmd: str) -> bool:
        cmd = unquoted(cmd)
        return any(cmd.lower().startswith(p.lower()) for p in ours)

    foreign = [(p, c) for p, c in running if not owned(c)]
    if foreign:
        stop_run(4, "a serve from another build is running: " + "; ".join(f"{p} {c}" for p, c in foreign))
    for pid, _ in running:
        kill(pid)
    # On Windows the exe stays locked until the process has gone.
    wait_gone([p for p, _ in running])


def find_claude() -> str:
    on_path = shutil.which("claude")
    if on_path:
        return on_path
    # The desktop app's bundled CLI, in a folder named by its version.
    if WINDOWS:
        pattern = str(Path(os.environ["APPDATA"]) / "Claude" / "claude-code" / "*" / "*" / "claude.exe")
    elif sys.platform == "darwin":
        pattern = str(Path.home() / "Library" / "Application Support" / "Claude" / "claude-code" / "*" / "*" / "claude")
    else:
        pattern = str(Path.home() / ".config" / "Claude" / "claude-code" / "*" / "*" / "claude")

    def version(p: str) -> tuple:
        name = re.sub(r"[^0-9.].*$", "", Path(p).parent.parent.name)
        return tuple(int(x) for x in name.split(".") if x.isdigit())

    bundled = sorted(glob.glob(pattern), key=version)
    if not bundled:
        stop_run(1, "no claude CLI on PATH or in the desktop app")
    return bundled[-1]


def standalone_env() -> dict[str, str]:
    """This environment without the variables a Claude Code session sets for its own children,
    so the tester runs as a standalone CLI with its own sign-in. `CLAUDE_CONFIG_DIR` and the
    `ANTHROPIC_*` settings stay."""
    return {
        k: v
        for k, v in os.environ.items()
        if not (k.startswith(("CLAUDE_CODE_", "CLAUDE_AGENT_SDK")) or k in ("CLAUDECODE", "CLAUDE_PID", "CLAUDE_EFFORT"))
    }


def check_signed_in(claude: str) -> None:
    """Refuses before the build when the CLI has no sign-in of its own: a session in the
    desktop app signs in through the app, which a `claude -p` it starts does not share."""
    done = subprocess.run(
        [claude, "auth", "status"], capture_output=True, text=True, encoding="utf-8", env=standalone_env()
    )
    try:
        signed_in = json.loads(done.stdout).get("loggedIn", False)
    except ValueError:
        signed_in = done.returncode == 0
    if not signed_in:
        stop_run(1, f"the claude CLI is not signed in; run `{claude} auth login` in a terminal first")


def entries(text: str, heading: str, name: str) -> list[str]:
    """The numbered entries under a `## <heading>` of a briefs file, each joined onto one line."""
    section = re.split(rf"(?m)^## {re.escape(heading)}\s*$", text, maxsplit=1)
    if len(section) < 2:
        stop_run(1, f"{name} has no '## {heading}' section")
    body = re.split(r"(?m)^## ", section[1], maxsplit=1)[0]
    found = [re.sub(r"\s+", " ", e).strip() for e in re.split(r"(?m)^\d+\.\s+", body)[1:]]
    if not found:
        stop_run(1, f"{name}'s '## {heading}' lists nothing")
    return found


def mastik(*arguments: str) -> int:
    return subprocess.run([str(EXE), *arguments]).returncode


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--run", type=int, default=1)
    ap.add_argument("--brief-index", type=int, default=-1)
    ap.add_argument("--brief-file")
    ap.add_argument("--prototypes", action="store_true")
    ap.add_argument("--motion", action="store_true")
    ap.add_argument("--setup", action="store_true")
    ap.add_argument("--seed")
    ap.add_argument("--all-tools", action="store_true")
    ap.add_argument("--photos", default=os.environ.get("MASTIK_DOGFOOD_PHOTOS"))
    ap.add_argument("--model", default="opus")
    ap.add_argument("--budget-usd", type=float, default=20)
    ap.add_argument("--out")
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--no-build", action="store_true")
    a = ap.parse_args()

    running = hosts()
    if a.check:
        if not running:
            print("no Mastik host is running")
        for h in running:
            print(f"{h['pid']:>8}  {h['host']:<7} {h['command']}")
        return
    if any(h["host"] == "window" for h in running):
        stop_run(3, "a Mastik window is running; the tester would edit it. Ask the person to close it.")

    if a.prototypes and a.motion:
        stop_run(1, "give --prototypes or --motion, not both")
    # A surfaced mode: its briefs, the word its entries split at, its setup prompt and its job.
    mode = None
    if a.prototypes:
        mode = {"briefs": "briefs-prototype.md", "half": "Prototype", "setup": "setup.md", "job": "make it play"}
    elif a.motion:
        mode = {"briefs": "briefs-motion.md", "half": "Motion", "setup": "setup-motion.md", "job": "make it move"}
    if a.setup and not mode:
        stop_run(1, "--setup builds a surface; give --prototypes or --motion too")
    if a.seed and not Path(a.seed).exists():
        stop_run(1, f"no seed document at {a.seed}")
    briefs_name = mode["briefs"] if mode else "briefs.md"
    briefs = (SKILL / briefs_name).read_text(encoding="utf-8")
    pool = entries(briefs, "Pool", briefs_name)
    if a.brief_file:
        brief = re.sub(r"\s+", " ", Path(a.brief_file).read_text(encoding="utf-8")).strip()
    elif a.brief_index >= 0:
        brief = pool[a.brief_index % len(pool)]
    else:
        stop_run(1, "give --brief-index <n> or --brief-file <path>")
    # A surfaced entry is its surface, then its job after `Prototype:` or `Motion:`; a brief
    # file under --prototypes or --motion must carry both halves too.
    surface = ""
    if mode:
        halves = re.split(rf"\s*{mode['half']}:\s*", brief, maxsplit=1)
        which = a.brief_file or f"brief {a.brief_index}"
        if len(halves) < 2:
            stop_run(1, f"{which} has no '{mode['half']}:' half")
        surface = re.sub(r"^Surface:\s*", "", halves[0]).strip()
        brief = (
            f"The document already holds this design, made in an earlier session: {surface} "
            f"Don't redesign it: read it, then {mode['job']}. {halves[1].strip()}"
        )
    passes = entries(briefs, "The passes", briefs_name)
    pass_text = "\n".join(f"{i + 1}. {p}" for i, p in enumerate(passes))

    claude = find_claude()
    check_signed_in(claude)
    stop_serve()
    if not a.no_build:
        built = subprocess.run(["cargo", "build", "--release", "-p", "mastik-app"], cwd=REPO).returncode
        if built != 0:
            stop_run(1, f"cargo build failed ({built})")

    if a.out:
        out = Path(a.out)
        out.mkdir(parents=True, exist_ok=True)
    else:
        # A fresh folder of this user's own, not a fixed name another user of a shared /tmp can own.
        stamp = datetime.now().strftime("%Y%m%d-%H%M%S")
        out = Path(tempfile.mkdtemp(prefix=f"mastik-dogfood-{stamp}-run{a.run}-"))
    # A rerun into the same folder must not leave an earlier attempt's results for this one's.
    for name in RUN_OUTPUTS:
        (out / name).unlink(missing_ok=True)
    shutil.rmtree(out / "photos", ignore_errors=True)
    # Claude names a session's folder after its real working path (`/private/var/…` on macOS).
    out = Path(os.path.realpath(out))
    doc = out / "page.mastik"

    if a.seed and not a.setup:
        shutil.copyfile(a.seed, doc)
    elif (seeded := mastik("run", str(SKILL / "seed.luau"), "-o", str(doc))) != 0:
        stop_run(1, f"seeding the document failed ({seeded})")

    photo_names: list[str] = []
    if a.photos and Path(a.photos).is_dir():
        into = out / "photos"
        into.mkdir(exist_ok=True)
        for f in Path(a.photos).iterdir():
            if f.is_file() and f.suffix.lower() in (".jpg", ".jpeg", ".png", ".webp"):
                shutil.copy(f, into)
        photo_names = sorted(str(f) for f in into.iterdir() if f.is_file())
    if photo_names:
        photo_text = "Photos you may use, as files: " + ", ".join(photo_names) + "."
    else:
        print("warning: no photos for this run (--photos or MASTIK_DOGFOOD_PHOTOS); pass 2 will have none to place", file=sys.stderr)
        photo_text = "There are no photo files for this run; get imagery however the tools allow, or say what stopped you."

    if a.setup:
        prompt = (SKILL / mode["setup"]).read_text(encoding="utf-8")
        prompt = prompt.replace("{{SURFACE}}", surface).replace("{{PHOTOS}}", photo_text)
    else:
        prompt = (SKILL / "tester.md").read_text(encoding="utf-8")
        prompt = prompt.replace("{{BRIEF}}", brief).replace("{{PASSES}}", pass_text).replace("{{PHOTOS}}", photo_text)
    (out / "prompt.md").write_text(prompt, encoding="utf-8")

    proxy_args = ["mcp-proxy"] + (["--tools", "all"] if a.all_tools else [])
    config = {"mcpServers": {"mastik": {"command": str(EXE), "args": proxy_args}}}
    config_path = out / "mcp.json"
    config_path.write_text(json.dumps(config, indent=2), encoding="utf-8")

    # The serve the tester's proxy will find: started here from the fresh build, so a stale one
    # cannot take the lock first.
    serve = subprocess.Popen(
        [str(EXE), "serve"],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        **({"creationflags": subprocess.CREATE_NO_WINDOW} if WINDOWS else {"start_new_session": True}),
    )
    # Its own session keeps a Ctrl+C or a closed terminal from reaching it, so every way out of
    # this script stops it: an exit, an exception, an interrupt, a SIGTERM, a SIGHUP (the terminal
    # closed) or a SIGQUIT, each of which would otherwise end Python without running `atexit`.
    # Only a SIGKILL leaves it. Left running, it would hold the serve lock and answer the person's
    # own agents.
    atexit.register(end_serve, serve)
    if not WINDOWS:
        for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGQUIT):
            signal.signal(sig, lambda signum, _: sys.exit(128 + signum))
    deadline = time.time() + 15
    while not any(h["pid"] == serve.pid for h in hosts()):
        if time.time() > deadline or serve.poll() is not None:
            stop_run(1, "the fresh serve did not start listening")
        time.sleep(0.2)

    claude_args = [
        claude, "-p",
        "--model", a.model,
        "--mcp-config", str(config_path),
        "--strict-mcp-config",
        "--setting-sources=project",
        "--disable-slash-commands",
        "--no-chrome",
        "--tools=ToolSearch",
        "--allowedTools", "mcp__mastik",
        "--permission-mode", "dontAsk",
        "--output-format", "json",
        "--max-budget-usd", str(a.budget_usd),
    ]
    done = subprocess.run(
        claude_args, input=prompt, cwd=out, capture_output=True, text=True, encoding="utf-8", env=standalone_env()
    )
    code = done.returncode
    answer_text = done.stdout

    intruders = [h for h in hosts() if h["pid"] != serve.pid]
    stop_serve()
    (out / "answer.json").write_text(answer_text, encoding="utf-8")
    if intruders:
        listed = "; ".join(f"{h['host']} {h['pid']} {h['command']}" for h in intruders)
        (out / "invalid.txt").write_text(f"other hosts ran during the run: {listed}", encoding="utf-8")

    # The setup pass ends on its manifest, the tester on its findings.
    collected = "surface.json" if a.setup else "findings.json"
    try:
        parsed = json.loads(answer_text)
    except ValueError:
        parsed = None
    if parsed and parsed.get("result"):
        result = str(parsed["result"])
        (out / "report.md").write_text(result, encoding="utf-8")
        blocks = re.findall(r"```json\s*([\s\S]*?)```", result)
        if blocks:
            (out / collected).write_text(blocks[-1].strip(), encoding="utf-8")

    # The tester's session, and from it one line per tool call: what was asked, whether it
    # failed, and the start of the answer.
    if parsed and parsed.get("session_id"):
        sid = parsed["session_id"]
        claude_dir = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude")
        log = claude_dir / "projects" / re.sub(r"[^A-Za-z0-9]", "-", str(out)) / f"{sid}.jsonl"
        if not log.exists():
            log = next((claude_dir / "projects").rglob(f"{sid}.jsonl"), None)
        if log and log.exists():
            shutil.copyfile(log, out / "transcript.jsonl")
            uses: dict[str, dict] = {}
            results: dict[str, dict] = {}
            for line in log.read_text(encoding="utf-8").splitlines():
                try:
                    entry = json.loads(line)
                except ValueError:
                    continue
                content = (entry.get("message") or {}).get("content")
                for part in content if isinstance(content, list) else []:
                    if part.get("type") == "tool_use":
                        uses[part["id"]] = part
                    elif part.get("type") == "tool_result":
                        results[part.get("tool_use_id")] = part
            calls = []
            for n, (uid, use) in enumerate(uses.items(), start=1):
                res = results.get(uid)
                text = ""
                if res:
                    c = res.get("content")
                    items = c if isinstance(c, list) else [c]
                    text = " ".join(i if isinstance(i, str) else str((i or {}).get("text", "")) for i in items)
                if len(text) > 400:
                    text = text[:400] + "..."
                calls.append(json.dumps({
                    "n": n, "tool": use.get("name"), "args": use.get("input"),
                    "error": bool(res and res.get("is_error")), "answer": text,
                }, ensure_ascii=False))
            (out / "calls.jsonl").write_text("\n".join(calls), encoding="utf-8")
        else:
            print(f"warning: no transcript for session {sid}", file=sys.stderr)

    if mastik("export", str(doc), "--png", "-o", str(out / "page.png")) != 0:
        print("warning: rendering page.png failed", file=sys.stderr)

    print(out)
    if intruders:
        stop_run(5, "invalid run: " + (out / "invalid.txt").read_text(encoding="utf-8"))
    if code != 0 or not parsed or parsed.get("is_error") or not (out / collected).exists():
        why = f"subtype {parsed.get('subtype')}, is_error {parsed.get('is_error')}" if parsed else "no JSON result"
        stop_run(6, f"the tester ended without a report (claude exit {code}, {why})")


if __name__ == "__main__":
    main()
