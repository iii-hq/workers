"""unused_code.py warns about what a pull request leaves unused, and only that."""

from __future__ import annotations

import json
import os
from pathlib import Path
import subprocess
import sys

SCRIPT = Path(__file__).parents[2] / "scripts" / "unused_code.py"

# knip's answer is a file of the repository, so each revision has its own.
NPX = """#!/usr/bin/env bash
echo "$*" >> "$(dirname "$0")/calls"
[ -f knip.json ] || { echo 'ERROR: no workspace' >&2; exit 2; }
cat knip.json
"""


def issue(path: str, **kinds: list) -> dict:
    return {"file": path, "files": [], "exports": [], "types": [], **kinds}


class Repo:
    def __init__(self, tmp_path: Path) -> None:
        self.root = tmp_path / "repo"
        self.bin = tmp_path / "bin"
        self.root.mkdir()
        self.bin.mkdir()
        (self.bin / "npx").write_text(NPX)
        (self.bin / "npx").chmod(0o755)
        self.git("init", "-q", "-b", "main")

    def git(self, *args: str) -> str:
        who = ["-c", "user.name=t", "-c", "user.email=t@example.com"]
        return subprocess.run(["git", *who, *args], cwd=self.root, check=True, capture_output=True, text=True).stdout

    def commit(self, issues: list[dict] | None, **files: str) -> None:
        answer = self.root / "knip.json"
        answer.unlink(missing_ok=True)
        if issues is not None:
            answer.write_text(json.dumps({"issues": issues}))
        for name, text in files.items():
            (self.root / f"{name}.ts").write_text(text)
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", "x")

    def run(self) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(SCRIPT), "--base", "HEAD^1"],
            cwd=self.root,
            env={**os.environ, "PATH": f"{self.bin}{os.pathsep}{os.environ['PATH']}"},
            capture_output=True,
            text=True,
            check=False,
        )


OLD = issue("a.ts", exports=[{"name": "old", "line": 3}])


def test_only_what_is_new_is_a_warning(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    repo.commit([OLD, issue("dead.ts", files=[{"name": "dead.ts"}])])
    repo.commit([
        # `old` moved down a line; `lost` lost its last use.
        issue("a.ts", exports=[{"name": "old", "line": 4}, {"name": "lost", "line": 9}]),
        issue("b.ts", types=[{"name": "Shape", "line": 1}]),
        issue("dead.ts", files=[{"name": "dead.ts"}]),
        issue("new,1.ts", files=[{"name": "new,1.ts"}]),
    ])
    result = repo.run()
    assert (result.returncode, result.stderr) == (0, "")
    assert [line for line in result.stdout.splitlines() if line.startswith("::")] == [
        "::warning file=a.ts,line=9,title=Unused code::"
        "Nothing outside this file uses the export lost. It is new in this pull request.",
        "::warning file=b.ts,line=1,title=Unused code::"
        "Nothing outside this file uses the exported type Shape. It is new in this pull request.",
        "::warning file=new%2C1.ts,title=Unused code::Nothing uses this file. It is new in this pull request.",
    ]
    assert "3 new, 2 from before" in result.stdout


def test_a_moved_file_brings_nothing_new(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    repo.commit([OLD], a="export const old = 1\n" * 20)
    repo.git("mv", "a.ts", "moved.ts")
    repo.commit([issue("moved.ts", exports=[{"name": "old", "line": 3}])])
    assert "0 new, 1 from before" in repo.run().stdout


def test_the_tree_is_as_before_on_a_branch_and_without_one(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    repo.commit([])
    repo.commit([OLD], b="new\n")
    head = repo.git("rev-parse", "HEAD")
    for branch in ("main", "HEAD"):
        if branch == "HEAD":
            repo.git("switch", "-q", "--detach")
        assert "1 new" in repo.run().stdout
        assert repo.git("rev-parse", "HEAD") == head
        assert repo.git("rev-parse", "--abbrev-ref", "HEAD").strip() == branch
        assert (repo.root / "b.ts").exists()


def test_a_finding_that_went_elsewhere_or_could_not_be_seen_is_not_new(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    repo.commit([OLD, issue("dead.ts", files=[{"name": "dead.ts"}])])
    repo.commit([
        # `old` went to a file of its own and is a type now; dead.ts has a use.
        issue("b.ts", types=[{"name": "old", "line": 1}, {"name": "Fresh", "line": 2}]),
        issue("dead.ts", exports=[{"name": "helper", "line": 7}]),
    ])
    out = repo.run().stdout
    assert "1 new, 2 from before" in out
    assert "exported type Fresh" in out


def test_names_can_not_break_an_annotation(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    repo.commit([])
    repo.commit([issue("a:%b\nc.ts", exports=[{"name": "x%\n::error::y", "line": 1}])])
    warnings = [line for line in repo.run().stdout.splitlines() if line.startswith("::")]
    assert warnings == [
        "::warning file=a%3A%25b%0Ac.ts,line=1,title=Unused code::"
        "Nothing outside this file uses the export x%25%0A::error::y. It is new in this pull request."
    ]


def test_both_revisions_are_judged_by_the_same_config(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    (repo.root / "knip.jsonc").write_text("{}")
    repo.commit([OLD])
    (repo.root / "knip.jsonc").write_text('{"ignore": []}')
    repo.commit([OLD])
    assert "0 new, 1 from before" in repo.run().stdout
    first, second = (repo.bin / "calls").read_text().splitlines()
    assert first == second
    assert "--include files,exports,types" in first
    assert "--config /" in first


def test_a_config_knip_can_not_load_costs_no_findings(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    (repo.bin / "npx").write_text(NPX + "exit 2\n")
    repo.commit([])
    repo.commit([OLD])
    assert "1 new" in repo.run().stdout


def test_an_ignored_file_of_ones_own_is_kept(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    repo.commit([], cache="tracked\n")
    (repo.root / ".gitignore").write_text("cache.ts\n")
    repo.git("rm", "-q", "--cached", "cache.ts")
    repo.commit([OLD])
    head = repo.git("rev-parse", "HEAD")
    (repo.root / "cache.ts").write_text("my own\n")
    result = repo.run()
    assert result.returncode == 0
    assert "The check could not run" in result.stdout
    assert (repo.root / "cache.ts").read_text() == "my own\n"
    assert repo.git("rev-parse", "HEAD") == head


def test_a_stylesheet_is_no_finding(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    repo.commit([])
    repo.commit([issue("a.css", files=[{"name": "a.css"}])])
    assert "0 new, 0 from before" in repo.run().stdout


def test_without_findings_the_base_is_not_looked_at(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    repo.commit([OLD])
    repo.commit([])
    assert "0 new, 0 from before" in repo.run().stdout
    assert len((repo.bin / "calls").read_text().splitlines()) == 1


def test_it_never_fails_and_never_loses_changes(tmp_path: Path) -> None:
    repo = Repo(tmp_path)
    repo.commit(None)
    repo.commit([OLD], b="new\n")
    # knip can't run at the base.
    result = repo.run()
    assert result.returncode == 0
    assert "::warning title=Unused code::The check could not run:" in result.stdout
    assert (repo.root / "b.ts").exists()

    (repo.root / "b.ts").write_text("being written\n")
    result = repo.run()
    assert result.returncode == 0
    assert "uncommitted changes" in result.stdout
    assert (repo.root / "b.ts").read_text() == "being written\n"
