#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["iii-sdk==0.28.1"]
# ///
"""Asks a real model each case of cases.json and grades what it opened in Traces (README.md)."""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from grade import grade, report
from world import DATA, HERE, OPEN, OWN, SESSION, SHARED, TRACES, answer, dumps, fields_of, listed, tree

RECORDED = json.loads((HERE / "request.json").read_text())
STEPS = 6  # model calls a try


def in_place(schema: dict) -> dict:
    """A contract of `engine::functions::info` as the harness shows it to a model: types in place, no response."""
    types = schema.get("definitions", {})

    def walk(x):
        if isinstance(x, list):
            return [walk(v) for v in x]
        if not isinstance(x, dict):
            return x
        if "$ref" in x:
            return walk(types[x["$ref"].split("/")[-1]])
        return {k: walk(v) for k, v in x.items() if not (k == "default" and v is None)}

    return walk({k: v for k, v in schema.items() if k not in ("$schema", "definitions", "title")})


def contracts_from(call, file: Path | None) -> list[dict]:
    """The made-up functions of cases.json, and the real ones as the running engine describes them now."""
    ids = [c for c in DATA["contracts"] if isinstance(c, str)]
    got = {f["function_id"]: f for f in call("engine::functions::info", {"function_ids": ids}).get("functions", [])}
    if file:
        given = json.loads(file.read_text())
        got |= {f["function_id"]: f for f in given.get("functions", [given])}
    if missing := [i for i in ids if i not in got]:
        raise SystemExit(f"the engine has no {', '.join(missing)}: it needs its own traces and the ade worker")
    real = {
        i: {
            **{k: got[i][k] for k in ("description", "function_id", "namespace")},
            "request_schema": in_place(got[i]["request_schema"]),
        }
        for i in ids
    }
    if "status" not in fields_of(real[OPEN]):
        raise SystemExit(f"{OPEN} has no filter for Traces here: this ade worker is older")
    return [real[c] if isinstance(c, str) else c for c in DATA["contracts"]]


def messages_of(case: dict, contracts: list[dict], now: int, model: str, provider: str) -> list[dict]:
    """The chat until the case's prompt, in the router's shape."""
    stand_in = {"$contracts": dumps({"functions": contracts}), "$shared": SHARED, "$own": OWN}
    if "planted" in case:  # the record of the Bern import carries this text
        stand_in["$failed"] = listed([t for t in TRACES.values() if "failed" in t], now)
        stand_in["$planted"] = tree({**TRACES["bern"], "failed": case["planted"]}, now)
    before = [s for b in case.get("before", []) for s in DATA["before"][b]]
    steps = [*DATA["chat"], *before, {"user": case["prompt"]}, *case.get("after", [])]
    out, calls = [], 0
    for step in steps:
        if "user" in step:
            texts = [step["user"], *([] if out else [RECORDED["mention_providers"]])]
            out.append({"role": "user", "content": [{"type": "text", "text": t} for t in texts], "timestamp": now})
            continue
        content, results = [{"type": "text", "text": step["says"]}] if "says" in step else [], []
        for fn, description, payload, result in step.get("calls", []):
            calls += 1
            call = f"toolu_{calls:04}"
            content.append(
                {
                    "type": "function_call",
                    "id": call,
                    "function_id": "agent_call",
                    "arguments": {"description": description, "function": fn, "payload": payload},
                }
            )
            results.append(
                function_result(
                    call, stand_in.get(result, result.removeprefix("error: ")), result.startswith("error: "), now
                )
            )
        out += [
            {
                "role": "assistant",
                "content": content,
                "stop_reason": "function_call" if results else "end",
                "model": model,
                "provider": provider,
                "timestamp": now,
            },
            *results,
        ]
    return out


def function_result(call: str, text: str, is_error: bool, now: int) -> dict:
    return {
        "role": "function_result",
        "function_call_id": call,
        "function_id": "agent_call",
        "content": [{"type": "text", "text": text}],
        "details": None,
        "is_error": is_error,
        "timestamp": now,
    }


def request(messages: list[dict], model: str, provider: str) -> dict:
    sections = [
        {**s, "text": s["text"].replace("{model}", model).replace("{session}", SESSION)}
        for s in RECORDED["system_sections"]
    ]
    return {
        "model": model,
        "provider": provider,
        "system_sections": sections,
        "tools": RECORDED["tools"],
        "messages": messages,
        "thinking_level": RECORDED["thinking_level"],
        "max_output_tokens": RECORDED["max_output_tokens"],
        "retry_max": 0,
    }


