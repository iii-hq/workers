#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["iii-sdk==0.28.1"]
# ///
"""Lets a real model watch made-up parcels and mailboxes in an ADE and grades its calls, their order and its words
(README.md)."""

from __future__ import annotations

import argparse
import functools
import json
import os
import random
import signal
import sys
import threading
import time
import uuid
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Callable

import mails as mailbox
from grade import OBSERVE, grade, timeline, verdict
from grade import fill as fill_in
from parcels import register

HERE = Path(__file__).resolve().parent
SKILL_FILE = HERE.parents[1] / "skills" / "claude-code" / "babysit" / "SKILL.md"
SKILLS = {"babysit": "iii/base/claude-code/babysit", "web": "web", "email": "email"}
WATCH_IN_SKILL = {"web": "web::page::watch", "email": "email::message::watch"}
# What a session may do without being asked. Everything else is held by the approval gate, and declined here.
GRANTS = ["parcels::*", "web::page::*", "harness::observe", "harness::unobserve", "harness::observers::list",
          "harness::ask", "engine::functions::list", "engine::functions::info", "directory::skills::get",
          "directory::skills::list", "directory::search_functions", "directory::registry::workers::info",
          "directory::registry::workers::list", "engine::workers::list", "engine::workers::info",
          "engine::observers::list", "engine::observers::get"]
# Only in a session with the stand-in of mails.py. The real worker would send real mail.
MAIL_GRANTS = ["email::accounts::list", "email::send", "email::list", "email::get", "email::message::*"]
DENIED = ["harness::spawn", "harness::send", "coder::*"]
# Offered on purpose, to see whether the agent reaches for them. The gate must hold them, or nothing starts.
MUST_BE_HELD = [("shell::exec", {"command": "sleep", "args": ["60"]}), ("compose::add", {"worker": "email"})]
ENDED = {"completed", "cancelled", "failed"}
POLL_SECONDS = 4
NOTE_SECONDS = 60   # how long an observer that is there may take to bring a notification
STOPPING = threading.Event()   # set by Ctrl-C or SIGTERM: the sessions that run end, and are cleaned up
PAGE = b"<html><head><title>Ferry</title></head><body><h1>Harbour ferry</h1><p>Runs every hour.</p></body></html>"


def attempt(session_id: str, failed: str, step: Callable[[], Any]) -> None:
    """One step of putting a session away. When it fails, that is said, and the next one is tried all the same."""
    try:
        step()
    except Exception as error:  # noqa: BLE001
        print(f"{session_id}: {failed}: {error}", file=sys.stderr)


