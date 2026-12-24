#!/usr/bin/env python3
"""The iii fx inventory: every Function of every Worker, its grade, and what keeps it there.

    fx_inventory.py                  writes fx-inventory.json and FX-INVENTORY.md
    fx_inventory.py --check          fails when they are stale
    fx_inventory.py --check --against before.json
                                     and when a Function got worse than in that inventory

The facts come from the files of git: each interface.json, and for a Worker without one the
Function ids that its source registers. So this is the file grade. `enforced` and `proven`
are earned only by a run, and the engine shows them (`engine::functions::info`).

For each Function: its grade, the grade of its whole chain with the Function that sets it, the
next grade with every obstacle to it, and what would close each one.

A Function has a proof when `proofs/iii.json` of its Worker names a theorem of its handler. That
the theorem holds is for `fx::prove` and the engine to say, and not for this script.
"""

import argparse
import collections
import json
import re
import sys
from pathlib import Path

GRADES = ["unknown", "self-declared", "declared", "confirmed", "enforced", "proven"]
ACCESS = {"read", "write", "delete"}
CONNECTS = {"connect", "get", "post", "put", "patch", "head", "options"}
UNREADABLE_ID = "an id not known"
SOURCES = {".rs", ".ts", ".tsx", ".mts", ".js", ".mjs", ".py", ".go"}
SKIPPED = {"node_modules", "target", "dist", "tests", "test", "fixtures", "examples", "e2e", "skills", "docs"}
# Functions that the engine hosts: they are on no chain.
HOSTED = ("engine::", "configuration::")
# In Lean: `def compare_and_set : Iii.Handler where`, and `id := name! "state::compare-and-set"`.
HANDLER = re.compile(r'def (\w+) : Iii\.Handler where\s+id := name! "([^"]+)"')
LANGUAGE = re.compile(r"^language:\s*(\w+)", re.M)
ID = r"[A-Za-z0-9_-]+(?:::[A-Za-z0-9_-]+)+"
REGISTRATION = re.compile(
    rf"""(?:register_?[fF]unction(?:_with)?|RegisterFunction)\s*(?:<[^>]*>)?\(\s*["'`]({ID})["'`]"""
)

# What closes an obstacle, and who can do it.
CLOSES = {
    "unreadable": (
        "the check cannot read the Function: add a case that runs the line, or type the effect where the line has it",
        "worker",
    ),
    "unregistered-id": ("make the id readable where the Function is registered", "worker"),
    "unreadable-target": (
        "name the target where it is called, or use a FunctionRef: the scan then reads the id",
        "worker",
    ),
    "unknown-dependency": ("give the dependency an interface.json, and check this Worker again", "dependency"),
    "unseen-effect": (
        "its line did not run, or its configuration key has no place in the check: add a case that runs it, or give the key a value in cases.json",
        "worker",
    ),
    "unrun-line": ("run fx::check: its not_seen names each line; add a case for it", "worker"),
    "no-interface": ("run fx::check on the Worker and keep its interface.json", "worker"),
    "no-seal": ("run it with fx.sealed: true from a trusted package", "operator"),
    "no-proof": (
        "write its decision apart from its work, and prove it: state/src/decide.rs and state/proofs are an example",
        "worker",
    ),
    "needs-connection": (
        "the library of the proofs has no word for a connection: add one to proofs/lean of iii",
        "iii",
    ),
    "needs-unknown": ("a proof needs a name for each target", "worker"),
    "needs-language": ("fx::prove reads only Rust now", "iii"),
    "unproven-dependency": ("a chain is proven when each Function of it is: prove this one too", "dependency"),
}


def load(root):
    """Every Function with an interface.json: {id: entry}."""
    functions = {}
    for path in sorted(root.glob("*/interface.json")):
        for function in json.loads(path.read_text())["functions"]:
            entry = dict(function, worker=path.parent.name, own=[], inherited=[])
            for effect in function["effects"]:
                entry["inherited" if "from" in effect else "own"].append(effect)
            functions[function["id"]] = entry
    return functions


def proved(root):
    """The Functions whose proof is in git. A theorem without a handler is a mistake, not a gap."""
    ids = set()
    for manifest in sorted(root.glob("*/proofs/iii.json")):
        lean = "\n".join(path.read_text() for path in sorted(manifest.parent.glob("*.lean")))
        handlers = dict(HANDLER.findall(lean))
        for theorem in json.loads(manifest.read_text())["theorems"]:
            name = theorem.rsplit(".", 1)[-1]
            function = handlers[name.removesuffix("_proven").removesuffix("_stands")]
            # `_stands` is about the store under the handler, and is no proof of the Function.
            if not name.endswith("_stands"):
                ids.add(function)
    return ids


