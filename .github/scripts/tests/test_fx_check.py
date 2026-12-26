from __future__ import annotations

import difflib
import json
import os
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

import pytest

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))

import fx_check  # noqa: E402


def interface(*functions: dict) -> str:
    """As fx::check writes it: two spaces, a newline at the end."""
    return json.dumps({"worker": "state", "source": {}, "build": {}, "functions": list(functions)}, indent=2) + "\n"


def entry(id: str, grade: str = "declared", errors: list[str] | None = None) -> dict:
    out = {"id": id, "grade": grade, "effects": []}
    if errors:
        out["errors"] = errors
    return out


COMMITTED = interface(entry("state::get"), entry("state::set"))
UNTYPED = "a write of state::set has no type: name it with .fx::<Write<T>>()"
CHECKED = interface(entry("state::get"), entry("state::set", "unknown", [UNTYPED]))


def diff(old: str, new: str) -> str:
    """The diff of fx::check: similar's unified diff, 3 lines of context."""
    name = "/w/state/interface.json"
    return "".join(
        difflib.unified_diff(
            old.splitlines(keepends=True),
            new.splitlines(keepends=True),
            f"{name} (the file)",
            f"{name} (the check)",
            n=3,
        )
    )


def result(**more) -> dict:
    out = {
        "worker": "state",
        "path": "/w/state",
        "interface": "/w/state/interface.json",
        "changed": False,
        "stale": False,
        "diff": None,
        "relinked": False,
        "errors": [],
        "functions": [
            {"id": "state::get", "grade": "declared", "cases": 2, "stopped": False, "not_reached": {}},
            {"id": "state::set", "grade": "declared", "cases": 3, "stopped": False, "not_reached": {}},
        ],
        "coverage": {"tool": "llvm", "lines": 900, "ran": 700},
        "warnings": [],
        "list": {},
        "boundary": "vm",
    }
    out.update(more)
    return out


def row(**more) -> fx_check.Row:
    values = dict(
        folder="state",
        mode="full",
        sandbox="vm",
        code=0,
        stdout=json.dumps(result()),
        stderr="state  running the cases\n",
        committed=COMMITTED,
        stale_mode="refuse",
        seconds=252,
    )
    values.update(more)
    return fx_check.Row(**values)


@pytest.mark.parametrize(
    "old, new",
    [
        (COMMITTED, CHECKED),
        (COMMITTED, "{}\n" + COMMITTED),  # an insertion before the first line
        (COMMITTED, COMMITTED + '{"more": 1}\n'),  # after the last line
        (COMMITTED, ""),  # each line removed
        ("", COMMITTED),  # no file before
        ("a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\n", "a\nB\nc\nd\ne\nf\ng\nh\ni\nJ\nk\n"),  # two hunks
    ],
)
def test_the_diff_of_the_check_gives_back_its_bytes(old: str, new: str) -> None:
    assert fx_check.apply_diff(old, diff(old, new)) == new


def test_a_diff_of_another_file_gives_nothing() -> None:
    assert fx_check.apply_diff("x\ny\n", diff(COMMITTED, CHECKED)) is None


@pytest.mark.parametrize(
    "text, mode",
    [
        ("name: state\n", "refuse"),
        ("name: state\nfx:\n  stale: warn\n", "warn"),
        ("fx:\n  # the publication compares\n  stale: ignore # no compare here\nname: x\n", "ignore"),
        ("fx: {stale: warn}\n", "warn"),
        ('fx: {stale: "ignore"}\n', "ignore"),
        ("fx: { stale: 'warn' }\n", "warn"),
        ("fx:\n  stale: 'warn'\n", "warn"),
        ('fx:\n  stale: "ignore" # no compare here\n', "ignore"),
        ("other:\n  stale: warn\n", "refuse"),
    ],
)
def test_the_stale_mode_of_the_manifest(text: str, mode: str) -> None:
    assert fx_check.stale_mode(text) == mode


def test_a_full_run_with_the_bytes_of_git_passes() -> None:
    text, ok = fx_check.section(row())
    assert ok
    assert text.startswith("### pass · `state` · full run, vm · 4 min 12 s\n")
    assert "| `state::set` | declared | 3 |" in text
    assert "The check made the bytes of `state/interface.json` in git (sha256 " in text
    assert "coverage: 700 of 900 lines (llvm)" in text