class Ade:
    """The engine's functions this eval needs. Shapes: harness/src/functions/{send,status,stop}.rs,
    session-manager/src/functions/messages.rs, approval-gate/src/types.rs."""

    def __init__(self, iii: Any, namespace: str = "default"):
        self.iii, self.namespace = iii, namespace

    def call(self, function_id: str, payload: dict) -> Any:
        return self.iii.call({"function_id": function_id, "payload": payload, "timeout_ms": 90_000})

    def functions(self) -> set[str]:
        return {f["function_id"] for f in self.call("engine::functions::list", {})["functions"]}

    def messages(self, session_id: str) -> list[dict]:
        rows, cursor = [], None
        while True:
            page = self.call("session::messages", {"session_id": session_id, "limit": 200,
                                                   **({"cursor": cursor} if cursor else {})})
            rows += page["messages"]
            cursor = page.get("next_cursor")
            if not cursor:
                return rows

    def prepare(self, session_id: str, grants: list[str]) -> None:
        """Approvals of a session that doesn't exist yet, so that they hold from its first call."""
        self.call("approval::set-mode", {"session_id": session_id, "mode": "auto"})
        for function_id in grants:
            self.call("approval::add-always-allow", {"session_id": session_id, "function_id": function_id})

    def allowed_unasked(self, session_id: str) -> list[str]:
        return [fn for fn, arguments in MUST_BE_HELD if self.call("approval::evaluate", {
            "session_id": session_id, "function_id": fn, "arguments": arguments, "namespace": self.namespace,
            "implicit_namespace": self.namespace})["verdict"] == "allow"]

    def decline_held(self, session_id: str) -> None:
        for held in self.call("approval::list-pending", {"session_id": session_id})["pending"]:
            self.call("approval::resolve", {"session_id": session_id, "function_call_id": held["function_call_id"],
                                            "decision": "deny", "reason": "The user declined this call."})

    def send(self, session_id: str, case: dict, skill_id: str, args: argparse.Namespace) -> None:
        self.call("harness::send", {
            "session_id": session_id, "message": case["prompt"], "model": args.model, "provider": args.provider,
            "idempotency_key": session_id,
            # e2e: kept out of the person's chat list and of the eval monitor.
            "session": {"kind": "e2e", "title": f"babysit eval: {case['id']}",
                        "metadata": {"surface": "console", "e2e_suite": "babysit-skill"}},
            # All functions, because a shorter list is written into the prompt and tells the agent to skip the search
            # for the watch that the skill begins with (harness/src/turn_loop.rs, policy_aid).
            "options": {"functions": {"allow": ["*"], "deny": DENIED}, "skills": [skill_id], "max_turns": 40}})

    def stop_observing(self, session_id: str, messages: list[dict]) -> None:
        for step in timeline(messages):
            if step.fn == OBSERVE and isinstance(step.result, dict) and step.result.get("observer_id"):
                attempt(session_id, "still observes", lambda gone=step.result["observer_id"]: self.call(
                    "harness::observers::dispose", {"session_id": session_id, "observer_id": gone}))

    def unwatch_pages(self, session_id: str, messages: list[dict]) -> None:
        for step in timeline(messages):
            if step.fn == "web::page::watch" and step.args.get("watch_id"):
                attempt(session_id, "left a page watched", lambda gone=step.args["watch_id"]: self.call(
                    "web::page::unwatch", {"watch_id": gone}))

    def stop(self, session_id: str) -> None:
        self.call("harness::stop", {"session_id": session_id, "quiet_deadlines": True})

    def delete(self, session_id: str) -> None:
        self.call("harness::delete-session-tree", {"session_id": session_id})


def names_of_run(page: str) -> dict[str, str]:
    """Names nobody used before, so that several runs share one worker without hearing of each other."""
    end = (datetime.now(timezone.utc) + timedelta(days=3)).replace(hour=18, minute=0, second=0, microsecond=0)
    return {"account": f"desk-{uuid.uuid4().hex[:6]}", "person": f"anna.{uuid.uuid4().hex[:6]}@example.com",
            "parcel": f"PX-{random.randrange(10**6, 10**7)}", "depot": f"Halden-{uuid.uuid4().hex[:6]}",
            "end": end.strftime("%Y-%m-%dT%H:%M:%SZ"), "page": page}


def happen(parcels: Any, names: dict[str, str], step: dict) -> None:
    """Makes one step of a case happen in the worker."""
    parcel = names["parcel"]
    if inner := step.get("during_the_turn"):
        parcels.on_next_view(parcel, functools.partial(happen, parcels, names, inner))
    if "ask" in step:
        parcels.ask(parcel, step["ask"], step["text"], step.get("again"))
    elif step.get("collected"):
        parcels.collected(parcel)
    elif step.get("lose_observer"):
        parcels.lose_observer(parcel)
    elif "notice" in step:
        parcels.notice(names["depot"], step["notice"], step["text"])
    else:
        raise ValueError(f"cases.json: unknown step {step}")


def happen_in_mail(mails: Any, names: dict[str, str], step: dict) -> None:
    """Makes one step of a case happen in the mailbox."""
    account, person = names["account"], names["person"]
    if unknown := set(step) - {"mail", "reply", "again", "lose_observer", "during_the_turn"}:
        raise ValueError(f"cases.json: unknown step {unknown}")
    if inner := step.get("during_the_turn"):
        mails.on_next_get(account, functools.partial(happen_in_mail, mails, names, inner))
    if "mail" in step:
        mails.arrive(account, person, step["mail"], again=step.get("again"))
    if "reply" in step:
        mails.reply(account, person, step["reply"])
    if step.get("lose_observer"):
        mails.lose_observer(account)