def language(folder):
    manifest = folder / "iii.worker.yaml"
    found = LANGUAGE.search(manifest.read_text()) if manifest.exists() else None
    return found[1] if found else "unknown"


def registered(folder):
    """The Function ids that the source of a Worker names in a registration."""
    ids = set()
    for path in sorted(folder.rglob("*")):
        if path.suffix not in SOURCES or SKIPPED & set(path.relative_to(folder).parts[:-1]):
            continue
        ids.update(REGISTRATION.findall(path.read_text(errors="replace")))
    return sorted(ids)


def calls(entry):
    return [effect["function"] for effect in entry["own"] if effect["kind"] == "call"]


def chain(functions, start):
    """The Functions that `start` reaches, each with the call that reached it, nearest first."""
    came_from, queue = {start: None}, collections.deque([start])
    while queue:
        caller = queue.popleft()
        for target in calls(functions[caller]) if caller in functions else []:
            if target not in came_from:
                came_from[target] = caller
                queue.append(target)
    return came_from


def path_to(came_from, target):
    path = [target]
    while came_from[path[-1]]:
        path.append(came_from[path[-1]])
    return path[::-1]


def effect_text(effect):
    return f"{effect['kind']} {effect.get('name') or effect.get('function') or ''}".strip()


def obstacles(entry, unproven=()):
    """What keeps a Function from the next file grade, then from the live grades. `unproven`: the
    Functions that it reaches, itself too, that have no proof."""
    found = []

    def add(blocks, kind, what):
        closes, who = CLOSES[kind]
        found.append({"blocks": blocks, "kind": kind, "what": what, "closes": closes, "who": who})

    grade = entry["grade"]
    for error in entry.get("errors", []):
        kind = "unregistered-id" if "found no registration" in error else "unreadable"
        add("declared", kind, error.split(": ", 1)[-1])
    if grade != "confirmed":
        for effect in entry["own"] + entry["inherited"]:
            if effect["kind"] == "unknown" and effect["function"] == UNREADABLE_ID:
                add("confirmed", "unreadable-target", "it calls a target whose id the check could not read")
            elif effect["kind"] == "unknown":
                add("confirmed", "unknown-dependency", effect["function"])
        unseen = sorted(
            {
                effect_text(effect)
                for effect in entry["own"]
                if effect.get("evidence") == "in code" and effect["kind"] != "unknown"
            }
        )
        for text in unseen:
            add("confirmed", "unseen-effect", text)
        if grade == "declared" and not any(item["blocks"] == "confirmed" for item in found):
            add(
                "confirmed",
                "unrun-line",
                "nothing in interface.json says why: a line that no case ran, or a case that failed",
            )
    add("enforced", "no-seal", "a file cannot say that a run is sealed")
    if entry["id"] in unproven:
        gaps = needs(entry)
        for kind, what in gaps:
            add("proven", kind, what)
        if not gaps:
            add("proven", "no-proof", "it has no proof, and each of its effects has a word in the library")
    for target in unproven:
        if target != entry["id"]:
            add("proven", "unproven-dependency", target)
    # The same thing once, however many places have it.
    return list({(item["blocks"], item["kind"], item["what"]): item for item in found}.values())


def needs(entry):
    """What a proof of this Function would need that is not there: (kind, what)."""
    found = []
    if entry["language"] != "rust":
        found.append(("needs-language", f"it is written in {entry['language']}"))
    connects = sorted({effect_text(effect) for effect in entry["own"] if effect["kind"] in CONNECTS})
    if connects:
        found.append(("needs-connection", ", ".join(connects)))
    if any(effect["kind"] == "unknown" for effect in entry["own"]):
        found.append(("needs-unknown", "a target that it calls has no name"))
    return found


def build(root):
    functions, proofs = load(root), proved(root)
    for id, entry in functions.items():
        entry.update(id=id, language=language(root / entry["worker"]))
    entries = []
    for id, entry in sorted(functions.items()):
        came_from = chain(functions, id)
        order = list(came_from)
        grade_of = lambda target: functions[target]["grade"] if target in functions else "unknown"
        lowest = min(order, key=lambda target: (GRADES.index(grade_of(target)), order.index(target)))
        unproven = [
            target
            for target in order
            if target not in proofs and (target in functions or not target.startswith(HOSTED))
        ]
        entries.append(
            {
                "id": id,
                "worker": entry["worker"],
                "private": bool(entry.get("private")),
                "grade": entry["grade"],
                "chain_grade": grade_of(lowest),
                "chain_set_by": path_to(came_from, lowest) if lowest != id else [],
                "effects": sorted({effect_text(effect) for effect in entry["own"] if effect["kind"] != "call"}),
                "calls": sorted(set(calls(entry))),
                "stated_laws": entry.get("laws") or [],
                "obstacles": obstacles(entry, unproven),
                "proof": "chain" if not unproven else "itself" if id in proofs else "none",
                "provable": id not in proofs and entry["grade"] != "unknown" and not needs(entry),
            }
        )
    without = []
    for manifest in sorted(root.glob("*/iii.worker.yaml")):
        folder = manifest.parent
        if (folder / "interface.json").exists():
            continue
        ids = registered(folder)
        without.append(
            {
                "worker": folder.name,
                "grade": "unknown",
                "functions_in_source": ids,
                "obstacle": CLOSES["no-interface"][0],
            }
        )
    return {"functions": entries, "workers_without_interface": without}


