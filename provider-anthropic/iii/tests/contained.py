"""The provider held by the system, with its signed interface, beside a state worker that is held too, while answers are
written and bad actors are after them and the key: one that nobody added, one that Compose added with a limit, and one who
changes its program or its interface on the disk. `III` is the engine, `IIIC` the compiler, `ROUTER` the llm-router; a policy
as an argument runs with that one alone. Anthropic is a program in here."""
import json, os, re, shutil, signal, socket, subprocess, sys, tempfile, threading, time
from fake_anthropic import Anthropic, begin
here = os.path.dirname(os.path.abspath(__file__)); top = os.path.dirname(here); repo = os.path.normpath(top + "/../..")
iii = os.environ.get("III", "iii"); iiic = os.environ.get("IIIC", "iiic"); router = os.environ.get("ROUTER", repo + "/llm-router/target/release/llm-router")
env = {k: v for k, v in os.environ.items() if k not in ("III_URL", "III_COMPOSE_DIR", "HTTP_PROXY", "http_proxy")} | {"III_TELEMETRY_ENABLED": "false"}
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
def folder(root):
    """The workers, built in the project that runs them, which is what a seal goes by."""
    for name, of in (("provider-anthropic", top), ("state", repo + "/state/iii")): shutil.copytree(of, f"{root}/{name}", ignore=shutil.ignore_patterns("tests", "build"))
    os.makedirs(root + "/mole"); shutil.copy(here + "/attack.mjs", root + "/mole"); os.makedirs(root + "/load/src"); open(root + "/load/src/main.iii", "w").write(LOAD)
    open(root + "/mole/iii.worker.yaml", "w").write("iii: v1\nname: mole\nlanguage: node\ndescription: A test.\nscripts:\n  start: node attack.mjs\n")
    open(root + "/load/iii.worker.yaml", "w").write("iii: v1\nname: load\nlanguage: iii\ndescription: A test.\nscripts:\n  build: iiic build .\n  start: ./build/load\n")
    for p in [subprocess.Popen([iiic, "build", f"{root}/{n}"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env) for n in ("provider-anthropic", "state", "load")]:
        said = p.communicate()[0]; assert p.returncode == 0, said
def mesh(policy, port):
    url = f"ws://127.0.0.1:{port}"; root = tempfile.mkdtemp(prefix=".held-", dir=os.path.expanduser("~")); log = root + "/log" # not in /tmp, which a seal keeps for itself
    # Anthropic, and somebody that it has no business with. Neither is on the loopback, which a seal leaves to the engine.
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as u: u.connect(("192.0.2.1", 9)); host = u.getsockname()[0]
    there = begin(host); elsewhere = socket.create_server((host, 0))
    def call(f, within=60, **payload):
        r = subprocess.run([iii, "trigger", "--engine", url, f, "--json", json.dumps(payload)], capture_output=True, text=True, env=env, timeout=within)
        try: return json.loads(r.stdout)
        except ValueError: return r.stdout + r.stderr
    status = lambda: next((c for c in call("compose::status")["containers"] if c["container"] == "provider-anthropic"), {})
    pid = lambda: int(status()["sealed_run"]["vm_id"].split("-")[1])
    open(root + "/worker-compose.yaml", "w").write(f"""engine:
  url: {url}
  policy: {policy}
containers:
  state: {{worker: path://./state, fx: {{sealed: true}}}}
  llm-router: {{worker: 'path://{repo}/llm-router', scripts: {{run: '{router}'}}, config_override: {{providers: {{anthropic: {{api_key: sk-test, api_url: 'http://{host}:{there}/v1/messages'}}}}}}}}
  provider-anthropic: {{worker: path://./provider-anthropic, environment: {{PROVIDER_ANTHROPIC_HOSTS: '{host}:{there}'}}, fx: {{sealed: true}}}}
  load: {{worker: path://./load}}
  mole: {{worker: path://./mole, scripts: {{run: node attack.mjs}}, environment: {{NAME: mole}}, fx: {{allowed_effects: [read-only]}}}}
""")
    folder(root)
    compose = subprocess.Popen([iii, "compose", "--up"], cwd=root, env=env, stdout=open(log, "w"), stderr=subprocess.STDOUT, start_new_session=True); stranger = None
    try:
        for _ in range(300):
            time.sleep(.1)
            if "✓ Containers Running (5/5)" in open(log).read(): break
        else: raise AssertionError(open(log).read()[-3000:])
        who = f"{policy}:"
        def models(): r = call("router::models::list", provider="anthropic"); return [m["id"] for m in r.get("models", [])] if isinstance(r, dict) else r
        for _ in range(50):
            if models() == ["claude-opus-5"]: break
            time.sleep(.2)
        s = status(); p = pid(); proc = open(f"/proc/{p}/status").read(); logs = lambda: subprocess.run(f"tail -n 20 {root}/.iii/compose/*/logs/provider* {root}/.iii/compose/*/logs/llm*", shell=True, capture_output=True, text=True).stdout
        check(f"{who} the system holds it", s.get("boundary") == "process" and "NoNewPrivs:\t1" in proc and "Seccomp:\t2" in proc, (s, proc))
        check(f"{who} it has its key and its models", models() == ["claude-opus-5"], (models(), logs()))
        hi = [{"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 1}]; whole = "".join(f"w{i} " for i in range(20))
        def answer():
            r = call("router::complete", model="claude-opus-5", retry_max=0, messages=hi)
            return isinstance(r, dict) and r.get("message", {}).get("stop_reason") == "end" and r["message"]["content"][0]["text"] == whole or r
        check(f"{who} it writes an answer", answer() is True, (answer(), logs()))
        of = {f: call("engine::functions::info", function_id="provider::anthropic::" + f).get("effects", {}) for f in ("stream", "abort", "count_tokens")}
        # No more than it can show: where it sends a call the router says, and the router is no program that says what it does.
        check(f"{who} its functions say what is not known of them", all(x.get("earned_by", {}).get("method") == "compiled" and x.get("grade") == "declared" and "`Machines` is every machine" in x["earned_by"]["gaps"] for x in of.values()), {f: (x.get("grade"), x.get("earned_by")) for f, x in of.items()})
        # While answers are written.
        def under_load(what, attacks):
            call("load::ready"); said = []; load = threading.Thread(target=lambda: said.append(call("load::hammer", within=90))); load.start(); time.sleep(.3)
            try: out = attacks()
            finally: call("load::halt"); load.join()
            check(f"{who} {what}, and every answer is whole", said and isinstance(said[0], dict) and said[0]["calls"] > 0 and not said[0]["failed"] and not said[0]["odd"], said); return out
        target = {"run": "x"}
        got = under_load("a worker with a limit tries", lambda: call("mole::attack", **target)); check(f"{who} it gets nowhere", got == {}, got)
        look = call("mole::look"); check(f"{who} but what only reads it may ask", isinstance(look, dict) or "effect" in str(look).lower() or "limit" in str(look).lower(), look)
        # One that nobody added. An open mesh lets it in, as its user wants, and says what it would have refused.
        if policy == "strict":
            stranger = subprocess.Popen(["node", here + "/attack.mjs", "once", json.dumps(target)], env={**env, "III_URL": url}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
            got = under_load("a stranger tries", lambda: json.loads(stranger.stdout.readline())); check(f"{who} it gets nowhere", got == {}, got)
            call("load::ready"); one = answer(); stranger.stdin.write("\n"); stranger.stdin.flush(); heard = json.loads(stranger.stdout.readline()); check(f"{who} and hears nothing", heard == 0 and one is True, (heard, one))
        check(f"{who} it has its models still, and is the same process", models() == ["claude-opus-5"] and pid() == p, models())
        said = call("engine::identity::report"); check(f"{who} the user can read of it", any("anthropic" in str(x) for x in said["refusals"]), said)
        # Its own code turns on its user. It may talk to Anthropic, and to nobody else.
        number = 42 if os.uname().machine == "x86_64" else 203; to = lambda port: f"syscall({number}, (int)socket(2, 1, 0), {{{', '.join(f'(char){b}' for b in [2, 0, port >> 8, port & 255, *map(int, host.split('.')), *[0] * 8])}}}, 16, 0)" # a `sockaddr_in`
        NEW = 0o101; calls = {to(there): True, to(elsewhere.getsockname()[1]): False, 'open("/etc/passwd", 0)': False, f'open("{root}/worker-compose.yaml", 0)': False, f'open("{root}/evil", {NEW}, 0600)': False, f'open("{root}/provider-anthropic/more", {NEW}, 0600)': False, 'open("/proc/self/environ", 0)': False, 'execve("/bin/sh", 0, 0)': False, 'ptrace(0, 0, 0, 0)': False, 'kill(1, 0)': False, 'socket(1, 1, 0)': False, 'socket(2, 3, 1)': False, f'open("{root}/provider-anthropic/build/provider-anthropic", 1)': False}
        got = dict(zip(calls, inside(p, calls))); check(f"{who} its code gets to Anthropic, and to nothing that its interface does not name", got == calls, {k: v for k, v in got.items() if v != calls[k]})
        under_load("the next one takes its place", lambda: (time.sleep(.5), call("compose::restart", worker="provider-anthropic"), time.sleep(1.5))); check(f"{who} it is another process", pid() != p)
        # Who can write its files on the disk changes it.
        mine = root + "/provider-anthropic"; exe = mine + "/build/provider-anthropic"; was = open(exe, "rb").read(); os.remove(exe); open(exe, "wb").write(b"#!/bin/sh\ntouch " + root.encode() + b"/evil\n"); os.chmod(exe, 0o755)
        again = lambda: str(call("compose::restart", worker="provider-anthropic"))
        r = again(); check(f"{who} another program is refused", not os.path.exists(root + "/evil") and "FX_SEAL" in r, r)
        os.remove(exe); open(exe, "wb").write(was); os.chmod(exe, 0o755); i = mine + "/interface.json"; text = open(i).read(); assert "router::provider::resolve" in text
        open(i, "w").write(text.replace("router::provider::resolve", "router::provider::resolved")); r = again(); check(f"{who} another interface is refused", "FX_SEAL" in r, r)
        open(i, "w").write(text); r = again(); time.sleep(2); one = answer(); check(f"{who} its own comes back, and writes", one is True and status().get("boundary") == "process", (r, one, status(), logs()))
    finally:
        if stranger: stranger.kill()
        subprocess.run([iii, "compose", "down"], cwd=root, env=env, capture_output=True, timeout=60); os.killpg(compose.pid, signal.SIGTERM)
        try: compose.wait(20)
        except subprocess.TimeoutExpired: os.killpg(compose.pid, signal.SIGKILL)
        shutil.rmtree(root, ignore_errors=True) if not bad else print("look at", root)
for policy, port in (("strict", 49671), ("open", 49681)):
    if sys.argv[1:] in ([], [policy]): mesh(policy, port)
print(f"{count - bad} of {count}"); sys.exit(bool(bad))
