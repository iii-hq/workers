#!/usr/bin/env python3
"""The workers that the PR CI of iii fx checks with `fx::check verify=true`.

    typed worker  a folder with iii.worker.yaml, and interface.json or cases.json
    targets       a typed worker with a changed file among the `source` keys of its
                  interface.json (head or base), interface.json, cases.json and
                  iii.worker.yaml, or with a new file that the source scan reads
                  ─► the run of the cases in sandboxes, then the compare
    relink        a typed worker, not a target, with an item that names a function of
                  a target (`from.function`, or the `function` of a `call` item); each
                  typed worker when a file of this check changed
                  ─► the relink: no sandbox, then the compare
    jail          the workers of JAIL_WORKERS that are targets, or each of them when
                  the sandbox adapter changed ─► the run of the cases in a jail (arm64)

`fx_targets.py --base <ref>` prints the lists as JSON and, with $GITHUB_OUTPUT set,
writes `fx_targets`, `fx_relink`, `fx_jail` and `fx`. `fx_targets.py compose` prints
the compose file of the checks: each typed worker of HEAD as a `path://` container,
so that the `from` items of a worker come from the files of the others.
"""

from __future__ import annotations

import argparse
import json
import os
import posixpath
import subprocess
import sys
from pathlib import Path

FX_FILES = ("iii.worker.yaml", "cases.json", "interface.json")
# The files at the top of a worker folder that `source` holds (iii's fx/source.rs).
TOP_FILES = frozenset(
    (
        "iii.worker.yaml",
        "cases.json",
        "Cargo.toml",
        "Cargo.lock",
        "go.mod",
        "go.sum",
        "go.work",
        "package.json",
        "package-lock.json",
        "npm-shrinkwrap.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "bun.lock",
        "bun.lockb",
        "pyproject.toml",
        "requirements.txt",
        "setup.cfg",
        "Pipfile",
        "Pipfile.lock",
        "uv.lock",
        "poetry.lock",
        "pdm.lock",
    )
)
# What the source scan reads and skips (iii's crates/iii-fx-scan/src/source.rs).
SCAN_SUFFIXES = frozenset((".js", ".mjs", ".cjs", ".ts", ".py", ".go", ".rs"))
SCAN_SKIP = frozenset(
    (
        "node_modules",
        "target",
        ".git",
        ".venv",
        "__pycache__",
        "dist",
        "vendor",
        "tests",
        "test",
        "__tests__",
        "e2e",
        "benches",
        "examples",
    )
)
TEST_ENDS = (
    ".test.ts",
    ".test.js",
    ".spec.ts",
    ".spec.js",
    "_test.go",
    "_test.py",
    "_tests.rs",
    "_test.rs",
)
# A change to one of these files changes how each worker is checked.
CHECK_FILES = (
    ".github/workflows/_fx-check.yml",
    ".github/scripts/fx_targets.py",
    ".github/scripts/fx_check.py",
)
# A change to one of these files changes how the jail check runs (only the jail job runs them).
JAIL_FILES = (".github/scripts/door_ci.sh",)
# The sandbox adapter that the checks build from this repository.
ADAPTER = "sandbox-libkrun"
# The workers whose check also runs in a jail: the jail must give the bytes of the VM.
# Their cases start no service and have no run with `loopback`: both need a VM. They have
# no `fails` either: the jail job runs on arm64, where the check refuses it in a jail.
JAIL_WORKERS = ("web",)


class Tree:
    """The files of one commit: their paths, and the text of a file on demand."""

    def __init__(self, files: dict[str, str]):
        self.paths = set(files)
        self._files = files
        self._interfaces: dict[str, dict | None] = {}

    @classmethod
    def at(cls, ref: str, cwd: Path | None = None) -> Tree:
        return GitTree(ref, cwd)

    def read(self, path: str) -> str | None:
        return self._files.get(path)

    def typed(self) -> list[str]:
        folders = {posixpath.dirname(path) for path in self.paths if path.endswith("/iii.worker.yaml")}
        return sorted(
            folder
            for folder in folders
            if f"{folder}/interface.json" in self.paths or f"{folder}/cases.json" in self.paths
        )

    def interface(self, folder: str) -> dict:
        if folder not in self._interfaces:
            text = self.read(f"{folder}/interface.json") if f"{folder}/interface.json" in self.paths else None
            try:
                value = json.loads(text) if text is not None else None
            except json.JSONDecodeError:
                print(f"::warning::{folder}/interface.json is not JSON", file=sys.stderr)
                value = None
            self._interfaces[folder] = value if isinstance(value, dict) else None
        return self._interfaces[folder] or {}

    def keys(self, folder: str) -> set[str]:
        """The `source` keys of the worker, as paths of the repository."""
        source = self.interface(folder).get("source")
        keys = (posixpath.normpath(posixpath.join(folder, key)) for key in (source or {}))
        return {key for key in keys if not key.startswith("../")} if isinstance(source, dict) else set()

    def functions(self, folder: str) -> set[str]:
        return {entry["id"] for entry in self._entries(folder) if isinstance(entry.get("id"), str)}

    def calls(self, folder: str) -> set[str]:
        """Each function that an item of the worker names: a call, or the owner of an item."""
        out = set()
        for entry in self._entries(folder):
            for item in entry.get("effects") or []:
                if not isinstance(item, dict):
                    continue
                owner = item.get("from")
                if isinstance(owner, dict) and isinstance(owner.get("function"), str):
                    out.add(owner["function"])
                if item.get("kind") == "call" and isinstance(item.get("function"), str):
                    out.add(item["function"])
        return out

    def _entries(self, folder: str) -> list[dict]:
        functions = self.interface(folder).get("functions")
        return [entry for entry in functions or [] if isinstance(entry, dict)]


