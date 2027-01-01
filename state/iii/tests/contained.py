"""The state worker held by the system, with its signed interface, while bad actors are after it: one that nobody added, one
that Compose added with a limit, and one who changes its program or its interface on the disk.
`III` is the engine, `IIIC` the compiler; `../build/state` has to be there."""
import json, os, re, shutil, signal, subprocess, sys, tempfile, threading, time
here = os.path.dirname(os.path.abspath(__file__)); top = os.path.dirname(here)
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
def mesh(policy, port):
    url = f"ws://127.0.0.1:{port}"; root = tempfile.mkdtemp(prefix=".held-", dir=os.path.expanduser("~")); log = root + "/log" # not in /tmp, which a seal keeps for itself
    def call(f, within=60, **payload):
        r = subprocess.run([iii, "trigger", "--engine", url, f, "--json", json.dumps(payload)], capture_output=True, text=True, env=env, timeout=within)
        try: return json.loads(r.stdout)
        except ValueError: return r.stdout + r.stderr
    status = lambda: next((c for c in call("compose::status")["containers"] if c["container"] == "state"), {})
    pid = lambda: int(status()["sealed_run"]["vm_id"].split("-")[1])
    shutil.copytree(top, root + "/state", ignore=shutil.ignore_patterns("tests", "build")); os.makedirs(root + "/mole"); shutil.copy(here + "/attack.mjs", root + "/mole")
    open(root + "/mole/iii.worker.yaml", "w").write("iii: v1\nname: mole\nlanguage: node\ndescription: A test.\nscripts:\n  start: node attack.mjs\n")
    open(root + "/worker-compose.yaml", "w").write(f"""engine:
  url: {url}
  policy: {policy}
containers:
  state: {{worker: path://./state, fx: {{sealed: true}}}}
  mole: {{worker: path://./mole, scripts: {{run: node attack.mjs}}, environment: {{NAME: mole}}, fx: {{allowed_effects: [read-only]}}}}
""")
    made = subprocess.run([iiic, "build", root + "/state"], capture_output=True, text=True, env=env); assert made.returncode == 0, made.stdout + made.stderr
    compose = subprocess.Popen([iii, "compose", "--up"], cwd=root, env=env, stdout=open(log, "w"), stderr=subprocess.STDOUT, start_new_session=True); stranger = None
    try:
        for _ in range(300):
            time.sleep(.1)
            if "✓ Containers Running (2/2)" in open(log).read(): break
        else: raise AssertionError(open(log).read()[-3000:])
        who = f"{policy}:"; s = status(); p = pid(); proc = open(f"/proc/{p}/status").read()
        check(f"{who} the system holds it", s.get("boundary") == "process" and "NoNewPrivs:\t1" in proc and "Seccomp:\t2" in proc, (s, proc))
        call("state::set", scope="orders", key="o1", value={"paid": True}); call("state::set", scope="../../out", key="k", value=1)
        good = lambda: call("state::get", scope="orders", key="o1") == {"paid": True}
        check(f"{who} it works there", good() and call("state::list", scope="orders"), call("state::get", scope="orders", key="o1"))
        info = call("engine::functions::info", function_id="state::set"); of = info.get("effects", {}) if isinstance(info, dict) else {}; check(f"{who} its functions have the grade that the system vouches for", of.get("grade") == "confirmed" and of.get("earned_by", {}).get("method") == "compiled", info)
        # One with a limit.
        got = call("mole::attack"); check(f"{who} a worker with a limit gets nowhere", got == {}, got)
        check(f"{who} and the value is what it was", good(), call("state::get", scope="orders", key="o1"))
        # It may read all there is, so what it hears of a read or a write is no more than that.
        # One that nobody added. An open mesh lets it in, as its user wants, and says what it would have refused.
        if policy == "strict":
          stranger = subprocess.Popen(["node", here + "/attack.mjs", "once"], env={**env, "III_URL": url}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
          got = json.loads(stranger.stdout.readline()); check(f"{who} a stranger gets nowhere", got == {}, got)
          good(); stranger.stdin.write("\n"); stranger.stdin.flush(); heard = json.loads(stranger.stdout.readline()); check(f"{who} and hears nothing", heard == 0, heard)
        mine = good()
        check(f"{who} the worker itself still answers", mine and pid() == p, (mine, status()))
        said = call("engine::identity::report"); check(f"{who} the user can read of it", any("state" in str(x) for x in said["refusals"]), said)
        # Its own code turns on its user.
        data = status(); inroot = root + "/data/state"; time.sleep(6) # so that the value is on the disk
        check(f"{who} its files are in its folder", sorted(os.listdir(inroot)) == ["..%2F..%2Fout.bin", "last-order", "orders.bin"] and not os.path.exists(root + "/out"), os.listdir(inroot))
        NEW = 0o101; calls = {'open("/etc/passwd", 0)': False, f'open("{root}/worker-compose.yaml", 0)': False, f'open("{root}/evil", {NEW}, 0600)': False, f'open("{inroot}/more", {NEW}, 0600)': True, 'open("/proc/self/environ", 0)': False, 'execve("/bin/sh", 0, 0)': False, 'ptrace(0, 0, 0, 0)': False, 'kill(1, 0)': False, 'socket(1, 1, 0)': False, 'socket(2, 3, 1)': False, f'open("{root}/state/build/state", 1)': False}
        got = dict(zip(calls, inside(p, calls))); check(f"{who} its code gets to nothing but what its interface names", got == calls, {k: v for k, v in got.items() if v != calls[k]}); os.path.exists(inroot + "/more") and os.remove(inroot + "/more")
        # It is replaced while others call it: the next one starts when it has stopped, and they wait.
        seen, going = [], [True]
        def ask():
            while going[0]: seen.append(call("state::get", scope="orders", key="o1"))
        asks = [threading.Thread(target=ask) for _ in range(6)]; [t.start() for t in asks]
        time.sleep(.5); r = call("compose::restart", worker="state"); time.sleep(.5); going[0] = False; [t.join() for t in asks]
        check(f"{who} nobody is refused while the next one takes its place", pid() != p and len(seen) > 20 and all(x == {"paid": True} for x in seen), (r, [x for x in seen if x != {"paid": True}][:3], len(seen)))
        # Who can write its files on the disk changes it.
        exe = root + "/state/build/state"; was = open(exe, "rb").read(); os.remove(exe); open(exe, "wb").write(b"#!/bin/sh\ntouch " + root.encode() + b"/evil\n"); os.chmod(exe, 0o755)
        r = call("compose::restart", worker="state"); check(f"{who} another program is refused", not os.path.exists(root + "/evil") and "FX_SEAL" in str(r), r)
        os.remove(exe); open(exe, "wb").write(was); os.chmod(exe, 0o755); i = root + "/state/interface.json"; text = open(i).read(); assert "data/state" in text
        open(i, "w").write(text.replace("data/state", ".")); r = call("compose::restart", worker="state"); check(f"{who} another interface is refused", "FX_SEAL" in str(r), r)
        open(i, "w").write(text); r = call("compose::restart", worker="state"); check(f"{who} its own comes back, with what it had", good() and status().get("boundary") == "process", (r, status()))
    finally:
        if stranger: stranger.kill()
        subprocess.run([iii, "compose", "down"], cwd=root, env=env, capture_output=True, timeout=60); os.killpg(compose.pid, signal.SIGTERM)
        try: compose.wait(20)
        except subprocess.TimeoutExpired: os.killpg(compose.pid, signal.SIGKILL)
        shutil.rmtree(root, ignore_errors=True) if not bad else print("look at", root)
for policy, port in (("strict", 49641), ("open", 49651)): mesh(policy, port)
print(f"{count - bad} of {count}"); sys.exit(bool(bad))
