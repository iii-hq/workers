#!/usr/bin/env python3
"""Whether a worker announces its changes, and whether its watches can end.

Reads the interface ``collect_worker_interface.py`` captured, so it judges what
the worker registers, not how its source is written. The rules are in
docs/sops/events-and-watches.md:

- a worker with a public function that changes data hosts an event, a private
  ``<worker>::on-<what>`` function;
- a ``watch`` that takes a ``watch_id`` has ``unwatch``, ``watch-status`` and an
  event under the same prefix.

"Changes data" is read from the verb in a function's name, so it can miss a
write and it can be wrong. A worker with nothing to announce is listed with its
reason in ``.github/workers-without-events.txt``.

A finding fails the job. The workers in ``KNOWN_GAPS`` lacked an event when the
rule became required: for them that one finding is a warning. Every other one
fails, also that a worker has its event now and is still in ``KNOWN_GAPS``.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import re
import sys

EXEMPT_FILE = pathlib.Path(__file__).resolve().parents[1] / "workers-without-events.txt"
# Only ever gets shorter. A new worker starts with its event.
KNOWN_GAPS = frozenset({"sandbox-libkrun", "slack", "tailscale"})
GUIDE = "docs/sops/events-and-watches.md"
WRITE_VERB_RE = re.compile(
    r"(?:^|[-_])(?:add|append|archive|close|create|delete|edit|grant|import|insert|merge|move|post|put|remove"
    r"|rename|reopen|reply|revoke|save|send|set|update|upload|write)(?:[-_]|$)"
)
# Targets that reload the worker's own settings are never news to anyone else.
OWN_SETTINGS_RE = re.compile(r"^on-(?:.*-)?(?:config|configuration|secret)(?:-|$)")
NAMED_WRITERS = 3


def _split(name: str) -> tuple[str, str]:
    prefix, _, last = name.rpartition("::")
    return prefix, last


def _is_internal(function: dict) -> bool:
    return (function.get("metadata") or {}).get("internal") is True


def _is_event(function: dict) -> bool:
    last = _split(function["name"])[1]
    return last.startswith("on-") and function.get("private") is True and not OWN_SETTINGS_RE.match(last)


def _is_writer(function: dict) -> bool:
    last = _split(function["name"])[1]
    return (
        function.get("private") is not True
        and not _is_internal(function)
        and not last.startswith("on-")
        and WRITE_VERB_RE.search(last) is not None
    )


def _takes_watch_id(function: dict) -> bool:
    properties = (function.get("request_schema") or {}).get("properties")
    return isinstance(properties, dict) and "watch_id" in properties


def read_exempt(path: pathlib.Path = EXEMPT_FILE) -> dict[str, str]:
    """The workers without an event, by name, with the reason each one gives."""
    exempt: dict[str, str] = {}
    for number, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        worker, separator, reason = line.partition(":")
        if not separator or not worker.strip() or not reason.strip():
            raise ValueError(f"{path.name}:{number} must be `<worker>: <reason>`")
        if worker.strip() in exempt:
            raise ValueError(f"{path.name}:{number} lists {worker.strip()} twice")
        exempt[worker.strip()] = reason.strip()
    return exempt


def missing_event(worker: str, functions: list[dict], exempt: dict[str, str]) -> str | None:
    """The finding that a worker changes data and has no event, unless it has a reason."""
    writers = sorted(function["name"] for function in functions if _is_writer(function))
    if worker in exempt or not writers or any(_is_event(function) for function in functions):
        return None
    named = ", ".join(writers[:NAMED_WRITERS]) + (" and more" if len(writers) > NAMED_WRITERS else "")
    return (
        f"{worker} changes data ({named}) but has no event: call a private {worker}::on-<what> after each "
        f"change, or say why not in .github/{EXEMPT_FILE.name}. See {GUIDE}"
    )


def event_findings(worker: str, functions: list[dict], exempt: dict[str, str]) -> list[str]:
    """What the worker's functions lack, one sentence each."""
    findings = []
    events = [function["name"] for function in functions if _is_event(function)]
    if worker in KNOWN_GAPS and events:
        findings.append(
            f"{worker} has the event {events[0]}: take it out of KNOWN_GAPS in {pathlib.Path(__file__).name}"
        )
    if worker in exempt and events:
        findings.append(f"{worker} has the event {events[0]}: take it off .github/{EXEMPT_FILE.name}")
    if missing := missing_event(worker, functions, exempt):
        findings.append(missing)

    names = {function["name"] for function in functions}
    for function in functions:
        prefix, last = _split(function["name"])
        if last != "watch" or not _takes_watch_id(function):
            continue
        missing = [f"{prefix}::{name}" for name in ("unwatch", "watch-status") if f"{prefix}::{name}" not in names]
        if not any(_split(event)[0] == prefix for event in events):
            missing.insert(0, f"a private {prefix}::on-event")
        if missing:
            findings.append(f"{function['name']} is missing {', '.join(missing)}. See {GUIDE}")
    return findings


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Fail on a worker whose changes nobody can observe.")
    parser.add_argument("--worker", required=True)
    parser.add_argument("--interface", required=True, type=pathlib.Path)
    args = parser.parse_args(argv)
    known_gap = None
    try:
        functions = json.loads(args.interface.read_text(encoding="utf-8")).get("functions") or []
        exempt = read_exempt()
        findings = event_findings(args.worker, functions, exempt)
        if args.worker in KNOWN_GAPS:
            known_gap = missing_event(args.worker, functions, exempt)
    except (OSError, ValueError) as error:
        findings = [f"{args.worker}: could not check its events: {error}"]
    for finding in findings:
        print(f"::{'warning' if finding == known_gap else 'error'}::{finding}")
    return 1 if any(finding != known_gap for finding in findings) else 0


if __name__ == "__main__":
    sys.exit(main())
