"""The cron worker held by the system, with its signed interface, beside a state worker that is held too, while schedules run
and bad actors are after them: one that nobody added, one that Compose added with a limit, and one who changes its program or
its interface on the disk. `III` is the engine, `IIIC` the compiler; a policy as an argument runs with that one alone."""
import json, os, re, shutil, signal, subprocess, sys, tempfile, threading, time
here = os.path.dirname(os.path.abspath(__file__)); top = os.path.dirname(here); store = os.path.normpath(top + "/../../state/iii")
iii = os.environ.get("III", "iii"); iiic = os.environ.get("IIIC", "iiic")
env = {k: v for k, v in os.environ.items() if k not in ("III_URL", "III_COMPOSE_DIR")} | {"III_TELEMETRY_ENABLED": "false"}
count = bad = 0
def check(what, good, said=""):
    global count, bad
    count += 1; print(("ok     " if good else "FAILED ") + what + ("" if good else f": {str(said)[-1500:]}"), flush=True)
    if not good: bad += 1
def inside(pid, calls):
    """Makes these C calls in the worker, as if its own code had turned on its user: whether each one went through."""
    with tempfile.NamedTemporaryFile("w", suffix=".gdb") as g:
        g.write("set confirm off\n" + "".join(f'set $r = (long)(int){c}\nprintf "=%ld\\n", $r\n' for c in calls) + "detach\n"); g.flush()
        out = subprocess.run(["gdb", "-q", "-batch", "-p", str(pid), "-x", g.name], capture_output=True, text=True, timeout=60)
    got = re.findall(r"^=(-?\d+)$", out.stdout, re.M); assert len(got) == len(calls), out.stdout + out.stderr
    return [int(x) >= 0 for x in got]