def levers(entries):
    """What one fix would touch: (kind, thing) and the Functions that it holds below `confirmed`."""
    held = collections.defaultdict(set)
    for entry in entries:
        for item in entry["obstacles"]:
            if item["blocks"] == "confirmed" and item["kind"] in ("unknown-dependency", "unseen-effect"):
                held[(item["kind"], item["what"])].add(entry["id"])
    return sorted(held.items(), key=lambda item: (-len(item[1]), item[0]))


def first_to_prove(entries):
    """The Functions to prove first: the ones on the most chains of others, that nothing stops."""
    provable = {entry["id"] for entry in entries if entry["provable"]}
    held = collections.defaultdict(set)
    for entry in entries:
        for item in entry["obstacles"]:
            if item["kind"] == "unproven-dependency" and item["what"] in provable:
                held[item["what"]].add(entry["id"])
    return sorted(held.items(), key=lambda item: (-len(item[1]), item[0]))


def table(rows):
    head, *body = rows
    return "\n".join(
        [
            "| " + " | ".join(map(str, head)) + " |",
            "|" + "---|" * len(head),
            *("| " + " | ".join(map(str, row)) + " |" for row in body),
        ]
    )


def share(part, whole):
    return f"{part} ({100 * part // whole if whole else 0}%)"


def render(inventory):
    entries, without = inventory["functions"], inventory["workers_without_interface"]
    count = lambda items, key, grade: sum(item[key] == grade for item in items)
    effectful = [entry for entry in entries if entry["effects"] or entry["calls"]]
    shown = [
        grade for grade in GRADES if any(entry["grade"] == grade or entry["chain_grade"] == grade for entry in entries)
    ]
    having = lambda kind: sum(any(item["kind"] == kind for item in entry["obstacles"]) for entry in entries)
    lines = [
        "# iii fx inventory",
        "",
        "Written by `.github/scripts/fx_inventory.py`. Do not edit it: change a Worker, run its check, and run the script.",
        "",
        "These are the grades of the files in git. `enforced` and `proven` are earned only by a live run, so no file has them.",
        "",
        "## Where the catalog stands",
        "",
        table(
            [
                ["Of", "Total", *shown],
                ["Functions", len(entries), *(count(entries, "grade", grade) for grade in shown)],
                [
                    "Functions with an effect or a call",
                    len(effectful),
                    *(count(effectful, "grade", grade) for grade in shown),
                ],
                ["Whole chains", len(entries), *(count(entries, "chain_grade", grade) for grade in shown)],
            ]
        ),
        "",
        f"{len(without)} more Workers have no `interface.json`. Every Function of theirs is `unknown`; the source of {sum(bool(item['functions_in_source']) for item in without)} of them names {sum(len(item['functions_in_source']) for item in without)} Functions where it registers them.",
        "",
        "## What one fix would touch",
        "",
        "Each row is one dependency that nobody could read, or one effect that no case ran, and how many Functions it holds below `confirmed`. A Function can be in several rows, so a fix need not raise all of them.",
        "",
        table(
            [
                ["Holds back", "What", "Functions", "Close it"],
                *(
                    [
                        len(ids),
                        f"`{what}`",
                        ", ".join(sorted({entry["worker"] for entry in entries if entry["id"] in ids})),
                        CLOSES[kind][0],
                    ]
                    for (kind, what), ids in levers(entries)[:20]
                ),
            ]
        ),
        "",
        "## The way to `proven`",
        "",
        table(
            [
                ["Functions", "", ""],
                [
                    share(sum(entry["proof"] != "none" for entry in entries), len(entries)),
                    "have a proof",
                    "The engine gives them `proven` in a sealed run of the binary that `fx::prove` built.",
                ],
                [
                    share(sum(entry["proof"] == "chain" for entry in entries), len(entries)),
                    "have a proof for the whole chain",
                    "Only these can answer a caller that wants `proven`.",
                ],
                [
                    share(sum(entry["provable"] for entry in entries), len(entries)),
                    "can have one now",
                    CLOSES["no-proof"][0] + ".",
                ],
                [
                    share(having("needs-connection"), len(entries)),
                    "open a connection",
                    CLOSES["needs-connection"][0] + ".",
                ],
                [
                    share(having("needs-unknown"), len(entries)),
                    "call a target without a name",
                    CLOSES["needs-unknown"][0] + ".",
                ],
                [
                    share(count(entries, "grade", "unknown"), len(entries)),
                    "could not be read",
                    CLOSES["unreadable"][0] + ".",
                ],
            ]
        ),
        "",
        "`can have one now` says that each effect has a word in the library of the proofs. It does not say that a law holds, or how much work it is.",
        "",
        "### Prove these first",
        "",
        "Each one is on the chain of many others, which can not be `proven` before it is.",
        "",
        table(
            [
                ["Function", "Chains that it holds back"],
                *([f"`{id}`", len(ids)] for id, ids in first_to_prove(entries)[:15]),
            ]
        ),
        "",
        "## By Worker",
    ]
    for worker in sorted({entry["worker"] for entry in entries}):
        mine = [entry for entry in entries if entry["worker"] == worker]
        lines += [
            "",
            f"### {worker}",
            "",
            f"{len(mine)} Functions, {sum(entry['proof'] != 'none' for entry in mine)} with a proof, and {sum(entry['provable'] for entry in mine)} more that can have one now.",
            "",
        ]
        rows = [["Function", "Grade", "Chain", "Set by", "Proof", "Next grade needs"]]
        for entry in mine:
            next_ = [item for item in entry["obstacles"] if item["blocks"] in ("declared", "confirmed")] or entry[
                "obstacles"
            ][:1]
            text = "; ".join(f"{item['kind']}: {item['what']}" for item in next_[:3]) + (
                f"; and {len(next_) - 3} more" if len(next_) > 3 else ""
            )
            rows.append(
                [
                    f"`{entry['id']}`",
                    entry["grade"],
                    entry["chain_grade"],
                    " → ".join(f"`{id}`" for id in entry["chain_set_by"][1:]),
                    {
                        "chain": "yes, and its chain",
                        "itself": "yes",
                        "none": "can have one" if entry["provable"] else "",
                    }[entry["proof"]],
                    text.replace("|", "\\|").replace("\n", " "),
                ]
            )
        lines += [table(rows)]
    lines += [
        "",
        "## Workers without an interface",
        "",
        table(
            [
                ["Worker", "Functions that its source names"],
                *(
                    [
                        item["worker"],
                        ", ".join(f"`{id}`" for id in item["functions_in_source"]) or "none that the script can read",
                    ]
                    for item in without
                ),
            ]
        ),
        "",
    ]
    return "\n".join(lines)


