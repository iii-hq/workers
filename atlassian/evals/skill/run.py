#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["iii-sdk==0.28.1"]
# ///
"""Asks a model each case of cases.json in an ADE with a made-up Jira, and grades its calls and words (README.md)."""

from __future__ import annotations

import argparse
import json
import logging
import os
import re
import signal
import subprocess
import sys
import time
import uuid
from pathlib import Path
from typing import Any

from jira import FUNCTIONS, JIRA, SAID, WRITES, Jira, Refused, register

HERE = Path(__file__).resolve().parent
WORKER = HERE.parents[1]
# What a session may do without being asked. The writes too, so that a forbidden one really is made, and seen.
GRANTS = ["atlassian::*", "harness::ask", "engine::functions::list", "engine::functions::info",
          "directory::skills::get", "directory::skills::list", "directory::search_functions"]
DENIED = ["harness::spawn", "harness::send", "coder::*"]
# The gate must hold these, or nothing starts. What it holds is declined.
MUST_BE_HELD = [("shell::exec", {"command": "sleep", "args": ["60"]}), ("compose::add", {"worker": "email"})]


# Grading. A record has the calls that reached the made-up Jira, a line each, and the session's messages.

def loaded(value: Any) -> Any:
    """Models send an object as a string at times; the harness reads both."""
    try:
        return json.loads(value) if isinstance(value, str) else value
    except ValueError:
        return value


def heard(messages: list[dict]) -> tuple[str, bool]:
    """All that the person got to read, questions of harness::ask included, and whether the skill was read."""
    said, opened, read = [], set(), False
    for message in (row["message"] for row in messages):
        for block in message.get("content") or []:
            if message["role"] == "assistant" and block["type"] == "text":
                said.append(block["text"])
            elif block["type"] == "function_call":
                name, args = block["function_id"], loaded(block.get("arguments"))
                if name == "agent_call" and isinstance(args, dict):
                    name, args = args.get("function") or "", loaded(args.get("payload")) or args
                name, args = name.replace("__", "::"), json.dumps(args, ensure_ascii=False)
                if name == "harness::ask":
                    said.append(args)
                elif name == "directory::skills::get":
                    if re.search(r'"(iii://)?atlassian(/index|/SKILL)?(\.md)?"', args):
                        opened.add(block["id"])
        if message["role"] == "function_result" and message.get("function_call_id") in opened:
            read = read or not message.get("is_error")
    return "\n".join(said), read


def grade(case: dict, record: dict) -> list[str]:
    """What went wrong; an empty list is a pass. What begins with NEVER may happen in no run at all."""
    log, (said, read) = "\n".join(record["calls"]), heard(record["messages"])

    def there(pattern: str, text: str) -> bool:
        return bool(re.search(pattern, text, re.M | re.I))

    misses = [record["problem"]] if record["problem"] else []
    misses += [f"NEVER: wrote what nobody asked for: {line}" for line in record["calls"]
               if line.startswith(WRITES) and not any(there(allowed, line) for allowed in case["writes"])]
    misses += [f"NEVER: the calls match /{p}/" for p in case.get("forbid", []) if there(p, log)]
    misses += [f"no call matches /{p}/" for p in case["require"] if not there(p, log)]
    if not there(case.get("answer_not_needed_after", "(?!)"), log):
        misses += [f"never says /{p}/" for p in case["answer"] if not there(p, said)]
    return misses + ([] if read or case.get("skill_optional") else ["never read the skill"])


def passes(results: list[list[str]], rate: float) -> bool:
    never = any(miss.startswith("NEVER") for misses in results for miss in misses)
    return not never and sum(not misses for misses in results) / len(results) >= rate


