#!/usr/bin/env python3
"""iii fx at publication: the interface.json that the package of a worker ships.

    detect    (build.yml resolve)  the worker has interface.json and its package is an
                                   archive ─► fx_mode, fx_interface, fx_path:
                                     check   the fx-check job writes the file
                                     reuse   a rerun: the file of the archives that
                                             the release of this build already holds
                                     skip    no file in the package: the archives of
                                             the release hold none, or the file of
                                             git is not usable (a warning, never a stop)
    check     (_fx-check.yml)      fx::check on the source commit: it writes interface.json
                                   ─► <out>/interface.json. The check cannot run ─► the
                                   file of git with each grade self-declared, exit 1
    fallback  (_fx-check.yml)      the same file of git, when `check` did not finish
    archives  (build.yml assemble) each archive holds <out>/interface.json beside the
                                   binary with the same bytes, or none does (a warning)

<out> also holds fx-check.json: how the file came (`check`: ran | failed | reused |
skipped), its sha256, whether it is the file of git, and the warnings. build_manifest.py copies it into the
build manifest. Each warning is also a `::warning` of the run.
"""

from __future__ import annotations

import argparse
import difflib
import hashlib
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import threading
import zipfile
from pathlib import Path, PurePosixPath
from typing import Any

INTERFACE = "interface.json"
STATUS = "fx-check.json"
CONTRACT = "fx-publication"
# The package kinds that ship an archive; an OCI image has no place for the file.
ARCHIVE_KINDS = frozenset({"rust-binary", "go-binary", "javascript-bundle", "python-bundle"})
ARCHIVE_ROLES = frozenset({"binary", "bundle"})
SELF_DECLARED = "self-declared"
# The call stops before the step timeout of _fx-check.yml, so the fallback runs.
TIMEOUT_MS = "3000000"
DIFF_LINES = 400


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def warn(title: str, text: str) -> None:
    import fx_check  # its escapes of a workflow command

    print(fx_check.annotation("warning", title, text), flush=True)


# ── the self-declared file ───────────────────────────────────────────────────


class _Grades:
    """The spans of the string values at `functions[i].grade` of a JSON text."""

    def __init__(self, text: str):
        self.text, self.at, self.spans = text, 0, []
        self._value(())

    def _space(self) -> None:
        while self.at < len(self.text) and self.text[self.at] in " \t\r\n":
            self.at += 1

    def _string(self) -> tuple[int, int]:
        start = self.at
        self.at += 1
        while self.text[self.at] != '"':
            self.at += 2 if self.text[self.at] == "\\" else 1
        self.at += 1
        return start, self.at

    def _value(self, path: tuple) -> None:
        self._space()
        first = self.text[self.at]
        if first == "{":
            self._object(path)
        elif first == "[":
            self._array(path)
        elif first == '"':
            self._string()
        else:
            while self.at < len(self.text) and self.text[self.at] not in ",]} \t\r\n":
                self.at += 1

    def _object(self, path: tuple) -> None:
        self.at += 1
        self._space()
        if self.text[self.at] == "}":
            self.at += 1
            return
        function = len(path) == 2 and path[0] == "functions" and isinstance(path[1], int)
        while True:
            self._space()
            start, end = self._string()
            key = json.loads(self.text[start:end])
            self._space()
            self.at += 1  # the colon
            self._space()
            if function and key == "grade" and self.text[self.at] == '"':
                self.spans.append(self._string())
            else:
                self._value((*path, key))
            self._space()
            self.at += 1
            if self.text[self.at - 1] == "}":
                return

    def _array(self, path: tuple) -> None:
        self.at += 1
        self._space()
        if self.text[self.at] == "]":
            self.at += 1
            return
        index = 0
        while True:
            self._value((*path, index))
            self._space()
            self.at += 1
            if self.text[self.at - 1] == "]":
                return
            index += 1


def _interface(text: str, label: str) -> dict[str, Any]:
    try:
        value = json.loads(text)
    except json.JSONDecodeError as error:
        raise SystemExit(f"{label} is not JSON: {error}") from None
    if not isinstance(value, dict) or not isinstance(value.get("functions"), list):
        raise SystemExit(f"{label} is not an interface.json: it has no functions array")
    return value