LOAD = '''resource Did = memory<Int>()
resource Began = memory<Int>()
/// What the schedules call.
export fn work(n: Int): Int { Did.set("${n}", Did.get("${n}").or(0) + 1); return n }
cron::on-run ~> (e) => {
  const r = e.run
  if r.status == Running { const k = "${e.schedule_id} ${r.scheduled_at.or(0)}"; Began.set(k, Began.get(k).or(0) + 1) }
}
/// What was seen.
export fn seen(): { did: Int, began: Int, twice: String[] } = { did: Did.list().sum(), began: Began.len(), twice: Began.keys().filter(k => Began.get(k) != Some(1)) }
'''
def folder(root):
    """The workers, built in the project that runs them, which is what a seal goes by."""
    for name, of in (("cron", top), ("state", store)): shutil.copytree(of, f"{root}/{name}", ignore=shutil.ignore_patterns("tests", "build"))
    os.makedirs(root + "/mole"); shutil.copy(here + "/attack.mjs", root + "/mole"); os.makedirs(root + "/load/src"); open(root + "/load/src/main.iii", "w").write(LOAD)
    open(root + "/mole/iii.worker.yaml", "w").write("iii: v1\nname: mole\nlanguage: node\ndescription: A test.\nscripts:\n  start: node attack.mjs\n")
    open(root + "/load/iii.worker.yaml", "w").write("iii: v1\nname: load\nlanguage: iii\ndescription: A test.\nscripts:\n  build: iiic build .\n  start: ./build/load\n")
    for p in [subprocess.Popen([iiic, "build", f"{root}/{n}"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env) for n in ("cron", "state", "load")]:
        said = p.communicate()[0]; assert p.returncode == 0, said
def mesh(policy, port):
    url = f"ws://127.0.0.1:{port}"; root = tempfile.mkdtemp(prefix=".held-", dir=os.path.expanduser("~")); log = root + "/log" # not in /tmp, which a seal keeps for itself
    def call(f, within=60, **payload):
        r = subprocess.run([iii, "trigger", "--engine", url, f, "--json", json.dumps(payload)], capture_output=True, text=True, env=env, timeout=within)
        try: return json.loads(r.stdout)
        except ValueError: return r.stdout + r.stderr
    status = lambda: next((c for c in call("compose::status")["containers"] if c["container"] == "cron"), {})
    pid = lambda: int(status()["sealed_run"]["vm_id"].split("-")[1])
    open(root + "/worker-compose.yaml", "w").write(f"""engine:
  url: {url}
  policy: {policy}
containers:
  state: {{worker: path://./state, fx: {{sealed: true}}}}
  cron: {{worker: path://./cron, fx: {{sealed: true}}}}
  load: {{worker: path://./load}}
  mole: {{worker: path://./mole, scripts: {{run: node attack.mjs}}, environment: {{NAME: mole}}, fx: {{allowed_effects: [read-only]}}}}
""")
    folder(root)
    compose = subprocess.Popen([iii, "compose", "--up"], cwd=root, env=env, stdout=open(log, "w"), stderr=subprocess.STDOUT, start_new_session=True); stranger = None
    try:
        for _ in range(300):
            time.sleep(.1)
            if "✓ Containers Running (4/4)" in open(log).read(): break
        else: raise AssertionError(open(log).read()[-3000:])
        who = f"{policy}:"
        for _ in range(50):
            l = call("cron::schedules::list")
            if isinstance(l, dict) and l.get("store") == "ready": break
            time.sleep(.2)
        s = status(); p = pid(); proc = open(f"/proc/{p}/status").read()
        check(f"{who} the system holds it", s.get("boundary") == "process" and "NoNewPrivs:\t1" in proc and "Seccomp:\t2" in proc, (s, proc))
        made = call("cron::schedules::create", name="each second", expression="* * * * * *", target={"function_id": "load::work", "input": {"n": 1}})["schedule"]; id = made["id"]
        kept = call("cron::schedules::create", name="kept", expression="0 0 9 * * Mon-Fri", target={"function_id": "load::work", "input": {"n": 2}})["schedule"]
        time.sleep(2.5); seen = call("load::seen"); check(f"{who} its schedules run there", seen["began"] >= 2 and seen["did"] >= 2, seen)
        plain = lambda: {k: v for k, v in call("cron::schedules::get", id=kept["id"])["schedule"].items() if k in ("name", "expression", "target", "enabled", "revision", "fires", "broken")}
        was_kept = plain(); ids = lambda: sorted(r["id"] for r in call("cron::schedules::list")["schedules"]); was_ids = ids()
        whole = lambda missed=1: (lambda r, seen: r["enabled"] and abs(r["fires"] + r["dropped"] - (r["next_at"] - r["since"]) // 1000) <= 1 and r["dropped"] <= missed and not r.get("failed") and not seen["twice"])(call("cron::schedules::get", id=id)["schedule"], call("load::seen"))
        told = lambda: (call("cron::schedules::get", id=id), call("load::seen"))
        of = {f: call("engine::functions::info", function_id="cron::schedules::" + f).get("effects", {}) for f in ("options", "create", "list")}
        check(f"{who} its functions have the grade that the system vouches for", of["options"].get("grade") == "confirmed" and all(x.get("earned_by", {}).get("method") == "compiled" for x in of.values()), of)
        # One with a limit.
        target = {"id": id, "revision": made["revision"]}
        got = call("mole::attack", **target); check(f"{who} a worker with a limit gets nowhere", got == {}, got)
        look = call("mole::look"); check(f"{who} but it may read, and hears what stands in the way where a function calls one that is not there", look["options"] and "harness::observers::list" in str(look["list"]), look)
        check(f"{who} and the schedules are what they were", plain() == was_kept and ids() == was_ids, (plain(), was_kept, ids()))
        # One that nobody added. An open mesh lets it in, as its user wants, and says what it would have refused.
        if policy == "strict":
          stranger = subprocess.Popen(["node", here + "/attack.mjs", "once", json.dumps(target)], env={**env, "III_URL": url}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
          got = json.loads(stranger.stdout.readline()); check(f"{who} a stranger gets nowhere", got == {}, got)
          time.sleep(2); stranger.stdin.write("\n"); stranger.stdin.flush(); heard = json.loads(stranger.stdout.readline()); check(f"{who} and hears nothing", heard == 0, heard)
          check(f"{who} and the schedules are what they were", plain() == was_kept and ids() == was_ids, (plain(), ids()))
        check(f"{who} no second was lost or ran twice", whole() and pid() == p, told())
        said = call("engine::identity::report"); check(f"{who} the user can read of it", any("cron" in str(x) for x in said["refusals"]), said)
        # Its own code turns on its user. It has no file, no host and no child of its own, so there is nothing that it may open.
        NEW = 0o101; calls = {'open("/etc/passwd", 0)': False, f'open("{root}/worker-compose.yaml", 0)': False, f'open("{root}/evil", {NEW}, 0600)': False, f'open("{root}/data/state/cron_schedules.bin", 0)': False, f'open("{root}/cron/more", {NEW}, 0600)': False, 'open("/proc/self/environ", 0)': False, 'execve("/bin/sh", 0, 0)': False, 'ptrace(0, 0, 0, 0)': False, 'kill(1, 0)': False, 'socket(1, 1, 0)': False, 'socket(2, 3, 1)': False, f'open("{root}/cron/build/cron", 1)': False}
        got = dict(zip(calls, inside(p, calls))); check(f"{who} its code gets to nothing but what its interface names", got == calls, {k: v for k, v in got.items() if v != calls[k]})
        # It is replaced while others call it: the next one starts when it has stopped, and they wait.
        seen, going = [], [True]
        def ask():
            while going[0]: seen.append(call("cron::schedules::options"))
        asks = [threading.Thread(target=ask) for _ in range(6)]; [t.start() for t in asks]
        time.sleep(.5); r = call("compose::restart", worker="cron"); time.sleep(.5); going[0] = False; [t.join() for t in asks]
        check(f"{who} nobody is refused while the next one takes its place", pid() != p and len(seen) > 20 and all(isinstance(x, dict) and "options" in x for x in seen), (r, [x for x in seen if not (isinstance(x, dict) and "options" in x)][:3], len(seen)))
        time.sleep(2.5); check(f"{who} and no second ran twice over it", whole(missed=5), told())
        # Who can write its files on the disk changes it.
        exe = root + "/cron/build/cron"; was = open(exe, "rb").read(); os.remove(exe); open(exe, "wb").write(b"#!/bin/sh\ntouch " + root.encode() + b"/evil\n"); os.chmod(exe, 0o755)
        r = call("compose::restart", worker="cron"); check(f"{who} another program is refused", not os.path.exists(root + "/evil") and "FX_SEAL" in str(r), r)
        os.remove(exe); open(exe, "wb").write(was); os.chmod(exe, 0o755); i = root + "/cron/interface.json"; text = open(i).read(); assert "harness::send" in text
        open(i, "w").write(text.replace("harness::send", "harness::sent")); r = call("compose::restart", worker="cron"); check(f"{who} another interface is refused", "FX_SEAL" in str(r), r)
        open(i, "w").write(text); r = call("compose::restart", worker="cron"); time.sleep(2); check(f"{who} its own comes back, with what it had", ids() == was_ids and plain() == was_kept and status().get("boundary") == "process", (r, status()))
        before = call("load::seen"); time.sleep(2.2); now = call("load::seen"); check(f"{who} and its schedules go on", now["began"] > before["began"] and not now["twice"], (before, now))
    finally:
        if stranger: stranger.kill()
        subprocess.run([iii, "compose", "down"], cwd=root, env=env, capture_output=True, timeout=60); os.killpg(compose.pid, signal.SIGTERM)
        try: compose.wait(20)
        except subprocess.TimeoutExpired: os.killpg(compose.pid, signal.SIGKILL)
        shutil.rmtree(root, ignore_errors=True) if not bad else print("look at", root)
for policy, port in (("strict", 49641), ("open", 49651)):
    if sys.argv[1:] in ([], [policy]): mesh(policy, port)
print(f"{count - bad} of {count}"); sys.exit(bool(bad))