def worse(before, after):
    """Every way in which `after` is a step back from `before`."""
    old = {entry["id"]: entry for entry in before["functions"]}
    new = {entry["id"]: entry for entry in after["functions"]}
    rank = lambda entry, key: GRADES.index(entry[key])
    found = []
    for id, entry in new.items():
        if id not in old:
            if entry["grade"] == "unknown":
                found.append(f"{id} is new and unknown: {entry['obstacles'][0]['what']}")
            continue
        for key, name in (("grade", "grade"), ("chain_grade", "chain")):
            if rank(entry, key) < rank(old[id], key):
                cause = (
                    " → ".join(entry["chain_set_by"])
                    if key == "chain_grade" and entry["chain_set_by"]
                    else entry["obstacles"][0]["what"]
                )
                found.append(f"{id}: its {name} went from {old[id][key]} to {entry[key]} ({cause})")
    found += [
        f"{id} has no proof now"
        for id, entry in new.items()
        if old.get(id, {}).get("proof", "none") != "none" and entry["proof"] == "none"
    ]
    known = {item["worker"] for item in before["workers_without_interface"]}
    found += [
        f"{item['worker']} has no interface.json"
        for item in after["workers_without_interface"]
        if item["worker"] not in known
    ]
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--against", type=Path, help="an earlier fx-inventory.json, such as the one of the base branch")
    args = parser.parse_args()
    data, page = args.root / "fx-inventory.json", args.root / "FX-INVENTORY.md"
    inventory = build(args.root)
    files = {data: json.dumps(inventory, indent=1, ensure_ascii=False) + "\n", page: render(inventory)}
    if not args.check:
        for path, text in files.items():
            path.write_text(text)
        print(
            f"{len(inventory['functions'])} Functions, {len(inventory['workers_without_interface'])} Workers without an interface"
        )
        return 0
    problems = worse(json.loads(args.against.read_text()), inventory) if args.against else []
    problems += [
        f"{path.name} is stale: run .github/scripts/fx_inventory.py"
        for path, text in files.items()
        if not path.exists() or path.read_text() != text
    ]
    for problem in problems:
        print(f"::error::{problem}")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
