#!/usr/bin/env python3
"""run.py <agent> [case..]: the same turns with the original of an agent and with the one in iii, each on an engine of its own, with a
program in fakes/ in place of the real agent. Says where they differ.
III_ENGINE_BIN, III_BINS (the originals: `<agent>`, `state`, `ide`); build the workers in iii first, with `iiic build`."""
import http.server, json, os, re, shutil, socket, sqlite3, subprocess, sys, tempfile, threading, time
here = os.path.dirname(os.path.abspath(__file__)); workers = os.path.abspath(here + "/../../../.."); bins = os.environ["III_BINS"]; iii = os.environ["III_ENGINE_BIN"]
# No key of the one who runs this, and no proxy: nothing here asks a real service.
env = {k: v for k, v in os.environ.items() if k in ("LANG", "TERM", "TMPDIR", "USER", "PYTHON")} | {"III_TELEMETRY_ENABLED": "false", "PATH": f"{here}/fakes:{bins}:{os.environ['PATH']}", "PI_OFFLINE": "1"}
CASES = json.load(open(here + "/cases.json"))
def plain(v):
    if isinstance(v, dict): return {k: "T" if k in ("timestamp", "updated_at_ms") and isinstance(x, int) else plain(x) for k, x in v.items()}
    if isinstance(v, list): return [plain(x) for x in v]
    if isinstance(v, str) and v[:1] == "{":
        try: return plain({"(text)": json.loads(v)})
        except ValueError: pass
    if isinstance(v, str): v = re.sub(r"\d{4}-\d\d-\d\dT[-:.0-9]+Z", "WHEN", re.sub(r"tmp-?tmp\w+|/tmp/tmp\w+", "TMP", v))
    if isinstance(v, str): v = re.sub(r"(iii-cursor-(create|send)-)[0-9a-f]{32}", r"\1KEY", v)
    return re.sub(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}", "ID", v) if isinstance(v, str) else v
class Echo(http.server.BaseHTTPRequestHandler):
    """A service that says what it was asked. The end of the path can be the status that it is to give."""
    protocol_version = "HTTP/1.1"
    def do(s):
        body = s.rfile.read(int(s.headers.get("content-length", 0))).decode(); last = s.path.split("?")[0].split("/")[-1]
        out = json.dumps({"method": s.command, "path": s.path, "body": body, **{k: s.headers.get(k) for k in ("authorization", "content-type", "user-agent", "content-length")}}).encode()
        if last == "text": out = b"no json"
        if last == "empty": out = b""
        if last == "completions": return s.chat(json.loads(body))
        s.send_response(int(last) if last.isdigit() else 200); s.send_header("content-length", str(len(out))); s.end_headers(); s.wfile.write(out)
    def chat(s, q):
        """A model that answers as the end of the last message asks for: a `tool` runs `ls` first, `refused` gets no answer, and a `slow` one takes its time."""
        def text(m): return m["content"] if isinstance(m.get("content"), str) else "".join(b.get("text", "") for b in m.get("content") or [])
        m = q["messages"][-1]; asked = text(m)
        if asked.endswith("refused"): out = b'{"error":{"message":"no such key"}}'; s.send_response(401); s.send_header("content-length", str(len(out))); s.end_headers(); return s.wfile.write(out)
        s.send_response(200); s.send_header("content-type", "text/event-stream"); s.send_header("connection", "close"); s.end_headers()
        def say(delta, end=None, **more): s.wfile.write(f"data: {json.dumps({'id': 'c', 'object': 'chat.completion.chunk', 'created': 1, 'model': q['model'], 'choices': [{'index': 0, 'delta': delta, 'finish_reason': end}], **more})}\n\n".encode()); s.wfile.flush()
        try:
            if m["role"] != "tool" and asked.endswith("tool"): say({"role": "assistant", "tool_calls": [{"index": 0, "id": "call_1", "type": "function", "function": {"name": "bash", "arguments": '{"command":"echo hi"}'}}]}); say({}, "tool_calls")
            else:
                for w in ["one ", "two"] if asked.endswith("slow") else ["you ", "said ", asked[-60:]]: say({"role": "assistant", "content": w}); time.sleep(3 if w == "one " else 0)
                say({}, "stop", usage={"prompt_tokens": 7, "completion_tokens": 3, "total_tokens": 10})
            s.wfile.write(b"data: [DONE]\n\n")
        except OSError: pass
        s.close_connection = True
    do_GET = do_POST = do_PUT = do_DELETE = do_PATCH = do
    def log_message(s, *a): pass
service = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Echo); threading.Thread(target=service.serve_forever, daemon=True).start(); HOST = f"http://127.0.0.1:{service.server_port}"
class Mesh:
    """An engine, and the workers that an agent needs."""
    def __init__(s, kind, agent):
        s.d = tempfile.mkdtemp(); s.ps = []; s.kind = kind
        with socket.socket() as x: x.bind(("127.0.0.1", 0)); port = x.getsockname()[1]
        s.url = f"ws://127.0.0.1:{port}"
        open(s.d + "/e.yaml", "w").write(f"workers:\n  - name: iii-worker-manager\n    config: {{host: 127.0.0.1, port: {port}}}\n  - name: configuration\n    config: {{adapter: {{name: fs, config: {{directory: {s.d}/conf}}}}}}\n")
        for path, what in FILES.get(agent, {}).items(): os.makedirs(os.path.dirname(f"{s.d}/home/{path}"), exist_ok=True); open(f"{s.d}/home/{path}", "w").write(json.dumps(what).replace("SERVICE", HOST))
        os.makedirs(s.d + "/home", exist_ok=True); s.start("engine", [iii, "--no-update-check", "--config", "e.yaml"]); time.sleep(1.2)
        os.makedirs(s.d + "/hermes"); db = sqlite3.connect(s.d + "/hermes/state.db"); n = ("input_tokens", "output_tokens", "cache_read_tokens", "cache_write_tokens", "reasoning_tokens", "estimated_cost_usd", "actual_cost_usd", "cost_source")
        db.execute(f"CREATE TABLE sessions ({','.join(n)})"); db.execute("INSERT INTO sessions VALUES (3, NULL, 1, 2, 0, 0.5, 0, 'table')"); db.commit(); db.close()
        s.start("state", [bins + "/state", "--url", s.url]); s.start("probe", [here + "/probe/build/probe"])
        if kind == "iii":
            s.start("ide", [bins + "/ide", "--url", s.url])
            for w in ("programs", "agent-base", "http-client"): s.start(w, [f"{workers}/{w}/iii/build/{w}"])
            s.start(agent, [f"{workers}/{agent}/iii/build/{agent}"])
        else: s.start(agent, ORIGINALS.get(agent, [bins + "/" + agent, "--url", s.url]))
        end = time.time() + 15
        while "function_not_found" in json.dumps(s.call("probe::turn", {"agent": CALLED.get(agent, agent), "request": {"session_id": "none"}, "do": "status"})):
            if time.time() > end: print(f"{agent} ({kind}) is not there:", open(f"{s.d}/{agent}.log").read()[-600:]); break
            time.sleep(.3)
        if agent in SETTINGS: s.settings(agent, {})
    def settings(s, agent, more):
        # Before the worker has its entry, it would write its own over this one.
        end = time.time() + 5
        while "erred" in s.call("configuration::get", {"id": agent}) and time.time() < end: time.sleep(.2)
        time.sleep(.3)
        said = s.call("configuration::set", {"id": agent, "value": json.loads(json.dumps(SETTINGS[agent] | more).replace("SERVICE", HOST))}); time.sleep(.7)
        if "erred" in said: print(f"{agent} ({s.kind}) does not take its settings:", said["erred"])
    def start(s, name, command):
        os.makedirs(f"{s.d}/{name}-home", exist_ok=True); cwd = f"{s.d}/work"; os.makedirs(cwd, exist_ok=True)
        s.ps.append(subprocess.Popen(command, cwd=s.d if name == "engine" else cwd, env=env | {"III_URL": s.url, "HERMES_HOME": s.d + "/hermes", "HOME": s.d + "/home"}, stdout=open(f"{s.d}/{name}.log", "w"), stderr=subprocess.STDOUT))
    def call(s, f, data):
        r = subprocess.run([iii, "call", "--engine", s.url, "--timeout-ms", "30000", f, "--json", json.dumps(data)], env=env, capture_output=True, text=True)
        try: return json.loads(r.stdout)
        except ValueError: return {"said": r.stdout[-400:], "erred": r.stderr[-400:]}
    def end(s):
        for p in reversed(s.ps): p.terminate()
        for p in s.ps:
            try: p.wait(5)
            except subprocess.TimeoutExpired: p.kill()
# Where the functions have another name than the worker.
CALLED = {"claude-code": "claude"}
ORIGINALS = {"hermes": ["sh", "-c", f"PYTHONPATH={workers}/hermes exec ${{PYTHON:-python3}} -m src.main"], **{w: ["node", f"{bins}/{w}.mjs"] for w in ("opencode", "pi", "cursor", "claude-code")}}
def play(kind, agent, cases, out):
    m = Mesh(kind, agent)
    try:
        for name, c in cases:
            if agent in SETTINGS and c[0].get("with"): m.settings(agent, c[0]["with"])
            out[name] = [plain(m.call("probe::turn", {"agent": CALLED.get(agent, agent), **turn, "request": {"session_id": name, **turn["request"]}})) for turn in c if "request" in turn]
    finally:
        m.end(); out["(logs)"] = {n: open(f"{m.d}/{n}").read()[-3000:] for n in os.listdir(m.d) if n.endswith(".log")} if os.environ.get("LOGS") else None; shutil.rmtree(m.d)
def differ(a, b, at=""):
    if type(a) == type(b) == dict: return [d for k in sorted(a.keys() | b.keys()) for d in differ(a.get(k, "(nothing)"), b.get(k, "(nothing)"), f"{at}.{k}")]
    if type(a) == type(b) == list and len(a) == len(b): return [d for i, (x, y) in enumerate(zip(a, b)) for d in differ(x, y, f"{at}[{i}]")]
    return [] if a == b else [(at, a, b)]
agent = sys.argv[1]; known = CASES["known"]; SETTINGS = CASES["settings"]; FILES = CASES["files"]; cases = [(n, c) for n, c in CASES[agent].items() if len(sys.argv) < 3 or n in sys.argv[2:]]; a, b = {}, {}
ts = [threading.Thread(target=play, args=(k, agent, cases, o)) for k, o in (("original", a), ("iii", b))]; [t.start() for t in ts]; [t.join() for t in ts]
if os.environ.get("LOGS"): print(json.dumps([a.pop("(logs)"), b.pop("(logs)")], indent=1).replace("\\n", "\n"))
bad = 0
for n, _ in cases:
    d = [x for x in differ(a.get(n), b.get(n)) if not any(x[1:] == (k["original"], k["iii"]) for k in known)]; bad += bool(d); print(("same   " if not d else "DIFFER ") + n)
    for at, x, y in d[:int(os.environ.get("MOST", 4))]: print(f"   {at}\n      original {json.dumps(x)[:400]}\n      iii      {json.dumps(y)[:400]}")
    if os.environ.get("SHOW"): print("   ", json.dumps(b.get(n))[:3000])
print(f"{agent}: {len(cases) - bad} of {len(cases)} the same"); sys.exit(bad > 0)
