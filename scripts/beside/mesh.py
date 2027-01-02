"""What the side-by-side tests share: an engine with workers on it, and what differs between two answers.
III_ENGINE_BIN; III_BINS: a folder with the workers that are released, as programs, and `ide`."""
import traceback, http.server, json, os, re, shutil, socket, sqlite3, subprocess, sys, tempfile, threading, time
here = os.path.dirname(os.path.abspath(__file__)); workers = os.path.abspath(here + "/../.."); bins = os.environ["III_BINS"]; iii = os.environ["III_ENGINE_BIN"]
# No key of the one who runs this, and no proxy: nothing here asks a real service.
env = {k: v for k, v in os.environ.items() if k in ("LANG", "TERM", "TMPDIR", "USER", "PYTHON", "III_LIBSSL")} | {"III_TELEMETRY_ENABLED": "false", "PATH": f"{bins}:{os.environ['PATH']}"}
def plain(v, vary=()):
    """Without what is never the same twice: times, ids, temporary folders, and the fields in `vary`."""
    if isinstance(v, dict): return {k: "T" if k in ("timestamp", "updated_at_ms", *vary) and x is not None else plain(x, vary) for k, x in v.items()}
    if isinstance(v, list): return [plain(x, vary) for x in v]
    if isinstance(v, str) and v[:1] == "{":
        try: return plain({"(text)": json.loads(v)}, vary)
        except ValueError: pass
    if isinstance(v, str): v = re.sub(r"\d{4}-\d\d-\d\dT[-:.0-9]+Z", "WHEN", re.sub(r"tmp-?tmp\w+|/tmp/(tmp|iii-[a-z-]*-)\w+", "TMP", v))
    if isinstance(v, str): v = re.sub(r"(iii-cursor-(create|send)-|\b[ae]_)[0-9a-f]{32}", r"\1KEY", v)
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
    """An engine, and workers on it. `files`: what is in the home folder."""
    def __init__(s, kind, files={}, more_env={}, placed=lambda m, what: what):
        s.d = tempfile.mkdtemp(); s.ps = []; s.kind = kind; s.env = env | more_env
        with socket.socket() as x: x.bind(("127.0.0.1", 0)); port = x.getsockname()[1]
        s.url = f"ws://127.0.0.1:{port}"
        open(s.d + "/e.yaml", "w").write(f"workers:\n  - name: iii-worker-manager\n    config: {{host: 127.0.0.1, port: {port}}}\n  - name: configuration\n    config: {{adapter: {{name: fs, config: {{directory: {s.d}/conf}}}}}}\n")
        os.makedirs(s.d + "/home")
        for path, what in files.items(): what = placed(s, what); os.makedirs(os.path.dirname(f"{s.d}/home/{path}"), exist_ok=True); open(f"{s.d}/home/{path}", "w").write(what if isinstance(what, str) else json.dumps(what).replace("SERVICE", HOST)); os.chmod(f"{s.d}/home/{path}", 0o755)
        s.start("engine", [iii, "--no-update-check", "--config", "e.yaml"]); time.sleep(1.2)
    def native(s, *names):
        for n in names: s.start(n, [bins + "/" + n, "--url", s.url])
    def in_iii(s, *names):
        for n in names: s.start(n, [f"{workers}/{n}/iii/build/{n}"])
    def wait_for(s, name, f, data):
        end = time.time() + 15
        while "function_not_found" in json.dumps(s.call(f, data)):
            if time.time() > end: return print(f"{name} ({s.kind}) is not there:", open(f"{s.d}/{name}.log").read()[-600:])
            time.sleep(.3)
    def settings(s, name, value):
        # Before the worker has its entry, it would write its own over this one.
        end = time.time() + 5
        while "erred" in s.call("configuration::get", {"id": name}) and time.time() < end: time.sleep(.2)
        time.sleep(.3)
        said = s.call("configuration::set", {"id": name, "value": json.loads(json.dumps(value).replace("SERVICE", HOST))}); time.sleep(.7)
        if "erred" in said: print(f"{name} ({s.kind}) does not take its settings:", said["erred"])
    def start(s, name, command):
        os.makedirs(f"{s.d}/{name}-home", exist_ok=True); cwd = f"{s.d}/work"; os.makedirs(cwd, exist_ok=True)
        s.ps.append(subprocess.Popen(command, cwd=s.d if name == "engine" else cwd, env=s.env | {"III_URL": s.url, "HOME": s.d + "/home"}, stdout=open(f"{s.d}/{name}.log", "w"), stderr=subprocess.STDOUT))
    def call(s, f, data):
        r = subprocess.run([iii, "call", "--engine", s.url, "--timeout-ms", "30000", f, "--json", json.dumps(data)], env=env, capture_output=True, text=True)
        try: return json.loads(r.stdout)
        except ValueError: return {"said": r.stdout[-400:], "erred": re.sub(r'"stacktrace":"(\\.|[^"\\])*"', '"stacktrace":null', r.stderr if r.stderr.startswith("Error: {") else r.stderr[-400:])}
    def end(s):
        for p in reversed(s.ps): p.terminate()
        for p in s.ps:
            try: p.wait(5)
            except subprocess.TimeoutExpired: p.kill()
    def logs(s): return {n: open(f"{s.d}/{n}").read()[-int(os.environ.get("LOGS_MOST", 3000)):] for n in os.listdir(s.d) if n.endswith(".log")}
