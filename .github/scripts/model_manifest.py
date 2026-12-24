#!/usr/bin/env python3
"""Every edit of llm-router/model-manifest.json moves its `updated_at` forward.

    model_manifest.py BASE_FILE NEW_FILE

Running routers download the file from main and keep the last copy for the next
start, where the newer of it and the one built in counts. Two files of the same
time are told apart by nobody, and an older one is refused. So a changed file
needs a later time, a revert too. BASE_FILE may be missing (the file is new).
Exits 1 with the reason when the time did not move.
"""

from __future__ import annotations

import json
from pathlib import Path
import sys


def problem(base: str | None, new: str) -> str | None:
    """Why `new` cannot take the place of `base`, or None."""
    if base is None or json.loads(base) == json.loads(new):
        return None
    before, after = (json.loads(text).get("updated_at", "") for text in (base, new))
    # Both are UTC in one spelling (ModelManifest::parse), so text compares.
    if after > before:
        return None
    return (
        f"the model file changed, but its updated_at ({after}) is not later than "
        f"the one on the base branch ({before}): set it to now, in UTC"
    )


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__, file=sys.stderr)
        return 2
    base, new = (Path(arg) for arg in sys.argv[1:])
    found = problem(base.read_text() if base.is_file() else None, new.read_text())
    if found:
        print(f"::error file=llm-router/model-manifest.json::{found}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
