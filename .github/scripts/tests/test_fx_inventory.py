"""fx_inventory: what holds a Function back, and what counts as a step back."""

import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import fx_inventory as inventory


def function(id, grade="declared", effects=(), **more):
    return {"id": id, "description": "", "grade": grade, "laws": [], "effects": list(effects), **more}


def call(target, evidence="ran"):
    return {"kind": "call", "function": target, "evidence": evidence}


def worker(root, name, *functions, source=None, language="rust"):
    folder = root / name
    folder.mkdir(parents=True)
    (folder / "iii.worker.yaml").write_text(f"name: {name}\nlanguage: {language}\n")
    if functions:
        (folder / "interface.json").write_text(json.dumps({"worker": name, "functions": list(functions)}))
    for path, text in (source or {}).items():
        (folder / path).parent.mkdir(parents=True, exist_ok=True)
        (folder / path).write_text(text)


def entry(built, id):
    return next(item for item in built["functions"] if item["id"] == id)


def kinds(item, blocks):
    return [found["kind"] for found in item["obstacles"] if found["blocks"] == blocks]


def test_a_chain_has_the_grade_of_its_weakest_function_and_names_the_way(tmp_path):
    worker(
        tmp_path,
        "shop",
        function("shop::sell", "confirmed", [call("shop::log")]),
        function("shop::log", "confirmed", [call("stock::take")]),
    )
    worker(
        tmp_path,
        "stock",
        function(
            "stock::take",
            "declared",
            [{"kind": "write", "name": "stock:Stock", "evidence": "in code"}, call("shop::sell")],
        ),
    )
    built = inventory.build(tmp_path)
    sell = entry(built, "shop::sell")
    assert (sell["grade"], sell["chain_grade"]) == ("confirmed", "declared")
    assert sell["chain_set_by"] == ["shop::sell", "shop::log", "stock::take"]
    assert entry(built, "stock::take")["chain_set_by"] == []


def test_a_call_to_a_worker_without_an_interface_makes_the_chain_unknown(tmp_path):
    worker(
        tmp_path,
        "shop",
        function(
            "shop::ask",
            "declared",
            [
                call("harness::send"),
                {
                    "kind": "unknown",
                    "function": "harness::send",
                    "from": {"function": "harness::send", "grade": "unknown"},
                },
            ],
        ),
    )
    worker(
        tmp_path,
        "harness",
        source={
            "src/main.rs": 'iii.register_function(\n    "harness::send",\n    x);',
            "src/app.ts": "iii.registerFunction<In, Out>('harness::status', run)",
            "tests/a.rs": 'iii.register_function("test::only", x)',
        },
    )
    built = inventory.build(tmp_path)
    ask = entry(built, "shop::ask")
    assert ask["chain_grade"] == "unknown" and ask["chain_set_by"][-1] == "harness::send"
    assert kinds(ask, "confirmed") == ["unknown-dependency"]
    [harness] = built["workers_without_interface"]
    assert harness["functions_in_source"] == ["harness::send", "harness::status"]


@pytest.mark.parametrize(
    "effects, errors, blocks, expected",
    [
        (
            [{"kind": "unknown", "function": inventory.UNREADABLE_ID, "evidence": "in code"}],
            [],
            "confirmed",
            ["unreadable-target"],
        ),
        ([call("a::b", "in code")], [], "confirmed", ["unseen-effect"]),
        ([call("a::b", "seen")], [], "confirmed", ["unrun-line"]),
        ([], ["x::y: the check found no registration of it in the code"], "declared", ["unregistered-id"]),
        ([], ["x::y: src/a.rs:3 did not run"], "declared", ["unreadable"]),
        ([{"kind": "post", "name": "x:url", "evidence": "seen"}], [], "proven", ["needs-connection"]),
        (
            [{"kind": "unknown", "function": inventory.UNREADABLE_ID, "evidence": "in code"}],
            [],
            "proven",
            ["needs-unknown"],
        ),
        ([call("a::b", "seen")], [], "proven", ["no-proof"]),
    ],
)
def test_each_obstacle_has_its_kind_and_a_way_to_close_it(effects, errors, blocks, expected):
    item = {
        **function("x::y", "unknown" if errors else "declared"),
        "worker": "x",
        "language": "rust",
        "own": effects,
        "inherited": [],
        "errors": errors,
    }
    found = [each for each in inventory.obstacles(item, ["x::y"]) if each["blocks"] == blocks]
    assert [each["kind"] for each in found] == expected
    assert all(each["closes"] and each["who"] for each in found)


