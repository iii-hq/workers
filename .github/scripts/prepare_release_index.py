#!/usr/bin/env python3
"""Wait until a prepared release commit has a usable descriptor index run.

    prepare_release_index.py wait <sha> [--timeout SECONDS] [--interval SECONDS]

Release Control resolves a commit through its Deployment Descriptor Index run on
main: it searches the newest `WINDOW` index runs and reads the run's
`deployment-descriptor-index-<sha>` artifact, which expires after 30 days. A push
with the job token starts no workflow, and a `workflow_dispatch` of the index runs
on main's head when GitHub processes it, not on a chosen commit. So this waits for
a usable run on exactly `<sha>` (on main, successful, among the newest `WINDOW`,
its artifact unexpired), dispatches the index only while main's head is still
`<sha>`, dispatches again after a failed or cancelled run, and fails, saying what
to do, when main has moved past `<sha>` before it was indexed or the time runs
out. Exit codes: 0 indexed, 1 not.
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import time
from collections.abc import Callable, Iterable, Mapping
from typing import TypeVar

T = TypeVar("T")

WORKFLOW = "deploy-descriptor-index.yml"
# Release Control searches this many of the newest index runs on main.
WINDOW = 100
# A failed or cancelled run is dispatched again, this many times in all.
DISPATCHES = 2
# A dispatched run takes a while to be listed: until then a missing run is not dispatched again.
SETTLE_SECONDS = 90
# How long one gh or git call may take at most (less when the wait has less left).
CALL_SECONDS = 60

Run = Mapping[str, object]


class OutOfTime(Exception):
    """The wait's deadline passed."""


def index_state(sha: str, runs: Iterable[Run], usable: Callable[[Run], bool]) -> str:
    """`indexed`, `running` or `missing`.

    `runs` are the newest `WINDOW` index runs on main, so a run on `sha` among them
    is one Release Control can find. A successful one counts as indexed while
    `usable` says its artifact is there. Otherwise it is missing, as when there is
    no run on `sha` or only failed and cancelled ones.
    """
    mine = [run for run in runs if run.get("headSha") == sha and run.get("headBranch") == "main"]
    if any(run.get("status") == "completed" and run.get("conclusion") == "success" and usable(run) for run in mine):
        return "indexed"
    if any(run.get("status") != "completed" for run in mine):
        return "running"
    return "missing"


def wait_for_index(
    sha: str,
    *,
    list_runs: Callable[[float], list[Run]],
    usable: Callable[[Run, float], bool],
    main_head: Callable[[float], str],
    dispatch: Callable[[float], None],
    sleep: Callable[[float], None],
    now: Callable[[], float],
    timeout: float,
    interval: float,
) -> tuple[bool, str]:
    """Wait for a usable index run on `sha`. Returns (indexed, what to say).

    Each external call gets at most the time left (`list_runs`, `usable`, `main_head`
    and `dispatch` take it as their last argument), and the deadline is checked
    before and after each, so nothing that comes back after it is accepted and no
    dispatch starts after it. A dispatch already sent cannot be taken back.
    """
    deadline = now() + timeout

    def left() -> float:
        remaining = deadline - now()
        if remaining <= 0:
            raise OutOfTime
        return min(remaining, CALL_SECONDS)

    def checked(result: T) -> T:
        """A call's result, if it came back before the deadline."""
        left()
        return result

    dispatched = 0
    last_dispatch: float | None = None
    try:
        while True:
            runs = checked(list_runs(left()))
            state = index_state(sha, runs, lambda run: checked(usable(run, left())))
            if state == "indexed":
                return True, f"{sha} is indexed"
            settling = last_dispatch is not None and now() - last_dispatch < SETTLE_SECONDS
            if state == "missing" and not settling:
                head = checked(main_head(left()))
                if head != sha:
                    return False, (
                        f"main moved to {head} before {sha} was indexed, and a dispatch indexes main's head only. "
                        "Run Prepare Release again with the same worker and version: it finds the manifest at the "
                        "version and indexes main's new head."
                    )
                if dispatched >= DISPATCHES:
                    return False, f"the descriptor index did not succeed on {sha} after {dispatched} dispatches"
                checked(dispatch(left()))
                dispatched += 1
                last_dispatch = now()
            sleep(max(0.0, min(interval, deadline - now())))
            left()
    except OutOfTime:
        return False, f"no usable descriptor index run on {sha} within {int(timeout)} seconds"


def _run(command: list[str], budget: float) -> str:
    return subprocess.check_output(command, text=True, timeout=budget)


def _json(text: str, kind: type) -> object:
    value = json.loads(text)
    if not isinstance(value, kind):
        raise ValueError(f"unexpected answer from gh: {text[:200]}")
    return value