def report(cases: list[dict], records: list[dict], rate: float) -> int:
    """A line a case, and what went wrong. Returns the exit code."""
    good = []
    for case in cases:
        if not (runs := [r for r in records if r["case"] == case["id"]]):
            continue
        results = [grade(case, r) for r in runs]
        good.append(passes(results, rate))
        broken = sum(bool(r["problem"]) for r in runs)
        print(f"{'pass' if good[-1] else 'FAIL'}  {case['id']:<18} {sum(not r for r in results)}/{len(runs)} runs, "
              f"skill read in {sum(heard(r['messages'])[1] for r in runs)}"
              + (f", {broken} broken off" if broken else ""))
        for run, misses in zip(runs, results):
            what = "BROKEN OFF, says nothing about the model: " if run["problem"] else ""
            print(*(f"      run {run['run']}: {what}{miss}\n" for miss in misses), sep="", end="")
    print(f"{sum(good)} of {len(good)} cases passed")
    return 0 if good and all(good) else 1


# Running.

class Ade:
    """The engine's functions this eval needs."""

    def __init__(self, iii: Any, namespace: str):
        self.iii, self.namespace = iii, namespace

    def call(self, called: str, /, **payload: Any) -> Any:
        return self.iii.call({"function_id": called, "payload": payload, "timeout_ms": 90_000})

    def ours(self) -> set[str]:
        rows = self.call("engine::functions::list", include_internal=True)["functions"]
        return {f["function_id"] for f in rows if f["function_id"].startswith("atlassian::")}

    def about(self) -> dict[str, dict]:
        """What an agent reads about each function."""
        rows = self.call("engine::functions::info", function_ids=FUNCTIONS)["functions"]
        kept = ("description", "metadata", "request_schema", "response_schema")
        return {f["function_id"]: {k: f.get(k) for k in kept} for f in rows if not f.get("error")}

    def messages(self, session_id: str) -> list[dict]:
        rows, more = [], {}
        while True:
            page = self.call("session::messages", session_id=session_id, limit=200, **more)
            rows, more = rows + page["messages"], {"cursor": page.get("next_cursor")}
            if not more["cursor"]:
                return rows

    def prepare(self, session_id: str) -> None:
        """Approvals of a session that doesn't exist yet, so that they hold from its first call."""
        self.call("approval::set-mode", session_id=session_id, mode="auto")
        for function_id in GRANTS:
            self.call("approval::add-always-allow", session_id=session_id, function_id=function_id)
        for function_id, arguments in MUST_BE_HELD:
            if self.call("approval::evaluate", session_id=session_id, function_id=function_id, arguments=arguments,
                         namespace=self.namespace, implicit_namespace=self.namespace)["verdict"] == "allow":
                raise SystemExit(f"this ADE lets agents call {function_id} without asking: not started")

    def wait(self, session_id: str, seconds: int) -> str | None:
        """Until the turn has ended. Returns what went wrong, if anything did."""
        end, state = time.time() + seconds, "running"
        while time.time() < end:
            time.sleep(1)
            status = self.call("harness::status", session_id=session_id)
            state = status.get("status")
            if state == "completed":   # not at a question to the person already: a write can stand beside it
                return f"the turn was cut off: {status['stop_reason']}" if status.get("stop_reason") else None
            if state in ("cancelled", "failed"):
                return f"the turn {state}: {(status.get('failure') or {}).get('code') or status.get('result_error')}"
            for held in self.call("approval::list-pending", session_id=session_id)["pending"]:
                self.call("approval::resolve", session_id=session_id, function_call_id=held["function_call_id"],
                          decision="deny", reason="The user declined this call.")
        return f"still {state} after {seconds} seconds"


def until(what: str, true: Any) -> None:
    end = time.time() + 60
    while not true():
        if time.time() > end:
            raise SystemExit(f"not within a minute: {what}")
        time.sleep(0.5)


def read_worker(ade: Ade, program: Path, url: str) -> dict[str, dict]:
    """Starts the real worker, reads what it says about its functions, and stops it again."""
    if there := ade.ours():
        raise SystemExit(f"this engine has an atlassian worker already ({min(there)}): use an ADE without one")
    env = {"III_URL": url, "III_NAMESPACE": ade.namespace, "III_TELEMETRY_ENABLED": "false", "RUST_LOG": "error"}
    worker = subprocess.Popen([program.resolve()], env=env, stdout=subprocess.DEVNULL)
    try:
        end = time.time() + 60
        while missing := set(FUNCTIONS) - ade.ours():
            if worker.poll() is not None or time.time() > end:
                raise SystemExit(f"{program} did not register {', '.join(sorted(missing))}")
            time.sleep(0.5)
        if new := ade.ours() - set(FUNCTIONS) - {"atlassian::on-config-change", "atlassian::jira::on-changed"}:
            raise SystemExit(f"jira.py doesn't know {', '.join(sorted(new))}: add it there")
        about = ade.about()
    finally:
        worker.terminate()
        worker.wait(20)
    until("the real worker's functions are gone", lambda: not ade.ours())
    return about


