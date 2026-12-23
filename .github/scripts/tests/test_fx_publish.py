from __future__ import annotations

import io
import json
import os
import stat
import subprocess
import tarfile
import zipfile
from pathlib import Path

import fx_publish
import pytest
from _test_helpers import GIT_HERMETIC_ENV
from deployment_train import normalized_tar, normalized_zip

ROOT = Path(__file__).resolve().parents[3]
STATE = ROOT / "state" / "interface.json"


def interface(*functions: dict) -> str:
    return json.dumps({"worker": "smoke", "source": {}, "functions": list(functions)}, indent=2) + "\n"


def entry(id: str, grade: str) -> dict:
    return {
        "id": id,
        "request": {"properties": {"grade": {"type": ["string", "null"], "default": "confirmed"}}},
        "grade": grade,
        "effects": [],
    }


# ── self-declared ────────────────────────────────────────────────────────────


def test_self_declared_changes_only_the_grade_of_each_function_of_state() -> None:
    before = STATE.read_text(encoding="utf-8")
    after = fx_publish.self_declared(before)

    expected = json.loads(before)
    lowered = [f for f in expected["functions"] if f["grade"] != "unknown"]
    for function in lowered:
        function["grade"] = "self-declared"
    assert json.loads(after) == expected
    changed = [(a, b) for a, b in zip(before.splitlines(), after.splitlines(), strict=True) if a != b]
    assert len(changed) == len(lowered)
    assert all(
        a.strip() in ('"grade": "declared",', '"grade": "confirmed",') and b.strip() == '"grade": "self-declared",'
        for a, b in changed
    )


def test_self_declared_lowers_each_grade_and_never_raises_unknown() -> None:
    before = interface(entry("a", "confirmed"), entry("b", "declared"), entry("c", "unknown"), entry("d", "self-declared"))

    after = json.loads(fx_publish.self_declared(before))

    assert [f["grade"] for f in after["functions"]] == ["self-declared", "self-declared", "unknown", "self-declared"]
    # A `grade` inside a schema is not the grade of the function.
    assert all(f["request"]["properties"]["grade"]["default"] == "confirmed" for f in after["functions"])


@pytest.mark.parametrize("text", ["not json", "[]", '{"functions": {}}', '{"worker": "smoke"}'])
def test_self_declared_refuses_a_file_that_is_not_an_interface(text: str) -> None:
    with pytest.raises(SystemExit, match="interface.json"):
        fx_publish.self_declared(text)


# ── detect ───────────────────────────────────────────────────────────────────


def descriptor(tmp_path: Path, kind: str, path: str = "workers/smoke") -> Path:
    file = tmp_path / "deployment-descriptor.json"
    file.write_text(
        json.dumps({"source_sha": "a" * 40, "source": {"path": path}, "artifact": {"kind": kind}}), encoding="utf-8"
    )
    return file


def outputs(mode: str) -> str:
    return f"fx_mode={mode}\nfx_interface={'true' if mode in ('check', 'reuse') else 'false'}\nfx_path=workers/smoke\n"


@pytest.mark.parametrize(
    ("kind", "has_file", "mode"),
    [
        ("rust-binary", True, "check"),
        ("go-binary", True, "check"),
        ("javascript-bundle", True, "check"),
        ("python-bundle", True, "check"),
        ("rust-binary", False, ""),
        ("oci-image", True, ""),
    ],
)
def test_detect_names_a_worker_with_interface_json_and_an_archive(
    tmp_path: Path, kind: str, has_file: bool, mode: str
) -> None:
    source = tmp_path / "source" / "workers" / "smoke"
    source.mkdir(parents=True)
    if has_file:
        (source / "interface.json").write_text(interface(entry("a", "declared")), encoding="utf-8")
    output = tmp_path / "github-output"

    assert fx_publish.main([
        "detect", "--descriptor", str(descriptor(tmp_path, kind)),
        "--source-root", str(tmp_path / "source"), "--github-output", str(output),
        "--out", str(tmp_path / "out"),
    ]) == 0

    assert output.read_text(encoding="utf-8") == outputs(mode)
    assert not (tmp_path / "out").exists()


def test_detect_refuses_a_path_outside_the_source(tmp_path: Path) -> None:
    with pytest.raises(SystemExit, match="source.path"):
        fx_publish.main([
            "detect", "--descriptor", str(descriptor(tmp_path, "rust-binary", "../smoke")),
            "--source-root", str(tmp_path),
        ])


