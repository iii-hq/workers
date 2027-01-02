"""All workers that are written in iii, at once: what differs from the workers they were made from, and whether they run
together on one engine.

  all.py [engine] [part..] [-w worker,worker] [--release] [--more]     no part: all of them
    build     checks, tests and builds each `<worker>/iii`, in copies: nothing is written into the workers
    compare   its interface against the schemas, the source and the README of the original
    live      all of them on one engine: who connects, who ends, memory, and whether the catalog is the interface
    calls     every function that only reads, with the smallest input: crashes, internal errors, answers that do not fit.
              --more: also those that only their name says to read (`list`, `get`, `status` ..)
    suites    the originals' own tests that speak to a worker, and how to point them at the one in iii: SUITES.md

`III` (or the first argument) is the engine or its folder, `IIIC` the compiler. `BUILDS` holds the copies, builds and logs
(../../../all-builds), `REPORTS` gets ALL.md and SUITES.md (../../../gaps), `RUST_BIN` has builds of workers that stay as
they are, as folders with `:` between. `GDB=worker,worker` starts these under gdb, and their log has where they crashed. `live` and `calls` run in a network and a process space of their own (`unshare`, as
root): nothing reaches the outside, and nothing stays behind. Parts can run side by side: each has its own engine."""
import concurrent.futures, contextlib, ctypes, fcntl, hashlib, json, os, re, shutil, signal, socket, struct, subprocess, sys, tempfile, time
here = os.path.dirname(os.path.abspath(__file__)); top = os.path.abspath(here + "/../.."); home = os.path.dirname(top)
PARTS = ("build", "live", "calls", "compare", "suites")
args = sys.argv[1:]; release = "--release" in args; more = "--more" in args; only = None
if "-w" in args: i = args.index("-w"); only = set(args[i + 1].split(",")); del args[i:i + 2]
args = [a for a in args if a not in ("--release", "--more")]; inside = "--inside" in args; args = [a for a in args if a != "--inside"]
parts = [a for a in args if a in PARTS + ("originals",)]; rest = [a for a in args if a not in parts]
if "-h" in args or "--help" in args or len(rest) > 1: sys.exit(__doc__)
def program(path, name): return os.path.join(path, name) if os.path.isdir(path) else path
iii = os.path.abspath(program(rest[0], "iii")) if rest else shutil.which(program(os.environ.get("III", "iii"), "iii")) or "iii"
iiic = os.environ.get("IIIC", "iiic"); builds = os.path.abspath(os.environ.get("BUILDS", home + "/all-builds")); reports = os.environ.get("REPORTS", home + "/gaps")
rust_bin = os.environ.get("RUST_BIN", f"{home}/wt/release:{home}/wt/debug").split(":")
# What a program of a test gets to see. No key of whoever runs this is in it.
clean = {k: os.environ[k] for k in ("PATH", "LANG", "USER", "TERM") if k in os.environ} | {"III_TELEMETRY_ENABLED": "false"}
workers = sorted(w for w in os.listdir(top) if os.path.exists(f"{top}/{w}/iii/iii.worker.yaml") and (not only or w in only))
os.makedirs(builds + "/results", exist_ok=True); os.makedirs(builds + "/logs", exist_ok=True)

# What is wrong, the most serious first. The number of a kind is its place in the report.
KINDS = ["does not check", "does not build", "its tests fail", "ended", "does not connect", "serves nothing", "loses its connection", "crashed by a call", "function missing", "not in the catalog",
         "internal error", "no answer in time", "answer does not fit", "function missing, perhaps", "field missing", "required differs", "type differs", "values differ", "error code missing, perhaps",
         "only in the catalog", "looser or tighter without harm", "field added", "function added", "description differs", "null differs", "does not stop when asked", "undeclared error", "title differs", "note"]
found = {}
def say(worker, kind, text): found.setdefault(worker, []).append([KINDS.index(kind), kind, text])
@contextlib.contextmanager
def lock(name):
    with open(f"{builds}/.{name}.lock", "w") as f: fcntl.flock(f, fcntl.LOCK_EX); yield
def text_of(path):
    try: return open(path, encoding="utf-8", errors="replace").read()
    except OSError: return ""
def run(command, within, **more_args):
    """Code and text of a program, which ends with its time, and all that it started with it."""
    p = subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace", start_new_session=True, preexec_fn=with_parent, **more_args)
    try: out, _ = p.communicate(timeout=within); return p.returncode, out
    except subprocess.TimeoutExpired: os.killpg(p.pid, signal.SIGKILL); out, _ = p.communicate(); return -1, out + f"\nnot done after {within} s"

# --- build
def files_of(worker):
    for root, folders, names in os.walk(f"{top}/{worker}/iii"):
        if root == f"{top}/{worker}/iii": folders[:] = [f for f in folders if f not in ("build", "node_modules")]
        folders[:] = [f for f in folders if f not in ("rust", "target", ".git")] # Its own tests may take in files of `tests`.
        for n in sorted(names): yield os.path.relpath(os.path.join(root, n), f"{top}/{worker}/iii")
def copied(worker):
    """A copy of the worker as it is now, in the folder of the builds, and whether it changed since the last time."""
    at = f"{builds}/{worker}"; stamp = hashlib.sha256(str(os.stat(iiic).st_mtime if os.path.exists(iiic) else 0).encode())
    names = list(files_of(worker)); content = {n: open(f"{top}/{worker}/iii/{n}", "rb").read() for n in names}
    for n in sorted(names): stamp.update(n.encode() + b"\0" + content[n])
    if text_of(at + "/.stamp") == stamp.hexdigest(): return at, False
    shutil.rmtree(at, ignore_errors=True)
    for n in names:
        os.makedirs(os.path.dirname(f"{at}/{n}"), exist_ok=True); open(f"{at}/{n}", "wb").write(content[n])
        if os.access(f"{top}/{worker}/iii/{n}", os.X_OK): os.chmod(f"{at}/{n}", 0o755)
    return at, stamp.hexdigest()
def built(worker):
    """The program of a worker, built when its source or the compiler changed, or why there is none."""
    with lock(worker):
        at, stamp = copied(worker); mode = "release" if release else "dev"; out = f"{at}/build/{worker}"
        known = json.loads(text_of(at + "/.built") or "{}") if not stamp else {}
        if known.get("mode") in (mode, "release"): return out if os.path.exists(out) else None, known
        known = {"mode": mode}
        code, text = run([iiic, "check", at], 300, env=clean | {"HOME": builds}, cwd=builds); known["check"] = None if code == 0 else text
        if code == 0:
            code, text = run([iiic, "build"] + ([] if release else ["--dev"]) + [at], 600, env=clean | {"HOME": builds}, cwd=builds); known["build"] = None if code == 0 and os.path.exists(out) else text
        known["bytes"] = os.path.getsize(out) if os.path.exists(out) else 0
        open(at + "/.built", "w").write(json.dumps(known))
        if stamp: open(at + "/.stamp", "w").write(stamp)
        return out if known["bytes"] else None, known