class GitTree(Tree):
    def __init__(self, ref: str, cwd: Path | None = None):
        self.ref, self.cwd = ref, cwd
        listing = subprocess.run(
            ["git", "ls-tree", "-r", "-z", "--name-only", ref],
            cwd=cwd,
            check=True,
            capture_output=True,
            text=True,
        ).stdout
        super().__init__({})
        self.paths = {path for path in listing.split("\0") if path}

    def read(self, path: str) -> str | None:
        done = subprocess.run(
            ["git", "show", f"{self.ref}:{path}"],
            cwd=self.cwd,
            capture_output=True,
            text=True,
        )
        return done.stdout if done.returncode == 0 else None


def under(path: str, folder: str) -> str | None:
    """The path from `folder`, or None when it is not in it."""
    if not folder:
        return path
    return path[len(folder) + 1 :] if path.startswith(folder + "/") else None


def scanned(relative: str) -> bool:
    """The source scan reads this file of a folder (a path from the folder)."""
    parts = relative.split("/")
    name = parts[-1]
    if any(part in SCAN_SKIP or part.startswith(".") for part in parts):
        return False
    if name.startswith(("test_", "zz_iii_fx_")) or name.endswith(TEST_ENDS):
        return False
    dot = name.rfind(".")
    return 0 < dot < len(name) - 1 and name[dot:] in SCAN_SUFFIXES


def new_source(path: str, folder: str, keys: set[str]) -> bool:
    """A new file that `source` would hold: a file at the top that the source rule
    names, or a file that the scan reads in the folder or in a Rust path dependency
    (a folder whose Cargo.toml is a key; not a workspace root above the folder)."""
    if posixpath.dirname(path) == folder and posixpath.basename(path) in TOP_FILES:
        return True
    roots = {folder} | {
        posixpath.dirname(key)
        for key in keys
        if posixpath.basename(key) == "Cargo.toml"
        and under(folder, posixpath.dirname(key)) is None
        and posixpath.dirname(key) != folder
    }
    return any((rel := under(path, root)) is not None and scanned(rel) for root in roots)


def plan(changed: set[str], added: set[str], head: Tree, base: Tree) -> dict[str, list[str]]:
    typed = head.typed()
    targets = []
    for folder in typed:
        keys = head.keys(folder) | base.keys(folder)
        own = {f"{folder}/{name}" for name in FX_FILES}
        if changed & (keys | own) or any(new_source(path, folder, keys) for path in added):
            targets.append(folder)
    called = set()
    for folder in targets:
        called |= head.functions(folder) | base.functions(folder)
    check_changed = bool(changed & set(CHECK_FILES))
    relink = [folder for folder in typed if folder not in targets and (check_changed or head.calls(folder) & called)]
    adapter = any(under(path, ADAPTER) is not None and not path.endswith(".md") for path in changed)
    jail_changed = adapter or bool(changed & set(JAIL_FILES))
    jail = [folder for folder in JAIL_WORKERS if folder in typed and (folder in targets or jail_changed)]
    return {"targets": targets, "relink": relink, "jail": jail}


def compose(tree: Tree, root: Path) -> str:
    lines = [
        "# The workers of the fx checks of this repository, each a path:// container.",
        "containers:",
    ]
    for folder in tree.typed():
        name = tree.interface(folder).get("worker")
        name = name if isinstance(name, str) and name else posixpath.basename(folder)
        lines += [f"  {name}:", f"    worker: path://{root / folder}"]
    return "\n".join(lines) + "\n"


def git_lines(*args: str) -> list[str]:
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout.splitlines()


def main(argv: list[str] | None = None) -> int:
    argv = list(sys.argv[1:] if argv is None else argv)
    if argv[:1] == ["compose"]:
        parser = argparse.ArgumentParser(prog="fx_targets.py compose")
        parser.add_argument("--root", default=".", help="the checkout (default: .)")
        args = parser.parse_args(argv[1:])
        root = Path(args.root).resolve()
        sys.stdout.write(compose(Tree.at("HEAD", root), root))
        return 0

    parser = argparse.ArgumentParser()
    parser.add_argument("--base", required=True, help="base git ref")
    parser.add_argument("--head", default="HEAD", help="head git ref (default: HEAD)")
    args = parser.parse_args(argv)
    span = f"{args.base}...{args.head}"
    changed = set(git_lines("diff", "--no-renames", "--name-only", span))
    added = set(git_lines("diff", "--no-renames", "--name-only", "--diff-filter=A", span))
    try:
        base = git_lines("merge-base", args.base, args.head)[0]
    except (subprocess.CalledProcessError, IndexError):
        base = args.base
    result = plan(changed, added, Tree.at(args.head), Tree.at(base))
    print(json.dumps(result))

    output = os.environ.get("GITHUB_OUTPUT")
    if output:
        with open(output, "a") as f:
            for key in ("targets", "relink", "jail"):
                f.write(f"fx_{key}={json.dumps(result[key])}\n")
            f.write(f"fx={'true' if any(result.values()) else 'false'}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
