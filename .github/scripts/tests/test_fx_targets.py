from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

import pytest

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))

import fx_targets  # noqa: E402
from _test_helpers import GIT_HERMETIC_ENV  # noqa: E402

JAIL_WORKERS = fx_targets.JAIL_WORKERS


def interface(worker: str, source: dict[str, str], functions: list[dict]) -> str:
    return json.dumps({"worker": worker, "source": source, "build": {}, "functions": functions})


def function(id: str, *items: dict) -> dict:
    return {"id": id, "grade": "declared", "effects": list(items)}


STATE = interface(
    "state",
    {
        "../crates/kv/Cargo.toml": "sha256:1",
        "../crates/kv/src/lib.rs": "sha256:2",
        "Cargo.toml": "sha256:3",
        "cases.json": "sha256:4",
        "iii.worker.yaml": "sha256:5",
        "src/main.rs": "sha256:6",
    },
    [function("state::get"), function("state::set", {"kind": "call", "function": "state::on-changed"})],
)
# `orders` calls state::set; its item of the called function carries `from`.
ORDERS = interface(
    "orders",
    {"iii.worker.yaml": "sha256:7", "src/index.ts": "sha256:8"},
    [
        function(
            "orders::place",
            {"kind": "call", "function": "state::set", "evidence": "seen"},
            {"kind": "write", "name": "state:Entry", "from": {"function": "state::set", "grade": "declared"}},
        )
    ],
)
# `audit` calls state::get, which has no items: only the call item names it.
AUDIT = interface(
    "audit",
    {"iii.worker.yaml": "sha256:9", "main.go": "sha256:10"},
    [function("audit::log", {"kind": "call", "function": "state::get", "evidence": "seen"})],
)
NOTES = interface("notes", {"iii.worker.yaml": "sha256:11"}, [function("notes::save")])


def tree(more: dict[str, str | None] | None = None) -> fx_targets.Tree:
    files = {
        "state/iii.worker.yaml": "name: state\n",
        "state/cases.json": "{}",
        "state/interface.json": STATE,
        "state/src/main.rs": "",
        "state/README.md": "",
        "crates/kv/Cargo.toml": "",
        "crates/kv/src/lib.rs": "",
        "orders/iii.worker.yaml": "name: orders\n",
        "orders/cases.json": "{}",
        "orders/interface.json": ORDERS,
        "audit/iii.worker.yaml": "name: audit\n",
        "audit/cases.json": "{}",
        "audit/interface.json": AUDIT,
        "notes/iii.worker.yaml": "name: notes\n",
        "notes/cases.json": "{}",
        "notes/interface.json": NOTES,
        "http/iii.worker.yaml": "name: http\n",
        "iii-cloud/evals/skill/cases.json": "{}",
        "sandbox-libkrun/src/main.rs": "",
    }
    for path, text in (more or {}).items():
        if text is None:
            files.pop(path, None)
        else:
            files[path] = text
    return fx_targets.Tree(files)


def plan(
    changed: list[str], added: list[str] = (), head: fx_targets.Tree | None = None, base: fx_targets.Tree | None = None
) -> dict:
    return fx_targets.plan(set(changed), set(added), head or tree(), base or tree())


@pytest.fixture(autouse=True)
def jail_worker_of_the_tree(monkeypatch: pytest.MonkeyPatch) -> None:
    """The tree of these tests has no `web`: its `state` takes that place in the jail."""
    monkeypatch.setattr(fx_targets, "JAIL_WORKERS", ("state",))


def test_the_cases_of_each_jail_worker_run_in_the_jail_job() -> None:
    for worker in JAIL_WORKERS:
        cases = json.loads((SCRIPTS.parents[1] / worker / "cases.json").read_text())
        for run in [cases, *cases.get("runs", [])]:
            assert not run.get("loopback"), (worker, run.get("name"))
            assert not any(case.get("fails") for case in run.get("cases", [])), (worker, run.get("name"))
            kinds = {fixture["type"] for fixture in run.get("fixtures", [])}
            assert not kinds & {"service", "postgres"}, (worker, run.get("name"))