def first(text, lines=3): return " / ".join(x.strip() for x in text.strip().splitlines()[:lines])[:400].replace(builds + "/", "")
def part_build():
    def one(w):
        program, known = built(w); tested = None
        if program: tested = run([iiic, "test", f"{builds}/{w}"], 300, env=clean | {"HOME": builds}, cwd=builds)
        return w, known, tested
    with concurrent.futures.ThreadPoolExecutor(4) as pool: done = list(pool.map(one, workers))
    good = 0
    for w, known, tested in done:
        if known.get("check"): say(w, "does not check", first(known["check"]))
        elif known.get("build"): say(w, "does not build", first(known["build"]))
        elif tested[0]: open(f"{builds}/logs/{w}.test", "w").write(tested[1]); say(w, "its tests fail", first("\n".join(x for x in tested[1].splitlines() if not x.startswith("ok")), 4))
        else: good += 1
    size = sum(os.path.getsize(os.path.join(r, n)) for r, _, names in os.walk(builds) for n in names if not os.path.islink(os.path.join(r, n)))
    return f"{good} of {len(workers)} check, pass their tests and are built; programs {sum(k.get('bytes', 0) for _, k, _ in done) >> 20} MB, the folder {size >> 20} MB"

# --- compare
def resolved(schema, root, seen=()):
    """Without `$ref` and single `allOf`; None when it comes back to itself."""
    if schema is True: return {}, seen
    while isinstance(schema, dict):
        if "$ref" in schema:
            if schema["$ref"] in seen: return None, seen
            seen += (schema["$ref"],); to = root
            for step in schema["$ref"].lstrip("#/").split("/"): to = to.get(step.replace("~1", "/").replace("~0", "~"), {}) if isinstance(to, dict) else {}
            schema = {**to, **{k: v for k, v in schema.items() if k != "$ref"}}
        elif isinstance(schema.get("allOf"), list) and len(schema["allOf"]) == 1: schema = {**schema["allOf"][0], **{k: v for k, v in schema.items() if k != "allOf"}}
        else: return schema, seen
    return {}, seen
def values(s): return [s["const"]] if "const" in s else s.get("enum")
def flat(schema, root, path="", out=None, seen=(), required=True):
    """Each field by its path: types, values, whether it has to be there, whether it may be null, and its texts."""
    out = {} if out is None else out; s, seen = resolved(schema, root, seen)
    here_ = out.setdefault(path, {"types": set(), "values": set(), "required": required, "null": False, "text": "", "title": ""})
    if s is None: here_["types"].add("again"); return out
    here_["text"] = here_["text"] or s.get("description", ""); here_["title"] = here_["title"] or s.get("title", "")
    kinds = s.get("type", []); kinds = {kinds} if isinstance(kinds, str) else set(kinds)
    choices = [c for c in s.get("oneOf", s.get("anyOf", []))]; vs = values(s)
    if "null" in kinds: here_["null"] = True; kinds.discard("null")
    if vs is not None:
        here_["null"] |= None in vs; here_["values"] |= {json.dumps(v) for v in vs if v is not None}
        kinds = kinds or {{str: "string", bool: "boolean", int: "integer", float: "number"}.get(type(v), "object") for v in vs if v is not None}
    if not kinds and "properties" in s: kinds = {"object"}
    if not kinds and not choices and vs is None: kinds = {"any"}
    here_["types"] |= kinds
    for name, p in (s.get("properties") or {}).items(): flat(p, root, f"{path}.{name}", out, seen, name in s.get("required", []))
    if s.get("items") not in (None, True, {}): flat(s["items"], root, path + "[]", out, seen)
    if s.get("additionalProperties") not in (None, True, False, {}): flat(s["additionalProperties"], root, path + "{}", out, seen)
    parts_ = []; tags = []
    for c in choices:
        r, _ = resolved(c, root, seen); r = r or {}
        tags.append({n: values(x)[0] for n, p in r.get("properties", {}).items() for x in [resolved(p, root, seen)[0] or {}] if values(x) and len(values(x)) == 1} if r.get("type") != "null" else None)
    real = [t for t in tags if t is not None]; common = next((n for n in sorted(real[0]) if all(n in t for t in real) and len({str(t[n]) for t in real}) == len(real)), None) if len(real) > 1 else None
    for c, t in zip(choices, tags):
        if t is None: here_["null"] = True; continue
        if common: here_["types"].add("object")
        parts_.append(flat(c, root, path + (f"<{t[common]}>" if common else ""), {}, seen))
    for p in parts_:
        for k, v in p.items():
            o = out.setdefault(k, {**v, "types": set(), "values": set()}); o["types"] |= v["types"]; o["values"] |= v["values"]; o["null"] |= v["null"]
            if k != path: o["required"] = o["required"] and v["required"] and all(k in q for q in parts_ if k.split("<")[0] == k)
    return out
def plain(text): return re.sub(r"\s+", " ", text or "").strip()
def differences(worker, function, side, was, now):
    a, b = flat(was, was), flat(now, now); gone = []
    if a[""]["types"] == {"any"} or b[""]["types"] == {"any"}:
        if a[""]["types"] != b[""]["types"]: say(worker, "type differs", f"{function} {side}: {'/'.join(sorted(a['']['types']))} is {'/'.join(sorted(b['']['types']))}")
        return
    def under(p, tops): return any(p != t and p.startswith(t) and p[len(t)] in ".[{<" for t in tops)
    for kind, one, other in (("field missing", a, b), ("field added", b, a)):
        tops = [p for p in one if p not in other and p]
        # A tagged variant without a field of its own is its fields.
        for p in tops:
            if not under(p, tops): say(worker, kind, f"{function} {side}{p}{' (required)' if one[p]['required'] else ''}")
    for p in a:
        if p not in b: continue
        x, y = a[p], b[p]; at = f"{function} {side}{p}"
        if x["types"] != y["types"] and "again" not in x["types"] | y["types"]: say(worker, "type differs", f"{at}: {'/'.join(sorted(x['types']))} is {'/'.join(sorted(y['types']))}")
        if x["required"] != y["required"]: say(worker, "looser or tighter without harm" if x["required"] is (side != "response") else "required differs", f"{at}: {'required' if x['required'] else 'optional'} is {'required' if y['required'] else 'optional'}")
        if x["values"] != y["values"]: say(worker, "values differ", f"{at}: " + ", ".join([f"-{v}" for v in sorted(x["values"] - y["values"])] + [f"+{v}" for v in sorted(y["values"] - x["values"])])[:200])
        if x["null"] != y["null"]: say(worker, "null differs", f"{at}: {'may' if x['null'] else 'may not'} be null before")
        if plain(x["text"]) != plain(y["text"]) and p: say(worker, "description differs", f"{at}: \"{plain(x['text'])[:70]}\" is \"{plain(y['text'])[:70]}\"")
        elif x["title"] != y["title"]: say(worker, "title differs", f"{at}: \"{x['title']}\" is \"{y['title']}\"")
