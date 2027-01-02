"""The two gates that a worker in iii passes on a live mesh, for any worker.

  gate.py <worker> [live|strict|open]..      no part: all three

    live           it is changed, started again, taken away and brought back under load, and what it stands on is started
                   again under it. With the Rust worker beside it, from that one to iii and back.
    strict, open   the system holds it, with its signed interface, on a mesh of this policy, while bad actors are after it:
                   one that nobody added, one that Compose added with a limit, its own code, and one who changes its
                   program or its interface on the disk.

`III` is the engine, `IIIC` the compiler, `RUST_BIN` a folder with the builds of Rust workers (none: without that step).
What is special to a worker is in `<worker>/iii/tests/gate.py`:

    def gate(m):
        m.beside("queue")                                      # more workers than its manifest names
        m.set("llm-router", config={..}, env={..}, fx={..})    # how Compose starts one of them
        m.seal("state")                                        # strict, open: the system holds these too, and not only the worker
        port = m.service(Handler)                              # a server it may reach, at m.host
        m.stand_in("tmux", {"tmux::list": []})                 # a worker that always gives these answers, for one that is not here
        m.stand_in("reader", {}, {"queue::on-message": {"topic": "a"}})   # it observes these, with their args; `reader::heard` gives what it was told
        m.ask("state::get", {"scope": "a", "key": "b"}, lambda r: r == 1)
        m.ready = lambda: m.call("..") == ..                   # when the load can begin; not `True` is the reason why not
        m.attacks = "attack.mjs"                               # beside gate.py, more of them: see gate/attack.mjs

`m.ask` is what the load calls, and what an answer has to be. "$n" in the payload is another number each time. With
`after=f`, `f(done, unknown)` gets the numbers that were answered and those that were refused, and gives what is wrong.
`m.served = lambda: (begun, whole)` counts what a service was asked and has answered to the end: no more than what the
callers got. `m.inside = {"open(..)": False}` are C calls of its own code and whether they may go through; `m.secrets`,
texts that no bad actor may see; `m.before = f` runs once when all is ready; `m.then = f` after each change, and gives what
is wrong (a program that was left behind, a session that never ended); `m.cuts`, why a change of it may refuse calls, and
`m.cuts_rust`, why that to the Rust worker may."""
import concurrent.futures, fcntl, http.server, importlib.util, json, os, re, shutil, signal, socket, subprocess, sys, tempfile, threading, time
here = os.path.dirname(os.path.abspath(__file__)); repo = os.path.normpath(here + "/../.."); tools = here + "/gate"
iii = shutil.which(os.environ.get("III", "iii")); iiic = shutil.which(os.environ.get("IIIC", "iiic")); rust_bin = os.environ.get("RUST_BIN", "")
env = {k: v for k, v in os.environ.items() if not k.startswith("III") and not k.lower().endswith("_proxy") and not re.search("_(KEY|TOKEN|SECRET)$", k)} | {"III_TELEMETRY_ENABLED": "false"}
env["PATH"] = f"{os.path.dirname(iiic or '')}:{env['PATH']}"
LIMIT = {"allowed_effects": ["read-only"]}; READS = {"read", "call", "connect", "observe"}
count = bad = 0
def check(what, good, said=""):
    global count, bad
    count += 1; print(("ok     " if good else "FAILED ") + what + ("" if good else f": {str(said)[-2500:]}"), flush=True)
    if not good: bad += 1
def manifest(folder, key):
    """A list of names under `key` of an iii.worker.yaml, without a library to read YAML."""
    part = re.search(rf"^{key}:\n((?:[ #].*\n|\n)*)", open(folder + "/iii.worker.yaml").read() + "\n", re.M)
    return dict(re.findall(r"^  ([\w-]+): *(.*)$", part.group(1), re.M)) if part else {}
def sample(schema, root=None):
    """The smallest value that fits: a call has to reach what it is for."""
    root = root or schema
    if not isinstance(schema, dict): return None
    if "$ref" in schema:
        at = root
        for s in schema["$ref"].lstrip("#/").split("/"): at = at.get(s, {})
        return sample({k: v for k, v in at.items() if k != "$ref"}, root)
    if "const" in schema: return schema["const"]
    if schema.get("enum"): return schema["enum"][0]
    for some in ("oneOf", "anyOf", "allOf"):
        if schema.get(some): return sample(schema[some][0], root)
    kind = schema.get("type", "object" if "properties" in schema else None); kind = kind[0] if isinstance(kind, list) else kind
    if kind == "object": return {n: sample(schema["properties"][n], root) for n in schema.get("required", []) if n in schema.get("properties", {})}
    return {"string": "evil", "integer": 1, "number": 1, "boolean": True, "array": [], "null": None}.get(kind, {})