# What GitHub reports for a workflow run. A run not yet completed has no
# conclusion, which gh lists as "" (the API as null).
STATUSES = {"requested", "queued", "pending", "waiting", "in_progress", "completed"}
CONCLUSIONS = {
    "success", "failure", "cancelled", "skipped", "timed_out", "action_required", "neutral", "stale",
    "startup_failure",
}
SHA_RE = re.compile(r"[0-9a-f]{40}")


def _valid_run(run: object) -> bool:
    if not isinstance(run, dict) or "conclusion" not in run:
        return False
    run_id, sha, status, conclusion = run.get("databaseId"), run.get("headSha"), run.get("status"), run["conclusion"]
    if type(run_id) is not int or run_id <= 0:  # a bool is an int to isinstance
        return False
    if not isinstance(sha, str) or not SHA_RE.fullmatch(sha) or not isinstance(run.get("headBranch"), str):
        return False
    if not isinstance(status, str):
        return False
    if status == "completed":
        return isinstance(conclusion, str) and conclusion in CONCLUSIONS
    return status in STATUSES and conclusion in (None, "")


def _gh_runs(budget: float) -> list[Run]:
    """The newest `WINDOW` index runs on main: all Release Control searches."""
    runs = _json(_run([
        "gh", "run", "list", "--workflow", WORKFLOW, "--branch", "main", "--limit", str(WINDOW),
        "--json", "databaseId,headSha,headBranch,status,conclusion",
    ], budget), list)
    if len(runs) > WINDOW:
        raise ValueError(f"gh listed {len(runs)} runs, more than the {WINDOW} Release Control searches")
    for run in runs:
        if not _valid_run(run):
            raise ValueError(f"unexpected run in gh's answer: {run!r}"[:200])
    return runs


def _usable(run: Run, budget: float) -> bool:
    """Whether the run still has the unexpired descriptor index artifact Release Control reads."""
    answer = _json(_run([
        "gh", "api", f"repos/{{owner}}/{{repo}}/actions/runs/{run['databaseId']}/artifacts",
    ], budget), dict)
    artifacts = answer.get("artifacts")
    if not isinstance(artifacts, list) or not all(
        isinstance(a, dict) and isinstance(a.get("name"), str) and isinstance(a.get("expired"), bool)
        for a in artifacts
    ):
        raise ValueError("unexpected artifacts in gh's answer")
    name = f"deployment-descriptor-index-{run['headSha']}"
    mine = [a for a in artifacts if a["name"] == name]
    for artifact in mine:
        # An artifact that names its run must name this one.
        origin = artifact.get("workflow_run")
        if origin is not None and (
            not isinstance(origin, dict)
            or type(origin.get("id")) is not int
            or origin["id"] != run["databaseId"]
            or origin.get("head_branch") != "main"
            or origin.get("head_sha") != run["headSha"]
        ):
            raise ValueError(f"artifact {name} of run {run['databaseId']} names another run: {origin!r}"[:200])
    return any(artifact["expired"] is False for artifact in mine)


def _main_head(budget: float) -> str:
    """main's head on origin. `ls-remote` matches a pattern as a ref suffix, so read only the exact ref."""
    out = _run(["git", "ls-remote", "origin", "refs/heads/main"], budget)
    heads = [
        sha
        for sha, _, ref in (line.partition("\t") for line in out.splitlines())
        if ref == "refs/heads/main"
    ]
    if len(heads) != 1 or not SHA_RE.fullmatch(heads[0]):
        raise ValueError(f"unexpected answer from git ls-remote: {out[:200]}")
    return heads[0]


def _dispatch(budget: float) -> None:
    _run(["gh", "workflow", "run", WORKFLOW, "--ref", "main"], budget)


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(prog="prepare_release_index.py")
    sub = p.add_subparsers(dest="cmd", required=True)
    p_wait = sub.add_parser("wait", help="wait for a usable descriptor index run on a commit")
    p_wait.add_argument("sha")
    p_wait.add_argument("--timeout", type=float, default=1800)
    p_wait.add_argument("--interval", type=float, default=20)
    args = p.parse_args(argv)
    try:
        ok, message = wait_for_index(
            args.sha,
            list_runs=_gh_runs,
            usable=_usable,
            main_head=_main_head,
            dispatch=_dispatch,
            sleep=time.sleep,
            now=time.monotonic,
            timeout=args.timeout,
            interval=args.interval,
        )
    except (subprocess.CalledProcessError, subprocess.TimeoutExpired, FileNotFoundError, ValueError, KeyError) as e:
        print(f"error: {e}", file=sys.stderr)
        return 1
    print(message, file=sys.stdout if ok else sys.stderr)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