def test_typed_workers_have_a_manifest_and_an_interface_or_cases() -> None:
    head = tree({"http/cases.json": "{}"})
    assert head.typed() == ["audit", "http", "notes", "orders", "state"]
    # cases.json out of a worker folder (no iii.worker.yaml beside it) is not a worker.
    assert "iii-cloud/evals/skill" not in head.typed()


def test_nothing_changed_checks_nothing() -> None:
    assert plan([]) == {"targets": [], "relink": [], "jail": []}
    assert plan(["README.md", "http/src/main.rs", ".github/workflows/ci.yml"]) == {
        "targets": [],
        "relink": [],
        "jail": [],
    }


@pytest.mark.parametrize(
    "path",
    [
        "state/src/main.rs",  # a source key
        "state/Cargo.toml",  # a source key at the top
        "crates/kv/src/lib.rs",  # a path dependency, out of the folder
        "state/interface.json",
        "state/cases.json",
        "state/iii.worker.yaml",
    ],
)
def test_a_changed_source_key_or_fx_file_makes_a_target(path: str) -> None:
    assert plan([path])["targets"] == ["state"]


def test_a_file_that_is_not_a_source_key_makes_no_target() -> None:
    assert plan(["state/README.md", "state/tests/live.rs", "crates/kv/README.md"])["targets"] == []


def test_a_key_of_the_base_counts_too() -> None:
    # The head file dropped src/old.rs from `source`: its deletion still counts.
    base = tree({"state/interface.json": interface("state", {"src/old.rs": "sha256:0"}, [])})
    assert plan(["state/src/old.rs"], base=base)["targets"] == ["state"]


@pytest.mark.parametrize(
    "path",
    [
        "state/src/new.rs",
        "state/src/deep/new.rs",
        "crates/kv/src/new.rs",
        "state/package.json",  # a manifest that the source rule reads at the top
    ],
)
def test_a_new_file_that_the_scan_reads_makes_a_target(path: str) -> None:
    assert plan([path], added=[path])["targets"] == ["state"]


@pytest.mark.parametrize(
    "path",
    [
        "state/tests/new.rs",
        "state/src/dist/x.js",
        "state/.hidden/x.rs",
        "state/docs/x.md",
        "state/ui/package.json",  # not at the top of the folder
        "crates/other/src/x.rs",  # not a path dependency of the worker
    ],
)
def test_a_new_file_that_the_scan_skips_makes_no_target(path: str) -> None:
    assert plan([path], added=[path])["targets"] == []


def test_a_workspace_root_above_the_worker_is_not_a_code_folder() -> None:
    source = {"../Cargo.toml": "sha256:0", "Cargo.toml": "sha256:1", "src/main.rs": "sha256:2"}
    head = tree({"state/interface.json": interface("state", source, [])})
    assert plan(["other/src/x.rs"], added=["other/src/x.rs"], head=head)["targets"] == []
    assert plan(["Cargo.toml"], head=head)["targets"] == ["state"]


def test_callers_of_a_target_get_the_relink() -> None:
    # orders has a `from` item of state::set; audit only a call item of state::get.
    assert plan(["state/src/main.rs"]) == {"targets": ["state"], "relink": ["audit", "orders"], "jail": ["state"]}


def test_a_function_that_the_target_drops_still_finds_its_callers() -> None:
    head = tree({"state/interface.json": interface("state", {"src/main.rs": "sha256:6"}, [])})
    assert plan(["state/src/main.rs"], head=head)["relink"] == ["audit", "orders"]


def test_a_caller_that_is_a_target_gets_the_full_run_only() -> None:
    result = plan(["state/src/main.rs", "orders/src/index.ts"])
    assert result["targets"] == ["orders", "state"]
    assert result["relink"] == ["audit"]


def test_a_worker_with_no_interface_at_the_head_is_not_checked() -> None:
    head = tree({"state/interface.json": None, "state/cases.json": None})
    assert plan(["state/src/main.rs", "state/interface.json"], head=head)["targets"] == []


def test_a_new_typed_worker_is_a_target() -> None:
    head = tree({"http/cases.json": "{}"})
    assert plan(["http/cases.json"], added=["http/cases.json"], head=head)["targets"] == ["http"]


def test_a_change_to_this_check_relinks_every_typed_worker() -> None:
    for path in fx_targets.CHECK_FILES:
        assert plan([path]) == {"targets": [], "relink": ["audit", "notes", "orders", "state"], "jail": []}


