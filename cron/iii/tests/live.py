"""The cron worker is changed, taken away and brought back while schedules run and others use it: from Rust to iii and back,
over the same records. `III` is the engine, `IIIC` the compiler, `RUST` the Rust worker, `STATE` a state worker;
`../build/cron` has to be there.

No time may run twice, and each one that did not run has to be accounted for."""
import json, os, signal, subprocess, sys, tempfile, threading, time
here = os.path.dirname(os.path.abspath(__file__)); top = os.path.dirname(here)
iii = os.environ.get("III", "iii"); iiic = os.environ.get("IIIC", "iiic"); rust = os.environ.get("RUST", top + "/../target/release/cron"); state = os.environ.get("STATE", top + "/../../state/target/release/state")
count = bad = 0
def check(what, good, said=""):
    global count, bad
    count += 1; print(("ok     " if good else "FAILED ") + what + ("" if good else f": {str(said)[-1500:]}"), flush=True)
    if not good: bad += 1
LOAD = '''resource Going = memory<Bool>()
resource Did = memory<Int>()
resource Began = memory<Int>()
resource Ticked = memory<Int>()
type Said = { calls: Int, failed: Int, slowest: Int, why: Map<String, Int> }
/// What the schedules call.
export fn work(n: Int): Int { Did.set("${n}", Did.get("${n}").or(0) + 1); return n }
cron::on-run ~> (e) => {
  const r = e.run
  if r.status == Running { const k = "${e.schedule_id} ${r.scheduled_at.or(0)}"; Began.set(k, Began.get(k).or(0) + 1) }
}
cron::on-tick { expression: "* * * * * *" } ~> (t) => { Ticked.set(t.scheduled_time, Ticked.get(t.scheduled_time).or(0) + 1) }
/// What was seen.
export fn seen(): { did: Int, began: Int, twice: String[], ticks: Int, ticked_twice: String[] } = {
  did: Did.list().sum(), began: Began.len(), twice: Began.keys().filter(k => Began.get(k) != Some(1)), ticks: Ticked.len(), ticked_twice: Ticked.keys().filter(k => Ticked.get(k) != Some(1)),
}
/// Asks for the list until `halt`.
export fn hammer(): Said {
  let out = Said { calls: 0, failed: 0, slowest: 0, why: map() }
  let why: Map<String, Int> = map()
  while !Going.get("halt").or(false) {
    const t = now()
    const r: Json = call("cron::schedules::preview", { expression: "0 0 9 * * *" }) with { timeout: 10000 } ?> {
      Ok(v) => v
      Err(e) => { out.failed += 1; why.update(e.code, 0, n => n + 1); sleep(5); continue }
    }
    out.slowest = max(out.slowest, now() - t)
    out.calls += 1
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
def worker(name, text, source):
    os.makedirs(f"{root}/{name}/src"); open(f"{root}/{name}/src/main.iii", "w").write(source); open(f"{root}/{name}/iii.worker.yaml", "w").write(text)
worker("load", "iii: v1\nname: load\nlanguage: iii\ndescription: A test.\nscripts:\n  build: iiic build .\n  start: ./build/load\n", LOAD)
# The types of the events come from the worker beside it.
os.symlink(top, root + "/cron")
built = subprocess.run([iiic, "build", root + "/load"], capture_output=True, text=True, env=env); assert built.returncode == 0, built.stdout + built.stderr
CRON = {"rust": f"{{worker: 'path://{top}/..', scripts: {{run: '{rust}'}}}}", "iii": f"{{worker: 'path://{top}', scripts: {{run: '{top}/build/cron'}}}}", None: None}
STORE = f"{{worker: 'path://{top}/../../state', scripts: {{run: '{state}'}}}}"
def write(which):
    open(root + "/worker-compose.yaml", "w").write(f"engine:\n  url: {url}\ncontainers:\n  load: {{worker: path://./load}}\n  state: {STORE}\n" + (f"  cron: {CRON[which]}\n" if which else ""))
def serving(): return next((x.get("id") for x in call("engine::workers::list")["workers"] if x.get("name") == "cron"), None)
running = "rust"
def change(to):
    """Compose changes nothing when its file says what runs already, so then the worker is restarted."""
    global running
    was = serving(); t = time.time()
    if to == running: r = call("compose::restart", worker="cron")
    else: write(to); r = call("compose::up", file=root + "/worker-compose.yaml")
    running = to; took = time.time() - t; check(f"another process is there ({to})" if to else "it is gone", (serving() not in (was, None)) == bool(to), (was, serving(), r))
    return took, json.dumps(r)
ids = []
def rows(): return [call("cron::schedules::get", id=i).get("schedule") for i in ids]
def under_load(what, steps, outage=False):
    call("load::ready"); said = [None] * 4; before = call("load::seen")
    def go(i): said[i] = call("load::hammer")
    threads = [threading.Thread(target=go, args=(i,)) for i in range(len(said))]
    for t in threads: t.start()
    time.sleep(1.5); out = ""
    for s in steps: d, text = change(s); out += f"[{s} {d:.1f} s]\n{text}"; time.sleep(3)
    call("load::halt")
    for t in threads: t.join()
    good = [s for s in said if isinstance(s, dict)]; why = {}
    for s in good:
        for k, n in s["why"].items(): why[k] = why.get(k, 0) + n
    now = call("load::seen")
    print(f"       {what}: {sum(s['calls'] for s in good)} calls, {sum(s['failed'] for s in good)} refused {why}, the slowest {max((s['slowest'] for s in good), default=0)} ms; {now['began'] - before['began']} runs, {now['ticks'] - before['ticks']} ticks", flush=True)
    check(f"{what}: no time runs twice, and no tick comes twice", now["began"] > before["began"] and now["ticks"] > before["ticks"] and not now["twice"] and not now["ticked_twice"], (now, out))
    if not outage: check(f"{what}: nobody is refused", len(good) == len(said) and not why, (why, said, out))
    # Each second since the schedule was made is in its totals.
    time.sleep(1); all_of = rows()
    short = [(r["fires"], r["dropped"], r["since"], r["next_at"]) for r in all_of if abs(r["fires"] + r["dropped"] - (r["next_at"] - r["since"]) // 1000) > 1] if all(all_of) else all_of
    check(f"{what}: every time is accounted for", not short, (short, out))
write("rust")
compose = subprocess.Popen([iii, "compose", "--up"], cwd=root, env=env, stdout=open(log, "w"), stderr=subprocess.STDOUT, start_new_session=True)
try:
    for _ in range(300):
        time.sleep(.1)
        if "✓ Containers Running" in open(log).read(): break
    else: raise AssertionError(open(log).read()[-3000:])
    while call("cron::schedules::list").get("store") != "ready": time.sleep(.2)
    def make(**more):
        r = call("cron::schedules::create", **{"name": "é %", "expression": "* * * * * *", "target": {"function_id": "load::work", "input": {"n": len(ids)}}, **more}); ids.append(r["schedule"]["id"])
    for m in ["skip", "run_once", "skip", "run_once"]: make(missed=m, overlap="queue" if len(ids) > 1 else "skip")
    def odd(name): return call("cron::schedules::create", name=name, expression="0 0 9 * * Mon-Fri", timezone="America/Sao_Paulo", target={"agent": {"prompt": "é\n\"x\"", "model": "m"}}, enabled=False, max_fires=3, expires_at=4102444800000, timeout_ms=5000)["schedule"]
    def told(s): r = call("cron::schedules::get", id=s["id"]); return r.get("schedule", r)
    a = told(odd("from Rust"))
    under_load("from Rust to iii", ["iii"])
    check("iii reads the schedules of Rust", told(a) == a, (told(a), a))
    who = call("engine::workers::list"); check("it is the one in iii that answers", any(w.get("name") == "cron" and w.get("runtime") == "iii" for w in who["workers"]), [(w["name"], w["runtime"]) for w in who["workers"]])
    b = told(odd("from iii"))
    under_load("iii again", ["iii"])
    under_load("taken away and back", [None, "iii"], outage=True)
    under_load("from iii to Rust", ["rust"])
    check("Rust reads the schedules of iii", told(b) == b and told(a) == a, (told(b), b))
finally:
    subprocess.run([iii, "compose", "down"], cwd=root, env=env, capture_output=True, timeout=60)
    os.killpg(compose.pid, signal.SIGTERM)
    try: compose.wait(20)
    except subprocess.TimeoutExpired: os.killpg(compose.pid, signal.SIGKILL)
    if bad: print(root)
    else: subprocess.run(["rm", "-r", root])
print(f"{count - bad} of {count}"); sys.exit(bool(bad))