def prove(root, name, **handlers):
    """`proofs/` of a Worker with one theorem for each handler."""
    folder = root / name / "proofs"
    folder.mkdir()
    (folder / "Entry.lean").write_text(
        "".join(
            f'noncomputable def {handler} : Iii.Handler where\n  id := name! "{id}"\n\n'
            for handler, id in handlers.items()
        )
    )
    (folder / "iii.json").write_text(
        json.dumps({"library": "Rust", "theorems": [f"Shop.{handler}_proven" for handler in handlers]})
    )


def test_a_chain_is_proven_when_each_function_of_it_has_a_proof(tmp_path):
    write = {"kind": "write", "name": "shop:Row", "evidence": "ran"}
    worker(
        tmp_path,
        "shop",
        function("shop::sell-one", effects=[write, call("shop::log"), call("engine::log::info")]),
        function("shop::log"),
        function("shop::many", effects=[call("shop::sell-one")]),
    )
    prove(tmp_path, "shop", sell_one="shop::sell-one")
    built = inventory.build(tmp_path)
    sell, log, many = (entry(built, f"shop::{name}") for name in ("sell-one", "log", "many"))
    assert [item["proof"] for item in (sell, log, many)] == ["itself", "none", "none"]
    # What the engine hosts is on no chain.
    assert [item["what"] for item in sell["obstacles"] if item["blocks"] == "proven"] == ["shop::log"]
    assert (sell["provable"], log["provable"]) == (False, True)
    assert inventory.first_to_prove(built["functions"]) == [("shop::log", {"shop::sell-one", "shop::many"})]

    (tmp_path / "shop" / "proofs" / "iii.json").unlink()
    without = inventory.build(tmp_path)
    assert "shop::sell-one has no proof now" in inventory.worse(built, without)
    prove_all = {"sell_one": "shop::sell-one", "log": "shop::log"}
    (tmp_path / "shop" / "proofs" / "Entry.lean").unlink()
    (tmp_path / "shop" / "proofs").rmdir()
    prove(tmp_path, "shop", **prove_all)
    assert entry(inventory.build(tmp_path), "shop::sell-one")["proof"] == "chain"


def test_a_theorem_of_no_handler_is_an_error(tmp_path):
    worker(tmp_path, "shop", function("shop::sell"))
    prove(tmp_path, "shop", sell="shop::sell")
    (tmp_path / "shop" / "proofs" / "Entry.lean").write_text("")
    with pytest.raises(KeyError):
        inventory.build(tmp_path)


def test_a_theorem_about_the_store_is_no_proof_of_the_function(tmp_path):
    worker(tmp_path, "shop", function("shop::sell"), function("shop::log"))
    prove(tmp_path, "shop", sell="shop::sell", log="shop::log")
    manifest = tmp_path / "shop" / "proofs" / "iii.json"
    theorems = ["Shop.sell_proven", "Shop.sell_stands", "Shop.log_stands"]
    manifest.write_text(json.dumps({"library": "Claims", "theorems": theorems}))
    assert inventory.proved(tmp_path) == {"shop::sell"}


def test_only_rust_can_have_a_proof_now(tmp_path):
    worker(tmp_path, "shop", function("shop::sell"), language="typescript")
    sell = entry(inventory.build(tmp_path), "shop::sell")
    assert not sell["provable"] and kinds(sell, "proven") == ["needs-language"]


def test_a_step_back_is_named_with_its_cause(tmp_path):
    worker(
        tmp_path / "before",
        "shop",
        function("shop::a", "confirmed", [call("shop::b")]),
        function("shop::b", "confirmed"),
    )
    worker(
        tmp_path / "after",
        "shop",
        function("shop::a", "confirmed", [call("shop::b")]),
        function("shop::b", "declared"),
        function("shop::new", "unknown", errors=["shop::new: src/a.rs:3 did not run"]),
    )
    worker(tmp_path / "after", "late", source={"src/a.py": "iii.register_function('late::run', f)"})
    before, after = inventory.build(tmp_path / "before"), inventory.build(tmp_path / "after")
    assert inventory.worse(before, before) == []
    found = inventory.worse(before, after)
    assert any(
        text.startswith("shop::a: its chain went from confirmed to declared (shop::a → shop::b)") for text in found
    )
    assert any(text.startswith("shop::b: its grade went from confirmed to declared") for text in found)
    assert any("shop::new is new and unknown" in text for text in found)
    assert "late has no interface.json" in found
    # A Function that got better, or that is gone, is no step back.
    assert inventory.worse(after, before) == []


def test_the_files_in_git_are_current():
    root = Path(__file__).resolve().parents[3]
    built = inventory.build(root)
    assert json.loads((root / "fx-inventory.json").read_text()) == built
    assert (root / "FX-INVENTORY.md").read_text() == inventory.render(built)