def test_the_jail_runs_its_workers_when_they_or_the_adapter_changed() -> None:
    assert plan(["orders/src/index.ts"])["jail"] == []
    assert plan(["sandbox-libkrun/src/main.rs"]) == {"targets": [], "relink": [], "jail": ["state"]}
    assert plan(["sandbox-libkrun/README.md", "sandbox-libkrun/CHANGELOG.md"])["jail"] == []


def test_a_change_to_a_script_of_the_jail_job_runs_the_jail() -> None:
    assert plan([".github/scripts/door_ci.sh"]) == {"targets": [], "relink": [], "jail": ["state"]}


def test_each_repo_script_of_the_fx_check_workflow_triggers_a_check() -> None:
    text = (SCRIPTS.parents[1] / ".github/workflows/_fx-check.yml").read_text()
    # fx_publish.py runs from the tooling checkout of the run (publication only).
    run = {m.group(1) for m in re.finditer(r"(?<!run-tooling/)(?:\.\./)?(\.github/scripts/[\w.-]+)", text)}
    run.discard(".github/scripts/fx_publish.py")
    assert run, "no script found in _fx-check.yml"
    assert run <= set(fx_targets.CHECK_FILES) | set(fx_targets.JAIL_FILES)


def test_the_jail_skips_a_worker_that_is_not_typed() -> None:
    head = tree({"state/interface.json": None, "state/cases.json": None})
    assert plan(["sandbox-libkrun/src/main.rs"], head=head)["jail"] == []


def test_the_compose_file_names_each_typed_worker_by_the_worker_of_its_file(tmp_path: Path) -> None:
    head = tree({"notes/interface.json": interface("notes-svc", {}, []), "http/cases.json": "{}"})
    text = fx_targets.compose(head, tmp_path)
    assert text.splitlines() == [
        "# The workers of the fx checks of this repository, each a path:// container.",
        "containers:",
        "  audit:",
        f"    worker: path://{tmp_path / 'audit'}",
        "  http:",
        f"    worker: path://{tmp_path / 'http'}",
        "  notes-svc:",
        f"    worker: path://{tmp_path / 'notes'}",
        "  orders:",
        f"    worker: path://{tmp_path / 'orders'}",
        "  state:",
        f"    worker: path://{tmp_path / 'state'}",
    ]


def git(cwd: Path, *args: str) -> str:
    return subprocess.run(
        ["git", *args], cwd=cwd, check=True, env=GIT_HERMETIC_ENV, capture_output=True, text=True
    ).stdout


def test_main_reads_git_and_writes_the_outputs(
    tmp_path: Path, github_output: Path, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture
) -> None:
    repo = tmp_path / "repo"
    (repo / "state" / "src").mkdir(parents=True)
    (repo / "state" / "iii.worker.yaml").write_text("name: state\n")
    (repo / "state" / "cases.json").write_text("{}")
    (repo / "state" / "interface.json").write_text(
        interface("state", {"src/main.rs": "sha256:1"}, [function("state::get")])
    )
    (repo / "state" / "src" / "main.rs").write_text("fn main() {}\n")
    git(repo, "init", "-q", "-b", "main")
    git(repo, "config", "user.email", "t@example.com")
    git(repo, "config", "user.name", "T")
    git(repo, "add", ".")
    git(repo, "commit", "-q", "-m", "base")
    git(repo, "checkout", "-q", "-b", "pr")
    (repo / "state" / "src" / "main.rs").write_text("fn main() { }\n")
    (repo / "state" / "src" / "new.rs").write_text("\n")
    git(repo, "add", ".")
    git(repo, "commit", "-q", "-m", "pr")
    monkeypatch.chdir(repo)

    assert fx_targets.main(["--base", "main"]) == 0
    assert json.loads(capsys.readouterr().out) == {"targets": ["state"], "relink": [], "jail": ["state"]}
    assert github_output.read_text().splitlines() == [
        'fx_targets=["state"]',
        "fx_relink=[]",
        'fx_jail=["state"]',
        "fx=true",
    ]

    assert fx_targets.main(["compose", "--root", str(repo)]) == 0
    assert f"worker: path://{repo / 'state'}" in capsys.readouterr().out
