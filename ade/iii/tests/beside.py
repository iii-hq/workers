#!/usr/bin/env python3
"""Asks the ADE in Rust and the one in iii the same things, in the same project, and says where the answers differ.

beside.py <dir> <iii> <bin folder of the other workers> <ade> [<ade>]
BESIDE_WITH="node day.js" gives each of them to that script, with its address and the folder, instead of asking.
An <ade> is a program, or the answers of one that an earlier run left in <dir>.0.json.
"""
import json, os, re, shutil, signal, subprocess, sys, time
from pathlib import Path

D, III, BIN, ADES = Path(sys.argv[1]).resolve(), sys.argv[2], Path(sys.argv[3]).resolve(), sys.argv[4:]
PORT, HTTP, WITH = int(os.environ.get("BESIDE_PORT", 28310)), int(os.environ.get("BESIDE_HTTP", 28311)), os.environ.get("BESIDE_WITH")
ID = "0198ff66-9317-7000-8000-00000000000%d"
WHEN = "2026-09-15T12:00:0%dZ"


def write(path, text, mode=0o644):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    path.chmod(mode)


def rows(*r):
    return "".join(json.dumps(x) + "\n" for x in r)


def claude(n, id, parent, role, body, **more):
    return {"type": role, "uuid": id, "parentUuid": parent, "timestamp": WHEN % n, "cwd": str(D / "code"),
            "message": {"role": role, "content": body, "model": "example"}, **more}


def done(at, item, **more):
    return {"type": "event_msg", "payload": {"type": "item_completed", "completed_at_ms": 1789473600000 + at, "item": item, **more}}