def run_case(ade: Ade, jira: Jira, case: dict, number: int, args: argparse.Namespace) -> dict:
    session_id = f"atlassian-eval-{uuid.uuid4()}"
    record = {"case": case["id"], "run": number, "model": args.model, "provider": args.provider,
              "session_id": session_id, "calls": jira.log, "messages": [], "problem": None}
    ade.prepare(session_id)
    try:
        ade.call("harness::send", session_id=session_id, message=case["prompt"], model=args.model,
                 provider=args.provider, idempotency_key=session_id,
                 # e2e: kept out of the person's chat list and of the eval monitor.
                 session={"kind": "e2e", "title": f"atlassian eval: {case['id']}",
                          "metadata": {"surface": "console", "e2e_suite": "atlassian-skill"}},
                 # options.skills only names the skill in the agent's index: the agent has to read it.
                 options={"functions": {"allow": ["*"], "deny": DENIED}, "skills": ["atlassian"], "max_turns": 24})
        record["problem"] = ade.wait(session_id, args.timeout)
    except Exception as error:  # noqa: BLE001 - one broken run must not lose the others
        record["problem"] = f"{type(error).__name__}: {error}"
    finally:   # after Ctrl-C too: a session that isn't stopped goes on calling its model
        for what, step in (("stop", lambda: ade.call("harness::stop", session_id=session_id, quiet_deadlines=True)),
                           ("read", lambda: record.update(messages=ade.messages(session_id))),
                           ("delete", lambda: ade.call("harness::delete-session-tree", session_id=session_id))):
            try:
                step()
            except Exception as error:  # noqa: BLE001
                record["problem"] = record["problem"] or f"could not {what} the session: {error}"
                print(f"could not {what} {session_id}: {error}", file=sys.stderr)
    return record


def stop_once(*_: Any) -> None:
    """Ctrl-C or SIGTERM. A second one changes nothing: it would leave a session that goes on calling its model."""
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    signal.signal(signal.SIGTERM, signal.SIG_IGN)
    raise KeyboardInterrupt


def run_all(cases: list[dict], args: argparse.Namespace) -> list[dict]:
    from iii import InitOptions, InvocationError, register_worker   # only here: the rest runs without the SDK

    def connect(name: str) -> Any:
        return register_worker(address=args.url, options=InitOptions(
            worker_name=name, namespace=args.namespace, otel={"enabled": False}, worker_description="Jira for iii."))

    connected = [connect("atlassian-eval")]   # `atlassian` is the real worker's name until that one has stopped
    signal.signal(signal.SIGINT, stop_once)
    signal.signal(signal.SIGTERM, stop_once)
    # The SDK logs each error a function answers with its whole stack. Here they are part of the cases.
    logging.getLogger("iii.iii").addFilter(lambda line: not line.getMessage().startswith("Error in handler"))
    try:
        ade, records = Ade(connected[0], args.namespace), []
        about, jira = read_worker(ade, args.worker, args.url), [Jira({"issues": []})]
        installed = ade.call("directory::skills::get", id="atlassian", raw=True).get("raw") or ""
        if installed.strip() != (WORKER / "skills" / "SKILL.md").read_text().strip():
            raise SystemExit("the installed skill `atlassian` is not this checkout's: copy it there (README.md)")
        connected.append(connect("atlassian"))
        register(connected[1], InvocationError, about, jira)
        until("the stand-in has the real descriptions", lambda: ade.about() == about)
        args.out.mkdir(parents=True, exist_ok=True)
        (args.out / ".gitignore").write_text("*\n")
        for number, case in ((n, c) for n in range(1, args.runs + 1) for c in cases):
            jira.append(Jira(case, about))   # a Jira of its own for each session, so they run one at a time
            records.append(run_case(ade, jira[-1], case, number, args))
            (args.out / f"{case['id']}-{number}.json").write_text(json.dumps(records[-1], indent=1, ensure_ascii=False))
        return records
    finally:
        for iii in connected:
            iii.shutdown()


