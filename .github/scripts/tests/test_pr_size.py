"""pr_size.py labels open pull requests by size and never touches their code."""

from __future__ import annotations

import json
import os
from pathlib import Path
import subprocess
import sys

import pytest
import yaml

GITHUB = Path(__file__).parents[2]
SCRIPT = GITHUB / "scripts" / "pr_size.py"
sys.path.insert(0, str(SCRIPT.parent))

import pr_size  # noqa: E402

# Answers from answers.json, by the first words of the call; writes go to calls.
GH = """#!/usr/bin/env python3
import json, os, sys
args = sys.argv[2:]
here = os.path.dirname(os.path.abspath(__file__))
answers = json.load(open(os.path.join(here, "answers.json")))
key = "graphql" if args[0] == "graphql" else args[0]
if key == "graphql":
    key += next((" " + a.split("=", 1)[1] for a in args if a.startswith("after=")), "")
reads = key.startswith("graphql") or "--paginate" in args
if not reads:
    open(os.path.join(here, "calls"), "a").write(" ".join(args) + "\\n")
    refusal = next((v for k, v in answers.get("refuse", {}).items() if k in args), None)
    if refusal:
        sys.exit(refusal)
elif key not in answers:
    sys.exit(f"no answer for {key}")
print(json.dumps(answers.get(key, {})))
"""


def file(path: str, additions: int, deletions: int = 0) -> dict:
    return {"path": path, "additions": additions, "deletions": deletions}


def pull(number: int, files: list[dict], *labels: str, more: bool = False) -> dict:
    return {
        "number": number,
        "labels": {"nodes": [{"name": label} for label in labels]},
        "files": {"pageInfo": {"hasNextPage": more}, "nodes": files},
    }


def page(pulls: list[dict], after: str | None = None) -> dict:
    info = {"hasNextPage": after is not None, "endCursor": after}
    return {"data": {"repository": {"pullRequests": {"pageInfo": info, "nodes": pulls}}}}


def run(tmp_path: Path, answers: dict, *args: str) -> tuple[subprocess.CompletedProcess[str], list[str]]:
    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    (bin_dir / "gh").write_text(GH)
    (bin_dir / "gh").chmod(0o755)
    (bin_dir / "answers.json").write_text(json.dumps(answers))
    result = subprocess.run(
        [sys.executable, str(SCRIPT), "--repo", "o/r", "--pause", "0", *args],
        env={**os.environ, "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}"},
        capture_output=True,
        text=True,
        check=False,
    )
    calls = bin_dir / "calls"
    return result, calls.read_text().splitlines() if calls.exists() else []


ALL_LABELS = {"repos/o/r/labels?per_page=100": [[{"name": size.name} for size in pr_size.SIZES]]}


@pytest.mark.parametrize(
    ("lines", "label"),
    [
        (0, "size:XS"), (9, "size:XS"), (10, "size:S"), (29, "size:S"), (30, "size:M"), (99, "size:M"),
        (100, "size:L"), (499, "size:L"), (500, "size:XL"), (999, "size:XL"), (1000, "size:XXL"),
    ],
)
def test_the_label_follows_the_changed_lines(lines: int, label: str) -> None:
    size, counted = pr_size.size_of([file("a/src/x.rs", lines)])
    assert (size.name, counted) == (label, lines)


def test_tests_and_lock_files_do_not_make_a_change_bigger() -> None:
    tests = [
        "harness/tests/a.rs", "ade/web/src/a.test.ts", "harness/src/send_tests.rs", "harness/src/ask/tests.rs",
        ".github/scripts/tests/test_a.py", "x/test_a.py", "x/__tests__/a.ts", "x/tests/golden/a.json",
    ]
    code = [file("a/src/latest.rs", 3, 4)]
    noise = [file("Cargo.lock", 900), file("ade/pnpm-lock.yaml", 900)]
    assert pr_size.size_of(code + noise + [file(path, 500) for path in tests])[1] == 7
    # Alone, tests are the change.
    assert pr_size.size_of(noise + [file(path, 5) for path in tests])[1] == 40
    assert pr_size.size_of(noise) == (pr_size.SIZES[0], 0)


def test_it_corrects_only_its_own_labels(tmp_path: Path) -> None:
    result, calls = run(tmp_path, {
        "graphql": page([pull(1, [file("a.rs", 5)], "bug")], after="next"),
        "graphql next": page([
            pull(2, [file("a.rs", 50)], "e2e", "size:XS"),
            pull(3, [file("a.rs", 50)], "size:M"),
        ]),
        **ALL_LABELS,
    })
    assert result.returncode == 0, result.stderr
    assert calls == [
        "repos/o/r/issues/1/labels -f labels[]=size:XS",
        "repos/o/r/issues/2/labels -f labels[]=size:M",
        "--method DELETE repos/o/r/issues/2/labels/size:XS",
    ]
    assert result.stdout.endswith("3 open, 2 changed\n")