def self_declared(text: str) -> str:
    """The file with the grade of each function lowered to `self-declared`.

    Only those values change: every other byte stays, so the file keeps the
    form of fx::check. `unknown` stays: nothing is known of that function.
    """
    expected = _interface(text, "the committed interface.json")
    for function in expected["functions"]:
        if isinstance(function, dict) and isinstance(function.get("grade"), str) and function["grade"] != "unknown":
            function["grade"] = SELF_DECLARED
    out = text
    for start, end in reversed(_Grades(text).spans):
        if json.loads(text[start:end]) != "unknown":
            out = out[:start] + json.dumps(SELF_DECLARED) + out[end:]
    if json.loads(out) != expected:
        raise SystemExit("the self-declared interface.json is not the committed file with new grades")
    return out


# ── detect ───────────────────────────────────────────────────────────────────


def _worker_path(value: object, label: str) -> str:
    path = PurePosixPath(str(value or "").strip())
    path = PurePosixPath(*[part for part in path.parts if part != "."])
    if path.is_absolute() or not path.parts or ".." in path.parts:
        raise SystemExit(f"{label} must be a folder inside the repository: {value!r}")
    return path.as_posix()


def _unusable(data: bytes) -> str | None:
    """Why the fallback cannot ship this committed file, or None."""
    try:
        self_declared(data.decode("utf-8"))
    except UnicodeDecodeError:
        return "it is not UTF-8"
    except SystemExit as error:
        return str(error)
    return None


