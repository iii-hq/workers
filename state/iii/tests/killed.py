"""A state worker that is killed again and again keeps every write that it answered. `III` is the engine;
`../build/state` has to be there, or `STATE` names another one. `python3 killed.py [seconds]`

Each counter has one caller that adds one. One that was not answered may have been made or not, so what is there at the end
lies between what was answered and what was asked."""
import json, os, signal, socket, subprocess, sys, tempfile, threading, time
here = os.path.dirname(os.path.abspath(__file__)); iii = os.environ.get("III", "iii"); secs = float(sys.argv[1]) if len(sys.argv) > 1 else 15
program = os.environ.get("STATE", here + "/../build/state"); root = tempfile.mkdtemp(prefix="killed-")
with socket.socket() as s: s.bind(("127.0.0.1", 0)); port = s.getsockname()[1]
open(root + "/engine.yaml", "w").write(f"workers:\n  - name: configuration\n    config: {{adapter: {{name: fs, config: {{directory: ./config}}}}}}\n  - name: iii-worker-manager\n    config: {{port: {port}, host: 127.0.0.1}}\n")
env = {**os.environ, "III_URL": f"ws://127.0.0.1:{port}", "III_COMPOSE_DIR": root, "III_TELEMETRY_ENABLED": "false"}; log = open(root + "/log", "w")
run = lambda *a: subprocess.Popen(a, cwd=root, env=env, stdout=log, stderr=log)
engine = run(iii, "--no-update-check", "--config", root + "/engine.yaml"); held = [run(program)]; over = False; kills = 0
def call(f, **data):
    r = subprocess.run([iii, "call", f, "--port", str(port), "--json", json.dumps(data)], capture_output=True, text=True, env=env, timeout=20)
    return json.loads(r.stdout or '{"n": 0}') if r.returncode == 0 else None
def until(f, within=30):
    end = time.time() + within
    while time.time() < end:
        v = f()
        if v is not None: return v
        time.sleep(.05)
    raise AssertionError(open(root + "/log").read()[-2000:])
asked = [0] * 6; answered = [0] * 6; old = []
def count(i):
    known = 0
    while not over:
        asked[i] += 1; r = call("state::update", scope="n", key=str(i), ops=[{"type": "increment", "path": "n", "by": 1}])
        if r is None: continue
        answered[i] += 1; now = r["new_value"]["n"]
        # What was answered once never goes back.
        if now <= known: old.append((i, known, now))
        known = now
try:
    until(lambda: call("state::set", scope="n", key="ready", value=1))
    all_ = [threading.Thread(target=count, args=(i,)) for i in range(6)]; [t.start() for t in all_]; end = time.time() + secs
    while time.time() < end:
        time.sleep(.7); held[0].send_signal(signal.SIGKILL); held[0].wait(); kills += 1; held[0] = run(program)
    over = True; [t.join() for t in all_]
    there = [until(lambda: call("state::get", scope="n", key=str(i)))["n"] for i in range(6)]
    good = not old and all(a <= t <= q for a, t, q in zip(answered, there, asked)) and sum(answered) > 50
    print(json.dumps({"good": good, "kills": kills, "answered": answered, "there": there, "asked": asked, "went_back": old[:5]}))
finally:
    over = True; held[0].kill(); engine.kill()
sys.exit(0 if good else 1)