@pytest.mark.parametrize(
    ("data", "why"),
    [
        (b"{ half", "is not JSON"),
        (b'{"worker": "smoke"}', "no functions array"),
        (b'{"functions": []}\xff', "not UTF-8"),
    ],
)
def test_detect_ships_no_interface_when_the_file_of_git_is_not_usable(
    tmp_path: Path, capsys: pytest.CaptureFixture[str], data: bytes, why: str
) -> None:
    """Never a stop: the build goes on without the file, and the run and the manifest say why."""
    source = tmp_path / "source" / "workers" / "smoke"
    source.mkdir(parents=True)
    (source / "interface.json").write_bytes(data)
    output = tmp_path / "github-output"

    assert fx_publish.main([
        "detect", "--descriptor", str(descriptor(tmp_path, "rust-binary")),
        "--source-root", str(tmp_path / "source"), "--github-output", str(output),
        "--out", str(tmp_path / "out"),
    ]) == 0

    assert output.read_text(encoding="utf-8") == outputs("skip")
    assert sorted(path.name for path in (tmp_path / "out").iterdir()) == ["fx-check.json"]
    state = status(tmp_path)
    assert state["check"] == "skipped" and state["source_sha"] == "a" * 40
    assert state["interface_sha256"] is None and state["same_as_git"] is None
    assert len(state["warnings"]) == 1 and why in state["warnings"][0]
    assert "the package ships no interface.json" in state["warnings"][0]
    assert "::warning title=iii fx (workers/smoke)::workers/smoke/interface.json is not usable" in capsys.readouterr().out


FAKE_GH = """#!/usr/bin/env python3
import json, os, shutil, sys
args = sys.argv[1:]
with open(os.environ["FAKE_GH_ARGS"], "a") as f:
    f.write(json.dumps(args) + "\\n")
release = os.environ.get("FAKE_GH_RELEASE", "")
if os.environ.get("FAKE_GH_FAIL"):
    sys.stderr.write("HTTP 502: Bad Gateway\\n")
    sys.exit(1)
if not release:
    sys.stderr.write("release not found\\n")
    sys.exit(1)
if args[:2] == ["release", "view"]:
    print("\\n".join(sorted(os.listdir(release))))
elif args[:2] == ["release", "download"]:
    into = args[args.index("--dir") + 1]
    for i, arg in enumerate(args):
        if arg == "--pattern":
            shutil.copy(os.path.join(release, args[i + 1]), into)
"""


