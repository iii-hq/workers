#!/usr/bin/env python3
"""Warn about the unused files and exports a pull request adds, never about old ones.

    unused_code.py --base HEAD^1

knip looks through the pnpm workspace twice, at HEAD and at the base, and what
it finds only at HEAD is new. So a file or an export that lost its last use
counts too, not only one that was written without any, and there is no list of
today's findings to keep up to date.

Both runs use HEAD's knip.jsonc. A finding that only moved to another file, or
that knip could not see before because its whole file was unused, isn't new.

It switches the working tree to the base and back, and refuses when there are
changes to lose or an ignored file is in the way. The workspace's dependencies must be installed; HEAD's serve
both runs. Findings are warnings and the exit code is always 0, as for unused
dependencies (unused_deps.py).
"""
from __future__ import annotations

import argparse
from collections import Counter
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from typing import NamedTuple

from unused_deps import KNIP_VERSION

KNIP = (
    "npx", "--yes", f"knip@{KNIP_VERSION}",
    "--include", "files,exports,types",
    "--no-config-hints", "--no-progress", "--no-exit-code",
    "--reporter", "json",
)
WORDS = {
    "files": "Nothing uses this file",
    "exports": "Nothing outside this file uses the export {name}",
    "types": "Nothing outside this file uses the exported type {name}",
}


class Finding(NamedTuple):
    kind: str
    path: str
    name: str


def git(*args: str) -> str:
    return subprocess.run(["git", *args], check=True, stdout=subprocess.PIPE, text=True).stdout


def look(config: list[str]) -> dict[Finding, int | None]:
    """What knip finds in the tree as it is, and the line of each."""
    done = subprocess.run([*KNIP, *config], stdout=subprocess.PIPE, text=True, check=False)
    try:
        # A tool's config that knip can't load is an exit code beside a full
        # answer: at the base, one of its packages may be gone.
        issues = json.loads(done.stdout)["issues"]
    except ValueError:
        raise RuntimeError(f"knip ended with {done.returncode} and no answer") from None
    found: dict[Finding, int | None] = {}
    for issue in issues:
        # An @import from another stylesheet is no use to knip.
        if issue["file"].endswith(".css"):
            continue
        for kind in WORDS:
            for item in issue.get(kind, []):
                name = "" if kind == "files" else item["name"]
                found[Finding(kind, issue["file"], name)] = item.get("line")
    return found


def look_at(revision: str, config: list[str]) -> dict[Finding, int | None]:
    """The same for another revision; the tree is as it was afterwards."""
    here = git("rev-parse", "--abbrev-ref", "HEAD").strip()
    back = ["--detach", git("rev-parse", "HEAD").strip()] if here == "HEAD" else [here]
    # An ignored file that the other revision tracks is somebody's own: git
    # refuses to switch over it, and there is no base to compare with.
    switch = ("switch", "--quiet", "--no-overwrite-ignore")
    git(*switch, "--detach", revision)
    try:
        return look(config)
    finally:
        git(*switch, *back)


def moved(base: str, head: str) -> dict[str, str]:
    """Where a file that was moved since the base is now."""
    fields = git("diff", "--name-status", "-z", "-M", "--diff-filter=R", base, head).split("\0")
    return {fields[at + 1]: fields[at + 2] for at in range(0, len(fields) - 2, 3)}


def added(
    now: dict[Finding, int | None], before: dict[Finding, int | None], paths: dict[str, str]
) -> dict[Finding, int | None]:
    """The findings of `now` that `before` didn't have."""
    old = {Finding(kind, paths.get(path, path), name) for kind, path, name in before}
    # One that is gone from its file went to another one, or became a type.
    gone = Counter(finding.name for finding in old if finding.name and finding not in now)
    new = {}
    for finding, line in now.items():
        if finding in old or Finding("files", finding.path, "") in old:
            continue
        if gone[finding.name] > 0:
            gone[finding.name] -= 1
            continue
        new[finding] = line
    return new


def annotation(finding: Finding, line: int | None) -> str:
    def escaped(text: str) -> str:
        return text.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")

    file = escaped(finding.path).replace(":", "%3A").replace(",", "%2C")
    place = f"file={file}" + (f",line={line}" if line else "")
    words = WORDS[finding.kind].format(name=finding.name)
    return f"::warning {place},title=Unused code::{escaped(words)}. It is new in this pull request."


def check(base: str) -> None:
    if git("status", "--porcelain", "--untracked-files=no").strip():
        print("::warning title=Unused code::There are uncommitted changes, so the base could not be looked at.")
        return
    with tempfile.TemporaryDirectory() as folder:
        config: list[str] = []
        if Path("knip.jsonc").exists():
            config = ["--config", shutil.copy("knip.jsonc", folder)]
        # Pinned: the branch may move on while this runs.
        head = git("rev-parse", "HEAD").strip()
        base = git("rev-parse", base).strip()
        now = look(config)
        before = look_at(base, config) if now else {}
    new = added(now, before, moved(base, head) if now else {})
    for finding, line in sorted(new.items(), key=lambda item: (item[0].path, item[1] or 0, item[0].name)):
        print(annotation(finding, line))
    print(f"{len(new)} new, {len(now) - len(new)} from before (knip {KNIP_VERSION}).")
    if new:
        print("Remove what nothing uses, or drop the `export`. An entry point knip can't see goes in knip.jsonc.")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--base", required=True, help="the revision to compare HEAD with")
    try:
        check(parser.parse_args().base)
    except Exception as error:  # noqa: BLE001 - a warning-only check never fails CI
        print(f"::warning title=Unused code::The check could not run: {(str(error) or repr(error)).splitlines()[0]}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