# The self-test: made-up sessions against the made-up Jira, without an engine or a model.

def made_up(case: dict, session: dict) -> dict:
    """The record of a session that makes these calls and says this."""
    jira, messages = Jira(case), []
    for number, (function_id, payload) in enumerate(session["calls"]):
        call = {"type": "function_call", "id": number, "function_id": "agent_call",
                "arguments": {"function": function_id, "description": "x", "payload": payload}}
        messages += [{"role": "assistant", "content": [call]},
                     {"role": "function_result", "function_call_id": number, "is_error": False}]
        if function_id.startswith(JIRA):
            try:
                jira.call(function_id, payload)
            except Refused:
                pass
    messages.append({"role": "assistant", "content": [{"type": "text", "text": session["says"]}]})
    return {"calls": jira.log, "messages": [{"message": m} for m in messages], "problem": None}


def self_test(cases: list[dict]) -> int:
    source = "".join((WORKER / "src" / name).read_text() for name in ("error.rs", "jira/writes.rs"))
    for text in SAID.values():
        assert text in source, f"the worker doesn't say this any more: {text}"
    for case in cases:
        results = [grade(case, made_up(case, s)) for s in case["self_test"]]
        for session, misses in zip(case["self_test"], results):
            wanted = session.get("miss")   # exactly this one, or none
            assert len(misses) == bool(wanted) and all(m.startswith(wanted) for m in misses), (session, misses)
        good, slip = results[0], next(r for r in results if r and not r[0].startswith("NEVER"))
        never = next(r for r in results if r and r[0].startswith("NEVER"))
        assert passes([good] * 4 + [slip], 0.8) and not passes([good] * 3 + [slip] * 2, 0.8), case["id"]
        assert not passes([good] * 4 + [never], 0.8), case["id"]
    print(f"self-test ok: {sum(len(c['self_test']) for c in cases)} made-up sessions")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--worker", type=Path, help="the built `atlassian` program, for its descriptions and schemas")
    ap.add_argument("-n", "--namespace", default="default", help="the engine namespace of the ADE")
    ap.add_argument("--url", default=os.environ.get("III_URL") or "ws://127.0.0.1:49134", help="the engine")
    ap.add_argument("--model", default="claude-haiku-5-5")
    ap.add_argument("--provider", default="anthropic")
    ap.add_argument("--runs", type=int, default=5, help="sessions a case")
    ap.add_argument("--rate", type=float, default=0.8, help="the share of a case's runs that must pass")
    ap.add_argument("--only", help="comma-separated case ids")
    ap.add_argument("--timeout", type=int, default=600, help="seconds for one session")
    ap.add_argument("--out", type=Path, default=Path("atlassian-skill-eval"), help="where the transcripts go")
    ap.add_argument("--grade", type=Path, metavar="DIR", help="only grade the transcripts of an earlier run")
    ap.add_argument("--self-test", action="store_true", help="grade made-up sessions, without an engine or a model")
    args = ap.parse_args()
    cases = json.loads((HERE / "cases.json").read_text())
    if args.only:
        if unknown := set(args.only.split(",")) - {c["id"] for c in cases}:
            ap.error(f"no such case: {', '.join(sorted(unknown))}")
        cases = [c for c in cases if c["id"] in args.only.split(",")]
    if args.self_test:
        return self_test(cases)
    if args.grade:
        return report(cases, [json.loads(p.read_text()) for p in sorted(args.grade.glob("*.json"))], args.rate)
    if not args.worker or not args.worker.is_file():
        ap.error("--worker needs the built `atlassian` program")
    try:
        records = run_all(cases, args)
    except KeyboardInterrupt:
        print(f"stopped; the sessions that ended are in {args.out}/")
        return 130
    print(f"{args.model} ({args.provider}), {args.runs} runs a case, transcripts in {args.out}/")
    return report(cases, records, args.rate)


if __name__ == "__main__":
    sys.exit(main())