def test_a_relink_shows_the_grades_of_the_file() -> None:
    relinked = result(
        relinked=True,
        boundary=None,
        list=None,
        coverage=None,
        functions=[{"id": "state::get", "grade": "declared", "cases": 0}],
    )
    text, ok = fx_check.section(row(mode="relink", sandbox=None, stdout=json.dumps(relinked), seconds=1))
    assert ok
    assert text.startswith("### pass · `state` · relink, no sandbox · 1 s\n")
    assert "| `state::get` | declared | 0 |" in text


def test_a_stale_file_fails_with_the_error_the_unknown_function_and_the_diff() -> None:
    stale = diff(COMMITTED, CHECKED)
    message = (
        "/w/state/interface.json is not what the check makes (fx.stale: refuse). "
        "`iii call fx::check path=/w/state` writes it.\n" + stale
    )
    stderr = (
        "state  running the cases\n== boundary: vm (sandbox=vm)\n"
        f"Error: {json.dumps({'code': 'FX_STALE', 'message': message, 'stacktrace': None})}\n"
    )
    text, ok = fx_check.section(row(code=1, stdout="", stderr=stderr))
    assert not ok
    assert text.startswith("### FAIL · `state` · full run, vm · FX_STALE · 4 min 12 s\n")
    assert "| `state::set` | **unknown** (git: declared) |  |" in text
    assert "Error: {" not in text  # the report leaves out the error shown above
    assert f"- ERROR: {UNTYPED} → `state::set`" in text
    assert "```diff\n" + stale in text
    assert "== boundary: vm (sandbox=vm)" in text  # the report of the check


def test_a_stale_file_with_warn_passes_with_a_warning() -> None:
    stale = diff(COMMITTED, CHECKED)
    warned = result(
        stale=True,
        diff=stale,
        errors=[UNTYPED],
        warnings=["/w/state/interface.json is not what the check makes (fx.stale: warn): see `diff`."],
    )
    text, ok = fx_check.section(row(stdout=json.dumps(warned), stale_mode="warn"))
    assert ok
    assert text.startswith("### warn · `state` · full run, vm · 4 min 12 s\n")
    assert "- /w/state/interface.json is not what the check makes (fx.stale: warn)" in text
    assert f"- ERROR: {UNTYPED} → `state::set`" in text
    assert "```diff\n" + stale in text


def test_an_error_in_the_file_is_marked_and_passes() -> None:
    passed = result(
        errors=[UNTYPED],
        functions=[{"id": "state::set", "grade": "unknown", "cases": 3, "stopped": False, "not_reached": {}}],
    )
    text, ok = fx_check.section(row(stdout=json.dumps(passed), committed=CHECKED))
    assert ok
    assert "| `state::set` | **unknown** | 3 |" in text
    assert f"- ERROR: {UNTYPED} → `state::set`" in text


def test_ignore_says_that_nothing_was_compared() -> None:
    text, ok = fx_check.section(row(stale_mode="ignore"))
    assert ok and "`fx.stale: ignore`: the check compared nothing." in text


def test_the_annotation_escapes_the_colons_of_its_title() -> None:
    assert fx_check.annotation("error", "fx::check state, x", "FX_STALE: 100%\nsee") == (
        "::error title=fx%3A%3Acheck state%2C x::FX_STALE: 100%25%0Asee"
    )


def test_another_error_fails_with_its_message() -> None:
    error = {"code": "FX_NO_SANDBOX", "message": "no /dev/kvm and no jail: sudo x/iii-door install"}
    text, ok = fx_check.section(row(code=1, stdout="", stderr=f"Error: {json.dumps(error)}\n"))
    assert not ok
    assert "FX_NO_SANDBOX" in text.splitlines()[0]
    assert "no /dev/kvm and no jail: sudo x/iii-door install" in text


def test_a_call_that_did_not_reach_the_check_fails_with_its_output() -> None:
    text, ok = fx_check.section(row(code=2, stdout="", stderr="error: connection refused\n"))
    assert not ok
    assert text.splitlines()[0] == "### FAIL · `state` · full run, vm · exit 2 · 4 min 12 s"
    assert "connection refused" in text