SOURCES = (".rs", ".go", ".ts", ".mts", ".mjs", ".js", ".py")
def source_of(worker):
    """The original's own code without its tests, with the crates of this repository that it uses."""
    todo, done, out = [f"{top}/{worker}"], set(), {}
    while todo:
        at = todo.pop()
        if at in done: continue
        done.add(at)
        for c in re.findall(r'path\s*=\s*"([^"]+)"', text_of(at + "/Cargo.toml")):
            c = os.path.normpath(os.path.join(at, c))
            if c.startswith(top + "/crates/") and os.path.isdir(c): todo.append(c)
        for root, folders, names in os.walk(at):
            folders[:] = [f for f in folders if f not in ("iii", "node_modules", "target", "dist", "tests", "test", "testkit", "ui", "native-ui", "web", "vendor", "examples", "benches", "build", ".git", "specs")]
            for n in names:
                if not n.endswith(SOURCES) or re.search(r"(^|[_.])tests?\.", n): continue
                text = text_of(os.path.join(root, n)); cut = re.search(r"#\[cfg\((all\()?test\b[^\n]*\n(\s*#\[[^\n]*\n)*\s*(pub(\([^)]*\))? )?mod \w+ \{", text)
                out[os.path.relpath(os.path.join(root, n), top)] = text[:cut.start()] if cut else text
    return out
ID = r"[a-z][\w-]*(?:::[\w-]+)+"
def part_compare():
    if any(original(w) for w in workers): alone(["originals"])
    for w in workers:
        now = json.loads(text_of(f"{builds}/{w}/interface.json") or text_of(f"{top}/{w}/iii/interface.json") or '{"functions": []}'); functions = {f["id"]: f for f in now["functions"]}; served = set(json.loads(text_of(f"{builds}/results/catalog.json") or "{}").get(w, []))
        mine = "\n".join(text_of(f"{top}/{w}/iii/{n}") for n in files_of(w) if n.endswith(".iii")); broken = json.loads(text_of(f"{builds}/{w}/.built") or "{}").get("check")
        if broken: say(w, "note", "it does not check now, so its interface may be older than its source: what is missing here may be there")
        def there(i): return i in functions or i in served or i.endswith(("::native-ui", "::ui-content", "::configuration-id")) and i.rsplit("::", 1)[1].replace("-", "_") in mine.replace("-", "_")
        def missing(i, surely): say(w, "function missing" if surely and not (broken and re.search(rf"\bfn {re.escape(i.split('::')[-1].replace('-', '_'))}\b", mine.replace("-", "_"))) else "function missing, perhaps", i + f" ({surely or perhaps})")
        golden = {}
        for root, _, names in os.walk(f"{top}/{w}/tests/golden/schemas"):
            for n in sorted(names):
                if n.endswith(".json"): g = json.loads(text_of(os.path.join(root, n)))
                else: continue
                if isinstance(g, dict) and "function_id" in g: golden[g["function_id"]] = g
        said = json.loads(text_of(f"{builds}/results/original-{w}.json") or "{}"); known = {**said, **golden}
        code = source_of(w); every = "\n".join(code.values()); readme = text_of(f"{top}/{w}/README.md"); manifest = text_of(f"{top}/{w}/iii.worker.yaml")
        own = {i.split("::")[0] for i in functions} | {i.split("::")[0] for i in golden} | {w}
        registered, mentioned = {}, {}
        for path, text in code.items():
            for m in re.finditer(r'["\'`](' + ID + r')["\'`]', text):
                i = m.group(1); line = text[text.rfind("\n", 0, m.start()) + 1:m.start()]; before = text[max(0, m.start() - 160):m.start()]
                if i.split("::")[0] not in own or line.lstrip().startswith(("//", "#", "*")): continue
                where = f"{path}:{text.count(chr(10), 0, m.start()) + 1}"
                called = re.search(r"(call|trigger|invoke|observe|request)\w*\s*\(\s*[^;)]*$|CallRequest[^;]*$", before[-90:])
                if re.search(r"(regist|RegisterFunction)[^;]*$", before, re.I) and not re.search(r"call\w*\($", before) or re.search(r"const\s+\w+\s*(:[^=]*)?=\s*$", before): registered.setdefault(i, where)
                elif not called: mentioned.setdefault(i, where)
        for i in re.findall(r"^\|\s*`(" + ID + r")`", readme, re.M) + re.findall(r"^#+.*?`(" + ID + r")`", readme, re.M):
            if i.split("::")[0] in own and not any(k.startswith(i + "::") for k in {**functions, **known, **registered}): mentioned.setdefault(i, f"{w}/README.md")
        for i in sorted(known):
            if not there(i): missing(i, "golden" if i in golden else "the original registers it")
        listed = " ".join([readme, manifest]); perhaps = ""
        for i, where in sorted({**mentioned, **registered}.items()):
            if there(i) or i in known: continue
            perhaps = where; missing(i, where if i in registered and not said and re.search(rf"`{re.escape(i)}`", listed) else None)
        joined = plain(re.sub(r'\\\n\s*|"\s*\n?\s*"|\n\s*//[/!]?', " ", every).replace('\\"', '"')); words = set(re.findall(r"\w+", every))
        for i, f in sorted(functions.items()):
            if i in known:
                g = known[i]
                if "description" in g and plain(g["description"]) != plain(f["description"]): say(w, "description differs", f"{i}: \"{plain(g['description'])[:80]}\" is \"{plain(f['description'])[:80]}\"")
                request, response = (g.get(k + "_schema", g.get(k + "_format")) for k in ("request", "response"))
                if request is not None: differences(w, i, "request", request, f["request"])
                if response is not None: differences(w, i, "response", response, f["response"])
                if g.get("args_format") and f.get("args"): differences(w, i, "args", g["args_format"], f["args"])
                continue
            if re.search(r"::observer-\d+$", i): continue # An observer without a name.
            tail = i.split("::", 1)[1]
            if i not in every and i not in readme and not re.search(r'["\'`:}]' + re.escape(tail) + r'["\'`]', every): say(w, "function added", i); continue
            if plain(f["description"]) not in joined: say(w, "description differs", f"{i}: \"{plain(f['description'])[:80]}\" is not in the original's source")
            for side in ("request", "response"):
                for p in flat(f[side], f[side]):
                    name = re.split(r"[.\[\]{}<>]", p.rstrip("[]{}"))[-1]; humps = re.sub(r"_(\w)", lambda m: m.group(1).upper(), name); snake = re.sub(r"(?<!^)([A-Z])", r"_\1", name).lower()
                    if "." in p and re.fullmatch(r"\w+", name) and not {name, humps, snake, "r#" + name} & words: say(w, "field added", f"{i} {side}{p}: no such word in the original's source")
        # Error codes: what stands in the original as one, and nowhere in the worker in iii.
        mine += json.dumps(now)
        codes = set(re.findall(r'\bcode:\s*(?:Some\()?"(\w+)"', every)) | set(re.findall(r'(?:_CODE|ERR\w*|CODE_\w+)\s*(?::[^=\n]*)?=\s*"(\w+)"', every)) | set(re.findall(r'Error::\w*\(\s*"([A-Z][A-Z0-9]*_[A-Z0-9_]+)"', every)) | set(re.findall(r"^\|\s*`([A-Z][A-Z0-9_]{3,}|[A-Z]+[0-9]{3})`", readme, re.M))
        for c in sorted(codes):
            variant = "".join(x.capitalize() for x in c.split("_"))
            if len(c) > 2 and not c.isdigit() and not re.search(rf"\b({c}|{variant})\b", mine) and not re.search(rf"(var|var_os|env|getenv)\W+{c}\b|\benv\W+{c}", every): say(w, "error code missing, perhaps", c)
    serious = sum(any(k < KINDS.index("error code missing, perhaps") for k, _, _ in found.get(w, [])) for w in workers)
    return f"{len(workers) - serious} of {len(workers)} have the functions and fields of the original, as far as its schemas and source say"