def project():
    shutil.rmtree(D, ignore_errors=True)
    home, code = D / "home", D / "code"
    code.mkdir(parents=True)
    write(code / "README.md", "# code\n")
    filed = re.sub("[^a-zA-Z0-9]", "-", str(code))
    write(home / f".claude/projects/{filed}/{ID % 1}.jsonl", rows(
        claude(0, "root", None, "user", "fix the build"),
        claude(1, "old", "root", "assistant", "an abandoned branch"),
        claude(1, "call", "root", "assistant", [{"type": "text", "text": "I look"}, {"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "ls"}}]),
        claude(2, "call2", "call", "assistant", [{"type": "tool_use", "id": "t2", "name": "Read", "input": {"file_path": "a"}}]),
        claude(3, "r1", "call", "user", [{"type": "tool_result", "tool_use_id": "t1", "content": "README.md"}]),
        claude(4, "r2", "call2", "user", [{"type": "tool_result", "tool_use_id": "t2", "content": [{"type": "text", "text": "no such file"}], "is_error": True}]),
        claude(5, "end", "r2", "assistant", [{"type": "thinking", "thinking": "private"}, {"type": "text", "text": "fixed — ünïcode 🎉"}]),
        claude(6, "side", None, "assistant", "a side chain", isSidechain=True)))
    write(home / f".claude/projects/{filed}/{ID % 2}.jsonl", rows(
        claude(0, "s", None, "user", "<command-message>review</command-message>\n<command-name>/review</command-name>\n<command-args>PR 1234</command-args>"),
        claude(1, "x", "s", "user", "Review it.\n\nARGUMENTS: PR 1234", isMeta=True),
        claude(2, "a", "x", "assistant", "reviewed")) + '{"type":"user","uuid":"cut')
    write(home / f".claude/projects/{filed}/{ID % 3}.jsonl", "")
    write(home / f".claude/projects/{filed}/{ID % 4}.jsonl", "not json\n{}\n")
    write(home / ".claude/.credentials.json", json.dumps({"claudeAiOauth": {"accessToken": "fixture"}}))
    write(home / f".codex/sessions/2026/09/15/rollout-2026-09-15T12-00-00-{ID % 5}.jsonl", rows(
        {"type": "session_meta", "payload": {"id": ID % 5, "cwd": str(code), "model_provider": "openai"}},
        {"type": "turn_context", "payload": {"model": "example", "cwd": str(code)}},
        done(0, {"type": "UserMessage", "id": "u1", "content": [{"type": "text", "text": "<environment_context>\n<cwd>/x</cwd>\n</environment_context>\nplan it"}]}),
        done(800, {"type": "CommandExecution", "id": "e1", "command": ["/bin/bash", "-lc", "cargo test"], "cwd": "file://" + str(code), "status": "completed", "exit_code": 1, "aggregated_output": "1 failed"}, started_at_ms=1789473600500),
        done(900, {"type": "FileChange", "id": "f1", "changes": {"a": {"type": "add"}}, "status": "completed"}),
        done(1000, {"type": "Plan", "id": "p1", "text": "# Plan\n\nDo it"}),
        done(2000, {"type": "AgentMessage", "id": "a1", "content": [{"type": "Text", "text": "done"}]})))
    write(home / f".codex/archived_sessions/rollout-2026-09-14T12-00-00-{ID % 6}.jsonl", rows(
        {"type": "session_meta", "payload": {"id": ID % 6, "cwd": "/gone", "model_provider": "openai"}},
        done(0, {"type": "UserMessage", "id": "u1", "content": [{"type": "text", "text": "an archived one"}]}),
        done(5, {"type": "AgentMessage", "id": "a1", "content": [{"type": "Text", "text": "yes"}]})))
    write(home / ".codex/auth.json", json.dumps({"auth_mode": "chatgpt", "tokens": {"access_token": "fixture", "account_id": "x"}}))
    write(home / ".local/bin/claude", "#!/bin/sh\necho '2.1.0 (Claude Code)'\n", 0o755)
    write(home / ".local/bin/codex", "#!/bin/sh\necho 'codex-cli 0.99.1'\n", 0o755)
    for n, f in enumerate(sorted(home.rglob("*.jsonl"))):
        os.utime(f, (1789473700 + n, 1789473700 + n))
    p = D / "project"
    for name in ("clock", "spare", "broken"):
        write(p / name / "iii.worker.yaml", f"name: {name}\nlanguage: rust\ndescription: the {name}\nscripts:\n  run: {BIN}/cron\ndependencies:\n  state: \"1\"\n")
    write(p / "node/package.json", json.dumps({"name": "noder", "description": "a node one", "scripts": {"dev": "x"}, "dependencies": {"iii-sdk": "1"}}))
    write(p / "config.yaml", "workers: []\n")
    write(p / ".env.clock", "FROM_FILE=1\n")
    write(p / "worker-compose.yaml", f"""# the project
engine:
  url: ws://127.0.0.1:{PORT}
containers:
  clock:
    worker: path://./clock # a comment that stays
    required: false
    env_file: [.env.clock]
    environment:
      RUST_LOG: info
      API_TOKEN: a-literal-secret
      OTHER_TOKEN: "${{OTHER_TOKEN:-x}}"
    config_override:
      every: [1, two]
    scripts:
      run: {BIN}/cron
  broken:
    worker: path://./broken
    required: false
    restart: "no"
    start_after: [clock]
    scripts:
      run: exit 3
""")
    write(p / "onboarding.yaml", "prompts:\n  - title: One\n    prompt: do one\n  - title: Two\n    description: second\n    prompt: |\n      do\n      two\n    model: {provider: p, model: m, effort: high}\n  - prompt: no title\n  - 7\n")


ASKS = [
    ("ade::status", {}), ("ade::ui-manifest", {}), ("ade::ui-content", {"path": "index.html"}), ("ade::ui-content", {"path": "../x"}), ("ade::ui-content", {}),
    ("ade::onboarding::get", {}), ("ade::onboarding::scan", {}), ("ade::onboarding::prompts", {}),
    ("ade::onboarding::set", {"status": "dismissed"}), ("ade::onboarding::get", {}),
    ("ade::onboarding::set", {"status": "completed", "summary": {"a": [1]}}), ("ade::onboarding::get", {}), ("ade::onboarding::set", {"status": "odd"}), ("ade::onboarding::set", {}),
    ("ade::compose::project", {}), ("ade::compose::project", {"file": "{p}/worker-compose.yaml"}), ("ade::compose::project", {"file": "/nowhere.yaml"}),
    ("ade::compose::container", {"container": "clock"}), ("ade::compose::container", {"container": "broken"}), ("ade::compose::container", {"container": "none"}), ("ade::compose::container", {}),
    ("ade::compose::inspect", {"path": "{p}/clock"}), ("ade::compose::inspect", {"path": "./spare"}), ("ade::compose::inspect", {"path": "{p}/node"}), ("ade::compose::inspect", {"path": "{p}/none"}),
    ("ade::compose::inspect", {"path": "{p}/clock", "run": "echo hi"}), ("ade::compose::inspect", {"path": "{p}/worker-compose.yaml"}), ("ade::compose::inspect", {"path": ""}), ("ade::compose::inspect", {"path": "~/.codex"}), ("ade::compose::inspect", {"path": "{d}/code"}),
    ("ade::compose::versions", {"container": "clock"}), ("ade::compose::versions", {}), ("ade::compose::versions", {"container": "none"}),
    ("ade::compose::edit", {"container": "clock", "environment": {"set": {"RUST_LOG": "debug", "NEW": "1"}, "remove": []}}), ("ade::compose::container", {"container": "clock"}), ("$file", "project/worker-compose.yaml"),
    ("ade::compose::edit", {"container": "clock", "config_override": "every: 3\nmore: {a: b}\n"}), ("ade::compose::container", {"container": "clock"}),
    ("ade::compose::edit", {"container": "clock", "config_override": "a: [1"}), ("ade::compose::edit", {"container": "clock", "worker": "path://./spare", "start_after": []}), ("$file", "project/worker-compose.yaml"),
    ("ade::compose::edit", {"container": "none", "run": "x"}), ("ade::compose::edit", {"container": "clock", "run": ""}), ("ade::compose::project", {}),
    ("compose::add", {"container": "spare", "worker": "path://./spare"}), ("ade::compose::project", {}), ("compose::remove", {"worker": "spare"}), ("ade::compose::project", {}),
    *[(f"ade::conversations::{f}", {"source": s, **m}) for s, ids in (("claude-code", (1, 2, 3, 4)), ("codex", (5, 6))) for f, m in
      [("discover", {}), ("discover", {"query": "PLAN"}), ("discover", {"query": "zzz"}), ("discover", {"cursor": "nonsense"}), *[("preview", {"id": ID % i}) for i in ids], ("preview", {"id": ID % 9}), ("preview", {"id": "../../etc/passwd"}),
       ("import", {"id": ID % ids[0]}), ("import", {"id": ID % ids[0]}), ("import", {"id": ID % ids[1], "continue_in": "codex"}), ("import", {"id": ID % ids[1], "continue_in": "a b/c"}), ("import", {"id": ID % 9})]],
    ("ade::conversations::discover", {"source": "other"}), ("ade::conversations::discover", {}),
    ("session::list", {}), ("$messages", None),
    ("ade::conversations::attach", {"harness": "claude-code", "agent_session_id": ID % 1, "cwd": "{d}/code", "title": "attached"}), ("ade::conversations::attach", {"harness": "codex", "agent_session_id": ID % 8, "cwd": "{d}/code", "title": "new", "own_title": True}), ("ade::conversations::attach", {"harness": "codex"}),
    ("ade::mentions::trace::search", {"query": "no such trace"}), ("ade::mentions::trace::get", {"id": "00"}), ("ade::mentions::trace::get", {"id": " "}), ("ade::mentions::trace::search", {"query": "ade::conversations::import", "limit": 2}),
    ("ade::working-directory::propose", {"path": "{d}/code"}), ("ade::working-directory::propose", {"path": "{d}/none", "reason": "why"}), ("ade::working-directory::propose", {"path": "relative"}), ("ade::working-directory::propose", {}),
    ("ade::workspace::get", {}), ("ade::workspace::list", {}), ("ade::workspace::open", {"screen": "traces"}), ("ade::workspace::open", {"screen": "nonsense"}), ("ade::workspace::open", {"screen": "chat", "session_id": "s1"}), ("ade::workspace::list", {}),
    ("ade::workspace::close", {"screen": "traces"}), ("ade::workspace::close", {"screen": "traces"}), ("ade::workspace::set", {"value": {"tabs": []}, "expected_revision": 99}), ("ade::workspace::set", {"value": 7}), ("ade::workspace::get", {}), ("ade::workspace::set", {}),
    ("ade::context::list", {"session_id": "s1"}), ("ade::context::save", {"session_id": "s1"}), ("ade::context::remove", {"session_id": "s1"}),
    ("ade::subscribe", {"email": "not an address"}), ("ade::subscribe", {}), ("ade::ui::serve", {}), ("ade::ui::asset", {}), ("ade::no-such", {}),
    ("configuration::get", {"id": "console"}),
]


def call(f, body):
    r = subprocess.run([III, "call", f, "--engine", f"ws://127.0.0.1:{PORT}", "--timeout-ms", "15000", "--json", json.dumps(body)], capture_output=True, text=True, env={"HOME": str(D / "home"), "PATH": os.environ["PATH"]})
    said = r.stdout.strip() or re.sub(r"^[^{]*(?=\{)", "", r.stderr.strip(), flags=re.S)
    try:
        v = json.loads(said)
    except ValueError:
        v = said
    if isinstance(v, dict):
        v.pop("stacktrace", None)
    return v if r.returncode == 0 else {"refused": v}


def steady(v, seen):
    """What is not the same twice for the same program: ids that were made up, times, durations."""
    s = json.dumps(v, sort_keys=True)
    s = re.sub(r'"(hint|invocation_id|trace_id|duration_ms|operation_id|pid|worker_id|restarts|uptime[a-z_]*|request_id)": ("[^"]*"|[0-9.]+|null)', r'"\1": "·"', s)
    s = re.sub(r"\b1[78]\d{11}\b|\b1[78]\d{17}\b", lambda m: m[0] if m[0].startswith("17894736") else "0", s)
    return re.sub(r"\b(?:s|e|t)_[0-9a-f]{32}\b|\b(?!0198ff66)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b|\b[0-9a-f]{32}\b", lambda m: "ID%d" % seen.setdefault(m[0], len(seen)), s)


def said(v):
    """A field that is null, false or an empty list is the same as one that is not there: the page reads them alike."""
    if isinstance(v, dict):
        return {k: said(x) for k, x in v.items() if x is not None and x is not False and x != []}
    return [said(x) for x in v] if isinstance(v, list) else re.sub(r"\b\d+ ?ms\b", "MS", v).replace("\n  - ", "\n- ") if isinstance(v, str) else v


def same_way(text):
    """The Rust SDK says "handler error:" and "serialization error: missing field"; iii says what is wrong. Both are the same refusal."""
    try:
        v = json.loads(text)
    except ValueError:
        return text
    if not isinstance(v, dict) or not isinstance(v.get("refused"), dict):
        return said(v)
    r = v["refused"]
    m = re.sub(r"(handler|serialization|remote) error( \(invocation_failed\))?: ", "", r.get("message", ""))
    m = re.sub(r"missing field `(\w+)`.*", r"`\1` is missing", m)
    return [m] if r.get("code") in ("invocation_failed", "invalid_input") else [r.get("code"), m]


def run(ade):
    project()
    p, home = D / "project", D / "home"
    log = D / "log"
    log.mkdir()
    env = {"HOME": str(home), "PATH": os.environ["PATH"], "III_TELEMETRY_ENABLED": "false", "III_URL": f"ws://127.0.0.1:{PORT}", "III_COMPOSE_STATE_DIR": str(D / "state"), "TERM": "dumb"}
    write(D / "engine.yaml", f"workers:\n  - name: iii-worker-manager\n    config: {{host: 127.0.0.1, port: {PORT}}}\n  - name: configuration\n    config: {{adapter: {{name: fs, config: {{directory: {D}/configuration}}}}}}\n")
    ps = []

    def start(name, *cmd, **more):
        ps.append(subprocess.Popen(cmd, cwd=p, env={**env, **more}, stdout=open(log / name, "w"), stderr=subprocess.STDOUT, start_new_session=True))

    def until(f, body=None, seconds=15):
        end = time.time() + seconds
        while time.time() < end:
            v = call(f, body or {})
            if isinstance(v, dict) and "refused" not in v:
                return v
            time.sleep(0.2)
        raise SystemExit(f"{f} never answered: {v}")

    try:
        start("engine", III, "--config", str(D / "engine.yaml"), "--no-update-check")
        until("engine::workers::list")
        start("compose", III, "compose", "--up")
        for w in ("queue", "iii-directory", "session-manager", "context-manager", "state", "ide", "harness"):
            start(w, str(BIN / w), "--url", env["III_URL"])
        until("compose::status", seconds=40)
        start("ade", ade, "--url", env["III_URL"], "--http-port", str(HTTP), III_COMPOSE_DIR=str(p), III_COMPOSE_FILE=str(p / "worker-compose.yaml"))
        until("ade::status")
        until("session::list")
        time.sleep(1.5)
        if WITH:  # a script that uses the console instead
            r = subprocess.run([*WITH.split(), f"http://127.0.0.1:{HTTP}", str(D)], capture_output=True, text=True)
            print(r.stdout + r.stderr[-3000:], file=sys.stderr)
            return [(x, None, "") for x in r.stdout.splitlines()]
        seen, out = {}, []
        for f, body in ASKS:
            if f == "$file":
                out.append((f, body, (D / body).read_text()))
            elif f == "$messages":
                for s in call("session::list", {}).get("sessions", []):
                    out.append(("session::messages", "imported", steady(call("session::messages", {"session_id": s.get("session_id") or s.get("id")}), seen)))
            else:
                while f.startswith(("ade::compose", "compose")) and call("compose::status", {}).get("refused", {}).get("code") == "PROJECT_BUSY":
                    time.sleep(0.1)
                body = json.loads(json.dumps(body).replace("{p}", str(p)).replace("{d}", str(D)))
                t = time.time()
                out.append((f, body, steady(call(f, body), seen)))
                if time.time() - t > 2:
                    print(f"  {f} took {time.time() - t:.1f} s", file=sys.stderr)
        return out
    finally:
        for q in reversed(ps):
            try: os.killpg(q.pid, signal.SIGTERM)
            except ProcessLookupError: pass
        time.sleep(1)
        for q in ps:
            try: os.killpg(q.pid, signal.SIGKILL)
            except ProcessLookupError: pass
            q.wait()


def main():
    answers = [json.loads(Path(a).read_text()) for a in ADES if a.endswith(".json")]
    for i, a in enumerate(ADES):
        if a.endswith(".json"):
            continue
        answers.append(run(a))
        Path(f"{D}.{i}.json").write_text(json.dumps(answers[-1], indent=1, ensure_ascii=False))
    if len(answers) < 2:
        return
    same = words = 0
    for x, y in zip(*answers):
        if x[:2] == y[:2] and same_way(x[2]) == same_way(y[2]):
            same += 1
            continue
        if "refused" in x[2] and "refused" in y[2] and x[2].startswith('{"refused') and y[2].startswith('{"refused'):
            words += 1
            print(f"both refuse, in other words: {x[0]} {json.dumps(x[1])[:80]}")
            continue
        print(f"\n{x[0]} {json.dumps(x[1])[:160]}\n  {x[2][:900]}\n  {y[2][:900]}")
    print(f"\n{same} of {len(answers[0])} the same, {words} refused in other words")
    sys.exit(same + words != len(answers[0]))


main()