FAKE_III = """#!/usr/bin/env python3
import json, os, socket, sys, time
args = sys.argv[1:]
with open(os.environ["FAKE_ARGS"], "a") as f:
    f.write(json.dumps(args) + "\\n")
if args[:1] == ["-c"]:  # the engine: listen on the port of its config
    port = int(open(args[1]).read().split("port: ")[1].split()[0])
    server = socket.create_server(("127.0.0.1", port))
    while True:
        server.accept()[0].close()
if args[:1] == ["compose"]:  # the daemon: serve until stopped
    if os.environ.get("FAKE_DAEMON_FAILS"):
        sys.stderr.write("the daemon stops\\n")
        sys.exit(3)
    assert os.environ["SKIP_UI_BUILD"] == "1"
    open(os.environ["FAKE_ARGS"] + ".daemon", "w").write(os.environ["TMPDIR"])
    time.sleep(3600)
if args[:2] == ["call", "engine::functions::list"]:
    print('["fx::check"]' if os.path.exists(os.environ["FAKE_ARGS"] + ".daemon") else "[]")
    sys.exit(0)
path = next(a for a in args if a.startswith("path="))[5:]
sys.stderr.write("progress of " + path + "\\n")
if path.endswith("/orders"):
    sys.stderr.write('Error: {"code": "FX_STALE", "message": "stale", "stacktrace": null}\\n')
    sys.exit(1)
print(json.dumps({"worker": os.path.basename(path), "stale": False, "relinked": "full=true" not in args,
                  "errors": [], "warnings": [], "functions": [{"id": "f", "grade": "declared", "cases": 1}],
                  "boundary": None}))
"""


@pytest.fixture
def fake_iii(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    fake = tmp_path / "iii"
    fake.write_text(FAKE_III)
    fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
    monkeypatch.setenv("FAKE_ARGS", str(tmp_path / "args.jsonl"))
    return fake


def calls(tmp_path: Path) -> list[list[str]]:
    return [json.loads(line) for line in (tmp_path / "args.jsonl").read_text().splitlines()]


def repo(tmp_path: Path) -> Path:
    root = tmp_path / "repo"
    for name in ("state", "orders"):
        (root / name).mkdir(parents=True)
        (root / name / "interface.json").write_text(COMMITTED)
        (root / name / "iii.worker.yaml").write_text(f"name: {name}\n")
    return root


COMMON = ["call", "fx::check", "--print-result", "--timeout-ms", "18000000"]


def test_run_checks_each_worker_and_writes_the_summary(
    tmp_path: Path, fake_iii: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    root = repo(tmp_path)
    summary = tmp_path / "summary.md"
    monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(summary))

    code = fx_check.main(
        [
            "--iii",
            str(fake_iii),
            "--engine",
            "ws://127.0.0.1:49180",
            "--compose",
            "/t/worker-compose.yaml",
            "--root",
            str(root),
            "--work",
            str(tmp_path / "work"),
            "--sandbox",
            "jail",
            "--full",
            '["state"]',
            "--relink",
            '["orders"]',
        ]
    )

    assert code == 1
    engine = ["--engine", "ws://127.0.0.1:49180"]
    assert calls(tmp_path) == [
        COMMON[:2]
        + engine
        + COMMON[2:]
        + [f"path={root / 'state'}", "file=/t/worker-compose.yaml", "verify=true", "full=true", "sandbox=jail"],
        COMMON[:2] + engine + COMMON[2:] + [f"path={root / 'orders'}", "file=/t/worker-compose.yaml", "verify=true"],
    ]
    text = summary.read_text()
    assert text.startswith("## fx::check (sandbox=jail)\n")
    assert "| `state` | full run | pass |" in text
    assert "| `orders` | relink | FAIL: FX_STALE |" in text
    assert (tmp_path / "work" / "logs" / "state.log").read_text() == f"progress of {root / 'state'}\n"


def test_run_starts_an_engine_and_a_daemon_and_stops_them(
    tmp_path: Path, fake_iii: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    root = repo(tmp_path)
    monkeypatch.delenv("GITHUB_STEP_SUMMARY", raising=False)
    work = tmp_path / "work"

    code = fx_check.main(
        [
            "--iii",
            str(fake_iii),
            "--compose",
            "/t/c.yaml",
            "--root",
            str(root),
            "--work",
            str(work),
            "--relink",
            '["state"]',
        ]
    )

    assert code == 0
    started = calls(tmp_path)  # the processes write their lines as they start: any order
    assert ["-c", "config.yaml", "--no-update-check"] in started
    url = next(argv for argv in started if argv[0] == "compose")[2]
    assert ["compose", "--engine", url] in started and url.startswith("ws://127.0.0.1:")
    assert started[-1][:4] == ["call", "fx::check", "--engine", url]
    assert (tmp_path / "args.jsonl.daemon").read_text() == str(work / "tmp")
    assert f"port: {url.rsplit(':', 1)[1]}" in (work / "engine" / "config.yaml").read_text()
    assert "idle_timeout_ms: 600000" in (work / "engine" / "config.yaml").read_text()
    # Both process groups are gone: no process holds the engine's port any more.
    assert not fx_check.Stack._listens(int(url.rsplit(":", 1)[1]))


def test_a_daemon_that_does_not_come_up_fails_with_its_log(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    broken = tmp_path / "iii"
    broken.write_text("#!/bin/sh\necho 'no such option' >&2\nexit 2\n")
    broken.chmod(0o755)
    summary = tmp_path / "summary.md"
    monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(summary))
    code = fx_check.main(
        [
            "--iii",
            str(broken),
            "--compose",
            "c",
            "--root",
            str(repo(tmp_path)),
            "--work",
            str(tmp_path / "work"),
            "--full",
            '["state"]',
        ]
    )
    assert code == 1
    assert "the engine is not up" in summary.read_text()
    assert "no such option" in summary.read_text()


@pytest.mark.parametrize("make", ["missing", "not executable"])
def test_an_iii_that_cannot_start_fails_with_a_summary(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str], make: str
) -> None:
    iii = tmp_path / "bin" / "iii"
    if make == "not executable":
        iii.parent.mkdir()
        iii.write_text("#!/bin/sh\n")
    summary = tmp_path / "summary.md"
    monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(summary))
    code = fx_check.main(
        ["--iii", str(iii), "--compose", "c", "--root", str(repo(tmp_path)), "--work", str(tmp_path / "work")]
        + ["--full", '["state"]']
    )
    assert code == 1
    assert str(iii) in summary.read_text()
    assert "::error title=fx%3A%3Acheck::" in capsys.readouterr().out


