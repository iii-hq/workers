#!/usr/bin/env python3
"""Keep source files at 500 lines or fewer.

    file_size.py --base HEAD^1 [--head HEAD]

Only what changed since the base revision is looked at, so there is no list
of today's long files to keep up to date:

- a new file, or one that was short enough, may not go over the limit;
- a file that is over it already may shrink or stay, not grow.

Tests don't count: files that are tests by name or folder and Rust's
`#[cfg(test)] mod … { … }` blocks are left out, so a fix is never kept from its
test. A Rust test module in a file of its own that is named otherwise can't be
told from source; it needs an exception. Vendored and generated files don't
count either.

A file that must be longer gets a line in `file_size_exceptions.txt`: its path,
the lines it may have, and the reason.
"""
from __future__ import annotations

import argparse
import os
import pathlib
import re
import subprocess
import sys
from typing import NamedTuple

LIMIT = 500
EXCEPTIONS = ".github/scripts/file_size_exceptions.txt"

SOURCE = re.compile(r"\.(rs|go|py|[cm]?[jt]s|[jt]sx|css|sh|swift|kt)$")
LEFT_OUT = re.compile(
    r"(^|/)(vendor|node_modules|dist|tests?|testdata|__tests__|e2e|benches|(__)?fixtures(__)?|golden)/"
    r"|[._-](test|tests|spec|stories|bench)\.\w+$"
    r"|(^|/)(tests?\.rs|conftest\.py|test_[^/]*\.py)$"
    r"|[._-](gen|generated)\.\w+$"
)
GENERATED = re.compile(r"@generated|Code generated .* DO NOT EDIT")
# What a comment or a string holds is no code: a `}` there ends no module. All of
# them in one pattern, so that a quote in a comment or a char opens no string.
NO_CODE = re.compile(
    r"//[^\n]*"
    r"|/\*(?:/\*(?:(?!\*/).)*\*/|(?!/\*|\*/).)*\*/"  # one inside another too
    r'|\b[bc]?r(#*)".*?"\1'
    r'|"(?:\\.|[^"\\])*"'
    r"|'(?:\\.[^'\n]*|[^'\\\n])'",  # a char; a lifetime has no second quote
    re.DOTALL,
)
# rustfmt puts a top-level module's closing brace alone at the start of a line.
RUST_TESTS = re.compile(
    r"^#\[cfg\((?:all\()?test\b[^\n]*\n(?:#\[[^\n]*\n)*(?:pub(?:\([^)]*\))? )?mod \w+ \{\n.*?^\}\n?",
    re.MULTILINE | re.DOTALL,
)


class Change(NamedTuple):
    path: str
    before: int | None
    """None: the file is new."""
    after: int


def git(*args: str, stdin: bytes | None = None) -> bytes:
    return subprocess.run(["git", *args], check=True, capture_output=True, input=stdin).stdout


def read_all(names: list[str]) -> list[str]:
    """The text of every `<revision>:<path>`, read by one git process; empty
    for what is no file, such as a submodule."""
    out = git("cat-file", "--batch", "-z", stdin=b"".join(os.fsencode(name) + b"\0" for name in names))
    texts = []
    at = 0
    for name in names:
        missing = os.fsencode(name) + b" missing\n"
        if out.startswith(missing, at):
            texts.append("")
            at += len(missing)
            continue
        header_end = out.index(b"\n", at)
        header = re.fullmatch(rb"\w+ (\w+) (\d+)", out[at:header_end])
        at = header_end + 1
        if not header:  # a submodule whose commit isn't here
            texts.append("")
            continue
        text = out[at : at + int(header[2])]
        texts.append(text.decode("utf-8", "replace") if header[1] == b"blob" else "")
        at += len(text) + 1
    return texts


def counted(path: str) -> bool:
    return bool(SOURCE.search(path)) and not LEFT_OUT.search(path)