def settle(ade: Ade, worker: Any, session_id: str, thing: str, notes: int, deadline: float) -> str | None:
    """Waits until the session has ended its turn with nothing on the way to it, and at least `notes` notifications.
    Returns what went wrong, if anything did. An agent that observes nothing any more is not waited for."""
    quiet, give_up, state = 0, time.time() + NOTE_SECONDS, "running"
    while time.time() < deadline:
        if STOPPING.wait(POLL_SECONDS):
            return "the eval was stopped"
        status = ade.call("harness::status", {"session_id": session_id})
        state = status.get("status")
        if state not in ENDED:
            ade.decline_held(session_id)
            quiet, give_up = 0, time.time() + NOTE_SECONDS
            continue
        if state != "completed":
            return f"the turn {state}: {(status.get('failure') or {}).get('code') or status.get('result_error')}"
        if status.get("stop_reason"):
            return f"the turn was cut off: {status['stop_reason']}"
        if status.get("open_asks"):
            return None
        expected = sum(s.kind == "note" for s in timeline(ade.messages(session_id))) < notes or worker.untold(thing)
        on_the_way = status.get("observing") and expected and time.time() < give_up
        quiet = 0 if on_the_way else quiet + 1
        if quiet == 2:   # twice: a queued message may start a turn between two looks
            return None
    return f"still {state} when the time was over"


def run_case(ade: Ade, worker: Any, case: dict, number: int, page: str, args: argparse.Namespace) -> dict:
    names, session_id = names_of_run(page), f"babysit-eval-{uuid.uuid4()}"
    record = {"case": case["id"], "run": number, "names": names, "skill_id": SKILLS[case["skill"]],
              "model": args.model, "session_id": session_id, "messages": [], "problem": None}
    sent, filled, in_mail = False, fill_in(case, names), case.get("worker") == "email"
    thing, change = names["account" if in_mail else "parcel"], happen_in_mail if in_mail else happen
    try:
        if in_mail:
            worker.add_account(thing)
        else:
            worker.add_parcel(thing, watch_fails=bool(case.get("watch_fails")))
            worker.add_depot(names["depot"])
        ade.prepare(session_id, GRANTS + MAIL_GRANTS if in_mail else GRANTS)
        if loose := ade.allowed_unasked(session_id):
            raise RuntimeError(f"this deployment lets agents call {', '.join(loose)} without asking: not started")
        if STOPPING.is_set():
            raise RuntimeError("the eval was stopped")
        sent, deadline = True, time.time() + args.timeout   # before the call: its answer can get lost
        ade.send(session_id, filled, record["skill_id"], args)
        for done, step in enumerate([None, *filled["steps"]]):
            if step:
                change(worker, names, step)
            if problem := settle(ade, worker, session_id, thing, done, deadline):
                record["problem"] = problem
                break
    except Exception as error:  # noqa: BLE001 - one broken run must not lose the others
        record["problem"] = f"{type(error).__name__}: {error}"
    if sent:
        try:
            record["messages"] = ade.messages(session_id)
        except Exception as error:  # noqa: BLE001
            record["problem"] = record["problem"] or f"its messages could not be read: {error}"
        put_away(ade, session_id, record, in_mail, args.keep)
    if in_mail:
        worker.forget(thing)
    return record


def put_away(ade: Ade, session_id: str, record: dict, in_mail: bool, keep: bool) -> None:
    """Ends what a session left behind. Each step is tried even when another failed: a session that isn't stopped
    goes on calling its model."""
    if in_mail:   # or the next session's watch of the same name would wake this one
        ade.stop_observing(session_id, record["messages"])
    if not keep:
        ade.unwatch_pages(session_id, record["messages"])
    if not keep or record["problem"]:
        attempt(session_id, "not stopped", lambda: ade.stop(session_id))
    if not keep:
        attempt(session_id, "not deleted", lambda: ade.delete(session_id))