@pytest.fixture
def fake_gh(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    fake = bin_dir / "gh"
    fake.write_text(FAKE_GH, encoding="utf-8")
    fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
    monkeypatch.setenv("PATH", f"{bin_dir}{os.pathsep}{os.environ['PATH']}")
    monkeypatch.setenv("FAKE_GH_ARGS", str(tmp_path / "gh-args.jsonl"))
    release = tmp_path / "release"
    release.mkdir()
    return release


def published(release: Path, name: str, members: dict[str, bytes]) -> None:
    files = []
    for member, data in members.items():
        path = release.parent / "published-members" / name / member
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        files.append((path, member))
    (normalized_zip if name.endswith(".zip") else normalized_tar)(files, release / name)


def rerun(tmp_path: Path, monkeypatch: pytest.MonkeyPatch, release: Path | None, committed: bytes) -> str:
    source = tmp_path / "source" / "workers" / "smoke"
    source.mkdir(parents=True, exist_ok=True)
    (source / "interface.json").write_bytes(committed)
    monkeypatch.setenv("FAKE_GH_RELEASE", str(release) if release else "")
    output = tmp_path / "github-output"
    output.write_text("", encoding="utf-8")
    assert fx_publish.main([
        "detect", "--descriptor", str(descriptor(tmp_path, "rust-binary")),
        "--source-root", str(tmp_path / "source"), "--github-output", str(output),
        "--out", str(tmp_path / "out"), "--release-tag", "build-smoke-" + "a" * 40, "--repository", "o/r",
    ]) == 0
    return output.read_text(encoding="utf-8")


def test_a_rerun_ships_the_interface_of_the_published_archives_without_the_check(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, fake_gh: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    """The first run shipped the self-declared fallback; git (and a new check) say otherwise."""
    first = fx_publish.self_declared(CHECKED).encode()
    published(fake_gh, "smoke-x86_64-unknown-linux-gnu.tar.gz", {"smoke": b"bin", "interface.json": first})
    published(fake_gh, "smoke-x86_64-pc-windows-msvc.zip", {"smoke.exe": b"bin", "interface.json": first})
    (fake_gh / "smoke-screenshot-board.png").write_bytes(b"png")

    assert rerun(tmp_path, monkeypatch, fake_gh, CHECKED.encode()) == outputs("reuse")

    assert (tmp_path / "out" / "interface.json").read_bytes() == first
    state = status(tmp_path)
    assert state["check"] == "reused"
    assert state["interface_sha256"] == fx_publish.sha256_bytes(first)
    assert state["same_as_git"] is False
    assert state["warnings"] == [
        f"a rerun of build-smoke-{'a' * 40}: the package ships the interface.json of its published archives;"
        " fx::check did not run"
    ]
    assert "::warning title=iii fx (workers/smoke)::a rerun of" in capsys.readouterr().out
    # Only the archives come down; nothing of the release stays in the artifact folder.
    download = [json.loads(line) for line in (tmp_path / "gh-args.jsonl").read_text().splitlines()][-1]
    assert download[:2] == ["release", "download"]
    assert [download[i + 1] for i, arg in enumerate(download) if arg == "--pattern"] == [
        "smoke-x86_64-pc-windows-msvc.zip", "smoke-x86_64-unknown-linux-gnu.tar.gz",
    ]
    assert sorted(path.name for path in (tmp_path / "out").iterdir()) == ["fx-check.json", "interface.json"]


def test_a_rerun_of_archives_without_interface_ships_none(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, fake_gh: Path
) -> None:
    published(fake_gh, "smoke-x86_64-unknown-linux-gnu.tar.gz", {"smoke": b"bin"})

    assert rerun(tmp_path, monkeypatch, fake_gh, COMMITTED.encode()) == outputs("skip")

    state = status(tmp_path)
    assert state["check"] == "skipped" and state["interface_sha256"] is None
    assert "its published archives hold no interface.json" in state["warnings"][0]
    assert not (tmp_path / "out" / "interface.json").exists()


@pytest.mark.parametrize("assets", ["none", "screenshots"])
def test_a_first_run_checks(tmp_path: Path, monkeypatch: pytest.MonkeyPatch, fake_gh: Path, assets: str) -> None:
    if assets == "screenshots":
        (fake_gh / "smoke-screenshot-board.png").write_bytes(b"png")
    release = fake_gh if assets == "screenshots" else None

    assert rerun(tmp_path, monkeypatch, release, COMMITTED.encode()) == outputs("check")
    assert not (tmp_path / "out").exists()


def test_a_rerun_refuses_published_archives_that_disagree(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, fake_gh: Path
) -> None:
    published(fake_gh, "smoke-a.tar.gz", {"smoke": b"bin", "interface.json": COMMITTED.encode()})
    published(fake_gh, "smoke-b.tar.gz", {"smoke": b"bin"})
    with pytest.raises(SystemExit, match="disagree on interface.json"):
        rerun(tmp_path, monkeypatch, fake_gh, COMMITTED.encode())


def test_detect_stops_when_the_release_cannot_be_read(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, fake_gh: Path
) -> None:
    """Not a missing release: a guess here could change published bytes."""
    monkeypatch.setenv("FAKE_GH_FAIL", "1")
    with pytest.raises(SystemExit, match="HTTP 502"):
        rerun(tmp_path, monkeypatch, fake_gh, COMMITTED.encode())


# ── check and fallback ───────────────────────────────────────────────────────

COMMITTED = interface(entry("smoke::get", "declared"), entry("smoke::set", "declared"))
CHECKED = interface(entry("smoke::get", "confirmed"), entry("smoke::set", "unknown"))

FAKE_III = """#!/usr/bin/env python3
import json, os, sys
args = sys.argv[1:]
with open(os.environ["FAKE_ARGS"], "a") as f:
    f.write(json.dumps(args) + "\\n")
path = next(a for a in args if a.startswith("path="))[5:]
sys.stderr.write("progress of " + path + "\\n")
mode = os.environ["FAKE_MODE"]
if mode == "fail":
    sys.stderr.write('Error: {"code": "FX_NO_SANDBOX", "message": "no /dev/kvm here\\\\nthe root step", "stacktrace": null}\\n')
    sys.exit(1)
if mode == "garbage":
    open(os.path.join(path, "interface.json"), "w").write("{ half")
    print(json.dumps({"worker": "smoke"}))
    sys.exit(0)
open(os.path.join(path, "interface.json"), "w").write(os.environ["FAKE_WRITE"])
print(json.dumps({"worker": "smoke", "changed": True, "errors": ["a write has no type"],
                  "warnings": ["a case stopped"], "functions": [], "boundary": "vm"}))
"""


def git(root: Path, *args: str) -> str:
    return subprocess.run(
        ["git", *args], cwd=root, env=GIT_HERMETIC_ENV, check=True, capture_output=True, text=True
    ).stdout


@pytest.fixture
def source(tmp_path: Path) -> Path:
    root = tmp_path / "source"
    worker = root / "workers" / "smoke"
    worker.mkdir(parents=True)
    (worker / "iii.worker.yaml").write_text("name: smoke\n", encoding="utf-8")
    (worker / "interface.json").write_text(COMMITTED, encoding="utf-8")
    git(root, "init", "-q")
    git(root, "add", ".")
    git(root, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "smoke")
    return root


@pytest.fixture
def fake_iii(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    fake = tmp_path / "iii"
    fake.write_text(FAKE_III, encoding="utf-8")
    fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
    monkeypatch.setenv("FAKE_ARGS", str(tmp_path / "args.jsonl"))
    monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(tmp_path / "summary.md"))
    return fake


def check(tmp_path: Path, source: Path, fake_iii: Path, mode: str, write: str = CHECKED) -> int:
    os_env = {"FAKE_MODE": mode, "FAKE_WRITE": write}
    with pytest.MonkeyPatch.context() as patch:
        for key, value in os_env.items():
            patch.setenv(key, value)
        return fx_publish.main([
            "check", "--root", str(source), "--worker", "./workers/smoke/",
            "--work", str(tmp_path / "work"), "--out", str(tmp_path / "out"),
            "--iii", str(fake_iii), "--engine", "ws://127.0.0.1:49180", "--sandbox", "vm",
        ])


def status(tmp_path: Path) -> dict:
    return json.loads((tmp_path / "out" / "fx-check.json").read_text(encoding="utf-8"))


def test_check_ships_the_file_the_check_wrote_and_warns_that_it_differs_from_git(
    tmp_path: Path, source: Path, fake_iii: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert check(tmp_path, source, fake_iii, "ok") == 0

    argv = json.loads((tmp_path / "args.jsonl").read_text(encoding="utf-8"))
    worker = source / "workers" / "smoke"
    assert argv[:3] == ["call", "fx::check", "--engine"]
    assert f"path={worker}" in argv and "sandbox=vm" in argv
    assert "verify=true" not in argv  # the publication check writes
    compose = next(a for a in argv if a.startswith("file="))[5:]
    assert f"path://{worker}" in Path(compose).read_text(encoding="utf-8")
    assert (tmp_path / "out" / "interface.json").read_text(encoding="utf-8") == CHECKED
    assert status(tmp_path) == {
        "contract": "fx-publication",
        "path": "workers/smoke",
        "source_sha": git(source, "rev-parse", "HEAD").strip(),
        "check": "ran",
        "interface_sha256": fx_publish.sha256_bytes(CHECKED.encode()),
        "same_as_git": False,
        "warnings": [
            "interface.json of the check differs from git: the package ships the bytes of the check",
            "fx::check: a case stopped",
            "fx::check ERROR: a write has no type",
        ],
    }
    out = capsys.readouterr().out
    assert "::warning title=iii fx (workers/smoke)::interface.json of the check differs from git" in out
    summary = (tmp_path / "summary.md").read_text(encoding="utf-8")
    assert "| `smoke::set` | **unknown** | declared |" in summary
    assert '-      "grade": "declared",' in summary and '+      "grade": "unknown",' in summary
    assert (tmp_path / "work" / "logs" / "check.log").read_text(encoding="utf-8") == f"progress of {worker}\n"


def test_check_stubs_the_console_ui_of_each_worker_of_the_compose_run(
    tmp_path: Path, source: Path, fake_iii: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    # The daemon also builds the dependencies and dependents of the target.
    for folder in (source / "workers" / "smoke", source / "dependent"):
        folder.mkdir(exist_ok=True)
        (folder / "iii.worker.yaml").write_text(f"name: {folder.name}\n", encoding="utf-8")
        (folder / "build.rs").write_text('ensure_console_ui(&["dist/page.js"]);\n', encoding="utf-8")

    assert check(tmp_path, source, fake_iii, "ok") == 0

    err = capsys.readouterr().err
    for folder in (source / "workers" / "smoke", source / "dependent"):
        page = folder / "ui" / "dist" / "page.js"
        assert f"SKIP_UI_BUILD=1): {page}" in err
        assert not page.exists()  # removed after the check


def test_check_with_the_bytes_of_git_has_no_warning(
    tmp_path: Path, source: Path, fake_iii: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    assert check(tmp_path, source, fake_iii, "ok", write=COMMITTED) == 0

    assert status(tmp_path)["same_as_git"] is True
    assert status(tmp_path)["warnings"] == ["fx::check: a case stopped", "fx::check ERROR: a write has no type"]
    assert "differs from git" not in capsys.readouterr().out
    assert (tmp_path / "out" / "interface.json").read_text(encoding="utf-8") == COMMITTED


@pytest.mark.parametrize(
    ("mode", "reason"),
    [
        ("fail", "FX_NO_SANDBOX: no /dev/kvm here"),
        ("garbage", "the check wrote no valid interface.json"),
    ],
)
def test_check_that_cannot_run_ships_the_committed_file_self_declared(
    tmp_path: Path, source: Path, fake_iii: Path, capsys: pytest.CaptureFixture[str], mode: str, reason: str
) -> None:
    assert check(tmp_path, source, fake_iii, mode) == 1

    shipped = (tmp_path / "out" / "interface.json").read_text(encoding="utf-8")
    assert shipped == fx_publish.self_declared(COMMITTED)
    assert status(tmp_path)["check"] == "failed"
    assert status(tmp_path)["same_as_git"] is False
    warning = (
        f"fx::check could not run ({reason}): the package ships interface.json of git"
        " with each grade self-declared"
    )
    assert status(tmp_path)["warnings"] == [warning]
    assert f"::warning title=iii fx (workers/smoke)::{warning}" in capsys.readouterr().out


def test_a_warning_is_one_workflow_command(capsys: pytest.CaptureFixture[str]) -> None:
    fx_publish.warn("iii fx (a, b: c)", "two\nlines, 100%")
    assert capsys.readouterr().out == "::warning title=iii fx (a%2C b%3A c)::two%0Alines, 100%25\n"


def test_check_without_an_engine_binary_falls_back(tmp_path: Path, source: Path, fake_iii: Path) -> None:
    code = fx_publish.main([
        "check", "--root", str(source), "--worker", "workers/smoke",
        "--work", str(tmp_path / "work"), "--out", str(tmp_path / "out"),
        "--iii", str(tmp_path / "absent-iii"), "--sandbox", "vm",
    ])

    assert code == 1
    assert status(tmp_path)["check"] == "failed"
    assert "absent-iii" in status(tmp_path)["warnings"][0]


def test_fallback_writes_the_committed_file_self_declared(tmp_path: Path, source: Path) -> None:
    # A file that the check left behind is not the file of git.
    (source / "workers" / "smoke" / "interface.json").write_text("{ half", encoding="utf-8")

    assert fx_publish.main([
        "fallback", "--root", str(source), "--worker", "workers/smoke",
        "--out", str(tmp_path / "out"), "--reason", "the job stopped before the check",
    ]) == 0

    assert (tmp_path / "out" / "interface.json").read_text(encoding="utf-8") == fx_publish.self_declared(COMMITTED)
    assert status(tmp_path)["warnings"] == [
        "fx::check could not run (the job stopped before the check): the package ships interface.json"
        " of git with each grade self-declared"
    ]


def test_check_refuses_a_worker_without_interface_json_in_git(tmp_path: Path, source: Path, fake_iii: Path) -> None:
    with pytest.raises(SystemExit, match="no interface.json"):
        fx_publish.main([
            "fallback", "--root", str(source), "--worker", "workers/other",
            "--out", str(tmp_path / "out"), "--reason", "x",
        ])


# ── archives ─────────────────────────────────────────────────────────────────


def archive(tmp_path: Path, name: str, members: dict[str, bytes]) -> dict:
    files = []
    for member, data in members.items():
        path = tmp_path / "members" / name / member
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        files.append((path, member))
    target = tmp_path / "prepared" / name
    (normalized_zip if name.endswith(".zip") else normalized_tar)(files, target)
    return {"unit": name, "name": name, "role": "binary", "sha256": "0" * 64, "size": 0}


def test_packed_is_true_when_each_archive_holds_the_same_bytes(tmp_path: Path) -> None:
    data = COMMITTED.encode()
    artifacts = [
        archive(tmp_path, "smoke-linux.tar.gz", {"smoke": b"bin", "interface.json": data}),
        archive(tmp_path, "smoke-windows.zip", {"smoke.exe": b"exe", "interface.json": data}),
        {"unit": "x", "name": "smoke-linux.sha256", "role": "checksum", "sha256": "0" * 64, "size": 0},
    ]
    assert fx_publish.packed(tmp_path / "prepared", artifacts, data) is True


def test_packed_is_false_when_no_archive_holds_it(tmp_path: Path) -> None:
    artifacts = [archive(tmp_path, "smoke-linux.tar.gz", {"smoke": b"bin"})]
    assert fx_publish.packed(tmp_path / "prepared", artifacts, COMMITTED.encode()) is False


@pytest.mark.parametrize("other", [None, CHECKED.encode()])
def test_packed_refuses_archives_that_disagree(tmp_path: Path, other: bytes | None) -> None:
    data = COMMITTED.encode()
    second = {"smoke.exe": b"exe"} if other is None else {"smoke.exe": b"exe", "interface.json": other}
    artifacts = [
        archive(tmp_path, "smoke-linux.tar.gz", {"smoke": b"bin", "interface.json": data}),
        archive(tmp_path, "smoke-windows.zip", second),
    ]
    with pytest.raises(SystemExit, match="smoke-windows.zip"):
        fx_publish.packed(tmp_path / "prepared", artifacts, data)


def test_archives_command_warns_when_nothing_is_packed(
    tmp_path: Path, capsys: pytest.CaptureFixture[str]
) -> None:
    artifacts = [archive(tmp_path, "smoke-linux.tar.gz", {"smoke": b"bin"})]
    prepared = tmp_path / "prepared" / "prepared-artifacts.json"
    prepared.write_text(json.dumps({"artifacts": artifacts}), encoding="utf-8")
    shipped = tmp_path / "interface.json"
    shipped.write_text(COMMITTED, encoding="utf-8")

    assert fx_publish.main(["archives", "--prepared", str(prepared), "--interface", str(shipped)]) == 0

    assert "::warning title=iii fx::the archives carry no interface.json" in capsys.readouterr().out


def test_member_reads_only_the_top_level_file(tmp_path: Path) -> None:
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as tar:
        info = tarfile.TarInfo("nested/interface.json")
        info.size = 2
        tar.addfile(info, io.BytesIO(b"{}"))
    (tmp_path / "nested.tar.gz").write_bytes(buffer.getvalue())
    with zipfile.ZipFile(tmp_path / "nested.zip", "w") as zip_file:
        zip_file.writestr("nested/interface.json", b"{}")

    assert fx_publish.member(tmp_path / "nested.tar.gz") is None
    assert fx_publish.member(tmp_path / "nested.zip") is None


@pytest.mark.parametrize("kind", ["tar.gz", "zip"])
@pytest.mark.parametrize("alias", ["./interface.json", "interface.json/.", ".//interface.json"])
def test_member_reads_the_file_by_any_spelling_of_its_name(tmp_path: Path, kind: str, alias: str) -> None:
    source = tmp_path / "interface.json"
    source.write_bytes(COMMITTED.encode())
    target = tmp_path / f"smoke.{kind}"
    (normalized_zip if kind == "zip" else normalized_tar)([(source, alias)], target)

    assert fx_publish.member(target) == COMMITTED.encode()


@pytest.mark.parametrize("kind", ["tar.gz", "zip"])
def test_member_reads_the_last_spelling_as_an_extraction_leaves_it(tmp_path: Path, kind: str) -> None:
    buffer = io.BytesIO()
    if kind == "zip":
        with zipfile.ZipFile(buffer, "w") as zip_file:
            zip_file.writestr("interface.json", b"first")
            zip_file.writestr("./interface.json", b"last")
    else:
        with tarfile.open(fileobj=buffer, mode="w:gz") as tar:
            for name, data in (("interface.json", b"first"), ("./interface.json", b"last")):
                info = tarfile.TarInfo(name)
                info.size = len(data)
                tar.addfile(info, io.BytesIO(data))
    (tmp_path / f"twice.{kind}").write_bytes(buffer.getvalue())

    assert fx_publish.member(tmp_path / f"twice.{kind}") == b"last"


def test_a_rerun_reads_the_published_file_of_an_older_bundle_include(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, fake_gh: Path
) -> None:
    """An older source packed `include: ["./interface.json"]` as it was written."""
    published(fake_gh, "smoke.tar.gz", {"dist/index.mjs": b"js", "./interface.json": COMMITTED.encode()})

    assert rerun(tmp_path, monkeypatch, fake_gh, COMMITTED.encode()) == outputs("reuse")
    assert (tmp_path / "out" / "interface.json").read_bytes() == COMMITTED.encode()
    assert status(tmp_path)["same_as_git"] is True


# ── the workflows ────────────────────────────────────────────────────────────

WORKFLOWS = ROOT / ".github" / "workflows"
AFTER_A_SKIP = "${{ !cancelled() && !failure() }}"


def workflow(name: str) -> dict:
    import yaml

    return yaml.load((WORKFLOWS / name).read_text(encoding="utf-8"), Loader=yaml.BaseLoader)


def step(steps: list[dict], name: str) -> dict:
    return next(s for s in steps if s.get("name") == name)


def needs(job: dict) -> set[str]:
    value = job.get("needs", [])
    return {value} if isinstance(value, str) else set(value)


def test_build_runs_the_fx_check_only_for_a_worker_with_interface_json() -> None:
    build = workflow("build.yml")
    resolve = build["jobs"]["resolve"]
    detect = step(resolve["steps"], "Find interface.json of the worker")
    assert detect["id"] == "fx"
    assert "run-tooling/.github/scripts/fx_publish.py detect" in detect["run"]
    # A rerun reads the release of this build: its archives decide.
    assert '--release-tag "$RELEASE_TAG"' in detect["run"] and '--out "$RUNNER_TEMP/fx-out"' in detect["run"]
    assert detect["env"] == {"GH_TOKEN": "${{ github.token }}"}
    assert build["env"]["RELEASE_TAG"] == "build-${{ inputs.worker }}-${{ inputs.source_sha }}"
    assert resolve["outputs"]["fx_mode"] == "${{ steps.fx.outputs.fx_mode }}"
    assert resolve["outputs"]["fx_interface"] == "${{ steps.fx.outputs.fx_interface }}"
    assert resolve["outputs"]["fx_path"] == "${{ steps.fx.outputs.fx_path }}"
    # The tooling comes after the frontend build: nothing of it is in the tree before.
    names = [s.get("name") or s.get("uses") for s in resolve["steps"]]
    assert names.index("Build embedded frontends once") < names.index("Find interface.json of the worker")
    # resolve gives the artifact of a rerun or of an unusable file; fx-check, of a check.
    upload = step(resolve["steps"], "Upload interface.json of a rerun, or why there is none")
    assert upload["if"] == "steps.fx.outputs.fx_mode == 'reuse' || steps.fx.outputs.fx_mode == 'skip'"
    assert upload["with"]["name"] == "build-fx-${{ inputs.worker }}"
    assert upload["with"]["path"] == "${{ runner.temp }}/fx-out/"
    assert upload["with"]["if-no-files-found"] == "error"

    fx = build["jobs"]["fx-check"]
    assert fx["needs"] == "resolve"
    assert fx["if"] == "needs.resolve.outputs.fx_mode == 'check'"
    assert fx["uses"] == "./.github/workflows/_fx-check.yml"
    assert fx["with"] == {
        "ref": "${{ inputs.source_sha }}",
        "publish": "${{ needs.resolve.outputs.fx_path }}",
        "artifact": "build-fx-${{ inputs.worker }}",
    }


def test_each_job_after_the_fx_check_runs_when_it_is_skipped_but_never_after_a_failure() -> None:
    """A skip passes down the needs chain: without this condition a worker
    without interface.json would never be built, uploaded or handed over."""
    jobs = workflow("build.yml")["jobs"]

    def ancestors(name: str) -> set[str]:
        out = set()
        for parent in needs(jobs[name]):
            out |= {parent} | ancestors(parent)
        return out

    after = sorted(name for name in jobs if "fx-check" in ancestors(name))
    assert after == ["assemble", "build", "manifest", "sign", "upload"]
    for name in after:
        # The signed door's sign job runs only for a source with the door.
        door = " && needs.resolve.outputs.door_sign == 'true'" if name == "sign" else ""
        assert jobs[name]["if"] == AFTER_A_SKIP.replace(" }}", f"{door} }}}}"), name
        assert "always()" not in str(jobs[name]), name


def test_each_archive_and_the_capture_get_the_interface_of_the_fx_check() -> None:
    jobs = workflow("build.yml")["jobs"]
    assert jobs["build"]["with"]["interface_artifact"] == (
        "${{ needs.resolve.outputs.fx_interface == 'true' && format('build-fx-{0}', inputs.worker) || '' }}"
    )
    # The archives and the capture get a file (check or reuse); the manifest, each status.
    for name, condition in (
        ("assemble", "needs.resolve.outputs.fx_interface == 'true'"),
        ("manifest", "needs.resolve.outputs.fx_mode != ''"),
    ):
        download = next(
            s for s in jobs[name]["steps"]
            if str(s.get("uses", "")).startswith("actions/download-artifact@") and "build-fx" in str(s)
        )
        assert download["if"] == condition, name
        assert download["with"] == {"name": "build-fx-${{ inputs.worker }}", "path": "build-fx"}

    assemble = jobs["assemble"]["steps"]
    archives = step(assemble, "Check interface.json in each archive")
    assert "fx_publish.py archives" in archives["run"] and "--interface build-fx/interface.json" in archives["run"]
    stage = step(assemble, "Stage immutable bytes for interface capture")
    assert stage["env"]["FX_INTERFACE"] == (
        "${{ needs.resolve.outputs.fx_interface == 'true' && 'build-fx/interface.json' || '' }}"
    )
    assert '${FX_INTERFACE:+--interface "$FX_INTERFACE"}' in stage["run"]
    names = [s.get("name") for s in assemble]
    assert names.index("Assemble immutable release") < names.index("Check interface.json in each archive")
    assert names.index("Check interface.json in each archive") < names.index("Stage immutable bytes for interface capture")

    write = step(jobs["manifest"]["steps"], "Write the build manifest")
    assert write["env"]["FX_DIR"] == "${{ needs.resolve.outputs.fx_mode != '' && 'build-fx' || '' }}"
    assert '${FX_DIR:+--fx-dir "$FX_DIR"}' in write["run"]


def test_the_build_of_the_branch_installs_the_alpha_of_iii_fx() -> None:
    assert workflow("build.yml")["env"]["III_RELEASE_TAG"] == "iii-alpha/v0.28.1-alpha.1"


FAKE_TRAIN = """import json, os, sys
with open(os.environ["FAKE_CALLS"], "a") as handle:
    handle.write(json.dumps(sys.argv[1:]) + "\\n")
if sys.argv[1:] == ["build", "--help"]:
    print("usage: deployment_train.py build --descriptor D --unit U --out O")
    if os.environ["FAKE_NEW"] == "1":
        print("  --interface INTERFACE  the pipeline's interface.json")
"""


@pytest.mark.parametrize(
    ("artifact", "new", "packs", "warns"),
    [
        ("build-fx-smoke", "1", True, False),
        ("build-fx-smoke", "0", False, True),
        ("", "1", False, False),
    ],
)
def test_the_build_unit_passes_interface_only_to_a_train_that_knows_it(
    tmp_path: Path, artifact: str, new: str, packs: bool, warns: bool
) -> None:
    script = step(workflow("_deploy-build.yml")["jobs"]["build"]["steps"], "Build immutable artifact")["run"]
    train = tmp_path / ".github" / "scripts" / "deployment_train.py"
    train.parent.mkdir(parents=True)
    train.write_text(FAKE_TRAIN, encoding="utf-8")
    calls = tmp_path / "calls.jsonl"
    interface_path = str(tmp_path / "fx interface" / "interface.json")
    env = {
        "PATH": os.environ["PATH"], "FAKE_CALLS": str(calls), "FAKE_NEW": new, "BUILD_UNIT": "smoke-linux",
        "INTERFACE_ARTIFACT": artifact, "FX_INTERFACE": interface_path, "PREPARED_SHA": "a" * 40,
    }

    done = subprocess.run(["bash", "-c", script], cwd=tmp_path, env=env, capture_output=True, text=True)

    assert done.returncode == 0, done.stderr
    lines = [json.loads(line) for line in calls.read_text(encoding="utf-8").splitlines()]
    assert (["build", "--help"] in lines) == bool(artifact)
    built = lines[-1]
    base = ["build", "--descriptor", "deployment-input/deployment-descriptor.json", "--unit", "smoke-linux",
            "--out", "release-output"]
    assert built == (base + ["--interface", interface_path] if packs else base)
    assert ("::warning title=iii fx::" in done.stdout) == warns


def test_publish_mode_of_the_fx_check_never_fails_and_always_uploads_the_file() -> None:
    fx = workflow("_fx-check.yml")
    inputs = fx["on"]["workflow_call"]["inputs"]
    assert {name: inputs[name]["default"] for name in ("ref", "publish", "artifact")} == {
        "ref": "", "publish": "", "artifact": "",
    }
    job = fx["jobs"]["fx-check"]
    assert job["env"]["PUBLISH"] == "${{ inputs.publish }}"
    steps = job["steps"]
    checkout = steps[0]
    assert checkout["with"]["ref"] == "${{ inputs.ref }}"
    tooling = steps[1]
    assert tooling["if"] == "inputs.publish != ''"
    assert tooling["with"]["ref"] == "${{ github.sha }}" and tooling["with"]["path"] == "run-tooling"

    # Each step that sets up the check gives the fallback at publication, not a failed job.
    publish = step(steps, "fx::check for the publication")
    setup = steps[2:steps.index(publish)]
    pr_check = step(steps, "fx::check")
    setup.remove(pr_check)
    assert setup and all(s["continue-on-error"] == "${{ inputs.publish != '' }}" for s in setup)
    assert pr_check["if"] == "inputs.publish == ''"
    assert publish["if"] == "inputs.publish != ''" and publish["continue-on-error"] == "true"
    assert int(publish["timeout-minutes"]) * 60_000 > int(fx_publish.TIMEOUT_MS)
    assert "run-tooling/.github/scripts/fx_publish.py check" in publish["run"]
    assert "--sandbox vm" in publish["run"] and '--worker "$PUBLISH"' in publish["run"]

    fallback = step(steps, "The file of git, self-declared, when the check did not finish")
    assert fallback["if"] == "always() && inputs.publish != ''"
    assert "fx_publish.py fallback" in fallback["run"]
    upload = step(steps, "Upload interface.json for the package")
    assert upload["if"] == "always() && inputs.publish != ''"
    assert upload["with"]["name"] == "${{ inputs.artifact }}"
    assert upload["with"]["if-no-files-found"] == "error"
    assert steps.index(publish) < steps.index(fallback) < steps.index(upload)