# --- live
STAY = ("configuration", "ide", "database", "image-resize") # Workers that others need and that stay as they are.
# What one has to be told before it starts (the engine fills in the variables of the settings). No key is real, and there is nobody outside to show it to.
TOLD = {"engine": {"DEVIN_API_KEY": "none", "DEVIN_ORG_ID": "none"}, "mcp-server": {"III_MCP_DANGEROUSLY_RUN_WITHOUT_RBAC": "true", "III_MCP_DANGEROUSLY_ALLOW_PUBLIC_HTTP": "true"}}
def existing(worker):
    return next((f"{d}/{worker}" for d in rust_bin if os.access(f"{d}/{worker}", os.X_OK) and os.path.isfile(f"{d}/{worker}")), None)
def original(worker): return None if os.path.isdir(f"{top}/{worker}/tests/golden/schemas") else existing(worker)
def with_parent(): ctypes.CDLL(None).prctl(1, signal.SIGKILL) # However this one ends, what it started does too.
def alone(what):
    """These parts in a network and a process space of their own, which both end with them."""
    flags = [*what] + ["--release"] * release + ["--more"] * more + (["-w", ",".join(workers)] if only else [])
    room = tempfile.mkdtemp(prefix="all-iii-"); p = subprocess.Popen(["unshare", "--net", "--pid", "--fork", "--kill-child", "--mount-proc", sys.executable, "-I", os.path.abspath(__file__), iii, *flags, "--inside"],
                         env=clean | {"TMPDIR": room, "IIIC": iiic, "BUILDS": builds, "REPORTS": reports, "RUST_BIN": ":".join(rust_bin), "GDB": os.environ.get("GDB", "")}, preexec_fn=with_parent)
    try: return p.wait(900)
    except subprocess.TimeoutExpired: print(f"{' '.join(what)}: not done after 900 s"); return 1
    finally:
        if p.poll() is None: p.kill(); p.wait()
        shutil.rmtree(room, ignore_errors=True)
def loopback():
    with socket.socket() as s:
        name = b"lo"; flags = struct.unpack("16sH14s", fcntl.ioctl(s, 0x8913, struct.pack("16sH14s", name, 0, b"")))[1]
        fcntl.ioctl(s, 0x8914, struct.pack("16sH14s", name, flags | 1, b""))
