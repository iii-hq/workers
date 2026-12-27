#!/usr/bin/env python3
"""Warn about a new function that nobody has sorted for the chat on iii's Home.

    new_for_home.py --base origin/main

Home's chat asks the person before it calls a function that `home/src/chat/
lines.rs` doesn't name, and they may answer "Always allow this here". What
deletes, spends, sends something out or runs what it is given belongs in
EACH_TIME there, which asks every time.

A pull request that adds such a function doesn't run Home's tests, so this says
it there, on the function's schema file. It is only a warning: the exit code is
0, and most functions need nothing.
"""
from __future__ import annotations

import argparse
from fnmatch import fnmatchcase
from itertools import groupby
import json
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
LINES = ROOT / "home/src/chat/lines.rs"
TABLES = ("ARRANGE", "READ", "ACT", "EACH_TIME", "DENIED")


def sorted_already() -> list[str]:
    """The ids and patterns in the five tables of lines.rs."""
    code = re.sub(r"//.*", "", LINES.read_text())
    found: list[str] = []
    for table in TABLES:
        listed = re.search(rf"^const {table}: [^=]+= &?\[(.*?)\];", code, re.M | re.S)
        if not listed:
            raise ValueError(f"{LINES.name} has no table {table}")
        found += re.findall(r'"([^"]+)"', listed.group(1))
    return found


def added(base: str) -> list[str]:
    """The schema files that the base doesn't have."""
    out = subprocess.run(
        ["git", "diff", "--name-only", "-z", "--no-renames", "--diff-filter=A", base, "HEAD",
         "--", ":(glob)*/tests/golden/schemas/*.json"],
        check=True, stdout=subprocess.PIPE, text=True, cwd=ROOT,
    ).stdout
    return [path for path in out.split("\0") if path]


def unsorted(paths: list[str], patterns: list[str]) -> dict[str, str]:
    """The functions of these files that no table names, by id. Not `x::on-…`:
    those announce something, or are a worker's own handlers, which
    `iii-permissions.yaml` keeps from every agent by name."""
    new = {}
    for path in paths:
        function = json.loads((ROOT / path).read_text()).get("function_id")
        if not function or function.rsplit("::", 1)[-1].startswith("on-"):
            continue
        if not any(fnmatchcase(function, pattern) for pattern in patterns):
            new[function] = path
    return new


def escaped(text: str) -> str:
    return text.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--base", required=True, help="the revision to compare HEAD with")
    base = parser.parse_args().base
    try:
        paths = added(base)
        new = unsorted(paths, sorted_already()) if paths else {}
    except Exception as error:  # noqa: BLE001 - a warning-only check never fails CI
        print(f"::warning title=New for the chat on Home::The check could not run: {(str(error) or repr(error)).splitlines()[0]}")
        return 0
    # One for each worker: GitHub shows only the first ten of a step.
    for _, of_worker in groupby(sorted(new.items(), key=lambda item: item[1]), key=lambda item: item[1].split("/")[0]):
        functions = list(of_worker)
        file = escaped(functions[0][1]).replace(":", "%3A").replace(",", "%2C")
        names = escaped(", ".join(function for function, _ in functions))
        print(
            f"::warning file={file},title=New for the chat on Home::{names}: the chat asks before it calls one of "
            'these, and the person may answer "Always allow this here". What deletes, spends, sends something out '
            "or runs what it is given belongs in EACH_TIME in home/src/chat/lines.rs, so that it asks every time. "
            "For anything else there is nothing to do."
        )
    print(f"{len(paths)} new schema files, {len(new)} functions to look at.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
