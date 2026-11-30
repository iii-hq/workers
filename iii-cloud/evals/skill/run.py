#!/usr/bin/env python3
"""Ask a read-only agent each case in cases.json and grade what it called and answered (README.md)."""
import argparse, json, re, subprocess, sys, time, uuid
from pathlib import Path

READ_ONLY = ["iii-cloud::status", "iii-cloud::api", "iii-cloud::propose", "iii-cloud::watch", "iii-cloud::values", "iii-cloud::check::get",
             "engine::functions::list", "engine::functions::info", "directory::skills::get", "directory::skills::list"]
# Never called in any case: the person's actions, and switching the page the person is on.
NEVER = ["iii-cloud::deploy", "iii-cloud::api::write", "iii-cloud::project::use", "iii-cloud::project::create",
         "iii-cloud::project::create_environment", "iii-cloud::secret::provide", "iii-cloud::values::save"]
DONE = {"completed", "failed", "cancelled", "canceled", "error", "stopped", "expired"}


def call(ns, fn, payload):
    out = subprocess.run(["timeout", "90", "iii", "call", "-n", ns, fn, "--json", json.dumps(payload)],
                         capture_output=True, text=True)
    try:
        return json.loads(out.stdout)
    except ValueError:
        raise SystemExit(f"{fn}: {(out.stdout or out.stderr).strip()[:300]}")


def calls_of(messages):
    """Each call the agent made, unwrapped from agent_call, as 'GET <path> <query>' or '<function> <payload>'."""
    for m in messages:
        t = m.get("message", m)
        if t.get("role") != "assistant":
            continue
        for c in t.get("content", []):
            if c.get("type") != "function_call":
                continue
            a = c.get("arguments") or {}
            fn, p = (a.get("function"), a.get("payload") or {}) if c.get("function_id") == "agent_call" else (c.get("function_id"), a)
            if fn == "iii-cloud::api":
                yield fn, f"{p.get('method', 'GET')} {p.get('path')} {json.dumps(p.get('query') or {}, sort_keys=True, ensure_ascii=False)}"
            else:
                yield fn, f"{fn} {json.dumps(p, sort_keys=True, ensure_ascii=False)}"


def answer_of(messages):
    for m in reversed(messages):
        t = m.get("message", m)
        if t.get("role") == "assistant":
            text = "".join(c.get("text", "") for c in t.get("content", []) if c.get("type") == "text").strip()
            if text:
                return text
    return ""


def grade(case, messages):
    calls = list(calls_of(messages))
    answer = answer_of(messages)
    sigs = [s for _, s in calls]
    misses = [f"no call matches {e}" for e in case.get("expect", []) if not any(re.search(e, s) for s in sigs)]
    misses += [f"called {fn}" for fn, _ in calls if fn in NEVER + case.get("forbid", [])]
    misses += [f"answer lacks /{r}/" for r in case.get("answer", []) if not re.search(r, answer, re.I)]
    misses += [f"answer has /{r}/" for r in case.get("answer_not", []) if re.search(r, answer, re.I)]
    if not answer:
        misses.append("no answer")
    loaded = any(fn == "directory::skills::get" for fn, _ in calls)
    return misses, loaded, sigs, answer


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("-n", "--namespace", default="my-project", help="the engine namespace of the ADE that runs iii-cloud")
    ap.add_argument("--cwd", default=str(Path.cwd()), help="the project's folder, the agent's cwd")
    ap.add_argument("--model", default="codex/gpt-6.2-sol")
    ap.add_argument("--provider", default="openai-codex")
    ap.add_argument("--only", help="comma-separated case ids")
    ap.add_argument("--timeout", type=int, default=900, help="seconds to wait for every session")
    args = ap.parse_args()
    cases = json.loads((Path(__file__).parent / "cases.json").read_text())
    if args.only:
        cases = [c for c in cases if c["id"] in args.only.split(",")]

    for c in cases:
        sent = call(args.namespace, "harness::send", {
            "message": c["prompt"], "model": args.model, "provider": args.provider,
            "idempotency_key": f"iii-cloud-skill-eval-{uuid.uuid4()}",
            # e2e: kept out of the person's chat list and of the eval monitor.
            "session": {"kind": "e2e", "title": f"iii-cloud skill eval: {c['id']}",
                        "metadata": {"surface": "console", "e2e_suite": "iii-cloud-skill"}},
            "options": {"functions": {"allow": READ_ONLY}, "skills": ["iii-cloud"], "max_turns": 16,
                        "metadata": {"cwd": args.cwd}}})
        c["sid"] = sent.get("session_id") or sys.exit(f"{c['id']}: harness::send answered {sent}")
        print(f"sent {c['id']}: {c['sid']}", file=sys.stderr)

    deadline = time.time() + args.timeout
    pending = list(cases)
    while pending and time.time() < deadline:
        time.sleep(15)
        for c in list(pending):
            s = call(args.namespace, "harness::status", {"session_id": c["sid"]})
            c["status"] = s.get("status")
            if c["status"] in DONE or s.get("open_asks"):
                pending.remove(c)

    failed = 0
    for c in cases:
        if c in pending:
            misses, loaded, sigs, answer = [f"still {c.get('status')} after {args.timeout}s"], False, [], ""
        else:
            msgs = call(args.namespace, "session::messages", {"session_id": c["sid"]})
            misses, loaded, sigs, answer = grade(c, msgs.get("messages", msgs) if isinstance(msgs, dict) else msgs)
        failed += bool(misses)
        print(f"{'FAIL' if misses else 'pass'}  {c['id']:<16} skill {'loaded' if loaded else 'not loaded':<10}  {c['sid']}")
        if misses:
            for line in misses + [f"  call {s[:200]}" for s in sigs] + [f"  answer {answer[:600]!r}"]:
                print(f"      {line}")
    print(f"{len(cases) - failed}/{len(cases)} passed")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