class Mesh:
    """An engine with a home and data of its own, and programs on it."""
    def __enter__(self):
        self.root = tempfile.mkdtemp(prefix="mesh-"); self.programs = {}; self.ended = {}
        with socket.socket() as s:
            for self.port in range(50100 + os.getpid() % 1000, 60000):
                try: s.bind(("127.0.0.1", self.port)); break
                except OSError: pass
        self.url = f"ws://127.0.0.1:{self.port}"; self.env = clean | {"HOME": self.root + "/home", "TMPDIR": self.root + "/tmp", "III_URL": self.url}
        for d in ("home", "tmp", "engine"): os.mkdir(f"{self.root}/{d}")
        open(self.root + "/engine/config.yaml", "w").write(f"workers:\n  - name: iii-worker-manager\n    config:\n      port: {self.port}\n")
        self.start("engine", [iii, "--no-update-check", "--config", "config.yaml"], TOLD["engine"])
        for _ in range(200):
            if self.call("engine::workers::list", {})[0]: return self
            if self.programs["engine"].poll() is not None: break
            time.sleep(.1)
        text = text_of(self.root + "/engine.log"); self.__exit__(); raise SystemExit("the engine does not start: " + text[-2000:])
    def start(self, name, command, env={}):
        os.makedirs(f"{self.root}/{name}", exist_ok=True)
        with open(f"{self.root}/{name}.log", "a") as log:
            if name in os.environ.get("GDB", "").split(","): command = ["gdb", "-q", "-batch", "-ex", "run", "-ex", "bt 20", "--args", *command]
            self.programs[name] = subprocess.Popen(command, cwd=f"{self.root}/{name}", env=self.env | env, stdin=subprocess.PIPE, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
    def call(self, function, payload, within=15):
        """Whether it was answered, and the answer or the error."""
        try: r = subprocess.run([iii, "call", "--engine", self.url, "--timeout-ms", str(within * 1000), "--no-follow", function, "--json", json.dumps(payload)], capture_output=True, text=True, errors="replace", env=self.env, timeout=within + 10)
        except subprocess.TimeoutExpired: return False, {"code": "TIMEOUT", "message": f"nothing after {within + 10} s"}
        if r.returncode == 0:
            try: return True, json.loads(r.stdout) if r.stdout.strip() else None
            except ValueError: return True, r.stdout
        text = r.stderr.strip().removeprefix("Error: ")
        try: e = json.loads(text); return False, e if isinstance(e, dict) else {"code": "", "message": text}
        except ValueError: return False, {"code": "", "message": text}
    def lost(self, name):
        """How often it connected again: a program from iii says what it serves each time."""
        return max(0, len(re.findall(rf"^{re.escape(name)}: \d+ functions, \d+ observers", text_of(f"{self.root}/{name}.log"), re.M)) - 1)
    def connected(self): good, r = self.call("engine::workers::list", {}); return {w["name"]: w for w in r["workers"] if w["runtime"] != "engine"} if good else {}
    def catalog(self): good, r = self.call("engine::functions::list", {"include_internal": True}); return r["functions"] if good else []
    def log(self, name, n=300): return text_of(f"{self.root}/{name}.log").strip()[-n:].replace("\n", " / ")
    def memory(self, name):
        m = re.search(r"VmRSS:\s+(\d+)", text_of(f"/proc/{self.programs[name].pid}/status")); return int(m.group(1)) / 1024 if m else 0
    def over(self):
        """Programs that ended since the last time, with their code."""
        new = {n: p.returncode for n, p in self.programs.items() if p.poll() is not None and n not in self.ended}; self.ended.update(new); return new
    def stop(self, names, within=10):
        for n in names:
            if self.programs[n].poll() is None: self.programs[n].terminate()
        end = time.time() + within; slow = []
        for n in names:
            try: self.programs[n].wait(max(.01, end - time.time()))
            except subprocess.TimeoutExpired: slow.append(n)
            try: os.killpg(self.programs[n].pid, signal.SIGKILL)
            except ProcessLookupError: pass
            self.programs[n].wait()
        return slow
    def __exit__(self, *_):
        for n in self.programs:
            if os.path.exists(f"{self.root}/{n}.log"): shutil.copy(f"{self.root}/{n}.log", f"{builds}/logs/{n}.{'-'.join(parts)}.log")
        self.stop([n for n in self.programs if n != "engine"]); self.stop(["engine"]); shutil.rmtree(self.root, ignore_errors=True)
def part_originals():
    """What the originals without golden schemas say of themselves, from programs that are there."""
    done = 0
    with Mesh() as mesh:
        for w in workers:
            program = original(w)
            if not program: continue
            before = {f["function_id"] for f in mesh.catalog()}; mesh.start(w, [program, "--url", mesh.url]); mine = []; was = -1
            for _ in range(40):
                time.sleep(.25); mine = [f["function_id"] for f in mesh.catalog() if f["function_id"] not in before]
                if mine and len(mine) == was or mesh.over(): break
                was = len(mine)
            said = {i: i_ for i in mine for good, i_ in [mesh.call("engine::functions::info", {"function_id": i})] if good}
            mesh.stop([w]); done += bool(said); open(f"{builds}/results/original-{w}.json", "w").write(json.dumps(said))
    return f"{done} originals said what they serve"
def together(mesh):
    """All workers that could be built, and programs in the place of those that could not."""
    with concurrent.futures.ThreadPoolExecutor(4) as pool: have = {w: p for w, (p, _) in zip(workers, pool.map(built, workers)) if p}
    others = {w: p for w in {*STAY, *(w for w in workers if w not in have)} for p in [existing(w)] if p}
    for w, p in others.items(): mesh.start(w, [p, "--url", mesh.url])
    for w, p in have.items(): mesh.start(w, [p], TOLD.get(w, {}))
    end = time.time() + 40 # A call that a worker makes at its start may take 30 s to fail.
    while time.time() < end:
        serving = {f["worker_name"] for f in mesh.catalog()}
        if all(w in serving or mesh.programs[w].poll() is not None for w in have): break
        time.sleep(.5)
    # All start at once, so one may look for another that is not there yet: it gets a second start, as Compose gives it.
    again = mesh.over()
    for w, code in again.items():
        if w not in have: continue
        say(w, "ended" if code < 0 else "note", f"{'killed by signal ' + str(-code) if code < 0 else 'its first start, beside all others, ended with code ' + str(code)}: {mesh.log(w)}")
        del mesh.ended[w]; os.replace(f"{mesh.root}/{w}.log", f"{builds}/logs/{w}.first-start.log"); mesh.start(w, [have[w]], TOLD.get(w, {}))
    time.sleep(6 if again else 3); there = mesh.connected(); return have, others, there
def interface(worker): return json.loads(text_of(f"{builds}/{worker}/interface.json"))
def part_live(mesh=None):
    if mesh is None:
        with Mesh() as mesh: return part_live(mesh)
    have, others, there = mesh.all = getattr(mesh, "all", None) or together(mesh); over = mesh.over(); catalog = mesh.catalog(); listed = {}
    for f in catalog: listed.setdefault(f["worker_name"], set()).add(f["function_id"])
    everyone = {f["function_id"]: f["worker_name"] for f in catalog}; rss = {}
    for w in have:
        if w in over: say(w, "ended", f"code {over[w]}: {mesh.log(w)}"); continue
        if w not in there: say(w, "does not connect", mesh.log(w)); continue
        rss[w] = mesh.memory(w); ids = {f["id"] for f in interface(w)["functions"]}
        if ids and not listed.get(w): say(w, "serves nothing", f"connected, and none of its {len(ids)} functions is there: {mesh.log(w)}"); continue
        if n := mesh.lost(w): say(w, "loses its connection", f"{n} times while all started")
        for i in sorted(ids - listed.get(w, set())):
            if i in everyone: say(w, "not in the catalog", f"{i}: {everyone[i]} serves it")
            elif not mesh.call("engine::functions::info", {"function_id": i})[0]: say(w, "not in the catalog", i)
        for i in sorted(listed.get(w, set()) - ids):
            if not i.endswith(("::native-ui", "::ui-content", "::configuration-id")): say(w, "only in the catalog", i) # Those belong to the screens and settings.
    with lock("catalog"):
        path = builds + "/results/catalog.json"; json.dump(json.loads(text_of(path) or "{}") | {w: sorted(listed[w]) for w in have if w in listed}, open(path + ".new", "w")); os.replace(path + ".new", path)
    json.dump({w: round(m, 1) for w, m in rss.items()}, open(builds + "/results/memory.json", "w"))
    most = sorted(rss.items(), key=lambda x: -x[1])[:5]
    return (f"{len(rss)} of {len(have)} connect ({len(workers) - len(have)} are not built), {len(catalog)} functions; {sum(rss.values()):.0f} MB together, the most {', '.join(f'{w} {m:.0f}' for w, m in most)}; "
            f"the engine {mesh.memory('engine'):.0f} MB; not in iii: {', '.join(sorted(w for w in others if w in there)) or 'none'}; no program for {', '.join(w for w in STAY if w not in others and w != 'configuration') or 'none'}")

# --- calls
READS = re.compile(r"^(engine|configuration|compose|state|database)::(\w+::)*(get|list|info|status|tree|spans|schema|scopes|topic_stats)$")
NAMED = re.compile(r"(^|[:-])(get|list|status|info|read|search|find|preview|options|describe|schema|validate|check|stats|show|count|history|tree)$")
def only_reads(effects):
    """The functions whose effects, with those of all that they call, are only reads."""
    known = {}
    def good(i, above=()):
        if i in known: return known[i]
        if i in above: return True
        if i not in effects: return bool(READS.match(i))
        known[i] = all(e["kind"] == "read" or e["kind"] in ("call", "unknown") and "*" not in e.get("function", "*") and good(e["function"], above + (i,)) for e in effects[i]); return known[i]
    return {i for i in effects if good(i) and not re.search(r"::on-[\w-]+$", i)}
def smallest(schema, root, seen=(), free={}):
    """The smallest value that fits; `free` where anything does."""
    s, seen = resolved(schema, root, seen)
    if s is None: return None
    if "default" in s and s["default"] is not None: return s["default"]
    vs = values(s)
    if vs: return vs[0]
    choices = s.get("oneOf") or s.get("anyOf")
    if choices:
        c = next((c for c in choices if (resolved(c, root, seen)[0] or {}).get("type") != "null"), choices[0]); v = smallest(c, root, seen, free)
        if isinstance(v, dict) and "properties" in s: v = {**smallest({k: x for k, x in s.items() if k not in ("oneOf", "anyOf")}, root, seen, free), **v}
        return v
    kind = s.get("type"); kind = next((k for k in kind if k != "null"), "null") if isinstance(kind, list) else kind
    if kind == "object" or "properties" in s: return {n: smallest(p, root, seen, free) for n, p in s.get("properties", {}).items() if n in s.get("required", [])}
    if kind == "array": return [smallest(s.get("items", {}), root, seen, free)] * s.get("minItems", 0)
    if kind == "string": return {"uri": "http://127.0.0.1:9/", "date-time": "2026-01-01T00:00:00Z", "uuid": "00000000-0000-4000-8000-000000000000"}.get(s.get("format"), "a" * max(1, s.get("minLength", 1)))
    if kind in ("integer", "number"): return max(s.get("minimum", 1), s.get("exclusiveMinimum", 0) + 1 if "exclusiveMinimum" in s else s.get("minimum", 1))
    return {"boolean": False, "null": None}.get(kind, free)
def misfit(v, schema, root, path="", depth=0):
    """Why a value does not fit its schema, or None."""
    s, _ = resolved(schema, root)
    if not s or depth > 30: return None
    kinds = s.get("type"); kinds = [kinds] if isinstance(kinds, str) else kinds
    is_ = {"object": isinstance(v, dict), "array": isinstance(v, list), "string": isinstance(v, str), "boolean": isinstance(v, bool), "null": v is None,
           "integer": isinstance(v, (int, float)) and not isinstance(v, bool) and v == int(v) if not isinstance(v, float) or abs(v) < 1e300 else False, "number": isinstance(v, (int, float)) and not isinstance(v, bool)}
    if kinds and not any(is_.get(k) for k in kinds): return f"{path or 'the answer'} is {json.dumps(v)[:60]}, not {'/'.join(kinds)}"
    vs = values(s)
    if vs is not None and v not in vs: return f"{path or 'the answer'} is {json.dumps(v)[:60]}, none of its values"
    for key in ("oneOf", "anyOf"):
        if key in s:
            whys = [misfit(v, c, root, path, depth + 1) for c in s[key]]
            if all(whys): return min(whys, key=lambda w: "none of its values" in w)
    for c in s.get("allOf", []):
        if w := misfit(v, c, root, path, depth + 1): return w
    if isinstance(v, dict):
        for n in s.get("required", []):
            if n not in v: return f"{path}.{n} is missing"
        for n, x in v.items():
            p = s.get("properties", {}).get(n, s.get("additionalProperties")); w = misfit(x, p, root, f"{path}.{n}", depth + 1) if isinstance(p, dict) else None
            if p is False: return f"{path}.{n} is not in the schema"
            if w: return w
    if isinstance(v, list) and isinstance(s.get("items"), dict):
        for i, x in enumerate(v):
            if w := misfit(x, s["items"], root, f"{path}[{i}]", depth + 1): return w
REFUSED = re.compile(r"invalid|not.?found|missing|unknown|required|unsupported|denied|forbidden|unavailable|not.?(configured|ready|supported|connected|signed)|disabled|conflict", re.I)
INTERNAL = re.compile(r"internal|panic|WORKER_(EXITED|GONE|LOST|DISCONNECTED)|disconnect|worker.*(ended|stopped)|invocation_(failed|stopped)|not fit|unreachable code|index out|overflow", re.I)
def part_calls(mesh=None):
    if mesh is None:
        with Mesh() as mesh: return part_calls(mesh)
    have, _, there = mesh.all = getattr(mesh, "all", None) or together(mesh); mesh.over(); functions = {f["id"]: (w, f) for w in have if w in there for f in interface(w)["functions"]}
    reading = only_reads({i: f["effects"] for i, (_, f) in functions.items()})
    asked = sorted(i for i in functions if i in reading or more and NAMED.search(i.split("::")[-1]) and "::on-" not in i); answered = refused = 0
    def one(i):
        f = functions[i][1]; t = time.time(); tried = []
        for free in ({}, [], "a", 1): # Where the schema takes anything, a function may still want a list.
            payload = smallest(f["request"], f["request"], free=free); payload = payload if isinstance(payload, dict) else {}
            if payload in [p for p, _, _ in tried]: break
            tried.append((payload, *mesh.call(i, payload)))
            if tried[-1][1]: break
        return i, *(tried[-1] if tried[-1][1] else tried[0]), time.time() - t
    before = {w: mesh.lost(w) for w in have}
    with concurrent.futures.ThreadPoolExecutor(6) as pool: answers = list(pool.map(one, asked))
    for w, code in mesh.over().items():
        if w not in have: continue
        mine = [i for i in asked if functions[i][0] == w]; say(w, "crashed by a call" if mine else "ended", f"code {code}, " + (f"by one of {', '.join(mine[:12])}" if mine else "while others were called, and it was not") + f": {mesh.log(w)}")
    for w in have:
        if (n := mesh.lost(w) - before[w]) > 0: say(w, "loses its connection", f"{n} times while functions that only read were called")
    for i, payload, good, r, took in answers:
        w, f = functions[i]; with_ = json.dumps(payload)[:100]
        if good:
            answered += 1; why = misfit(r, f["response"], f["response"])
            if why: say(w, "answer does not fit", f"{i} {with_}: {why[:200]}")
            continue
        code, text = str(r.get("code", "")), str(r.get("message", "")); declared = {c["code"] for c in f.get("error_codes", [])}
        if re.search("timeout", code, re.I) and code not in declared: say(w, "no answer in time", f"{i} {with_}: {text[:150]}")
        elif code == "function_not_found" and f"Function {i} not found" in text: say(w, "internal error", f"{i}: was in the catalog, and is not found when it is called")
        elif code not in declared and (INTERNAL.search(code) or INTERNAL.search(text) and not REFUSED.search(code)): say(w, "internal error", f"{i} {with_}: {code} {text[:200]}")
        elif code not in declared and not REFUSED.search(code): refused += 1; say(w, "undeclared error", f"{i} {with_}: {code} {text[:150]}")
        else: refused += 1
    with open(f"{builds}/results/answers.txt", "w") as out:
        for i, payload, good, r, took in answers: out.write(f"{i} {json.dumps(payload)[:200]} -> {'' if good else 'refused '}{json.dumps(r)[:300]} ({took:.2f} s)\n")
    for w in mesh.stop(list(have)): say(w, "does not stop when asked", "still there 10 s after SIGTERM")
    return f"{len(asked)} functions that only read (of {len(functions)}): {answered} answered, {refused} refused the smallest input, {len(asked) - answered - refused} failed inside or gave no answer"

# --- suites
def with_modules(path):
    """A Rust test and the files that it takes in with `mod`."""
    todo, out = [path], {}
    while todo:
        p = todo.pop(); text = text_of(p)
        if p in out or not text: continue
        out[p] = text; folder = os.path.dirname(p); stem = os.path.basename(p)[:-3]; inner = folder if stem in ("mod", "main", "lib") or folder.endswith("/tests") else f"{folder}/{stem}"
        for named, m in re.findall(r'(?:#\[path\s*=\s*"([^"]+)"\]\s*)?(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;', text):
            todo += [os.path.normpath(f"{folder}/{named}")] if named else [f"{inner}/{m}.rs", f"{inner}/{m}/mod.rs"]
    return out
NEEDS = [(r"docker|podman", "docker"), (r"postgres", "Postgres"), (r"mysql", "MySQL"), (r"\bredis", "Redis"), (r"minio|STORAGE_E2E_S3", "an S3 store"), (r"chromium|CHROME", "Chromium"), (r"playwright", "Playwright"), (r'Command::new\("git"\)', "git"), (r"\bnpx?\b (ci|install)|pnpm", "npm packages"), (r"lsof", "lsof")]
def needs_of(text):
    env = sorted({v for v in re.findall(r'env::var(?:_os)?\(\s*"([A-Z][A-Z0-9_]+)"', text) + re.findall(r"process\.env\.([A-Z][A-Z0-9_]+)", text) + re.findall(r"\$\{([A-Z][A-Z0-9_]+):[-?]", text)} - {"HOME", "PATH", "CI", "UPDATE_GOLDENS", "USER", "TMPDIR", "RUST_LOG", "ROOT_DIR"})
    return [n for p, n in NEEDS if re.search(p, text)], env
def part_suites():
    lines = ["# The originals' tests that speak to a worker that runs", "", "Written by `lang/tests/all.py suites`, from what the files say. None of them was run.", "",
             f"`all.py build --release` puts the programs in `{builds}/<worker>/build/<worker>`; `PROGRAM` below is that path. `III_ENGINE_BIN` is the engine (`/tmp/iii-now`).", "",
             "How a suite is pointed at the program in iii:", "",
             "- **program**: a Rust test starts `CARGO_BIN_EXE_<worker>`, which cargo sets when it compiles. It needs a crate `<worker>/iii/tests/rust` whose `[[test]]` takes the original file by `path`, and whose `src/bin/<worker>.rs` becomes `PROGRAM` (`exec`, with `--url` put into `III_URL`), as in `cron/iii/tests/rust`. A test that passes `--config` or other arguments needs them translated there too.",
             "- **in process**: a Rust test starts the worker's own library in itself. It needs the same crate with a `src/lib.rs` that has the library's name, hands on the original's types, and whose `boot`/`register` starts `PROGRAM`, as in `state/iii/tests/rust`. Cases that reach into the library's insides can not be pointed elsewhere.",
             "- **script**: a shell script; the variable that is named gives it `PROGRAM`.",
             "- **engine only**: it speaks to an engine or a stand-in, and starts neither the program nor, as far as its text says, the library. Look before you count on it.", ""]
    total = 0
    for w in workers:
        rows = []; base = f"{top}/{w}"; cargo = text_of(base + "/Cargo.toml"); lib = re.search(r'^\[lib\][^\[]*?^name\s*=\s*"([^"]+)"', cargo, re.M | re.S); package = re.search(r'^name\s*=\s*"([^"]+)"', cargo, re.M)
        crate = (lib or package).group(1).replace("-", "_") if lib or package else None; targets = {}
        for root, folders, names in os.walk(base + "/tests"):
            folders[:] = [f for f in folders if f not in ("node_modules", "target")]
            for n in names:
                p = os.path.join(root, n)
                if root == base + "/tests" and n.endswith(".rs"): targets[n[:-3]] = p
                elif n == "main.rs" and os.path.dirname(root) == base + "/tests": targets[os.path.basename(root)] = p
                elif n.endswith(".sh") and re.search(r"\biii\b|III_", text_of(p)):
                    text = text_of(p); variable = re.search(r'^(WORKER_BIN\w*|\w*_BIN_TARGET)="?\$\{\1:-', text, re.M); fixed = re.search(r'^(WORKER_BIN\w*)=(.*)$', text, re.M)
                    rows.append(("script", f"`sh {os.path.relpath(p, top)}{' --no-build' if '--no-build' in text else ''}`".replace("`sh ", "`bash "), f"`{variable.group(1)}=PROGRAM`" if variable else f"no variable: `{fixed.group(0)[:80]}` has to be `PROGRAM`, so a copy of the script, or `CARGO_TARGET_DIR` with `PROGRAM` at that place" if fixed else "it starts no program of its own; see the test that it runs", text + "".join(text_of(os.path.join(r, x)) for r, _, xs in os.walk(os.path.dirname(p) + "/workers") if "node_modules" not in r for x in xs if x.endswith((".ts", ".mts")))))
                elif re.search(r"(\.(test|spec|e2e)\.(m?ts|m?js|js)|^test_.*\.py|_test\.go)$", n):
                    text = text_of(p)
                    if re.search(r"III_ENGINE_BIN|III_ENGINE_WS_URL|III_BIN\b|registerWorker\(\s*[`'\"]?ws|register_worker\(", text) and not re.search(r"vi\.mock\([^)]*iii-sdk", text):
                        rows.append(("in process", f"`cd {w} && " + ("python3 -m pytest " if n.endswith(".py") else "pnpm vitest run " if "vitest" in text else "node --test ") + os.path.relpath(p, base) + "`", "start `PROGRAM` with `III_URL` where it makes its own worker", text))
        for name, path in re.findall(r'\[\[test\]\]\s*name\s*=\s*"([^"]+)"\s*path\s*=\s*"([^"]+)"', cargo): targets[name] = f"{base}/{path}"
        ready = set(re.findall(r'^name = "(.*)"', text_of(base + "/iii/tests/rust/Cargo.toml").partition("[[test]]")[2], re.M)) | {n[:-3] for n in (os.listdir(base + "/iii/tests/rust/tests") if os.path.isdir(base + "/iii/tests/rust/tests") else []) if n.endswith(".rs")}
        for name, p in sorted(targets.items()):
            text = "\n".join(with_modules(p).values()); starts = re.findall(r'CARGO_BIN_EXE_([\w-]+)', text); engine = re.search(r"III_ENGINE_BIN|III_ENGINE_WS_URL|III_TEST_ENGINE|register_worker\(|III_BIN\"", text)
            own = crate and re.search(rf"\b{crate}::", text)
            if w in starts: how = "program"; point = "the crate has it" if name in ready else f"`{w}/iii/tests/rust` with `src/bin/{w}.rs`"
            elif engine and own: how = "in process"; point = "the crate has it" if name in ready else f"`{w}/iii/tests/rust` with `src/lib.rs` as `{crate}`"
            elif engine: how = "engine only"; point = "nothing to point"
            else: continue
            ignored = len(re.findall(r"#\[ignore", text)); tests = len(re.findall(r"#\[(?:tokio::|serial_test::)?test\b", text))
            named = re.findall(r'env::var(?:_os)?\(\s*"(III_\w+_BIN)"', text)
            if named and how != "program": point += f"; `{'`, `'.join(sorted(set(named) - {'III_ENGINE_BIN'}))}` name other programs" if set(named) - {"III_ENGINE_BIN"} else ""
            command = f"`cd {w}{'/iii/tests/rust' if name in ready else ''} && cargo test --test {name}{' -- --include-ignored' if ignored else ''}`"
            rows.append((how + f", {tests} tests" + (f", {ignored} ignored" if ignored else ""), command, point, text))
        # Unit tests beside the source that start an engine.
        inner = sorted({os.path.relpath(os.path.join(r, n), base) for r, _, names in os.walk(base + "/src") for n in names if n.endswith(".rs") and re.search(r'var(_os)?\(\s*"III_ENGINE_(BIN|WS_URL)"', text_of(os.path.join(r, n)))})
        if inner: rows.append(("in process, beside the source", f"`cd {w} && cargo test --lib`", f"they are part of the library ({', '.join(f'`{x}`' for x in inner[:3])}): to be written again", "\n".join(text_of(f"{base}/{x}") for x in inner)))
        lines += [f"## {w}", ""]
        if not rows: lines += ["No test of the original speaks to an engine or starts the program.", ""]; continue
        total += len(rows); lines += ["| Kind | Command | Pointed at iii by | Needs |", "|---|---|---|---|"]
        for how, command, point, text in rows:
            needs, env = needs_of(text); lines.append(f"| {how} | {command} | {point} | {'; '.join(filter(None, [', '.join(needs), ' '.join(f'`{v}`' for v in env[:10])])) or '-'} |")
        lines.append("")
    if not only: open(reports + "/SUITES.md", "w").write("\n".join(lines))
    else: print("\n".join(lines))
    return f"{total} suites"

# --- the whole
def told(part, line):
    """Keeps what a part found, and prints it in short."""
    with lock("results"):
        path = f"{builds}/results/{part}.json"; old = json.loads(text_of(path) or "{}") if only else {}
        kept = {w: f for w, f in old.get("found", {}).items() if w not in workers}
        json.dump({"line": line if not only else old.get("line", line), "found": {**kept, **found}, "at": time.strftime("%Y-%m-%d %H:%M"), "release": release}, open(path, "w"))
    for w in sorted(found):
        seen = {}
        for _, kind, text in sorted(found[w]): seen.setdefault(kind, []).append(text)
        print(f"{w}: " + "; ".join(f"{len(t)} {k}" for k, t in seen.items()))
        for kind, texts in seen.items():
            if KINDS.index(kind) < KINDS.index("error code missing, perhaps"):
                for t in texts[:3]: print(f"    {kind}: {t[:220]}")
    print(f"{part}: {line}", flush=True)
def report():
    """ALL.md, from what each part found when it ran last."""
    with lock("results"):
        said = {p: json.loads(text_of(f"{builds}/results/{p}.json") or "{}") for p in PARTS if p != "suites"}; per = {}; lines = ["# All workers in iii, together", "", "Written by `lang/tests/all.py`. The most serious is first, in each worker and among them. Nothing here is a pass because a README explains it: such a line only says so.", ""]
        general = lambda t: re.sub(r"provider::[\w-]+", "provider::*", t)
        for p, s in said.items():
            if s: lines.append(f"- **{p}** ({s['at']}{', release builds' if s['release'] else ', dev builds'}): {s['line']}")
            else: lines.append(f"- **{p}**: did not run")
            for w, f in s.get("found", {}).items(): per.setdefault(w, []).extend(f)
        every = sorted(w for w in os.listdir(top) if os.path.exists(f"{top}/{w}/iii/iii.worker.yaml")); clean_ = [w for w in every if not per.get(w)]
        lines += ["", "\"perhaps\" is read from the original's source by pattern and may be wrong. Descriptions, `null`, titles and undeclared errors are only counted, with two examples.", "", f"Nothing found: {', '.join(clean_) or 'none'}.", ""]
        count = {}
        for w, f in per.items():
            for k, kind, t in {(k, kind, general(t)) for k, kind, t in f if "::" in t and KINDS.index("function missing, perhaps") < k < KINDS.index("description differs")}: count.setdefault((k, kind, t), set()).add(w)
        shared = {x: ws for x, ws in count.items() if len(ws) >= 5}
        if shared:
            lines += ["## The same in many workers", "", "Said once here, and not again below: most come from a type that they share.", ""]
            groups = {}
            for (k, kind, t), ws in sorted(shared.items(), key=lambda x: x[0]): groups.setdefault((k, kind, tuple(sorted(ws))), []).append(t)
            for (k, kind, ws), ts in groups.items(): lines += [f"- {kind}, {len(ts)}, in {', '.join(ws)}:"] + [f"  - {t[:300]}" for t in ts[:6]] + ([f"  - and {len(ts) - 6} more"] if len(ts) > 6 else [])
            lines.append("")
        per = {w: [x for x in f if (x[0], x[1], general(x[2])) not in shared] for w, f in per.items()}; per = {w: f for w, f in per.items() if f}
        weight = lambda w: sorted(k for k, _, _ in per[w])[:1] + [-len([1 for k, _, _ in per[w] if k < KINDS.index('error code missing, perhaps')])]
        for w in sorted((w for w in per if w in every), key=weight):
            readme = text_of(f"{top}/{w}/iii/README.md"); lines += [f"## {w}", ""]; seen = {}
            for k, kind, text in sorted(per[w]): seen.setdefault((k, kind), []).append(text)
            for (k, kind), texts in seen.items():
                many = 2 if k >= KINDS.index("description differs") else 12; lines.append(f"- {kind}, {len(texts)}:" if len(texts) > 1 else f"- {kind}:")
                for t in texts[:many]:
                    i = re.match(ID, t); note = " (its README names this function)" if i and re.search(rf"`{re.escape(i.group())}`", readme) else ""
                    lines.append(f"  - {' '.join(t.replace('`', chr(39)).split())[:400]}{note}")
                if len(texts) > many: lines.append(f"  - and {len(texts) - many} more")
            lines.append("")
        open(reports + "/ALL.md", "w").write("\n".join(lines))
def main():
    global found
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143)); todo = parts or list(PARTS)
    if inside:
        loopback(); mesh = None
        with Mesh() if set(todo) & {"live", "calls"} else contextlib.nullcontext() as mesh:
            for p in todo:
                found = {}; line = globals()["part_" + p](*([mesh] if mesh else []))
                if p != "originals": told(p, line)
        return
    if set(todo) & {"live", "calls", "originals"} and os.geteuid() != 0: sys.exit("live and calls need root, for a network of their own")
    outside = [p for p in todo if p in ("live", "calls", "originals")]; code = 0
    for p in todo:
        if p in outside:
            if p == outside[0]: code |= alone(outside) # Together, on one engine.
            continue
        found = {}; told(p, globals()["part_" + p]())
    if todo != ["suites"]: report()
    sys.exit(code or any(json.loads(text_of(f"{builds}/results/{p}.json") or "{}").get("found") for p in todo))
if __name__ == "__main__": main()