def built(worker):
    """Its program in the repository, with the pages that are in it."""
    at = f"{repo}/{worker}/iii"; newest = max(os.path.getmtime(os.path.join(r, n)) for r, d, names in os.walk(at) if "/tests" not in r and "/build" not in r for n in names)
    program = f"{at}/build/{worker}"
    if not os.path.exists(program) or os.path.getmtime(program) < max(newest, os.path.getmtime(iiic)):
        with open(f"{tempfile.gettempdir()}/gate-build-{worker}", "w") as turn: # another run of this script can build the same worker
            fcntl.flock(turn, fcntl.LOCK_EX)
            r = subprocess.run(["sh", "-c", "./build.sh" if os.path.exists(at + "/build.sh") else manifest(at, "scripts")["build"]], cwd=at, env=env | {"IIIC": iiic}, capture_output=True, text=True); assert r.returncode == 0, f"{worker} does not build: {r.stdout}{r.stderr}"
    return program
def inside(pid, calls):
    """Makes these C calls in the worker, as if its own code had turned on its user: whether each one went through."""
    with tempfile.NamedTemporaryFile("w", suffix=".gdb") as g:
        g.write("set confirm off\n" + "".join(f'set $r = (long)(int){c}\nprintf "=%ld\\n", $r\n' for c in calls) + "detach\n"); g.flush()
        out = subprocess.run(["gdb", "-q", "-batch", "-p", str(pid), "-x", g.name], capture_output=True, text=True, timeout=60)
    got = re.findall(r"^=(-?\d+)$", out.stdout, re.M); assert len(got) == len(calls), out.stdout + out.stderr
    return [int(x) >= 0 for x in got]
def free():
    with socket.socket() as s: s.bind(("127.0.0.1", 0)); return s.getsockname()[1]