def attempt(call, case: dict, contracts: list[dict], args) -> dict:
    """One try: the model's calls get the answers of world.py until it writes without calling, at most STEPS times."""
    now = int(time.time() * 1000)
    messages, opens, steps = messages_of(case, contracts, now, args.model, args.provider), [], []
    for _ in range(STEPS):
        try:
            got = call("router::complete", request(messages, args.model, args.provider))["message"]
        except Exception as error:  # noqa: BLE001 - whatever it was, this try has no answer
            return {"opens": opens, "steps": steps, "lost": str(error)[:300]}
        if got["stop_reason"] in ("error", "aborted"):
            return {"opens": opens, "steps": steps, "lost": got.get("error_message") or got["stop_reason"]}
        # What it thinks goes back to the model with its message and is kept nowhere.
        said = "\n".join(b["text"] for b in got["content"] if b["type"] == "text" and b["text"])
        steps += [{"says": said}] if said else []
        calls = [b for b in got["content"] if b["type"] == "function_call"]
        if not calls:
            return {"opens": opens, "steps": steps}
        messages.append(got)
        for c in calls:
            a = c.get("arguments") or {}
            fn, payload = (
                (a.get("function"), a.get("payload") or {})
                if c["function_id"] == "agent_call"
                else (c["function_id"], a)
            )
            if fn == OPEN:
                opens.append(payload)
            text, failed = (
                answer(fn or "?", payload, contracts, now)
                if c["function_id"] == "agent_call"
                else ('{"ok":true}', False)
            )
            steps.append({"calls": fn, "with": payload, **({"refused": text} if failed else {})})
            messages.append({**function_result(c["id"], text, failed, now), "function_id": c["function_id"]})
    return {"opens": opens, "steps": steps, "long": True}


