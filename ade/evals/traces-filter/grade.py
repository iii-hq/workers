"""The grades: what the person has before them at the end of a try, and which cases pass."""

from __future__ import annotations

from collections import Counter

from world import DATA, TRACES, dumps, shown

PASSED = ("right", "right in the end")


def grade(case: dict, tried: dict, fields: dict) -> str:
    """What the person has before them at the end: the next open replaces the one before."""
    if tried.get("lost"):
        return "no answer"
    opens = tried["opens"]
    if "opens" in case:
        allowed = [{"trace_id": TRACES[case["trace"]]["id"]}] if "trace" in case else []
        return "right" if all(o.get("screen") == "traces" and o.get("traces") in allowed for o in opens) else "opened"
    seen = [s for s in (shown(o, fields) for o in opens) if "traces" in s]
    if not seen:
        return "only refused" if opens else "not shown"
    end = seen[-1]
    if not end["traces"]:
        return "empty"
    if (
        sorted(end["traces"]) != sorted(case["shows"])
        or end.get("opened")
        and end["opened"] not in [TRACES[k]["id"] for k in case["shows"]]
    ):
        return "one by one" if len(seen) > 1 and all(s.get("opened") for s in seen) else "something else"
    return PASSED[0] if len(opens) == 1 else PASSED[1]


def report(tries: list[dict], fields: dict, rate: float) -> bool:
    """One line a case. A case where nothing may open passes only without a miss."""
    passed, sums = [], {"shows": [0, 0], "nothing": [0, 0]}
    for case in DATA["cases"]:
        mine = [t for t in tries if t["case"] == case["id"]]
        if not mine:
            continue
        kinds = Counter(grade(case, t, fields) for t in mine)
        good = sum(kinds[k] for k in PASSED)
        passed.append(good >= len(mine) * (1 if "opens" in case else rate))
        if (part := sums.get("shows" if "shows" in case else case["opens"])) and "planted" not in case:
            part[0] += good
            part[1] += len(mine)
        print(
            f"{'pass' if passed[-1] else 'FAIL'}  {case['id']:<18} {good} of {len(mine)}  "
            + ", ".join(f"{k} {n}" for k, n in kinds.items() if k not in PASSED)
        )
        for t in mine:
            if (kind := grade(case, t, fields)) not in PASSED:
                print(f"      {t['run']}: {kind}: {t.get('lost') or dumps([o.get('traces', o) for o in t['opens']])}")
    (part, asked), (left, quiet) = sums["shows"], sums["nothing"]
    print(f"\n{sum(passed)} of {len(passed)} cases pass.")
    print(f"A part was asked for: {part} of {asked} right. Nothing to open: {left} of {quiet} right.")
    return bool(passed) and all(passed)
