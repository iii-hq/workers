"""The state worker is changed, taken away and brought back while others use it: from Rust to iii and back, on the same
files. `III` is the engine, `IIIC` the compiler, `RUST` the Rust worker; `../build/state` has to be there.

Each counter has one caller that adds one and looks at what comes back, so that a lost, doubled or old write shows."""
import json, os, signal, subprocess, sys, tempfile, threading, time
here = os.path.dirname(os.path.abspath(__file__)); top = os.path.dirname(here)
iii = os.environ.get("III", "iii"); iiic = os.environ.get("IIIC", "iiic"); rust = os.environ.get("RUST", top + "/../target/release/state")
count = bad = 0
def check(what, good, said=""):
    global count, bad
    count += 1; print(("ok     " if good else "FAILED ") + what + ("" if good else f": {str(said)[-1500:]}"), flush=True)
    if not good: bad += 1
LOAD = '''resource Going = memory<Bool>()
type Said = { calls: Int, wrong: Int, failed: Int, slowest: Int, why: Map<String, Int> }
/// Until `halt`, adds one to a counter of its own, and looks whether the answer is one more than the last.
export fn hammer(counter: String): Said {
  let out = Said { calls: 0, wrong: 0, failed: 0, slowest: 0, why: map() }
  let why: Map<String, Int> = map()
  let known: Int? = None
  while !Going.get("halt").or(false) {
    const t = now()
    const r: Json = call("state::update", { scope: "load", key: counter, ops: [{ "type": "increment", path: "n", by: 1 }] }) with { timeout: 10000 } ?> {
      Ok(v) => v
      Err(e) => {
        // Nobody knows whether this one was made.
        out.failed += 1
        why.update(e.code, 0, n => n + 1)
        known = None
        sleep(5)
        continue
      }
    }
    out.slowest = max(out.slowest, now() - t)
    out.calls += 1
    const n = r.get("new_value").then(v => v.get("n")).then(v => v.int()).or(-1)
    known ?> { Some(k) => { if n != k + 1 { out.wrong += 1 } }, None => {} }
    known = Some(n)
  }
  return Said { ..out, why }
}
/// Ends every `hammer`.
export fn halt() { Going.set("halt", true) }
/// Starts again.
export fn ready() { Going.set("halt", false) }
'''
port = 49634; url = f"ws://127.0.0.1:{port}"; env = {**os.environ, "III_TELEMETRY_ENABLED": "false"}; env.pop("III_URL", None)
root = tempfile.mkdtemp(prefix=".live-", dir=os.path.expanduser("~")); log = root + "/log"
def call(f, within=150, **payload):
    r = subprocess.run([iii, "trigger", "--engine", url, f, "--json", json.dumps(payload)], capture_output=True, text=True, env=env, timeout=within)
    try: return json.loads(r.stdout)
    except ValueError: return r.stdout + r.stderr
os.makedirs(root + "/load/src"); open(root + "/load/src/main.iii", "w").write(LOAD)
open(root + "/load/iii.worker.yaml", "w").write("iii: v1\nname: load\nlanguage: iii\ndescription: A test.\nscripts:\n  build: iiic build .\n  start: ./build/load\n")
built = subprocess.run([iiic, "build", root + "/load"], capture_output=True, text=True, env=env); assert built.returncode == 0, built.stdout + built.stderr
STATE = {"rust": f"{{worker: 'path://{top}/..', scripts: {{run: '{rust}'}}}}", "iii": f"{{worker: 'path://{top}', scripts: {{run: '{top}/build/state'}}}}", None: None}
def write(which):
    open(root + "/worker-compose.yaml", "w").write(f"engine:\n  url: {url}\ncontainers:\n  load: {{worker: path://./load}}\n" + (f"  state: {STATE[which]}\n" if which else ""))
def serving(): return next((x.get("id") for x in call("engine::workers::list")["workers"] if x.get("name") == "state"), None)
running = "rust"
def change(to):
    """Compose changes nothing when its file says what runs already, so then the worker is restarted."""
    global running
    was = serving(); t = time.time()
    if to == running: r = call("compose::restart", worker="state")
    else: write(to); r = call("compose::up", file=root + "/worker-compose.yaml")
    running = to; took = time.time() - t; check(f"another process is there ({to})" if to else "it is gone", (serving() not in (was, None)) == bool(to), (was, serving(), r))
    return took, json.dumps(r)
def under_load(what, steps, outage=False):
    call("load::ready"); said = [None] * 8
    def go(i): said[i] = call("load::hammer", counter=f"{what} {i}")
    threads = [threading.Thread(target=go, args=(i,)) for i in range(len(said))]
    for t in threads: t.start()
    time.sleep(1); out = ""
    for s in steps: d, text = change(s); out += f"[{s} {d:.1f} s]\n{text}"; time.sleep(1.5)
    call("load::halt")
    for t in threads: t.join()
    good = [s for s in said if isinstance(s, dict)]
    calls = sum(s["calls"] for s in good); why = {}
    for s in good:
        for k, n in s["why"].items(): why[k] = why.get(k, 0) + n
    print(f"       {what}: {calls} calls, {sum(s['failed'] for s in good)} refused {why}, the slowest {max((s['slowest'] for s in good), default=0)} ms", flush=True)
    check(f"{what}: no answer is lost, doubled or old", len(good) == len(said) and calls > 1000 and not any(s["wrong"] for s in good), (said, out))
    if not outage: check(f"{what}: nobody is refused", not why, (why, out))
    for i, s in enumerate(said):
        n = call("state::get", scope="load", key=f"{what} {i}")
        if not (isinstance(n, dict) and s["calls"] <= n["n"] <= s["calls"] + s["failed"]): check(f"{what}: what was acknowledged is there", False, (n, s)); break
    else: check(f"{what}: what was acknowledged is there", True)
write("rust")
compose = subprocess.Popen([iii, "compose", "--up"], cwd=root, env=env, stdout=open(log, "w"), stderr=subprocess.STDOUT, start_new_session=True)
try:
    for _ in range(300):
        time.sleep(.1)
        if "✓ Containers Running" in open(log).read(): break
    else: raise AssertionError(open(log).read()[-3000:])
    strange = {"ü/ %": [1, 2.5, None, {"deep": ["é", True]}], "empty": {}, "long": "x" * 3000}
    call("state::set", scope="a b/ü", key="k", value=strange)
    under_load("from Rust to iii", ["iii"])
    check("iii reads the files of Rust", call("state::get", scope="a b/ü", key="k") == strange, call("state::get", scope="a b/ü", key="k"))
    who = call("engine::workers::list"); check("it is the one in iii that answers", any(w.get("name") == "state" and w.get("runtime") == "iii" for w in who["workers"]), [(w["name"], w["runtime"]) for w in who["workers"]])
    call("state::set", scope="iii/ü", key="k", value=strange)
    under_load("iii again and again", ["iii"])
    under_load("taken away and back", [None, "iii"], outage=True)
    under_load("from iii to Rust", ["rust"])
    check("Rust reads the files of iii", call("state::get", scope="iii/ü", key="k") == strange and call("state::get", scope="a b/ü", key="k") == strange)
finally:
    subprocess.run([iii, "compose", "down"], cwd=root, env=env, capture_output=True, timeout=60)
    os.killpg(compose.pid, signal.SIGTERM)
    try: compose.wait(20)
    except subprocess.TimeoutExpired: os.killpg(compose.pid, signal.SIGKILL)
    if bad: print(root)
    else: subprocess.run(["rm", "-r", root])
print(f"{count - bad} of {count}"); sys.exit(bool(bad))
