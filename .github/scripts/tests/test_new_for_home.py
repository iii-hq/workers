"""new_for_home.py warns about new functions that the Dashboard's chat has no line for."""

from __future__ import annotations

import json
from pathlib import Path
import subprocess
import sys

import pytest

SCRIPTS = Path(__file__).parents[1]
ROOT = SCRIPTS.parents[1]
sys.path.insert(0, str(SCRIPTS))

import new_for_home  # noqa: E402


@pytest.fixture
def repo(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    monkeypatch.setattr(new_for_home, "ROOT", tmp_path)
    monkeypatch.setattr(sys, "argv", ["new_for_home.py", "--base", "HEAD^1"])
    git(tmp_path, "init", "-q")
    return tmp_path


def git(at: Path, *args: str) -> None:
    who = ["-c", "user.name=t", "-c", "user.email=t@example.com"]
    subprocess.run(["git", *who, *args], cwd=at, check=True, capture_output=True)


def commit(at: Path, *functions: str) -> None:
    for function in functions:
        schemas = at / function.split("::")[0] / "tests/golden/schemas"
        schemas.mkdir(parents=True, exist_ok=True)
        (schemas / f"{function.replace('::', '.')}.json").write_text(json.dumps({"function_id": function}))
    git(at, "add", "-A")
    git(at, "commit", "-q", "--allow-empty", "-m", "x")


def test_it_reads_the_tables_as_home_does() -> None:
    """lines.txt is written by the tables' own test, for the functions there are."""
    patterns = new_for_home.sorted_already()
    schemas = ROOT.glob("*/tests/golden/schemas/*.json")
    there = {json.loads(path.read_text()).get("function_id") for path in schemas}
    lines = (ROOT / "cockpit/tests/golden/lines.txt").read_text().splitlines()
    kept = [line.split("  ", 1) for line in lines]
    kept = [(function, line) for function, line in kept if function in there]
    assert len(kept) > 500
    for function, line in kept:
        named = any(new_for_home.fnmatchcase(function, pattern) for pattern in patterns)
        assert named == (line != "asks"), function


def test_only_a_new_function_without_a_line_is_asked_about(repo: Path, capsys: pytest.CaptureFixture[str]) -> None:
    commit(repo, "shop::refund")
    git(repo, "tag", "old")
    commit(repo, "shop::pay", "shop::order::close", "shop::order::delete", "shop::on-paid", "email::send", "till::open")
    (repo / "shop/tests/golden/schemas/shop.refund.json").write_text('{"function_id": "shop::refund", "new": 1}')
    commit(repo)
    sys.argv[-1] = "old"
    assert new_for_home.main() == 0
    out = capsys.readouterr().out.splitlines()
    assert len(out) == 3, out
    assert out[0].startswith(
        "::warning file=shop/tests/golden/schemas/shop.order.close.json,title=New for the Dashboard's chat::"
        "shop::order::close, shop::pay: "
    )
    assert "::till::open: " in out[1]
    assert out[2] == "6 new schema files, 3 functions to look at."


def test_a_renamed_function_is_a_new_one(repo: Path, capsys: pytest.CaptureFixture[str]) -> None:
    commit(repo, "shop::pay")
    folder = repo / "shop/tests/golden/schemas"
    text = json.dumps({"function_id": "shop::pay", "schema": "x" * 500})
    (folder / "shop.pay.json").write_text(text)
    commit(repo)
    (folder / "shop.pay.json").unlink()
    (folder / "shop.charge.json").write_text(text.replace("shop::pay", "shop::charge"))
    commit(repo)
    assert new_for_home.main() == 0
    assert "::shop::charge: " in capsys.readouterr().out


def test_a_comment_sorts_nothing(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    for name, tables in zip(("LINES", "READS"), new_for_home.TABLES):
        text = [f"const {table}: &[&str] = &[\n];" for table in tables if table != "READ"]
        if "READ" in tables:
            text.append('pub const READ: &[&str] = &[\n    // "shop::pay",\n    "shop::look",\n];')
        file = tmp_path / f"{name}.rs"
        file.write_text("\n".join(text))
        monkeypatch.setattr(new_for_home, name, file)
    assert new_for_home.sorted_already() == ["shop::look"]


def test_an_id_can_not_start_a_command(repo: Path, capsys: pytest.CaptureFixture[str]) -> None:
    commit(repo)
    commit(repo, "shop::a")
    path = repo / "shop/tests/golden/schemas/shop.a.json"
    path.write_text(json.dumps({"function_id": "shop::a\n::error::b"}))
    git(repo, "commit", "-qa", "--amend", "--no-edit")
    assert new_for_home.main() == 0
    out = capsys.readouterr().out.splitlines()
    assert len(out) == 2 and "shop::a%0A::error::b" in out[0], out


def test_it_never_fails(repo: Path, capsys: pytest.CaptureFixture[str], monkeypatch: pytest.MonkeyPatch) -> None:
    commit(repo)
    commit(repo, "shop::pay")
    lines = repo / "lines.rs"
    lines.write_text("const READ: &[&str] = &[];")
    monkeypatch.setattr(new_for_home, "LINES", lines)
    assert new_for_home.main() == 0
    assert "The check could not run: lines.rs has no table ARRANGE" in capsys.readouterr().out
