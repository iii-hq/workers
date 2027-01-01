"""The provider is changed, taken away and brought back while answers are being written: from Rust to iii and back. `III` is the
engine, `IIIC` the compiler, `RUST` the Rust worker, `STATE` and `ROUTER` the two that it needs; `../build/provider-anthropic`
has to be there. Anthropic is a program in here that takes a second for an answer.

Whoever asks gets a whole answer or hears that there is none, and none is paid for that nobody gets."""
import json, os, signal, socketserver, subprocess, sys, tempfile, threading, time
here = os.path.dirname(os.path.abspath(__file__)); top = os.path.dirname(here); repo = os.path.normpath(top + "/../..")
iii = os.environ.get("III", "iii"); iiic = os.environ.get("IIIC", "iiic")
rust, state, router = (os.environ.get(n, f"{repo}/{d}/target/release/{d}") for n, d in (("RUST", "provider-anthropic"), ("STATE", "state"), ("ROUTER", "llm-router")))
count = bad = 0
def check(what, good, said=""):
    global count, bad
    count += 1; print(("ok     " if good else "FAILED ") + what + ("" if good else f": {str(said)[-700:]}"), flush=True)
    if not good: bad += 1
class Anthropic(socketserver.StreamRequestHandler):
    begun = whole = 0; lock = threading.Lock()
    def say(self, e): b = f"event: {e['type']}\ndata: {json.dumps(e)}\n\n".encode(); self.wfile.write(b"%x\r\n" % len(b) + b + b"\r\n")
    def handle(self):
        while line := self.rfile.readline():
            length = 0
            while (h := self.rfile.readline().strip()): length = int(h.split(b":")[1]) if h.lower().startswith(b"content-length:") else length
            self.rfile.read(length)
            if line.startswith(b"GET"):
                b = b'{"data":[{"id":"claude-opus-5"}]}'; self.wfile.write(b"HTTP/1.1 200 OK\r\ncontent-length: %d\r\n\r\n" % len(b) + b); continue
            with self.lock: Anthropic.begun += 1
            try:
                self.wfile.write(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n")
                self.say({"type": "message_start", "message": {"usage": {"input_tokens": 3}}}); self.say({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})
                for i in range(20): self.say({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": f"w{i} "}}); time.sleep(.05)
                self.say({"type": "content_block_stop", "index": 0}); self.say({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 20}}); self.say({"type": "message_stop"})
                with self.lock: Anthropic.whole += 1
                self.wfile.write(b"0\r\n\r\n")
            except OSError: return
class Server(socketserver.ThreadingTCPServer): daemon_threads = True; allow_reuse_address = True
server = Server(("127.0.0.1", 0), Anthropic); threading.Thread(target=server.serve_forever, daemon=True).start()
LOAD = '''resource Going = memory<Bool>()
type Said = { calls: Int, failed: Int, odd: Int, slowest: Int, why: Map<String, Int> }
/// Asks one question after the other until `halt`.
export fn hammer(): Said {
  let out = Said { calls: 0, failed: 0, odd: 0, slowest: 0, why: map() }
  let why: Map<String, Int> = map()
  const whole = (0..20).map(i => "w${i} ").join("")
  while !Going.get("halt").or(false) {
    const t = uptime()
    const r: Json = call("router::complete", { model: "claude-opus-5", retry_max: 0, messages: [{ role: "user", content: [{ type: "text", text: "hi" }], timestamp: 1 }] }) with { timeout: 40000 } ?> {
      Ok(v) => v
      Err(e) => { out.failed += 1; why.update("${e.code}: ${e.message}", 0, n => n + 1); sleep(50); continue }
    }
    out.slowest = max(out.slowest, uptime() - t)
    const text = r.get("message").then(m => m.get("content")).then(c => c.items().first()).then(p => p.get("text")).then(t => t.string())
    if text == Some(whole) && r.get("message").then(m => m.get("stop_reason")) == Some("end") { out.calls += 1 } else { out.odd += 1; why.update("odd: ${r}", 0, n => n + 1) }
  }
  return Said { ..out, why }
}
/// Ends every `hammer`.
export fn halt() { Going.set("halt", true) }
/// Starts again.
export fn ready() { Going.set("halt", false) }
'''
port = 49664; url = f"ws://127.0.0.1:{port}"; env = {k: v for k, v in os.environ.items() if k not in ("III_URL", "HTTP_PROXY", "http_proxy")} | {"III_TELEMETRY_ENABLED": "false"}
root = tempfile.mkdtemp(prefix=".live-", dir=os.path.expanduser("~")); log = root + "/log"
def call(f, within=150, **payload):
    r = subprocess.run([iii, "trigger", "--engine", url, f, "--json", json.dumps(payload)], capture_output=True, text=True, env=env, timeout=within)
    try: return json.loads(r.stdout)
    except ValueError: return r.stdout + r.stderr
os.makedirs(root + "/load/src"); open(root + "/load/src/main.iii", "w").write(LOAD); open(root + "/load/iii.worker.yaml", "w").write("iii: v1\nname: load\nlanguage: iii\ndescription: A test.\nscripts:\n  build: iiic build .\n  start: ./build/load\n")
built = subprocess.run([iiic, "build", root + "/load"], capture_output=True, text=True, env=env); assert built.returncode == 0, built.stdout + built.stderr
OURS = {"rust": f"{{worker: 'path://{top}/..', scripts: {{run: '{rust}'}}}}", "iii": f"{{worker: 'path://{top}', scripts: {{run: '{top}/build/provider-anthropic'}}}}", None: None}
def write(which):
    open(root + "/worker-compose.yaml", "w").write(f"engine:\n  url: {url}\ncontainers:\n  load: {{worker: path://./load}}\n  state: {{worker: 'path://{repo}/state', scripts: {{run: '{state}'}}}}\n  llm-router: {{worker: 'path://{repo}/llm-router', scripts: {{run: '{router}'}}, config_override: {{providers: {{anthropic: {{api_key: sk-test, api_url: 'http://127.0.0.1:{server.server_address[1]}/v1/messages'}}}}}}}}\n" + (f"  provider-anthropic: {OURS[which]}\n" if which else ""))
def change(to):
    write(to if to != "again" else "iii"); t = time.time(); r = call("compose::restart", worker="provider-anthropic") if to == "again" else call("compose::up", file=root + "/worker-compose.yaml")
    return time.time() - t, json.dumps(r)
def under_load(what, steps, outage=False, cuts=False):
    call("load::ready"); said = [None] * 8; before = (Anthropic.begun, Anthropic.whole)
    def go(i): said[i] = call("load::hammer")
    threads = [threading.Thread(target=go, args=(i,)) for i in range(len(said))]
    for t in threads: t.start()
    time.sleep(2.5); out = "" # in the middle of an answer
    for s in steps: d, text = change(s); out += f"[{s} {d:.1f} s]\n{text}"; time.sleep(3)
    call("load::halt")
    for t in threads: t.join()
    time.sleep(1.5); good = [s for s in said if isinstance(s, dict)]; why = {}
    for s in good:
        for k, n in s["why"].items(): why[k[:300]] = why.get(k[:300], 0) + n
    begun, whole = (a - b for a, b in zip((Anthropic.begun, Anthropic.whole), before)); got = sum(s["calls"] for s in good)
    print(f"       {what}: {got} whole answers, {sum(s['failed'] for s in good)} refused, {sum(s['odd'] for s in good)} odd, the slowest {max((s['slowest'] for s in good), default=0)} ms; Anthropic began {begun}, and wrote {whole} to the end", flush=True)
    if why: print("       " + "\n       ".join(f"{n} x {k}" for k, n in why.items()), flush=True)
    check(f"{what}: answers come, and none is half of one", got > 20 and len(good) == len(said) and not any(s["odd"] for s in good), (said, out))
    if not outage and not cuts: check(f"{what}: nobody is refused", not why, (why, out))
    if not cuts: check(f"{what}: Anthropic writes none that nobody gets", begun == whole == got, (begun, whole, got, out))
write("rust")
compose = subprocess.Popen([iii, "compose", "--up"], cwd=root, env=env, stdout=open(log, "w"), stderr=subprocess.STDOUT, start_new_session=True)
try:
    for _ in range(300):
        time.sleep(.1)
        if "✓ Containers Running" in open(log).read(): break
    else: raise AssertionError(open(log).read()[-3000:])
    def models(): r = call("router::models::list", provider="anthropic"); return [m["id"] for m in r.get("models", [])] if isinstance(r, dict) else []
    def settled():
        for _ in range(100):
            if models() == ["claude-opus-5"]: return True
            time.sleep(.1)
        return False
    there = settled(); check("the Rust worker is there", there, (models(), open(log).read()[-1500:])); assert there
    under_load("from Rust to iii", ["iii"], cuts=True) # the Rust worker does not wait for what it is writing when it is told to end
    who = call("engine::workers::list"); check("it is the one in iii that answers", any(w.get("name") == "provider-anthropic" and w.get("runtime") == "iii" for w in who["workers"]), [(w["name"], w["runtime"]) for w in who["workers"]])
    check("and the router has its models", settled(), models())
    under_load("iii again", ["again", "again"])
    under_load("another build of it", ["rust", "iii"], cuts=True)
    under_load("taken away and back", [None, "iii"], outage=True)
    under_load("from iii to Rust", ["rust"])
finally:
    subprocess.run([iii, "compose", "down"], cwd=root, env=env, capture_output=True, timeout=60)
    os.killpg(compose.pid, signal.SIGTERM)
    try: compose.wait(20)
    except subprocess.TimeoutExpired: os.killpg(compose.pid, signal.SIGKILL)
    if bad: print(root)
    else: subprocess.run(["rm", "-r", root])
print(f"{count - bad} of {count}"); sys.exit(bool(bad))
