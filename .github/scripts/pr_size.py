#!/usr/bin/env python3
"""Label every open pull request with its size, size:XS to size:XXL.

    pr_size.py --repo OWNER/NAME [--most 100] [--dry-run]

The size is the number of added and deleted lines. Test files don't count unless
a pull request has nothing else, and lock files never do, so a well tested change
doesn't look like a big one. Rust tests inside a source file do count: telling
them apart would take the change itself, not only its numbers.

It asks GitHub for the numbers through `gh` and never fetches a pull request's
code. So it can run with a token that may write labels, also for pull requests
from forks. One run changes the labels of at most `--most` pull requests: GitHub
limits how much one token may write in an hour, and the next run goes on. A pull
request whose labels can't be changed doesn't keep the others from theirs; the run
fails at the end.
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import time
from typing import Any, NamedTuple


class Size(NamedTuple):
    name: str
    below: float
    color: str
    lines: str


SIZES = (
    Size("size:XS", 10, "0e8a16", "0-9"),
    Size("size:S", 30, "5ebd3e", "10-29"),
    Size("size:M", 100, "fbca04", "30-99"),
    Size("size:L", 500, "fe7d37", "100-499"),
    Size("size:XL", 1000, "d93f0b", "500-999"),
    Size("size:XXL", float("inf"), "b60205", "1,000 or more"),
)
NAMES = {size.name for size in SIZES}

TEST = re.compile(
    r"(^|/)(__tests__|tests?|e2e|testdata|golden)/"
    r"|[._-](test|tests|spec)\.\w+$"
    r"|(^|/)(tests\.rs|conftest\.py|test_[^/]*\.py)$"
)
LOCK = re.compile(r"(^|/)(Cargo\.lock|pnpm-lock\.yaml|package-lock\.json|uv\.lock|go\.sum)$")

# A page of 25 with their first 100 files each stays well below GitHub's limits.
OPEN = """
query($owner: String!, $name: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: 25, after: $after, orderBy: {field: CREATED_AT, direction: DESC}) {
      pageInfo { hasNextPage endCursor }
      nodes {
        number
        labels(first: 100) { nodes { name } }
        files(first: 100) { pageInfo { hasNextPage } nodes { path additions deletions } }
      }
    }
  }
}
"""


class Refused(Exception):
    """GitHub's words about a call it did not take."""


def gh(*args: str) -> Any:
    """What `gh api` answers."""
    done = subprocess.run(["gh", "api", *args], capture_output=True, text=True, check=False)
    if done.returncode:
        raise Refused(done.stderr.strip() or f"gh ended with {done.returncode}")
    return json.loads(done.stdout) if done.stdout.strip() else None


def write(pause: float, *args: str) -> None:
    """One change. GitHub asks for a second between two."""
    gh(*args)
    time.sleep(pause)


def counted(files: list[dict[str, Any]]) -> tuple[int, int]:
    """The changed lines of code and of tests."""
    code = tests = 0
    for file in files:
        path = file.get("path") or file["filename"]
        changed = file["additions"] + file["deletions"]
        if LOCK.search(path):
            continue
        if TEST.search(path):
            tests += changed
        else:
            code += changed
    return code, tests


def size_of(files: list[dict[str, Any]]) -> tuple[Size, int]:
    """The label for these files, and the lines it stands for."""
    code, tests = counted(files)
    lines = code or tests
    return next(size for size in SIZES if lines < size.below), lines


def open_pull_requests(repo: str) -> list[dict[str, Any]]:
    owner, name = repo.split("/")
    found: list[dict[str, Any]] = []
    after: list[str] = []
    while True:
        answer = gh("graphql", "-f", f"query={OPEN}", "-f", f"owner={owner}", "-f", f"name={name}", *after)
        page = answer["data"]["repository"]["pullRequests"]
        found += page["nodes"]
        if not page["pageInfo"]["hasNextPage"]:
            return found
        after = ["-f", f"after={page['pageInfo']['endCursor']}"]


def files_of(repo: str, pull: dict[str, Any]) -> list[dict[str, Any]]:
    """All its files, or the first 100 when they make it the largest size already."""
    first = pull["files"]["nodes"]
    if not pull["files"]["pageInfo"]["hasNextPage"] or counted(first)[0] >= SIZES[-2].below:
        return first
    pages = gh(f"repos/{repo}/pulls/{pull['number']}/files?per_page=100", "--paginate", "--slurp")
    return [file for page in pages for file in page]


def make_labels(repo: str, pause: float) -> None:
    pages = gh(f"repos/{repo}/labels?per_page=100", "--paginate", "--slurp")
    there = {label["name"] for page in pages for label in page}
    for size in SIZES:
        if size.name not in there:
            write(
                pause,
                f"repos/{repo}/labels",
                "-f", f"name={size.name}",
                "-f", f"color={size.color}",
                "-f", f"description={size.lines} changed lines, without test and lock files",
            )


def relabel(repo: str, number: int, name: str, has: set[str], pause: float) -> None:
    labels = f"repos/{repo}/issues/{number}/labels"
    if name not in has:
        write(pause, labels, "-f", f"labels[]={name}")
    for old in sorted(has - {name}):
        write(pause, "--method", "DELETE", f"{labels}/{old}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--repo", required=True, help="OWNER/NAME")
    parser.add_argument("--most", type=int, default=100, help="pull requests to change in one run (default: 100)")
    parser.add_argument("--pause", type=float, default=1, help="seconds after each change (default: 1)")
    parser.add_argument("--dry-run", action="store_true", help="say what would change, and change nothing")
    args = parser.parse_args()

    pulls = open_pull_requests(args.repo)
    wrong = []
    for pull in pulls:
        size, lines = size_of(files_of(args.repo, pull))
        has = {label["name"] for label in pull["labels"]["nodes"]} & NAMES
        if has != {size.name}:
            wrong.append((pull["number"], size.name, lines, has))
    if wrong and not args.dry_run:
        make_labels(args.repo, args.pause)
    refused = 0
    for number, name, lines, has in wrong[: args.most]:
        print(f"#{number}: {lines} lines, {name}" + (f" instead of {', '.join(sorted(has))}" if has else ""))
        if args.dry_run:
            continue
        try:
            relabel(args.repo, number, name, has, args.pause)
        except Refused as error:
            if "rate limit" in str(error).lower():
                raise
            refused += 1
            print(f"#{number}: {error}", file=sys.stderr)
    changed = min(len(wrong), args.most) - refused
    later = len(wrong) - args.most
    print(
        f"{len(pulls)} open, {changed} changed"
        + (f", {refused} refused" if refused else "")
        + (f", {later} left for the next run" if later > 0 else "")
    )
    return 1 if refused else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Refused as error:
        sys.exit(f"GitHub refused: {error}")