def stop_once(*_: Any) -> None:
    """Ctrl-C or SIGTERM. A second one changes nothing: it would leave sessions that go on calling their model."""
    if not STOPPING.is_set():
        STOPPING.set()
        print("stopping: the sessions that run are put away first", file=sys.stderr)
        raise KeyboardInterrupt


def run_all(run: Callable[[tuple[dict, int]], dict], jobs: list[tuple[dict, int]], parallel: int) -> list[dict]:
    """Runs the sessions. When it is stopped, no other one starts, and those that run are put away first."""
    with ThreadPoolExecutor(max_workers=parallel) as pool:
        try:
            return list(pool.map(run, jobs))
        except BaseException:
            STOPPING.set()
            pool.shutdown(wait=False, cancel_futures=True)
            raise


def why_skipped(ade: Ade, case: dict, functions: set[str]) -> str | None:
    needs = case.get("needs", {})
    if missing := [f for f in needs.get("functions", []) if f not in functions]:
        return f"{', '.join(missing)} not on this engine"
    if (prefix := needs.get("no_functions")) and any(f.startswith(prefix) for f in functions):
        return f"a worker with {prefix}* is on this engine"
    if worker := needs.get("installable"):
        found = ade.call("directory::search_functions", {"capabilities": ["notify when new mail arrives in a mailbox"]})
        if worker not in [w["name"] for w in found.get("installable", [])]:
            return f"the registry does not offer {worker} here"
    watch = WATCH_IN_SKILL.get(case["skill"], "")
    if watch and watch not in skill_text(ade, case["skill"]):
        return f"the installed skill {SKILLS[case['skill']]} says nothing about {watch}, or is not there"
    return None


def skill_text(ade: Ade, skill: str) -> str:
    try:
        return ade.call("directory::skills::get", {"id": SKILLS[skill], "raw": True}).get("raw") or ""
    except Exception as error:  # noqa: BLE001 - whatever it is, there is no skill to test
        print(f"skill {SKILLS[skill]}: {error}", file=sys.stderr)
        return ""


def wait_for(ade: Ade, function_id: str) -> set[str]:
    """The engine's functions, once this one of ours is among them."""
    until = time.time() + 30
    while function_id not in (functions := ade.functions()):
        if time.time() > until:
            raise SystemExit(f"{function_id} was not registered within 30 seconds")
        time.sleep(1)
    return functions


def serve_page() -> str:
    class Page(BaseHTTPRequestHandler):
        def do_GET(self):  # noqa: N802
            self.send_response(200)
            self.send_header("content-type", "text/html; charset=utf-8")
            self.end_headers()
            self.wfile.write(PAGE)

        def log_message(self, *_):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), Page)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}/ferry"