def test_an_engine_whose_daemon_fails_is_stopped(
    tmp_path: Path, fake_iii: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("FAKE_DAEMON_FAILS", "1")
    summary = tmp_path / "summary.md"
    monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(summary))
    work = tmp_path / "work"
    code = fx_check.main(
        [
            "--iii",
            str(fake_iii),
            "--compose",
            "c",
            "--root",
            str(repo(tmp_path)),
            "--work",
            str(work),
            "--full",
            '["state"]',
        ]
    )
    assert code == 1
    assert "fx::check is not up" in summary.read_text()
    assert "the daemon stops" in summary.read_text()
    port = int((work / "engine" / "config.yaml").read_text().split("port: ")[1].split()[0])
    assert not fx_check.Stack._listens(port)


def test_the_console_ui_assets_get_empty_stand_ins(tmp_path: Path) -> None:
    (tmp_path / "build.rs").write_text(
        'fn main() {\n    ui_build::ensure_console_ui(&["dist/page.js", "dist/styles.css"]);\n}\n'
    )
    (tmp_path / "ui" / "dist").mkdir(parents=True)
    (tmp_path / "ui" / "dist" / "page.js").write_text("built")
    assert fx_check.stub_console_ui(tmp_path) == [tmp_path / "ui" / "dist" / "styles.css"]
    assert (tmp_path / "ui" / "dist" / "page.js").read_text() == "built"
    assert fx_check.stub_console_ui(tmp_path / "ui") == []  # no build.rs


def test_the_assets_of_another_frontend_get_stand_ins_that_are_not_empty(tmp_path: Path) -> None:
    (tmp_path / "build.rs").write_text(
        "fn main() {\n"
        '    ui_build::ensure_console_ui(&["dist/page.js"]);\n'
        "    ui_build::ensure_built(&ui_build::Frontend {\n"
        '        dir: "native-ui",\n'
        '        assets: &["dist/native.js", "dist/native.widgets.json"],\n'
        '        packages: &["packages/native-ui"],\n'
        "        extra: &[],\n"
        '        skip_env: "SKIP_UI_BUILD",\n'
        "    });\n"
        "}\n"
    )
    native = tmp_path / "native-ui" / "dist"
    assert fx_check.stub_console_ui(tmp_path) == [
        tmp_path / "ui" / "dist" / "page.js",
        native / "native.js",
        native / "native.widgets.json",
    ]
    assert (tmp_path / "ui" / "dist" / "page.js").read_text() == ""
    assert (native / "native.js").read_text().strip()
    assert [w["id"] for w in json.loads((native / "native.widgets.json").read_text())] == ["stand-in"]
    assert fx_check.stub_console_ui(tmp_path) == []  # all there now


