"""The acp worker in Rust and the one in iii as an editor sees them: the same lines in, and every line out. The agent is `tests/brain`.
III_ENGINE_BIN; III_BINS: a folder with `iii-acp` (the original) and `state`. Build `tests/brain` and this worker before."""
import json, os, queue, re, subprocess, sys, threading, time
here = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, here + "/../../../scripts/beside")
from mesh import Mesh, both, bins, plain, tell
def ask(method, **params): return {"method": method, "params": params}
def note(method, **params): return {"note": method, "params": params}
def prompt(text, **more): return ask("session/prompt", sessionId="S", prompt=[{"type": "text", "text": text}, *more.get("more", [])])
NEW = ask("session/new", cwd="/w", mcpServers=[])
# A case has a program of its own. Its arguments come first, then lines and milliseconds; S is the session that `session/new` gave. {"again": [..]} starts another program.
BRAIN = ["--brain-fn", "brain::run", "--brain-stop-fn", "brain::stop"]
cases = {
    "before initialize": [[], NEW, "no json", "", ask("x/y"), ask("initialize", protocolVersion=1), ask("x/y"), ask("session/new"), ask("session/prompt"), ask("authenticate", methodId="x")],
    "an echo": [[], ask("initialize", protocolVersion=1, clientCapabilities={}), NEW, prompt("a b  c"), ask("session/list"), ask("session/set_mode", sessionId="S", modeId="code"), ask("session/set_mode", sessionId="S", modeId="nope"), ask("session/set_config_option", sessionId="S", configId="think", value="high"), ask("session/list"), ask("session/close", sessionId="S"), ask("session/list"), prompt("x")],
    "an agent": [BRAIN, ask("initialize", protocolVersion=1), NEW, prompt("now talk"), prompt("now mixed"), prompt("a tool"), prompt("a long"), prompt("nothing"), prompt("a broken"), prompt("with talk", more=[{"type": "resource", "resource": {"uri": "file:///x", "text": "inside talk"}}])],
    "stopped": [BRAIN, ask("initialize", protocolVersion=1), NEW, {"later": prompt("be slow")}, 700, prompt("more"), ask("session/close", sessionId="S"), note("session/cancel", sessionId="S"), 1500, prompt("now talk")],
    "no such agent": [["--brain-fn", "nobody::run"], ask("initialize", protocolVersion=1), NEW, prompt("hi")],
    "another program": [BRAIN, ask("initialize", protocolVersion=1), NEW, prompt("now talk"), ask("session/set_mode", sessionId="S", modeId="plan"), {"again": BRAIN}, ask("initialize", protocolVersion=1), prompt("x"), ask("session/load", sessionId="S", cwd="/v", mcpServers=[]), prompt("now talk"), ask("session/resume", sessionId="S", cwd="/u", mcpServers=[]), ask("session/list"), ask("session/load", sessionId="nope", cwd="/", mcpServers=[])],
    "wrong arguments": [["--model"], 300], "an old option": [["--use-canonical-brain"], 300],
}
wanted = {n: cases[n] for n in (sys.argv[1:] or cases)}
class Editor:
    def __init__(s, m, args):
        command = [bins + "/iii-acp", "--engine-url", m.url] if m.kind == "original" else [here + "/../build/acp"]
        s.p = subprocess.Popen(command + args, env=m.env | {"III_URL": m.url, "HOME": m.d + "/home"}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=open(m.d + "/acp.log", "a"), text=True, bufsize=1)
        s.lines = queue.Queue(); threading.Thread(target=lambda: [s.lines.put(json.loads(l)) for l in s.p.stdout], daemon=True).start()
    def say(s, line):
        try: s.p.stdin.write(line + "\n"); s.p.stdin.flush()
        except OSError: pass
    def heard(s, until, within=15):
        """All lines up to the answer to `until`, or what comes in this time."""
        got = []; end = time.time() + within
        while time.time() < end:
            try: got.append(s.lines.get(timeout=max(end - time.time(), .01)))
            except queue.Empty: break
            if until is not None and got[-1].get("id") == until: return got
        return got + ([{"never": until}] if until is not None else [])
def play(kind, out):
    m = Mesh(kind)
    try:
        m.native("state"); m.start("brain", [here + "/brain/build/brain"]); m.wait_for("state", "state::get", {"scope": "x", "key": "y"}); m.wait_for("brain", "brain::stop", {"session_id": "x"})
        for name, (args, *steps) in wanted.items():
            e = Editor(m, args); session = "S"; n = 0; said = out[name] = []
            def line(step, key):
                q = {"jsonrpc": "2.0", "method": step.get("method") or step["note"], "params": step["params"]}
                return json.dumps(q if "note" in step else q | {"id": key}).replace('"S"', json.dumps(session))
            for step in steps:
                n += 1
                if isinstance(step, int): said.append(e.heard(None, step / 1000)); continue
                if isinstance(step, str): e.say(step); said.append(e.heard(None, .3)); continue
                if "again" in step: e.p.stdin.close(); e.p.wait(10); e = Editor(m, step["again"]); continue
                if "later" in step: e.say(line(step["later"], n)); continue
                e.say(line(step, n))
                if "note" in step: continue
                got = e.heard(n); said.append(got)
                if step["method"] == "session/new" and "result" in got[-1]: session = got[-1]["result"]["sessionId"]
            e.p.stdin.close()
            try: said.append({"ended": e.p.wait(10) == 0})
            except subprocess.TimeoutExpired: said.append({"ended": "never"}); e.p.kill()
            out[name] = json.loads(re.sub(r"sess_[0-9a-f-]+|sess_ID", "SESSION", json.dumps(plain(said, ("created_at_ms", "updated_at_ms", "last_activity_ms")))))
    finally: m.end(); out["(logs)"] = m.logs()
# What does not fit is told in the words of each.
KNOWN = [{"original": f"{x}: {was}", "iii": f"{x}: {now}"} for x, was, now in (("parse error", "expected ident at line 1 column 2", "the line is no JSON"), ("invalid params", "missing field `cwd`", "`cwd` is missing"), ("invalid params", "missing field `sessionId`", "`sessionId` is missing"))]
a, b = both(play)
tell("acp", wanted, a, b, KNOWN)