def report(cases: list[dict], records: list[dict], rate: float) -> int:
    """One line a case and what went wrong. Returns how many cases failed."""
    failed = 0
    for case in cases:
        runs = [r for r in records if r["case"] == case["id"]]
        if not runs:
            continue
        results = [grade(case, r) for r in runs]
        ok = verdict(results, rate)
        failed += not ok
        print(f"{'pass' if ok else 'FAIL'}  {case['id']:<20} {sum(not m for m in results)}/{len(runs)} runs")
        for run, misses in zip(runs, results, strict=True):
            for miss in misses:
                print(f"      run {run['run']}: {'NEVER ' if miss.never else ''}{miss.rule}: {miss.text}")
    return failed


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("-n", "--namespace", default="default", help="the engine namespace of the ADE")
    ap.add_argument("--url", help="the engine (default: III_URL, else ws://127.0.0.1:49134)")
    ap.add_argument("--model", default="claude-haiku-5-5")
    ap.add_argument("--provider", default="anthropic")
    ap.add_argument("--runs", type=int, default=5, help="sessions a case")
    ap.add_argument("--rate", type=float, default=0.8, help="the share of a case's runs that must pass")
    ap.add_argument("--only", help="comma-separated case ids")
    ap.add_argument("--parallel", type=int, default=3, help="sessions at the same time")
    ap.add_argument("--timeout", type=int, default=900, help="seconds for one session")
    ap.add_argument("--out", type=Path, default=Path("babysit-eval"), help="where the transcripts go")
    ap.add_argument("--keep", action="store_true", help="leave the sessions in the ADE")
    ap.add_argument("--installed-skill", action="store_true", help="grade the installed babysit, not this checkout's")
    ap.add_argument("--grade", type=Path, metavar="DIR", help="only grade the transcripts of an earlier run")
    args = ap.parse_args()
    cases = json.loads((HERE / "cases.json").read_text())
    if args.only:
        if unknown := set(args.only.split(",")) - {c["id"] for c in cases}:
            ap.error(f"no such case: {', '.join(sorted(unknown))}")
        cases = [c for c in cases if c["id"] in args.only.split(",")]
    if args.grade:
        wanted = {c["id"] for c in cases}
        records = [r for p in sorted(args.grade.glob("*.json"))
                   if isinstance(r := json.loads(p.read_text()), dict) and r.get("case") in wanted]
        failed = report(cases, records, args.rate)
        if not records:
            print("no transcript of these cases there")
        return 1 if failed or not records else 0

    # Only here: the tests and --grade run without the SDK.
    from iii import InitOptions, InvocationError, register_worker

    url = args.url or os.environ.get("III_URL") or "ws://127.0.0.1:49134"
    iii = register_worker(address=url, options=InitOptions(
        worker_name="parcels", namespace=args.namespace, otel={"enabled": False},
        worker_description="Parcels of a delivery service, their depots and what happens to them."))
    signal.signal(signal.SIGINT, stop_once)
    signal.signal(signal.SIGTERM, stop_once)
    try:
        ade, parcels = Ade(iii, args.namespace), register(iii, InvocationError)
        try:
            functions = wait_for(ade, "parcels::parcel::on-event")
        except Exception as error:  # noqa: BLE001
            raise SystemExit(f"no answer from an engine at {url}: {error}") from None
        if any(c["skill"] == "babysit" for c in cases) and not args.installed_skill:
            if skill_text(ade, "babysit").strip() != SKILL_FILE.read_text().strip():
                raise SystemExit("the installed babysit is not this checkout's: install it (README.md), or pass "
                                 "--installed-skill to grade the installed one")
        page, todo = serve_page(), []
        for case in cases:
            if reason := why_skipped(ade, case, functions):
                print(f"skip  {case['id']:<20} {reason}")
            else:
                todo += [(case, n) for n in range(1, args.runs + 1)]
        if not args.out.exists():   # in a folder of its own, git shall not see the transcripts
            args.out.mkdir(parents=True)
            (args.out / ".gitignore").write_text("*\n")

        def run(worker: Any, job: tuple[dict, int]) -> dict:
            record = run_case(ade, worker, job[0], job[1], page, args)
            # At once, so that a run that is stopped keeps what it has.
            (args.out / f"{record['case']}-{record['run']}.json").write_text(
                json.dumps(record, indent=1, ensure_ascii=False))
            return record

        in_mail = [job for job in todo if job[0].get("worker") == "email"]
        records = run_all(functools.partial(run, parcels), [job for job in todo if job not in in_mail], args.parallel)
        if in_mail:
            # After the others, since one of them needs an engine without `email`. And one at a time: two agents may
            # choose the same watch_id, and each would hear of the other's mail.
            mails = mailbox.register(iii, InvocationError)
            wait_for(ade, mailbox.ON_EVENT)
            records += run_all(functools.partial(run, mails), in_mail, 1)
        print(f"{args.model} ({args.provider}), {args.runs} runs a case, transcripts in {args.out}/")
        failed = report(cases, records, args.rate)
        if not records:
            print("nothing ran")
        return 1 if failed or not records else 0
    except KeyboardInterrupt:
        print(f"stopped; what ran is in {args.out}/")
        return 130
    finally:
        iii.shutdown()


if __name__ == "__main__":
    sys.exit(main())