def reason(e):
    """What an error says. Its code is the name of a type in iii, and mostly `invocation_failed` in Rust."""
    try: return json.loads(e.strip().removeprefix("Error: "))["message"].removeprefix("handler error: ")
    except (ValueError, KeyError, AttributeError): return e
def differ(a, b, at=""):
    if at.endswith(".erred"): a, b = reason(a), reason(b)
    if type(a) == type(b) == dict: return [d for k in sorted(a.keys() | b.keys()) for d in differ(a.get(k, "(nothing)"), b.get(k, "(nothing)"), f"{at}.{k}")]
    if type(a) == type(b) == list and len(a) == len(b): return [d for i, (x, y) in enumerate(zip(a, b)) for d in differ(x, y, f"{at}[{i}]")]
    return [] if a == b else [(at, a, b)]
def both(play):
    """Runs `play(kind, out)` for `original` and `iii` at the same time, and gives what they put into `out`."""
    outs = {"original": {}, "iii": {}}
    def all_of(kind, out):
        try: play(kind, out)
        except Exception: out["(broke)"] = traceback.format_exc()
    ts = [threading.Thread(target=all_of, args=(k, o)) for k, o in outs.items()]; [t.start() for t in ts]; [t.join() for t in ts]
    return outs["original"], outs["iii"]
def tell(name, cases, a, b, known):
    """Says where they differ, and ends with 1 when they do. LOGS=1 and SHOW=1 say more, KEEP is a file for all answers, and MOST is how many differences of a case."""
    if os.environ.get("LOGS"): print(json.dumps([a.pop("(logs)", None), b.pop("(logs)", None)], indent=1).replace("\\n", "\n"))
    if os.environ.get("KEEP"): json.dump({"original": a, "iii": b}, open(os.environ["KEEP"], "w"))
    for kind, out in (("original", a), ("iii", b)):
        if "(broke)" in out: sys.exit(f"{name}: the run of {kind} broke, so nothing is compared\n{out['(broke)']}")
    bad = 0
    for n in cases:
        d = [x for x in differ(a.get(n), b.get(n)) if not any(x[1:] == (k["original"], k["iii"]) for k in known)]; never = not a.get(n) or not b.get(n) or '"never":' in json.dumps(b.get(n)); bad += bool(d or never); print(("DIFFER " if d else "NEVER  " if never else "same   ") + n)
        for at, x, y in d[:int(os.environ.get("MOST", 4))]: print(f"   {at}\n      original {json.dumps(x)[:400]}\n      iii      {json.dumps(y)[:400]}")
        if os.environ.get("SHOW"): print("   ", json.dumps(b.get(n))[:3000])
    print(f"{name}: {len(cases) - bad} of {len(cases)} the same"); sys.exit(bad > 0)