def test_missing_labels_are_made_first(tmp_path: Path) -> None:
    result, calls = run(tmp_path, {
        "graphql": page([pull(1, [file("a.rs", 5)])]),
        "repos/o/r/labels?per_page=100": [[{"name": "bug"}, {"name": "size:XS"}]],
    })
    assert result.returncode == 0, result.stderr
    made = [call for call in calls if call.startswith("repos/o/r/labels ")]
    assert len(made) == 5
    assert "name=size:S " in made[0]
    assert calls[-1] == "repos/o/r/issues/1/labels -f labels[]=size:XS"


def test_all_files_are_read_unless_the_first_make_it_the_largest(tmp_path: Path) -> None:
    rest = {"filename": "b.rs", "additions": 90, "deletions": 0}
    result, calls = run(tmp_path, {
        "graphql": page([pull(1, [file("a.rs", 20)], more=True), pull(2, [file("a.rs", 1000)], more=True)]),
        "repos/o/r/pulls/1/files?per_page=100": [[rest], [rest]],
        **ALL_LABELS,
    })
    assert result.returncode == 0, result.stderr
    assert calls == [
        # The answer above has only `b.rs`, as GitHub's would have all files.
        "repos/o/r/issues/1/labels -f labels[]=size:L",
        "repos/o/r/issues/2/labels -f labels[]=size:XXL",
    ]


def test_a_thousand_lines_of_tests_among_the_first_files_decide_nothing(tmp_path: Path) -> None:
    files = [
        {"filename": "a/tests/x.rs", "additions": 1000, "deletions": 0},
        {"filename": "a/src/x.rs", "additions": 20, "deletions": 0},
    ]
    result, calls = run(tmp_path, {
        "graphql": page([pull(1, [file("a/tests/x.rs", 1000)], more=True)]),
        "repos/o/r/pulls/1/files?per_page=100": [files],
        **ALL_LABELS,
    })
    assert result.returncode == 0, result.stderr
    assert calls == ["repos/o/r/issues/1/labels -f labels[]=size:S"]


@pytest.mark.parametrize(("refusal", "goes_on"), [("HTTP 404: Not Found", True), ("HTTP 403: API rate limit exceeded", False)])
def test_a_refused_change_keeps_only_its_own_label_back(tmp_path: Path, refusal: str, goes_on: bool) -> None:
    result, calls = run(tmp_path, {
        "graphql": page([pull(1, [file("a.rs", 5)]), pull(2, [file("a.rs", 5)])]),
        "refuse": {"repos/o/r/issues/1/labels": refusal},
        **ALL_LABELS,
    })
    assert result.returncode == 1
    assert refusal in result.stderr
    assert ("repos/o/r/issues/2/labels -f labels[]=size:XS" in calls) == goes_on
    assert ("2 open, 1 changed, 1 refused" in result.stdout) == goes_on


def test_one_run_changes_only_so_many_and_a_dry_run_nothing(tmp_path: Path) -> None:
    answers = {"graphql": page([pull(n, [file("a.rs", 5)]) for n in (1, 2, 3)]), **ALL_LABELS}
    (tmp_path / "a").mkdir()
    result, calls = run(tmp_path / "a", answers, "--most", "2")
    assert len(calls) == 2
    assert "3 open, 2 changed, 1 left for the next run" in result.stdout
    (tmp_path / "b").mkdir()
    result, calls = run(tmp_path / "b", answers, "--dry-run")
    assert (result.returncode, calls) == (0, [])
    assert "#3: 5 lines, size:XS" in result.stdout


def test_a_refused_call_fails_the_run(tmp_path: Path) -> None:
    result, calls = run(tmp_path, {})
    assert result.returncode != 0
    assert calls == []


def test_the_workflow_runs_only_the_repositorys_own_code() -> None:
    text = (GITHUB / "workflows" / "pr-size.yml").read_text()
    workflow = yaml.safe_load(text)
    # YAML reads the key `on` as true.
    assert set(workflow[True]) == {"schedule", "workflow_dispatch"}
    assert workflow["permissions"] == {"contents": "read"}
    job = workflow["jobs"]["label"]
    assert job["permissions"] == {"contents": "read", "pull-requests": "write"}
    checkout = next(step for step in job["steps"] if "uses" in step)
    assert "ref" not in checkout["with"]
    assert checkout["with"]["persist-credentials"] is False
