"""From source to a worker that runs, as an agent does it: `lang::plan`, then the call that it gives. Contained when that
is asked for, and as the policy of the mesh says when nothing is. `III` is the engine, `LANG_WORKER` this program.

The agent is a worker of the mesh, so that the engine knows that it is not the user who adds."""
import json, os, shutil, signal, subprocess, sys, tempfile, time
here = os.path.dirname(os.path.abspath(__file__))
iii = os.environ.get("III", "iii"); lang = os.path.abspath(os.environ.get("LANG_WORKER", here + "/../target/release/lang"))
count = bad = 0
def check(what, good, said=""):
    global count, bad
    count += 1
    if not good: bad += 1; print(f"FAILED {what}: {str(said)[-900:]}")
SOURCE = '''resource Notes = folder("data/%s")
/// Keeps a note
export fn keep(name: String, text: String): Int {
  Notes.at(name).write_text(text)
  return Notes.at(name).read().len()
}
test "it keeps" { expect keep(name: "a", text: "hey") == 3 }
'''
# A worker that passes calls on: for the engine, they are its own.
AGENT = '''/// Asks for any function
export fn ask(function: String, payload: Json): Json {
  const said: Json = call(function, payload) with { timeout: 140000 }
  return said
}
'''
def mesh(policy, port):
    url = f"ws://127.0.0.1:{port}"; env = {**os.environ, "III_TELEMETRY_ENABLED": "false"}; env.pop("III_URL", None)
    root = tempfile.mkdtemp(prefix=".contained-", dir=os.path.expanduser("~")); log = root + "/log"
    def call(f, within=150, **payload):
        r = subprocess.run([iii, "trigger", "--engine", url, f, "--json", json.dumps(payload)], capture_output=True, text=True, env=env, timeout=within)
        try: return json.loads(r.stdout)
        except ValueError: return r.stdout + r.stderr
    agent = lambda f, **payload: call("agent::ask", function=f, payload=payload)
    def worker(name, source):
        os.makedirs(f"{root}/{name}/src"); open(f"{root}/{name}/src/main.iii", "w").write(source)
        open(f"{root}/{name}/iii.worker.yaml", "w").write(f"iii: v1\nname: {name}\nlanguage: iii\ndescription: A test.\nscripts:\n  build: {lang} build .\n  start: ./build/{name}\n")
    def status(name):
        for _ in range(100):
            c = next((c for c in call("compose::status")["containers"] if c["container"] == name), {})
            if c.get("state") in ("ready", "failed"): return c
            time.sleep(.1)
        return c
    os.makedirs(root + "/lang"); shutil.copy(here + "/../iii.worker.yaml", root + "/lang"); shutil.copy(here + "/../interface.json", root + "/lang")
    open(root + "/worker-compose.yaml", "w").write(f"engine:\n  url: {url}\n{'  policy: ' + policy if policy else ''}\ncontainers:\n  lang: {{worker: path://./lang, scripts: {{run: '{lang} serve'}}}}\n  agent: {{worker: path://./agent}}\n")
    worker("agent", AGENT); worker("one", SOURCE % "one"); worker("two", SOURCE % "two")
    built = subprocess.run([lang, "build", root + "/agent"], capture_output=True, text=True, env=env); assert built.returncode == 0, built.stdout + built.stderr
    compose = subprocess.Popen([iii, "compose", "--up"], cwd=root, env=env, stdout=open(log, "w"), stderr=subprocess.STDOUT, start_new_session=True)
    try:
        for _ in range(200):
            time.sleep(.1)
            if "✓ Containers Running (2/2)" in open(log).read(): break
        else: raise AssertionError(open(log).read()[-3000:])
        strict = policy == "strict"; who = f"a {policy or 'new'} mesh"
        plan = agent("lang::plan", folder="one", contained=True); entry = plan["call"]["payload"]["workers"][0] if isinstance(plan, dict) and plan.get("call") else {}
        check(f"{who}: a plan that is asked to contain", entry.get("fx", {}).get("sealed") is True, plan)
        r = agent(plan["call"]["function_id"], **plan["call"]["payload"]); s = status("one")
        check(f"{who}: what the agent added is held by the system", s.get("boundary") == "process" and call("one::keep", name="a", text="hey") == 3 and os.path.exists(root + "/data/one/a"), (r, s))
        again = agent("lang::plan", folder="one", contained=True); check(f"{who}: one that is held and needs nothing new only starts again", again["call"]["function_id"] == "compose::restart", again)
        plan = agent("lang::plan", folder="two"); entry = plan["call"]["payload"]["workers"][0]
        check(f"{who}: a plan that is asked for nothing does as the mesh asks", entry["fx"].get("sealed", False) is strict, plan)
        entry["fx"].pop("sealed", None); r = agent("compose::add", workers=[entry]); s = status("two") if "WORKER_NOT_CONTAINED" not in str(r) else {}
        check(f"{who}: an agent adds a worker that nothing holds", ("WORKER_NOT_CONTAINED" in str(r)) is strict and bool(s) is not strict, (r, s))
        said = [x for x in call("engine::identity::report")["refusals"] if x["about"] == "compose::add two"]; check(f"{who}: and the user can read of it", said and said[0]["by"] == "agent", said)
        r = call("compose::add", workers=[entry]); check(f"{who}: the user adds what they like", status("two").get("state") == "ready" and call("two::keep", name="a", text="hey") == 3, r)
    finally:
        compose.terminate()
        try: compose.wait(20)
        except subprocess.TimeoutExpired: os.killpg(compose.pid, signal.SIGKILL)
        shutil.rmtree(root, ignore_errors=True) if not bad else print("look at", root)
for policy, port in ((None, 49361), ("strict", 49371)): mesh(policy, port)
print(f"{count - bad} of {count} as they should"); sys.exit(bad > 0)