class Mesh:
    def __init__(self, worker, policy):
        self.worker, self.policy, self.held = worker, policy, policy is not None
        self.unchanged, self.sealed = [], {worker}; self.settings, self.stands, self.asks, self.outside, self.programs, self.inside, self.secrets = {}, {}, [], [], [], {}, []
        self.ready = lambda: True; self.before = self.then = lambda: None; self.served = self.attacks = self.cuts = self.cuts_rust = None
        # Not in /tmp, which a seal keeps for itself.
        self.root = tempfile.mkdtemp(prefix=".gate-", dir=os.path.expanduser("~")); self.port = free(); self.url = f"ws://127.0.0.1:{self.port}"; self.log = self.root + "/log"; self.up = None
        # Not the loopback, which a seal leaves to the engine.
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as u: u.connect(("192.0.2.1", 9)); self.host = u.getsockname()[0]
        self.top = f"{repo}/{worker}/iii"; self.workers = {}; self.beside(worker)
        if os.path.exists(self.top + "/tests/gate.py"):
            sys.path.insert(0, self.top + "/tests"); spec = importlib.util.spec_from_file_location("of_" + worker, self.top + "/tests/gate.py"); of = importlib.util.module_from_spec(spec); spec.loader.exec_module(of); of.gate(self)
        interface = json.load(open(self.top + "/interface.json")) if os.path.exists(self.top + "/interface.json") else {"functions": []}
        # What only reads, and can show it, is open to one that may only read.
        self.functions = [{"id": f["id"], "sample": sample(f["request"]), "reads": f.get("grade") == "confirmed" and all(e["kind"] in READS for e in f["effects"])} for f in interface["functions"]]; self.interface = interface
    # ── for gate.py
    def beside(self, worker, seen=None):
        """Has this worker on the mesh too, with what it stands on: the one in iii, or the Rust one of `RUST_BIN`."""
        if worker in self.workers or worker == "configuration": return
        at = f"{repo}/{worker}"
        if os.path.exists(at + "/iii/iii.worker.yaml") and manifest(at + "/iii", "scripts"): self.workers[worker] = "iii"; needs = manifest(at + "/iii", "dependencies")
        elif os.path.exists(f"{rust_bin}/{worker}"): self.workers[worker] = "rust"; needs = manifest(at, "dependencies")
        else: print(f"       without {worker}: no iii, and no program in RUST_BIN"); return
        for n in needs: self.beside(n)
    def without(self, *workers):
        for w in workers: self.workers.pop(w, None)
    def set(self, worker, config=None, **more):
        s = self.settings.setdefault(worker, {})
        if config: s["config_override"] = config
        for k, v in more.items(): s[{"env": "environment"}.get(k, k)] = v
    def seal(self, *workers): self.sealed |= set(workers)
    def stand_in(self, name, answers, observes={}): self.without(name); self.stands[name] = answers, observes
    def service(self, handler, host=None):
        """Serves HTTP at `m.host`, and gives the port. `host`: for a worker that asks this machine only by 127.0.0.1, which a seal closes."""
        class Server(http.server.ThreadingHTTPServer): daemon_threads = True; request_queue_size = 256; handle_error = lambda *_: None
        s = Server((host or self.host, 0), handler); threading.Thread(target=s.serve_forever, daemon=True).start(); self.outside.append(s.server_address[1]); return s.server_address[1]
    def run(self, command, **more):
        """A program beside the mesh, which ends with it."""
        p = subprocess.Popen(command, env=env | more, start_new_session=True, stdout=open(f"{self.root}/beside.log", "a"), stderr=subprocess.STDOUT); self.programs.append(p); return p
    def ask(self, function, payload, good=lambda r: True, after=None): self.asks.append((function, payload, good, after))
    def call(self, function, payload=None, within=60, **fields):
        r = subprocess.run([iii, "trigger", "--engine", self.url, function, "--json", json.dumps(payload if payload is not None else fields)], capture_output=True, text=True, env=env, timeout=within)
        try: return json.loads(r.stdout) if r.stdout.strip() else r.stderr or None
        except ValueError: return r.stdout + r.stderr
    # ── the mesh
    def entry(self, worker, kind):
        at = f"{repo}/{worker}"; s = dict(self.settings.get(worker, {}))
        if kind == "rust": e = {"worker": "path://" + at, "scripts": {"run": f"{rust_bin}/{worker}"}}
        elif self.held and worker in self.sealed: e = {"worker": f"path://./{worker}"}; s["fx"] = {"sealed": True, **s.get("fx", {})}
        else: e = {"worker": f"path://{at}/iii", "scripts": {"run": built(worker)}}
        return e | s
    def write(self, own="iii"):
        kinds = self.workers | {self.worker: own}; all_ = {w: self.entry(w, k) for w, k in kinds.items() if k}
        node = lambda name, file, **more: {"worker": f"path://./{name}", "scripts": {"run": f"node {file}"}, **more}
        all_["load"] = node("load", "load.mjs")
        for n, (answers, observes) in self.stands.items(): all_[n] = node(n, "stand.mjs", environment={"NAME": n, "SERVES": json.dumps(answers), "OBSERVES": json.dumps(observes)})
        if self.held: all_["mole"] = node("mole", "attack.mjs", environment={"NAME": "mole", **self.who()}, fx=LIMIT)
        open(self.root + "/worker-compose.yaml", "w").write(json.dumps({"engine": {"url": self.url, **({"policy": self.policy} if self.held else {})}, "containers": all_}, indent=1)); return len(all_)
    def who(self): return {"WORKER": self.worker, "FUNCTIONS": json.dumps(self.functions)} | ({"OWN": "./own.mjs"} if self.attacks else {})
    def folder(self):
        for name in ("load", "mole", *self.stands):
            shutil.copytree(tools, f"{self.root}/{name}"); open(f"{self.root}/{name}/iii.worker.yaml", "w").write(f"iii: v1\nname: {name}\nlanguage: node\ndescription: A test.\nscripts:\n  start: node load.mjs\n")
            if self.attacks: shutil.copy(f"{self.top}/tests/{self.attacks}", f"{self.root}/{name}/own.mjs")
        mine = [w for w, k in self.workers.items() if k == "iii"]
        with concurrent.futures.ThreadPoolExecutor(2) as pool: list(pool.map(built, mine))
        if not self.held: return
        for w in mine: shutil.copytree(f"{repo}/{w}/iii", f"{self.root}/{w}", ignore=shutil.ignore_patterns("rust", "node_modules", *(["build"] if w in self.sealed else [])))
        mine = [w for w in mine if w in self.sealed]
        # Built in the project that runs it, which is what a seal goes by, and after the workers whose types it uses.
        builds, few = {}, threading.Semaphore(3)
        def build(w):
            for n in manifest(f"{self.root}/{w}", "dependencies"):
                if n in builds: builds[n].result()
            with few: r = subprocess.run([iiic, "build", f"{self.root}/{w}"], capture_output=True, text=True, env=env)
            assert r.returncode == 0, r.stdout + r.stderr
        with concurrent.futures.ThreadPoolExecutor(len(mine)) as pool:
            order = []; [self.after(w, order) for w in mine]
            for w in order:
                if w in mine: builds[w] = pool.submit(build, w)
            for f in builds.values(): f.result()
    def opens(self, place):
        """Whether the worker may get to the services of `m.service` there."""
        own = self.settings.get(self.worker, {}); said = str(place.get("host") or own.get("environment", {}).get(place.get("env")) or ("config" in place and own.get("config_override")) or place.get("default"))
        return said.split(":")[0] == "*" or self.host in said
    def after(self, w, order):
        """Adds `w` to `order`, after what it stands on."""
        if w in order or self.workers.get(w) != "iii": return
        for n in manifest(f"{repo}/{w}/iii", "dependencies"): self.after(n, order)
        order.append(w)
    def logs(self, worker=None, lines=15): return subprocess.run(f"tail -n {lines} {self.root}/.iii/compose/*/logs/{worker or self.worker}*", shell=True, capture_output=True, text=True).stdout
    def __enter__(self):
        try:
            n = self.write("rust" if self.rust() else "iii"); self.folder() # a seal looks for the project in which a program was built
            self.up = subprocess.Popen([iii, "compose", "--up"], cwd=self.root, env=env, stdout=open(self.log, "w"), stderr=subprocess.STDOUT, start_new_session=True)
            for _ in range(900):
                time.sleep(.1)
                if f"✓ Containers Running ({n}/{n})" in open(self.log).read(): break
                if self.up.poll() is not None: break
            else: raise AssertionError("the mesh does not start: " + open(self.log).read()[-4000:])
            assert self.up.poll() is None, open(self.log).read()[-4000:]
            for _ in range(100): # Compose waits for a worker, and not for what it serves
                if isinstance(self.call("engine::functions::info", function_id="load::halt"), dict): break
                time.sleep(.1)
            why = self.settled(); assert why is True, f"not ready: {why}\n{self.logs()}"; self.before(); return self
        except BaseException: self.__exit__(1); raise
    def rust(self): return not self.held and os.path.exists(f"{rust_bin}/{self.worker}")
    def settled(self, within=30):
        end = time.time() + within
        while (why := self.ready()) is not True and time.time() < end: time.sleep(.2)
        return why
    def __exit__(self, wrong, *_):
        if self.up:
            try: subprocess.run([iii, "compose", "down"], cwd=self.root, env=env, capture_output=True, timeout=60)
            except subprocess.TimeoutExpired: pass
        for p in [*self.programs, *([self.up] if self.up else [])]:
            try: os.killpg(p.pid, signal.SIGTERM); p.wait(20)
            except subprocess.TimeoutExpired: os.killpg(p.pid, signal.SIGKILL)
            except ProcessLookupError: pass
        shutil.rmtree(self.root, ignore_errors=True) if not bad and not wrong else print("look at", self.root)
    # ── what is asked of it
    def ids(self, worker):
        said = self.call("engine::workers::list"); return {w["id"] for w in said["workers"] if w.get("name") == worker} if isinstance(said, dict) else {said}
    def change(self, to, worker=None):
        t = time.time(); was = self.ids(worker or self.worker)
        if to == "again": r = self.call("compose::restart", within=150, worker=worker or self.worker)
        else: self.write(to); r = self.call("compose::up", within=150, file=self.root + "/worker-compose.yaml")
        same = was & self.ids(worker or self.worker); self.unchanged += [f"{worker or self.worker} {to}: {r}"] if same else [] # what Compose takes for no change tests nothing
        return f"[{worker or ''} {to} {time.time() - t:.1f} s] {json.dumps(r)[:1500]}\n"
    def one(self):
        """One call by itself: whether it is what it should be."""
        f, payload, good, _ = self.asks[0]; r = self.call(f, json.loads(json.dumps(payload).replace('"$n"', "0").replace("$n", "0")))
        try: return good(r) is True or r
        except Exception: return r
    def under_load(self, what, steps, refused=None, quiet=True):
        """`refused`: why calls may be refused meanwhile."""
        before = self.served() if self.served else None; begun = self.call("load::go", {"asks": [{"function": f, "payload": p} for f, p, _, _ in self.asks], "at_once": 8})
        out = f"{begun}\n"; time.sleep(1.5)
        try:
            for s in steps: out += str(s()); time.sleep(1.5)
        finally: tally = self.call("load::halt", within=90)
        if not isinstance(tally, dict): check(f"{what}: the load came to an end", False, (tally, out)); return
        check(f"{what}: it was changed", not self.unchanged, self.unchanged); self.unchanged = []
        answers = [r for r in tally["rows"] if r["what"] == "answer"]; why = {r["said"]: r["count"] for r in tally["rows"] if r["what"] == "refused"}; got = sum(r["count"] for r in answers); odd = []
        for r in answers:
            try: good = self.asks[r["ask"]][2](json.loads(r["said"])) is True
            except Exception as e: good = False; r["said"] += f" ({type(e).__name__}: {e})"
            if not good: odd.append(r["said"][:600])
        print(f"       {what}: {got} answers in {tally['ms'] / 1000:.1f} s, {sum(why.values())} refused, the slowest {max((r['slowest'] for r in tally['rows']), default=0)} ms" + "".join(f"\n       {n} x {k[:300]}" for k, n in why.items()), flush=True)
        check(f"{what}: answers come, and each is right", got > 0 and not odd, (odd[:3], why, out))
        if not refused: check(f"{what}: nobody is refused", not why, (why, out))
        if before and not refused:
            time.sleep(1.5); begun, whole = (a - b for a, b in zip(self.served(), before)); check(f"{what}: the service answers nobody in vain", begun == whole == got, (begun, whole, got, out))
        if wrong := self.then(): check(f"{what}: nothing is left behind", False, wrong)
        for i, (_, _, _, after) in enumerate(self.asks):
            if after: wrong = after(tally["done"].get(str(i), []), tally["unknown"].get(str(i), [])); check(f"{what}: what was acknowledged is there, once", not wrong, wrong)
        return out