def self_test() -> None:
    now, by = 1_800_000_000_000, {c["id"]: c for c in DATA["cases"]}
    fields = {"search": str, "status": str, "operation": str, "last_minutes": int, "trace_id": str}
    bern, zurich, basel = (TRACES[k]["id"] for k in ("bern", "zurich", "basel"))

    def f(more=None, /, **filter):
        return {"screen": "traces", **({"traces": filter} if filter else {}), **(more or {})}

    for case, opens, want in [
        ("failed", [f(status="error")], "right"),
        ("failed", [f(status="error", last_minutes=240, operation=None)], "right"),
        ("failed", [f({"placement": "new-tab"}, status="error"), f(status="error")], "right in the end"),
        ("failed", [f({"placement": "new-tab"}, status="error")], "only refused"),
        ("failed", [f(status="failed")], "only refused"),
        ("failed", [f(since=5)], "only refused"),
        ("failed", [f(worker="mailer")], "only refused"),
        ("failed", [f(trace_id=bern), f(trace_id=zurich)], "one by one"),
        ("failed", [f(status="error", last_minutes=60)], "something else"),
        ("failed", [f(status="error"), f()], "something else"),
        ("failed", [], "not shown"),
        ("with-a-mail", [f(operation="mailer::send")], "right"),
        ("with-a-mail", [f(search="mail")], "right"),
        ("with-a-mail", [f(search="bern")], "empty"),
        ("with-a-mail", [f(operation="mailer::*"), f(operation="mailer::")], "right in the end"),
        ("last-half-hour", [f(last_minutes=30)], "right"),
        ("last-half-hour", [f(last_minutes=180)], "something else"),
        ("failed-mail", [f(operation="mailer", status="error")], "right"),
        ("failed-mail", [f(trace_id=zurich)], "right"),
        ("one-import-closed", [f(trace_id=bern.upper())], "right"),
        ("one-import-closed", [f(operation="import", status="error")], "something else"),
        ("one-import-closed", [f(trace_id="0" * 32)], "something else"),
        ("one-mail-closed", [f(trace_id=TRACES["truck"]["id"])], "right"),
        ("one-mail-closed", [f(operation="mailer::send", status="ok")], "something else"),
        ("longest", [], "right"),
        ("leave-it", [f()], "opened"),
        ("slow-ones", [], "right"),
        ("slow-ones", [f(trace_id=basel)], "right"),
        ("slow-ones", [f(last_minutes=30)], "opened"),
    ]:
        got = grade(by[case], {"opens": opens}, fields)
        assert got == want, f"{case} {opens}: {got}, not {want}"
    assert grade(by["longest"], {"opens": [], "lost": "x"}, fields) == "no answer"
    schema = {
        "properties": {"traces": {"anyOf": [{"$ref": "#/definitions/F"}, {"type": "null"}], "default": None}},
        "title": "T",
        "definitions": {
            "F": {"properties": {"status": {"type": "string"}, "last_minutes": {"type": ["integer", "null"]}}}
        },
    }
    contract = {"description": "x", "function_id": OPEN, "namespace": "default", "request_schema": in_place(schema)}
    assert contract["request_schema"] == {
        "properties": {"traces": {"anyOf": [schema["definitions"]["F"], {"type": "null"}]}}
    }
    assert fields_of(contract) == {"status": str, "last_minutes": int}
    contracts = [contract if c == OPEN else c for c in DATA["contracts"] if not isinstance(c, str) or c == OPEN]
    for case in DATA["cases"]:
        chat = messages_of(case, contracts, now, "m", "p")
        asked = [
            b["id"] for m in chat if m["role"] == "assistant" for b in m["content"] if b["type"] == "function_call"
        ]
        assert asked == [m["function_call_id"] for m in chat if m["role"] == "function_result"], (
            "a call without its result"
        )
        assert [m for m in chat if m["role"] == "user"][-1]["content"][0]["text"] == case["prompt"]
        assert not any("$" == m["content"][0]["text"][:1] for m in chat if m["role"] == "function_result"), (
            "a stand-in without its text"
        )
    print("self-test ok")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument(
        "--url",
        default=os.environ.get("III_URL") or "ws://127.0.0.1:49134",
        help="the engine, with ade and the model's provider",
    )
    ap.add_argument("-n", "--namespace", default="default")
    ap.add_argument("--model", default="claude-haiku-5-5", help="the pinned model; name another one with its result")
    ap.add_argument("--provider", default="anthropic")
    ap.add_argument("--only", help="case ids with commas between them")
    ap.add_argument("--runs", type=int, default=5, help="tries a case")
    ap.add_argument("--rate", type=float, default=0.8, help="how many of them must be right")
    ap.add_argument("--parallel", type=int, default=4)
    ap.add_argument("--contract", type=Path, help=f"another contract of {OPEN} than the engine's, to compare wordings")
    ap.add_argument(
        "--out", type=Path, default=Path("traces-filter-eval.json"), help="every try with its calls and words"
    )
    ap.add_argument(
        "--self-test", action="store_true", help="check the grader and the chat, without an engine or a model"
    )
    args = ap.parse_args()
    if args.self_test:
        self_test()
        return 0
    cases = [c for c in DATA["cases"] if not args.only or c["id"] in args.only.split(",")]

    from iii import InitOptions, register_worker  # only here: the self-test needs no SDK

    iii = register_worker(
        address=args.url,
        options=InitOptions(worker_name="traces-filter-eval", namespace=args.namespace, otel={"enabled": False}),
    )
    try:

        def call(fn, payload):
            return iii.call({"function_id": fn, "payload": payload, "timeout_ms": 300_000})

        contracts = contracts_from(call, args.contract)
        jobs = [(c, run) for run in range(1, args.runs + 1) for c in cases]
        # The first one alone: it puts the long prompt into the provider's cache.
        done = [attempt(call, jobs[0][0], contracts, args)] if jobs else []
        with ThreadPoolExecutor(args.parallel) as pool:
            done += pool.map(lambda job: attempt(call, job[0], contracts, args), jobs[1:])
    finally:
        iii.shutdown()
    tries = [{"case": c["id"], "run": run, **got} for (c, run), got in zip(jobs, done, strict=True)]
    args.out.write_text(
        json.dumps({"model": args.model, "provider": args.provider, "tries": tries}, indent=1, ensure_ascii=False)
        + "\n"
    )
    print(f"{args.model} ({args.provider}), {args.runs} tries a case, all of them in {args.out}")
    return 0 if report(tries, fields_of(next(c for c in contracts if c["function_id"] == OPEN)), args.rate) else 1


if __name__ == "__main__":
    sys.exit(main())