@pytest.mark.parametrize("fails", [False, True])
def test_a_run_removes_only_the_stand_ins_that_it_made(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, fails: bool
) -> None:
    monkeypatch.delenv("GITHUB_STEP_SUMMARY", raising=False)
    worker = tmp_path / "w"
    (worker / "ui" / "dist").mkdir(parents=True)
    (worker / "build.rs").write_text(
        'fn main() {\n    ui_build::ensure_console_ui(&["dist/page.js", "dist/styles.css"]);\n}\n'
    )
    (worker / "ui" / "dist" / "page.js").write_text("built")
    seen: list[bool] = []

    def run(*args: object) -> None:
        seen.append((worker / "ui" / "dist" / "styles.css").exists())
        if fails:
            raise RuntimeError("no check")
        return fx_check.Row("w", "full", None, 0, "{}", "", None, "refuse", 0.0)

    monkeypatch.setattr(fx_check, "run", run)
    argv = ["--work", str(tmp_path / "work"), "--root", str(tmp_path), "--engine", "ws://x", "--compose", "c"]
    if fails:
        with pytest.raises(RuntimeError):
            fx_check.main([*argv, "--full", '["w"]'])
    else:
        fx_check.main([*argv, "--full", '["w"]'])
    assert seen == [True]
    assert not (worker / "ui" / "dist" / "styles.css").exists()
    assert (worker / "ui" / "dist" / "page.js").read_text() == "built"


def test_a_stand_in_that_a_build_replaced_stays(tmp_path: Path) -> None:
    built, stood = tmp_path / "page.js", tmp_path / "styles.css"
    built.write_text("built")
    stood.write_text("")
    fx_check.remove_stand_ins({built: "", stood: "", tmp_path / "gone.js": ""})
    assert built.read_text() == "built"
    assert not stood.exists()