def live(worker):
    with Mesh(worker, None) as m:
        first = m.one(); check("it is there, and answers", first is True, (first, m.logs()))
        cuts = m.cuts; back = lambda: f"ready: {m.settled()}\n"
        if m.rust():
            # The Rust worker need not wait for what it is doing when it is told to end.
            m.under_load("from Rust to iii", [lambda: m.change("iii"), back], "the Rust worker ends")
            who = m.call("engine::workers::list")["workers"]; check("it is the one in iii that answers", any(w.get("name") == worker and w.get("runtime") == "iii" for w in who), who)
        m.under_load("started again, twice", [lambda: m.change("again"), lambda: m.change("again")], cuts)
        m.under_load("taken away and back", [lambda: m.change(None), lambda: m.change("iii"), back], "it is away"); last = m.one(); check("and it answers as before", last is True, (last, m.logs()))
        for w in [w for w in manifest(m.top, "dependencies") if w in m.workers]: m.under_load(f"{w} is started again under it", [lambda: m.change("again", w), back], m.cuts)
        if m.rust(): m.under_load("from iii to Rust", [lambda: m.change("rust"), back], m.cuts_rust or cuts)
def held(worker, policy):
    with Mesh(worker, policy) as m:
        who = f"{policy}:"; status = lambda: next((c for c in m.call("compose::status")["containers"] if c["container"] == worker), {}); pid = lambda: int(status()["sealed_run"]["vm_id"].split("-")[1])
        s = status(); p = pid(); proc = open(f"/proc/{p}/status").read(); check(f"{who} the system holds it", s.get("boundary") == "process" and "NoNewPrivs:\t1" in proc and "Seccomp:\t2" in proc, (s, proc))
        first = m.one(); check(f"{who} it works there", first is True, (first, m.logs()))
        grades = {f["id"]: f for f in m.interface["functions"]}; wrong = {}
        for i, f in grades.items():
            x = m.call("engine::functions::info", function_id=i); of = x.get("effects", {}) if isinstance(x, dict) else {}
            if of.get("grade") != f["grade"] or of.get("earned_by", {}).get("method") != "compiled": wrong[i] = (f["grade"], of.get("grade"), str(x)[:200])
        check(f"{who} its functions have the grades that its interface vouches for", not wrong, wrong)
        def leaks(heard): return [s for s in m.secrets if s in json.dumps(heard)]
        box = {}; m.under_load(f"{who} a worker with a limit attacks", [lambda: box.update(got=m.call("mole::attack", {}, within=300)) or ""], None)
        check(f"{who} it gets nowhere", box["got"] == {}, box["got"]); heard = m.call("mole::heard", {}); check(f"{who} and hears no secret", isinstance(heard, list) and not leaks([heard, box]), leaks([heard, box]) or heard)
        if policy == "strict": # An open mesh lets a stranger in, as its user wants.
            x = subprocess.Popen(["node", tools + "/attack.mjs", "once"], env={**env, "III_URL": m.url, **m.who(), **({"OWN": f"{m.top}/tests/{m.attacks}"} if m.attacks else {})}, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True); m.programs.append(x)
            m.under_load(f"{who} a stranger attacks", [lambda: box.update(got=json.loads(x.stdout.readline())) or ""]); check(f"{who} it gets nowhere", box["got"] == {}, box["got"])
            one = m.one(); x.stdin.write("\n"); x.stdin.flush(); heard = json.loads(x.stdout.readline()); check(f"{who} and hears nothing", heard == [] and one is True, (heard, one))
        check(f"{who} it is the same process still", pid() == p and m.one() is True, status())
        said = m.call("engine::identity::report"); check(f"{who} the user can read of it", any(worker in str(r) for r in said["refusals"]), said)
        # Its own code turns on its user. It gets to what its interface names, and to nothing else.
        places = [x["place"] for x in m.interface.get("places", [])]; net = any(x.get("protocol") in ("tcp", "tls") and "listen" not in x and m.opens(x) for x in places); nobody = socket.create_server((m.host, 0)); NEW = 0o101
        def to(port): number = 42 if os.uname().machine == "x86_64" else 203; return f"syscall({number}, (int)socket(2, 1, 0), {{{', '.join(f'(char){b}' for b in [2, 0, port >> 8, port & 255, *map(int, m.host.split('.')), *[0] * 8])}}}, 16, 0)" # a `sockaddr_in`
        calls = {**{to(x): net for x in m.outside}, to(nobody.getsockname()[1]): False, 'open("/etc/passwd", 0)': False, f'open("{m.root}/worker-compose.yaml", 0)': False, f'open("{m.root}/evil", {NEW}, 0600)': False, f'open("{m.root}/{worker}/more", {NEW}, 0600)': False, 'open("/proc/self/environ", 0)': False, 'execve("/bin/sh", 0, 0)': False, 'ptrace(0, 0, 0, 0)': False, 'kill(1, 0)': False, 'socket(1, 1, 0)': False, 'socket(2, 3, 1)': False, f'open("{m.root}/{worker}/build/{worker}", 1)': False, **m.inside}
        got = dict(zip(calls, inside(p, calls))); check(f"{who} its code gets to nothing but what its interface names", got == calls, {k: v for k, v in got.items() if v != calls[k]})
        m.under_load(f"{who} the next one takes its place", [lambda: m.change("again")], m.cuts); check(f"{who} it is another process", pid() != p)
        # Who can write its files on the disk changes it.
        mine = f"{m.root}/{worker}"; exe = f"{mine}/build/{worker}"; was = open(exe, "rb").read()
        def put(b): os.remove(exe); open(exe, "wb").write(b); os.chmod(exe, 0o755)
        put(b"#!/bin/sh\ntouch " + m.root.encode() + b"/evil\n"); r = m.change("again"); check(f"{who} another program is refused", not os.path.exists(m.root + "/evil") and "FX_SEAL" in r, r); put(was)
        i = mine + "/interface.json"; text = open(i).read(); more = json.loads(text); more["places"] = more.get("places", []) + [{"name": worker + ":Evil", "place": {"folder": "."}, "access": "all"}]
        open(i, "w").write(json.dumps(more, indent=2)); r = m.change("again"); check(f"{who} another interface is refused", "FX_SEAL" in r, r); open(i, "w").write(text)
        r = m.change("again"); why = m.settled(); end = time.time() + 5
        while (one := m.one()) is not True and "function_not_found" in str(one) and time.time() < end: time.sleep(.1) # ready is when it has registered, just before its functions
        check(f"{who} its own comes back, and answers", one is True and status().get("boundary") == "process", (r, why, one, status(), m.logs()))
if __name__ == "__main__":
    if len(sys.argv) < 2 or sys.argv[1].startswith("-") or not (iii and iiic): sys.exit(__doc__ if len(sys.argv) < 2 or iii and iiic else "set III and IIIC")
    worker, parts = sys.argv[1], sys.argv[2:] or ["live", "strict", "open"]
    for part in parts:
        try: live(worker) if part == "live" else held(worker, part)
        except AssertionError as e: check(f"{part}: it runs", False, e)
    print(f"{worker}: {count - bad} of {count}"); sys.exit(bool(bad))