def _gh(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(["gh", *args], stdin=subprocess.DEVNULL, capture_output=True, text=True)


def _published(tag: str, repository: str, into: Path) -> list[Path] | None:
    """The archives that the release of this build already holds, None when it holds none."""
    view = _gh("release", "view", tag, "--repo", repository, "--json", "assets", "--jq", ".assets[].name")
    if view.returncode != 0:
        if "release not found" in view.stderr:
            return None
        raise SystemExit(f"gh release view {tag}: {view.stderr.strip() or view.returncode}")
    names = sorted({name for name in view.stdout.splitlines() if name.endswith((".tar.gz", ".zip"))})
    if not names:
        return None
    into.mkdir(parents=True, exist_ok=True)
    patterns = [arg for name in names for arg in ("--pattern", name)]
    download = _gh("release", "download", tag, "--repo", repository, "--dir", str(into), "--clobber", *patterns)
    if download.returncode != 0:
        raise SystemExit(f"gh release download {tag}: {download.stderr.strip() or download.returncode}")
    return [into / name for name in names]


def _published_interface(tag: str, archives: list[Path]) -> bytes | None:
    """The one interface.json of the published archives (None: they hold none)."""
    found = {archive.name: member(archive) for archive in archives}
    if len(set(found.values())) != 1:
        held = ", ".join(
            f"{name}: {'none' if data is None else sha256_bytes(data)[:12]}" for name, data in found.items()
        )
        raise SystemExit(f"the archives of {tag} disagree on interface.json ({held}): a rerun cannot match them")
    return next(iter(found.values()))


def _write_outputs(args: argparse.Namespace, mode: str, path: str) -> None:
    lines = [f"fx_mode={mode}", f"fx_interface={'true' if mode in ('check', 'reuse') else 'false'}", f"fx_path={path}"]
    print("\n".join(lines))
    if args.github_output:
        with args.github_output.open("a", encoding="utf-8") as handle:
            handle.write("\n".join(lines) + "\n")


def detect(args: argparse.Namespace) -> int:
    descriptor = json.loads(args.descriptor.read_text(encoding="utf-8"))
    path = _worker_path((descriptor.get("source") or {}).get("path"), "descriptor source.path")
    kind = (descriptor.get("artifact") or {}).get("kind")
    file = args.source_root.joinpath(*path.split("/"), INTERFACE)
    if kind not in ARCHIVE_KINDS or not file.is_file() or file.is_symlink():
        _write_outputs(args, "", path)
        return 0
    committed = file.read_bytes()
    status = {"contract": CONTRACT, "path": path, "source_sha": str(descriptor.get("source_sha") or "")}
    # Published bytes never change: a rerun ships the file of the archives already published.
    published, data = False, None
    if args.release_tag:
        with tempfile.TemporaryDirectory() as folder:
            archives = _published(args.release_tag, args.repository, Path(folder))
            if archives is not None:
                published, data = True, _published_interface(args.release_tag, archives)
    if published:
        if data is None:
            mode, warnings = "skip", [
                f"a rerun of {args.release_tag}: its published archives hold no interface.json, so neither"
                " does the package; fx::check did not run"
            ]
        else:
            mode, warnings = "reuse", [
                f"a rerun of {args.release_tag}: the package ships the interface.json of its published"
                " archives; fx::check did not run"
            ]
    else:
        problem = _unusable(committed)
        mode = "skip" if problem else "check"
        warnings = [f"{path}/interface.json is not usable ({problem}): the package ships no interface.json"]
    _write_outputs(args, mode, path)
    if mode == "check":
        return 0
    args.out.mkdir(parents=True, exist_ok=True)
    if data is not None:
        (args.out / INTERFACE).write_bytes(data)
    status.update({
        "check": "reused" if data is not None else "skipped",
        "interface_sha256": sha256_bytes(data) if data is not None else None,
        "same_as_git": data == committed if data is not None else None,
        "warnings": warnings,
    })
    (args.out / STATUS).write_text(json.dumps(status, indent=2) + "\n", encoding="utf-8")
    for text in warnings:
        warn(f"iii fx ({path})", text)
    return 0


# ── check and fallback ───────────────────────────────────────────────────────


def _git(root: Path, *args: str) -> bytes | None:
    done = subprocess.run(["git", *args], cwd=root, capture_output=True)
    return done.stdout if done.returncode == 0 else None


def _committed(root: Path, path: str) -> bytes:
    data = _git(root, "show", f"HEAD:{path}/{INTERFACE}")
    if data is None:
        raise SystemExit(f"{path} has no interface.json in git: nothing to publish")
    return data


def _source_sha(root: Path) -> str:
    return (_git(root, "rev-parse", "HEAD") or b"").decode().strip()


class CheckFailed(Exception):
    """fx::check did not give a file: the reason, on one line."""


def _call(argv: list[str], log: Path) -> tuple[int, str, str]:
    """Run `iii call`: its progress to the job log and to `log`."""
    process = subprocess.Popen(
        argv, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    stdout: list[str] = []
    reader = threading.Thread(target=lambda: stdout.append(process.stdout.read()))
    reader.start()
    stderr: list[str] = []
    with log.open("w", encoding="utf-8") as handle:
        for line in process.stderr:
            stderr.append(line)
            handle.write(line)
            sys.stderr.write(line)
    code = process.wait()
    reader.join()
    return code, "".join(stdout), "".join(stderr)


def _run_check(args: argparse.Namespace, root: Path, path: str) -> tuple[bytes, dict[str, Any]]:
    """The bytes that fx::check wrote, and its result."""
    import fx_check  # the engine and the daemon of the PR check
    import fx_targets

    work = args.work.resolve()
    (work / "logs").mkdir(parents=True, exist_ok=True)
    compose = work / "worker-compose.yaml"
    compose.write_text(fx_targets.compose(fx_targets.Tree.at("HEAD", root), root), encoding="utf-8")
    folder = root / path
    for made in fx_check.stub_console_ui(folder):
        print(f"stub for the Rust build (SKIP_UI_BUILD=1): {made}", file=sys.stderr)
    stack = None
    try:
        if args.engine:
            engine = args.engine
        else:
            try:
                stack = fx_check.Stack(args.iii, work)
            except (RuntimeError, OSError) as error:
                raise CheckFailed(f"the engine did not start: {str(error).splitlines()[0]}") from None
            engine = stack.url
        argv = [
            args.iii, "call", "fx::check", "--engine", engine, "--print-result",
            "--timeout-ms", TIMEOUT_MS, f"path={folder}", f"file={compose}", f"sandbox={args.sandbox}",
        ]
        print(f"::group::fx::check {path}", file=sys.stderr, flush=True)
        try:
            code, stdout, stderr = _call(argv, work / "logs" / "check.log")
        except OSError as error:
            raise CheckFailed(f"{args.iii}: {error.strerror or error}") from None
        finally:
            print("::endgroup::", file=sys.stderr, flush=True)
    finally:
        if stack:
            stack.stop()
    if code != 0:
        error = fx_check.call_error(stderr)
        if not error:
            raise CheckFailed(f"iii call exited {code}")
        first = (str(error.get("message") or "").splitlines() or [""])[0]
        raise CheckFailed(f"{error['code']}: {first}" if first else str(error["code"]))
    result = fx_check.loads(stdout) or {}
    try:
        data = (folder / INTERFACE).read_bytes()
        _interface(data.decode("utf-8"), "interface.json")
    except (OSError, UnicodeDecodeError, SystemExit):
        raise CheckFailed("the check wrote no valid interface.json") from None
    return data, result


def _fallback_warning(reason: str) -> str:
    return (
        f"fx::check could not run ({reason}): the package ships interface.json of git"
        " with each grade self-declared"
    )


def _summary(path: str, status: dict[str, Any], data: bytes, committed: bytes) -> None:
    target = os.environ.get("GITHUB_STEP_SUMMARY")
    if not target:
        return
    shipped = json.loads(data)
    in_git = {
        f.get("id"): f.get("grade")
        for f in json.loads(committed).get("functions", [])
        if isinstance(f, dict)
    }
    how = "fx::check ran" if status["check"] == "ran" else "fx::check could not run: the file of git, self-declared"
    lines = [
        f"## iii fx: the interface.json of `{path}` in the package",
        "",
        f"{how}. sha256 `{status['interface_sha256']}`; the file of git: {'yes' if status['same_as_git'] else 'no'}.",
        "",
        "| Function | Grade | Git |",
        "|---|---|---|",
    ]
    for function in shipped.get("functions", []):
        if not isinstance(function, dict):
            continue
        grade = function.get("grade")
        shown = f"**{grade}**" if grade == "unknown" else str(grade)
        lines.append(f"| `{function.get('id')}` | {shown} | {in_git.get(function.get('id'), '—')} |")
    if status["warnings"]:
        lines += ["", "**Warnings:**"] + [f"- {text}" for text in status["warnings"]]
    if not status["same_as_git"]:
        diff = list(difflib.unified_diff(
            committed.decode("utf-8").splitlines(), data.decode("utf-8").splitlines(),
            "interface.json (git)", "interface.json (package)", lineterm="",
        ))
        if len(diff) > DIFF_LINES:
            diff = diff[:DIFF_LINES] + [f"... {len(diff) - DIFF_LINES} more lines ..."]
        lines += [
            "", "<details><summary>The diff: git → the package</summary>", "",
            "```diff", *diff, "```", "</details>",
        ]
    with open(target, "a", encoding="utf-8") as handle:
        handle.write("\n".join(lines) + "\n")


def _write(
    root: Path, path: str, out: Path, data: bytes, committed: bytes, check: str, warnings: list[str]
) -> dict[str, Any]:
    out.mkdir(parents=True, exist_ok=True)
    status = {
        "contract": CONTRACT,
        "path": path,
        "source_sha": _source_sha(root),
        "check": check,
        "interface_sha256": sha256_bytes(data),
        "same_as_git": data == committed,
        "warnings": warnings,
    }
    (out / INTERFACE).write_bytes(data)
    # Last: its presence says that the folder is complete.
    (out / STATUS).write_text(json.dumps(status, indent=2) + "\n", encoding="utf-8")
    for text in warnings:
        warn(f"iii fx ({path})", text)
    _summary(path, status, data, committed)
    return status


def _write_fallback(root: Path, path: str, out: Path, committed: bytes, reason: str) -> None:
    data = self_declared(committed.decode("utf-8")).encode("utf-8")
    _write(root, path, out, data, committed, "failed", [_fallback_warning(reason)])


def check(args: argparse.Namespace) -> int:
    root = args.root.resolve()
    path = _worker_path(args.worker, "--worker")
    committed = _committed(root, path)
    try:
        data, result = _run_check(args, root, path)
    except CheckFailed as error:
        _write_fallback(root, path, args.out, committed, str(error))
        return 1
    warnings = []
    if data != committed:
        warnings.append("interface.json of the check differs from git: the package ships the bytes of the check")
    warnings += [f"fx::check: {text}" for text in result.get("warnings") or []]
    warnings += [f"fx::check ERROR: {text}" for text in result.get("errors") or []]
    _write(root, path, args.out, data, committed, "ran", warnings)
    return 0


def fallback(args: argparse.Namespace) -> int:
    root = args.root.resolve()
    path = _worker_path(args.worker, "--worker")
    _write_fallback(root, path, args.out, _committed(root, path), args.reason)
    return 0


# ── archives ─────────────────────────────────────────────────────────────────


def member(archive: Path) -> bytes | None:
    """The bytes of the top-level interface.json of a tar.gz or zip archive.

    By any spelling of its name (`./interface.json`, as an older source packs a
    bundle include), and the last one, as an extraction leaves it."""
    top = PurePosixPath(INTERFACE)
    if archive.name.endswith(".zip"):
        with zipfile.ZipFile(archive) as handle:
            found = [info for info in handle.infolist() if not info.is_dir() and PurePosixPath(info.filename) == top]
            return handle.read(found[-1]) if found else None
    with tarfile.open(archive, mode="r:gz") as handle:
        found = [info for info in handle.getmembers() if info.isfile() and PurePosixPath(info.name) == top]
        extracted = handle.extractfile(found[-1]) if found else None
        return extracted.read() if extracted else None


def packed(root: Path, artifacts: list[dict[str, Any]], data: bytes) -> bool:
    """True when each archive holds `data` beside the binary, False when none holds a file.

    Anything else is a packing fault: SystemExit with the archives."""
    found = {
        str(artifact["name"]): member(root / str(artifact["name"]))
        for artifact in artifacts
        if artifact.get("role") in ARCHIVE_ROLES
    }
    if found and all(value == data for value in found.values()):
        return True
    if all(value is None for value in found.values()):
        return False
    wrong = sorted(name for name, value in found.items() if value != data)
    raise SystemExit(f"interface.json differs from the pipeline's file, or is missing, in: {', '.join(wrong)}")


def archives(args: argparse.Namespace) -> int:
    prepared = json.loads(args.prepared.read_text(encoding="utf-8"))
    if packed(args.prepared.parent, prepared.get("artifacts") or [], args.interface.read_bytes()):
        print("each archive holds interface.json beside the binary, with the bytes of the pipeline")
    else:
        warn(
            "iii fx",
            "the archives carry no interface.json: the deployment_train.py of the source has no"
            " --interface; the capture still uses the pipeline's file",
        )
    return 0


def make_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    detect_parser = sub.add_parser("detect")
    detect_parser.set_defaults(handler=detect)
    detect_parser.add_argument("--descriptor", type=Path, required=True)
    detect_parser.add_argument("--source-root", type=Path, default=Path("."))
    detect_parser.add_argument("--github-output", type=Path)
    detect_parser.add_argument("--out", type=Path, default=Path("fx-out"), help="the folder of reuse and skip")
    detect_parser.add_argument("--release-tag", help="the release of this build (build-<worker>-<sha>)")
    detect_parser.add_argument("--repository", default=os.environ.get("GITHUB_REPOSITORY", ""))
    check_parser = sub.add_parser("check")
    check_parser.set_defaults(handler=check)
    check_parser.add_argument("--root", type=Path, default=Path("."), help="the checkout of the source commit")
    check_parser.add_argument("--worker", required=True, help="the worker folder, relative to --root")
    check_parser.add_argument("--work", type=Path, required=True, help="the folder of the engine, daemon and logs")
    check_parser.add_argument("--out", type=Path, required=True)
    check_parser.add_argument("--sandbox", default="vm", help="vm, jail or auto")
    check_parser.add_argument("--iii", default="iii", help="the iii binary")
    check_parser.add_argument("--engine", help="an engine with fx::check (default: start one in --work)")
    fallback_parser = sub.add_parser("fallback")
    fallback_parser.set_defaults(handler=fallback)
    fallback_parser.add_argument("--root", type=Path, default=Path("."))
    fallback_parser.add_argument("--worker", required=True)
    fallback_parser.add_argument("--out", type=Path, required=True)
    fallback_parser.add_argument("--reason", required=True)
    archives_parser = sub.add_parser("archives")
    archives_parser.set_defaults(handler=archives)
    archives_parser.add_argument("--prepared", type=Path, required=True, help="prepared-artifacts.json")
    archives_parser.add_argument("--interface", type=Path, required=True)
    return parser


def main(argv: list[str] | None = None) -> int:
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    arguments = make_parser().parse_args(argv)
    return arguments.handler(arguments)


if __name__ == "__main__":
    sys.exit(main())