def test_run_with_nothing_to_check_passes(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("GITHUB_STEP_SUMMARY", raising=False)
    assert fx_check.main(["--work", str(tmp_path)]) == 0


WORKFLOWS = Path(__file__).resolve().parents[2] / "workflows"


def workflow(name: str) -> dict:
    import yaml

    return yaml.load((WORKFLOWS / name).read_text(), Loader=yaml.BaseLoader)


def test_ci_runs_the_fx_check_only_when_fx_targets_names_a_worker() -> None:
    ci = workflow("ci.yml")
    discover = ci["jobs"]["discover"]
    step = next(s for s in discover["steps"] if s.get("id") == "fx")
    assert step["run"] == 'python3 -I .github/scripts/fx_targets.py --base "$BASE"'
    for key in ("fx", "fx_targets", "fx_relink", "fx_jail"):
        assert discover["outputs"][key] == f"${{{{ steps.fx.outputs.{key} }}}}"
    job = ci["jobs"]["fx-check"]
    assert job["uses"] == "./.github/workflows/_fx-check.yml"
    assert job["if"] == "needs.discover.outputs.fx == 'true'"
    assert job["with"] == {
        "targets": "${{ needs.discover.outputs.fx_targets }}",
        "relink": "${{ needs.discover.outputs.fx_relink }}",
        "jail": "${{ needs.discover.outputs.fx_jail }}",
    }


def test_the_fx_check_runs_vm_on_x86_and_jail_on_arm64_with_the_alpha() -> None:
    fx = workflow("_fx-check.yml")
    assert fx["env"]["III_RELEASE_TAG"] == "iii-alpha/v0.28.1-alpha.3"
    vm, jail = fx["jobs"]["fx-check"], fx["jobs"]["fx-check-jail"]
    assert vm["runs-on"] == "ubuntu-24.04" and jail["runs-on"] == "ubuntu-24.04-arm"
    adapter, worker = fx["jobs"]["fx-adapter"], fx["jobs"]["fx-worker"]
    assert vm["name"] == "fx-check (x86, vm)" and vm["needs"] == ["fx-adapter", "fx-worker"]
    assert vm["if"].startswith("always()")
    assert worker["strategy"]["fail-fast"] == "false" and worker["needs"] == "fx-adapter"
    gate = vm["steps"][-1]
    assert gate["if"] == "inputs.publish == ''"
    assert 'test "$ADAPTER" = success && test "$WORKERS" = success' in gate["run"]
    assert jail["if"] == "inputs.jail != '[]'"
    vm_steps, jail_steps = str(adapter["steps"] + worker["steps"]), str(jail["steps"])
    assert "/dev/kvm" in vm_steps and "--sandbox vm" in vm_steps
    assert "embed-init,embed-libkrunfw" in vm_steps
    assert "door_ci.sh install target/aarch64-unknown-linux-musl/release" in jail_steps
    assert "--sandbox jail" in jail_steps
    assert "III_FX_SANDBOX_ADAPTER=$RUNNER_TEMP/adapter/sandbox-libkrun" in vm_steps
    assert "III_FX_SANDBOX_ADAPTER=$PWD/target/release/sandbox-libkrun" in jail_steps
    for steps in (vm_steps, jail_steps):
        assert "cargo build --locked --release" in steps
        assert "https://install.iii.dev/iii/main/install.sh" in steps
    # The inputs reach the shell through the env, never as source.
    commands = [step.get("run", "") for job in fx["jobs"].values() for step in job["steps"]]
    assert all("${{ inputs." not in command for command in commands)


def test_each_check_call_ends_before_its_step_and_its_job() -> None:
    fx = workflow("_fx-check.yml")
    calls = []
    for job in fx["jobs"].values():
        for step in job["steps"]:
            run = step.get("run", "")
            if "fx_check.py" in run or "fx_publish.py check" in run:
                calls.append((int(step["timeout-minutes"]) * 60_000, int(job["timeout-minutes"]) * 60_000))
    assert calls
    for step_ms, job_ms in calls:
        assert int(fx_check.TIMEOUT_MS) < step_ms < job_ms <= 360 * 60_000


def test_the_matrix_checks_each_target_and_relink_and_the_gate_holds_it() -> None:
    fx = workflow("_fx-check.yml")
    adapter, worker, gate = (fx["jobs"][name] for name in ("fx-adapter", "fx-worker", "fx-check"))
    listing = next(s for s in adapter["steps"] if s.get("id") == "list")["run"]
    with tempfile.NamedTemporaryFile("r") as output:
        env = {**os.environ, "TARGETS": '["state","a/b"]', "RELINK": '["web"]', "GITHUB_OUTPUT": output.name}
        subprocess.run(["bash", "-c", listing], env=env, check=True)
        entries = json.loads(output.read().split("=", 1)[1])
    assert [e["worker"] for e in entries] == ["state", "a/b", "web"]
    assert [w for e in entries for w in json.loads(e["full"])] == ["state", "a/b"]
    assert [w for e in entries for w in json.loads(e["relink"])] == ["web"]
    for job in (adapter, worker):
        assert "continue-on-error" not in job
        assert all("continue-on-error" not in s for s in job["steps"])
    assert any("chmod +x" in s.get("run", "") for s in worker["steps"])
    assert worker["env"] == {"TARGETS": "${{ matrix.full }}", "RELINK": "${{ matrix.relink }}"}
    check = next(s for s in worker["steps"] if s.get("name") == "fx::check")
    assert "if" not in check
    assert '--full "$TARGETS" --relink "$RELINK"' in check["run"]
    assert " ".join(gate["if"].split()) == (
        "always() && (inputs.publish == '' && (inputs.targets != '[]' || inputs.relink != '[]')"
        " || inputs.publish != '' && !cancelled())"
    )


def test_one_last_job_is_green_only_when_each_check_is() -> None:
    last = workflow("_fx-check.yml")["jobs"]["fx-check-all"]
    assert last["name"] == "fx-check (all)"
    assert last["needs"] == ["fx-check", "fx-check-jail"]
    assert last["if"] == "always() && inputs.publish == ''"
    (step,) = last["steps"]
    for vm, jail, green in (
        ("success", "success", True),
        ("success", "skipped", True),
        ("skipped", "success", True),
        ("failure", "success", False),
        ("success", "failure", False),
        ("cancelled", "skipped", False),
    ):
        # The shell of a workflow step stops at the first command that fails.
        run = subprocess.run(["bash", "-e", "-c", step["run"]], env={**os.environ, "VM": vm, "JAIL": jail})
        assert (run.returncode == 0) is green, (vm, jail)