def lines(path: str, text: str) -> int:
    """How many lines of `text` count; 0 for a generated file."""
    if GENERATED.search("\n".join(text.split("\n", 5)[:5])):
        return 0
    if path.endswith(".rs"):
        text = NO_CODE.sub(lambda part: part[0].replace("\n", "\n "), text)
        text = RUST_TESTS.sub("", text)
    return len(text.splitlines())


def changes(base: str, head: str) -> list[Change]:
    """The changed files that count. A moved file is measured against itself,
    unless it didn't count where it was."""
    fields = os.fsdecode(git("diff", "--name-status", "-z", "-M", "--diff-filter=AMR", base, head)).split("\0")
    files = []
    at = 0
    while at < len(fields) - 1:
        status = fields[at][0]
        old = fields[at + 1]
        new = fields[at + 2] if status == "R" else old
        at += 3 if status == "R" else 2
        if counted(new):
            files.append((new, old if status != "A" and counted(old) else None))
    texts = iter(read_all([
        name for new, old in files for name in (f"{head}:{new}", *([f"{base}:{old}"] if old else []))
    ]))
    out = []
    for new, old in files:
        after = lines(new, next(texts))
        out.append(Change(new, lines(old, next(texts)) if old else None, after))
    return out


def read_exceptions(text: str) -> dict[str, int]:
    """`<path> <lines> <reason>` per line; raises ValueError without a reason."""
    allowed = {}
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        parts = re.fullmatch(r"(\S.*?\.\w+)\s+(\d+)\s+(\S.*)", line)
        if not parts:
            raise ValueError(f"{EXCEPTIONS}:{number}: want `<path> <lines> <reason>`, got {line!r}")
        allowed[parts[1]] = int(parts[2])
    return allowed


def grew(change: Change) -> bool:
    """Whether it was too long before and is longer now."""
    return change.before is not None and LIMIT < change.before < change.after


def problem(change: Change, allowed: dict[str, int]) -> str | None:
    if change.after <= max(LIMIT, allowed.get(change.path, 0)):
        return None
    if change.before is None:
        return f"is new and has {change.after} lines (limit {LIMIT})"
    if change.before <= LIMIT:
        return f"went from {change.before} to {change.after} lines (limit {LIMIT})"
    if grew(change):
        return f"is over the limit of {LIMIT} lines and grew from {change.before} to {change.after}"
    return None


def annotation(level: str, path: str, text: str) -> str:
    """A line GitHub shows at the file, whatever is in its name."""
    path = os.fsencode(path).decode("utf-8", "replace")
    message = f"{path} {text}.".replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
    file = path.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A").replace(":", "%3A").replace(",", "%2C")
    return f"::{level} file={file}::{message}"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--base", required=True)
    parser.add_argument("--head", default="HEAD")
    parser.add_argument("--over", choices=("warn", "fail"), default="fail",
                        help="when a new or shorter file goes over the limit (default: fail)")
    parser.add_argument("--growth", choices=("warn", "fail"), default="fail",
                        help="when a file that was over it already grows (default: fail)")
    args = parser.parse_args()
    os.chdir(git("rev-parse", "--show-toplevel").decode().strip())
    exceptions = pathlib.Path(EXCEPTIONS)
    failed = False
    try:
        allowed = read_exceptions(exceptions.read_text()) if exceptions.exists() else {}
    except ValueError as error:
        allowed = {}
        failed = "fail" in (args.over, args.growth)
        print(annotation("error" if failed else "warning", EXCEPTIONS, f"can't be read, so no exception holds: {error}"))
    found = [(change, text) for change in changes(args.base, args.head) if (text := problem(change, allowed))]
    for change, text in found:
        warns = (args.growth if grew(change) else args.over) == "warn"
        failed |= not warns
        print(annotation("warning" if warns else "error", change.path, text))
    if found:
        print(f"Split a file where the code has a seam. If that would make it worse, add it to {EXCEPTIONS} with the reason.")
    else:
        print(f"No file went over {LIMIT} lines, and no longer one grew.")
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
