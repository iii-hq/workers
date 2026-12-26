#!/usr/bin/env python3
"""Runs `fx::check verify=true` on each worker and writes the job summary.

    engine, daemon  an engine and a bare compose daemon (`iii compose`) in <--work>,
                    unless --engine names one; SKIP_UI_BUILD=1 for the Rust builds
    --full          each worker: the run of the cases in sandboxes, then the compare
                    (verify=true full=true sandbox=<--sandbox>)
    --relink        each worker: the relink of its `from` items, no sandbox, then the
                    compare (verify=true)

Each check runs in one compose file: each typed worker of the checkout as a
`path://` container (`fx_targets.py compose`), so the `from` items of a worker
come from the files of the others. The check writes nothing. Its result, or
its error, gives one section of $GITHUB_STEP_SUMMARY: the grade of each
function, the ERRORs (their functions are `unknown`), the warnings, the diff
from the file in git to the bytes of the check, and the report of the check.
FX_STALE (`fx.stale: refuse`, the default) carries no result: the section takes
the bytes of the check from the diff in its message. A failed check fails the
step; `fx.stale: warn` passes with a warning. The progress of each check goes
to the job log and to <--work>/logs/<worker>.log.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import signal
import socket
import subprocess
import sys
import threading
import time
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fx_targets  # noqa: E402

TIMEOUT_MS = "18000000"
UP_SECONDS = 60
DIFF_LINES = 2000
REPORT_LINES = 200
HUNK = re.compile(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")


@dataclass
class Row:
    folder: str
    mode: str  # "full" or "relink"
    sandbox: str | None
    code: int
    stdout: str
    stderr: str
    committed: str | None  # interface.json in git
    stale_mode: str  # fx.stale of iii.worker.yaml
    seconds: float


def apply_diff(old: str, diff: str) -> str | None:
    """The new text of a unified diff from `old`, or None when it does not apply."""
    lines = old.splitlines(keepends=True)
    out: list[str] = []
    at = 0
    hunk = False
    for line in diff.splitlines(keepends=True):
        match = HUNK.match(line)
        if match:
            start, count = int(match.group(1)), match.group(2)
            begin = start if count == "0" else start - 1
            if begin < at or begin > len(lines):
                return None
            out += lines[at:begin]
            at, hunk = begin, True
        elif not hunk or line.startswith("\\"):
            continue  # the headers; "\ No newline at end of file"
        elif line[:1] in (" ", "-"):
            if at >= len(lines) or lines[at].rstrip("\n") != line[1:].rstrip("\n"):
                return None
            if line[0] == " ":
                out.append(lines[at])
            at += 1
        elif line[:1] == "+":
            out.append(line[1:] if line.endswith("\n") else line[1:] + "\n")
        else:
            return None
    return "".join(out + lines[at:])


def stale_mode(manifest: str) -> str:
    """`fx.stale` of an iii.worker.yaml: refuse (the default), warn or ignore."""
    inline = re.search(r"^fx:\s*\{([^}]*)\}", manifest, re.M)
    if inline:
        found = re.search(r"\bstale:\s*[\"']?(\w+)", inline.group(1))
        return found.group(1) if found else "refuse"
    block = False
    for line in manifest.splitlines():
        if re.match(r"^fx:\s*(#.*)?$", line):
            block = True
        elif block and line.strip() and not line[0].isspace():
            block = False
        elif block:
            found = re.match(r"^\s+stale:\s*[\"']?(\w+)", line)
            if found:
                return found.group(1)
    return "refuse"


def duration(seconds: float) -> str:
    seconds = int(round(seconds))
    return f"{seconds // 60} min {seconds % 60} s" if seconds >= 60 else f"{seconds} s"


def loads(text: str | None) -> dict | None:
    try:
        value = json.loads(text) if text else None
    except json.JSONDecodeError:
        return None
    return value if isinstance(value, dict) else None


def call_error(stderr: str) -> dict | None:
    """The error that `iii call` prints for a failed function: `Error: {json}`."""
    for line in reversed(stderr.splitlines()):
        if line.startswith("Error: {"):
            error = loads(line[len("Error: ") :])
            if error and isinstance(error.get("code"), str):
                return error
    return None


def entries(interface: dict | None) -> dict[str, dict]:
    functions = (interface or {}).get("functions") or []
    return {e["id"]: e for e in functions if isinstance(e, dict) and isinstance(e.get("id"), str)}


def fenced(kind: str, text: str, limit: int, tail: bool = False) -> str:
    lines = text.splitlines()
    if len(lines) > limit:
        cut = len(lines) - limit
        if tail:
            lines = [f"... {cut} lines above ..."] + lines[-limit:]
        else:
            lines = lines[:limit] + [f"... {cut} more lines ..."]
    body = "\n".join(lines).replace("```", "`​``")
    return f"```{kind}\n{body}\n```"


def section(row: Row) -> tuple[str, bool]:
    """The summary of one check, and whether it passed."""
    result = loads(row.stdout) if row.code == 0 else None
    error = None if row.code == 0 else call_error(row.stderr)
    diff = None
    if result and result.get("stale"):
        diff = result.get("diff")
    elif error and error["code"] == "FX_STALE":
        diff = error.get("message", "").partition("\n")[2] or None
    committed = loads(row.committed)
    if diff and row.committed is not None:
        checked = loads(apply_diff(row.committed, diff))
    elif result and not result.get("stale"):
        checked = committed
    else:
        checked = None

    ok = result is not None
    label = "FAIL" if not ok else ("warn" if result.get("stale") else "pass")
    what = f"full run, {row.sandbox or 'auto'}" if row.mode == "full" else "relink, no sandbox"
    parts = [label, f"`{row.folder}`", what]
    if not ok:
        parts.append(error["code"] if error else f"exit {row.code}")
    parts.append(duration(row.seconds))
    out = ["### " + " · ".join(parts), ""]

    if error:
        message = error.get("message", "")
        out += [message.partition("\n")[0] if diff else fenced("text", message, 60), ""]
    elif row.code != 0:
        out += ["The call did not reach the check: see the report below.", ""]

    facts = []
    if result:
        if row.mode == "relink" and not result.get("relinked"):
            facts.append("the source of the file is not the folder now: the check ran the cases")
        if result.get("boundary"):
            facts.append(f"boundary: {result['boundary']}")
        coverage = result.get("coverage")
        if isinstance(coverage, dict):
            facts.append(f"coverage: {coverage.get('ran')} of {coverage.get('lines')} lines ({coverage.get('tool')})")
    if facts:
        out += ["; ".join(facts), ""]

    in_git = entries(committed)
    by_check = entries(checked)
    rows = []
    if result and isinstance(result.get("functions"), list):
        rows = [(f.get("id"), f.get("grade"), f.get("cases", "")) for f in result["functions"] if isinstance(f, dict)]
    elif checked:
        rows = [(id, e.get("grade"), "") for id, e in by_check.items()]
    if rows:
        out += ["| Function | Grade | Cases |", "|---|---|---|"]
        for id, grade, cases in rows:
            shown = f"**{grade}**" if grade == "unknown" else str(grade)
            before = (in_git.get(id) or {}).get("grade")
            if before and before != grade:
                shown += f" (git: {before})"
            out.append(f"| `{id}` | {shown} | {cases} |")
        out.append("")

    faults: dict[str, list[str]] = {}
    for text in (result or {}).get("errors") or []:
        faults.setdefault(text, [])
    for id, e in by_check.items():
        for text in e.get("errors") or []:
            faults.setdefault(text, []).append(id)
    if faults:
        out.append("**ERRORs** (the functions that an ERROR names are `unknown`):")
        for text, ids in faults.items():
            out.append(f"- ERROR: {text}" + (" → " + ", ".join(f"`{id}`" for id in ids) if ids else ""))
        out.append("")
    warnings = (result or {}).get("warnings") or []
    if warnings:
        out += ["**Warnings:**"] + [f"- {w}" for w in warnings] + [""]

    if ok and not result.get("stale"):
        if row.stale_mode == "ignore":
            out += ["`fx.stale: ignore`: the check compared nothing.", ""]
        elif row.committed is not None:
            digest = hashlib.sha256(row.committed.encode()).hexdigest()
            out += [f"The check made the bytes of `{row.folder}/interface.json` in git (sha256 `{digest[:16]}`).", ""]
    if diff:
        out += [
            "<details open><summary>The diff: interface.json in git → the bytes of the check</summary>",
            "",
            fenced("diff", diff, DIFF_LINES),
            "</details>",
            "",
        ]
    report = "\n".join(line for line in row.stderr.splitlines() if not (error and line.startswith("Error: {")))
    if report.strip():
        out += [
            "<details><summary>The report of the check</summary>",
            "",
            fenced("text", report, REPORT_LINES, tail=True),
            "</details>",
            "",
        ]
    return "\n".join(out), ok


# One widget that `iii-native-ui` accepts for each worker.
WIDGETS_STAND_IN = (
    json.dumps(
        [
            {
                "id": "stand-in",
                "title": "Stand-in",
                "blurb": "",
                "icon": "box",
                "sizes": ["S"],
                "size": "S",
                "catalog": 4,
                "params": [],
            }
        ]
    )
    + "\n"
)


def stub_console_ui(folder: Path) -> list[Path]:
    """The assets of a console UI (crates/console-ui) that a Rust build embeds: with
    SKIP_UI_BUILD=1 the build takes them as they are, so empty files stand in for
    the ones that are not there, as in harness-integration. The scan skips `dist`:
    no `source` key changes. The files that it made.

    The assets of each other frontend of the build (`ensure_built(&Frontend {
    dir, assets, .. })`, as a native app in `native-ui/`) get a stand-in too. It is
    not empty: the worker refuses an empty bundle at start, and reads a `.json`
    asset (the widget declarations) as a JSON array. It holds one widget, as a
    build with widgets does, so that the code that reads it runs."""
    build = folder / "build.rs"
    text = build.read_text() if build.is_file() else ""
    wanted: list[tuple[Path, str]] = []
    call = re.search(r"ensure_console_ui\(\s*&\[([^\]]*)\]", text)
    for asset in re.findall(r'"([^"]+)"', call.group(1) if call else ""):
        wanted.append((folder / "ui" / asset, ""))
    for body in re.findall(r"ensure_built\(\s*&(?:ui_build::)?Frontend\s*\{([^}]*)\}", text):
        directory = re.search(r'\bdir:\s*"([^"]+)"', body)
        assets = re.search(r"\bassets:\s*&\[([^\]]*)\]", body)
        if not (directory and assets):
            continue
        for asset in re.findall(r'"([^"]+)"', assets.group(1)):
            stand_in = WIDGETS_STAND_IN if asset.endswith(".json") else "/* fx check: a stand-in */\n"
            wanted.append((folder / directory.group(1) / asset, stand_in))
    made = []
    for path, stand_in in wanted:
        if not path.exists():
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(stand_in)
            made.append(path)
    return made


def stub_console_uis(root: Path, targets: list[str], made: dict[Path, str]) -> None:
    """stub_console_ui for the targets and each worker of the repository: the
    compose file of a check names them all, so the daemon can build any one."""
    repository = (path.parent.name for path in root.glob("*/iii.worker.yaml"))
    for name in sorted({*targets, *repository}):
        for path in stub_console_ui(root / name):
            made[path] = path.read_text()
            print(f"stub for the Rust build (SKIP_UI_BUILD=1): {path}", file=sys.stderr)


def remove_stand_ins(made: dict[Path, str]) -> None:
    """Remove the stand-ins of stub_console_uis: a later build would embed them.
    A file with other content now is a real build, and stays."""
    for path, stand_in in made.items():
        if path.is_file() and path.read_bytes() == stand_in.encode():
            path.unlink()


class Stack:
    """An engine and a bare compose daemon, each in its own process group."""

    def __init__(self, iii: str, work: Path):
        self.processes: list[subprocess.Popen] = []
        self.work = work
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            port = probe.getsockname()[1]
        self.url = f"ws://127.0.0.1:{port}"
        for name in ("engine", "daemon", "tmp"):
            (work / name).mkdir(parents=True, exist_ok=True)
        # The engine waits 600 s for a silent daemon. The SDK client of the daemon has its own
        # limit of 60 s, which this does not change.
        (work / "engine" / "config.yaml").write_text(
            f"workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
            "      idle_timeout_ms: 600000\n"
        )
        try:
            self._start([iii, "-c", "config.yaml", "--no-update-check"], "engine", os.environ)
            self._wait("the engine", "engine", lambda: self._listens(port))
            # The daemon's env reaches fx::check: its temp folder keeps the logs of a failed
            # check, and the env of the Rust builds (SKIP_UI_BUILD) comes from it.
            env = {**os.environ, "SKIP_UI_BUILD": "1", "TMPDIR": str(work / "tmp")}
            self._start([iii, "compose", "--engine", self.url], "daemon", env)
            listed = [iii, "call", "engine::functions::list", "--engine", self.url]
            self._wait(
                "fx::check",
                "daemon",
                lambda: '"fx::check"'
                in subprocess.run(listed, stdin=subprocess.DEVNULL, capture_output=True, text=True).stdout,
            )
        except BaseException:
            self.stop()  # main gets no Stack to stop
            raise

    def _start(self, argv: list[str], name: str, env) -> None:
        log = (self.work / f"{name}.log").open("w")
        self.processes.append(
            subprocess.Popen(
                argv,
                cwd=self.work / name,
                env=env,
                stdin=subprocess.DEVNULL,
                stdout=log,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
        )

    @staticmethod
    def _listens(port: int) -> bool:
        with socket.socket() as probe:
            return probe.connect_ex(("127.0.0.1", port)) == 0

    def _wait(self, what: str, name: str, ready) -> None:
        end = time.monotonic() + UP_SECONDS
        while time.monotonic() < end:
            if ready():
                return
            if any(process.poll() is not None for process in self.processes):
                break
            time.sleep(0.5)
        log = (self.work / f"{name}.log").read_text(errors="replace")[-4000:]
        raise RuntimeError(f"{what} is not up in {UP_SECONDS} s. {name}.log:\n{log}")

    def stop(self) -> None:
        for process in reversed(self.processes):
            for sig, wait in ((signal.SIGTERM, 15), (signal.SIGKILL, 5)):
                try:
                    os.killpg(process.pid, sig)
                    process.wait(wait)
                    break
                except (ProcessLookupError, subprocess.TimeoutExpired):
                    continue


def run(
    iii: str, engine: str, compose: str, root: Path, logs: Path, folder: str, mode: str, sandbox: str | None
) -> Row:
    path = (root / folder).resolve()
    argv = [
        iii,
        "call",
        "fx::check",
        "--engine",
        engine,
        "--print-result",
        "--timeout-ms",
        TIMEOUT_MS,
        f"path={path}",
        f"file={compose}",
        "verify=true",
    ]
    if mode == "full":
        argv.append("full=true")
        if sandbox:
            argv.append(f"sandbox={sandbox}")
    print(f"::group::fx::check {folder} ({mode})", file=sys.stderr, flush=True)
    began = time.monotonic()
    process = subprocess.Popen(
        argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    stdout: list[str] = []
    reader = threading.Thread(target=lambda: stdout.append(process.stdout.read()))
    reader.start()
    stderr = []
    with (logs / f"{folder.replace('/', '_')}.log").open("w") as log:
        for line in process.stderr:
            stderr.append(line)
            log.write(line)
            sys.stderr.write(line)
    code = process.wait()
    reader.join()
    print("::endgroup::", file=sys.stderr, flush=True)
    interface = path / "interface.json"
    manifest = path / "iii.worker.yaml"
    return Row(
        folder=folder,
        mode=mode,
        sandbox=sandbox,
        code=code,
        stdout="".join(stdout),
        stderr="".join(stderr),
        committed=interface.read_text() if interface.is_file() else None,
        stale_mode=stale_mode(manifest.read_text()) if manifest.is_file() else "refuse",
        seconds=time.monotonic() - began,
    )


def annotation(kind: str, title: str, message: str) -> str:
    """A workflow command; its title escapes `:` and `,`, as GitHub reads them."""

    def data(text: str) -> str:
        return text.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")

    title = data(title).replace(":", "%3A").replace(",", "%2C")
    return f"::{kind} title={title}::{data(message)}"


def write_summary(text: str) -> None:
    print(text)
    target = os.environ.get("GITHUB_STEP_SUMMARY")
    if target:
        with open(target, "a") as f:
            f.write(text + "\n")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--work", required=True, help="the folder of the engine, the daemon and the logs")
    parser.add_argument("--full", default="[]", help="JSON array of worker folders")
    parser.add_argument("--relink", default="[]", help="JSON array of worker folders")
    parser.add_argument("--sandbox", help="vm, jail or auto, for the full runs")
    parser.add_argument("--root", default=".", help="the checkout")
    parser.add_argument("--iii", default="iii", help="the iii binary")
    parser.add_argument("--engine", help="an engine with fx::check (default: start one in --work)")
    parser.add_argument("--compose", help="the compose file (default: fx_targets.py compose)")
    args = parser.parse_args(argv)
    work = [(folder, "full") for folder in json.loads(args.full)]
    work += [(folder, "relink") for folder in json.loads(args.relink)]
    if not work:
        return 0
    root = Path(args.root).resolve()
    folder = Path(args.work).resolve()
    logs = folder / "logs"
    logs.mkdir(parents=True, exist_ok=True)
    compose = args.compose
    if not compose:
        compose = str(folder / "worker-compose.yaml")
        Path(compose).write_text(fx_targets.compose(fx_targets.Tree.at("HEAD", root), root))
    title = f"## fx::check (sandbox={args.sandbox or 'auto'})"
    stack = None
    made: dict[Path, str] = {}
    try:
        if any(mode == "full" for _, mode in work):
            # A target may start a worker of this repository as a dependency (`state`)
            # or as a dependent (one that needs the target).
            stub_console_uis(root, [name for name, _ in work], made)
        if args.engine:
            engine = args.engine
        else:
            try:
                stack = Stack(args.iii, folder)
            except (RuntimeError, OSError) as error:  # OSError: the iii binary does not start
                write_summary(f"{title}\n\nFAIL: {fenced('text', str(error), 80)}")
                print(annotation("error", "fx::check", str(error).splitlines()[0]), flush=True)
                return 1
            engine = stack.url
        rows = [run(args.iii, engine, compose, root, logs, name, mode, args.sandbox) for name, mode in work]
    finally:
        if stack:
            stack.stop()
        remove_stand_ins(made)

    sections = [section(row) for row in rows]
    lines = [title, "", "| Worker | Check | Result | Time |", "|---|---|---|---|"]
    failed = False
    for row, (text, ok) in zip(rows, sections, strict=True):
        head = text.splitlines()[0].removeprefix("### ").split(" · ")
        result = head[0] if ok else f"FAIL: {head[3]}"
        check = "full run" if row.mode == "full" else "relink"
        lines.append(f"| `{row.folder}` | {check} | {result} | {duration(row.seconds)} |")
        if not ok:
            failed = True
            print(annotation("error", f"fx::check {row.folder}", f"{head[3]}: see the job summary"), flush=True)
        elif result == "warn":
            stale = annotation("warning", f"fx::check {row.folder}", "interface.json is stale (fx.stale: warn)")
            print(stale, flush=True)
    write_summary("\n".join(lines + [""] + [text for text, _ in sections]))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
