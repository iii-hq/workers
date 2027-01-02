# A registry with a few workers and a kit in three releases, which notes what it is asked. Everything is written below the home folder.
import hashlib, http.server, threading, urllib.parse
def sha(t): return hashlib.sha256(t.encode()).hexdigest()
def md(name, text, **more): return "---\n" + "".join(f"{k}: {v}\n" for k, v in {"name": name, **more}.items()) + f"---\n\n{text}\n"
MAIL = {"name": "mail", "description": "Sends mail", "type": "binary", "version": "1.2.3", "repo": "https://github.com/x/mail", "config": {"a": 1}, "supported_targets": ["x86_64-unknown-linux-gnu"], "total_downloads": 42, "dependencies": [{"name": "http", "version": "^1"}], "author": {"name": "X", "pfp": None, "verified": True}}
DETAIL = {**MAIL, "readme": "# Mail\n\nProse.", "functions": [{"name": "mail::send", "description": "Sends one", "request_schema": {"type": "object"}, "response_schema": {}, "metadata": {}}, {"name": "mail::ui", "description": "x", "metadata": {"internal": True}}, {"name": "mail::on-config-change", "description": "y"}, {"name": "mail::on-sent"}]}
SKILLS = {"mail": [("SKILL.md", md("mail", "# Mail\n\nHow to send.", description="Mail it")), ("index.md", "# Old\n"), ("skills/send/one.md", "# One\n\nSend one.\n"), ("agents/postman.md", md("Postman", "You carry mail.", description="Carries")), ("notes.txt", "no")], "evil": [("../../out.md", "x")]}
PLAN1, PLAN2 = (md("Planner", "You plan.\n\nFirst line.\n\n" + x, description="Plans", model="x/y") for x in ("Last line.", "Last line, better."))
FLOW1, FLOW2 = "# Flow\n\nStep one.\n", "# Flow\n\nStep one.\n\nStep two.\n"
KIT = {"1.0.0": {"agents/planner.md": PLAN1, "agents/reviewer.md": md("Reviewer", "You review.", description="Reviews"), "skills/tickets/flow.md": FLOW1, "skills/legacy/old.md": "# Old\n"},
       "1.1.0": {"agents/planner.md": PLAN2, "agents/reviewer.md": md("Reviewer", "You review.", description="Reviews"), "skills/tickets/flow.md": FLOW2, "skills/tickets/triage.md": "# Triage\n"},
       "2.0.0": {"agents/planner.md": PLAN2, "skills/tickets/flow.md": FLOW2}}
TAGS = {"latest": "1.1.0", "next": "2.0.0"}
def detail(v):
    fs = KIT[v]; agents = [p for p in fs if p[:6] == "agents"]; skills = [p for p in fs if p[:6] == "skills"]
    def entry(p): return {"id": p.split("/", 1)[1][:-3], "path": p, "sha256": sha(fs[p]), "size_bytes": len(fs[p])}
    return {"id": "acme/team", "author": {"handle": "acme", "name": "Acme", "verified": True}, "name": "team", "description": "A team", "tags": ["a"], "version": v, "license": "MIT", "published_at": "2026-01-02T03:04:05.000Z", "release_tags": TAGS, "counts": {"agents": len(agents), "skills": len(skills), "workers": 0}, "workers": [], "agents": [{**entry(p), "name": "N"} for p in agents], "skills": [{**entry(p), "title": "T"} for p in skills], "total_downloads": 7}
class Registry(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(s, *a): pass
    def say(s, v, status=200, raw=False):
        b = v.encode() if raw else json.dumps(v).encode(); s.send_response(status); s.send_header("content-type", "application/json"); s.send_header("content-length", str(len(b))); s.end_headers(); s.wfile.write(b)
    def do(s):
        body = s.rfile.read(int(s.headers.get("content-length", 0))).decode(); u = urllib.parse.urlsplit(s.path); q = dict(urllib.parse.parse_qsl(u.query)); p = urllib.parse.unquote(u.path).split("/")[1:]
        kind, p = p[0], p[1:]; asked[kind].append([s.command, "/".join(p), {k: "V" if k == "iii_version" else v for k, v in q.items()}, s.headers.get("content-type"), s.headers["user-agent"], json.loads(body.replace("0.29.0-rc.3", "V")) if body else None])
        if p[0] == "blobs": t = next((t for fs in KIT.values() for t in fs.values() if sha(t) == p[1]), None); return s.say(t, raw=True) if t else s.say({}, 404)
        if p == ["w"]:
            if q.get("search") == "broken": return s.say("<html>", raw=True)
            if q.get("search") == "busy": return s.say({}, 503)
            if "cursor" in q: return s.say({"workers": [{"name": "http"}]})
            return s.say({"workers": [MAIL, {"version": "1"}, {"name": "bare"}], "pagination": {"next_cursor": "c/2 +&", "has_more": True, "page_size": 2}})
        if p[0] == "w":
            if p[1] not in ("mail", "evil", "other") or q["version"] not in ("latest", "1.2.3"): return s.say({"error": "x"}, 500 if p[1] == "ill" else 404)
            if len(p) == 2: return s.say({"worker": DETAIL})
            return s.say({"name": "mail" if p[1] == "other" else p[1], "version": "1.2.3", "skills": [{"path": a, "content": b} for a, b in SKILLS.get(p[1], [])]})
        if p == ["k"]: return s.say({"kits": [{k: v for k, v in detail("1.1.0").items() if k not in ("agents", "skills", "workers")}], "pagination": {"has_more": False, "page_size": 20}})
        if p == ["k", "updates"]: return s.say({"kits": [{"kit": k["kit"], "current": k["version"], "available": "1.1.0" if k["version"] < "1.1.0" else None, "latest": "1.1.0", "major": False} for k in json.loads(body)["kits"]]})
        if p[:3] == ["k", "acme", "new"]: return s.say({"code": "incompatible_engine", "error": "needs iii 9"}, 409)
        if p[:3] != ["k", "acme", "team"]: return s.say({}, 404)
        if p[3:] == ["versions"]: return s.say({"release_tags": TAGS, "versions": [{"version": v, "published_at": "2026-01-02T03:04:05.000Z", "license": "MIT", "tags": [t for t, x in TAGS.items() if x == v]} for v in reversed(KIT)]})
        v = TAGS.get(q["version"], q["version"])
        if v not in KIT: return s.say({}, 404)
        if p[3:] == []: return s.say({"kit": detail(v)})
        if p[3:] == ["readme"]: return s.say("# Team\n", raw=True)
        if p[3:] == ["functions"]: return s.say({"functions": [{"id": "mail::send", "used_by": ["planner"], "status": "ok"}]})
        s.say({"version": v, "files": [{"path": a, "kind": a[:5], "sha256": sha(b), "size_bytes": len(b), "content": b} for a, b in KIT[v].items()], "workers": []})
    def safe(s):
        try: s.do()
        except OSError: s.close_connection = True
    do_GET = do_POST = safe
class Many(http.server.ThreadingHTTPServer): daemon_threads = True; request_queue_size = 64
registry = Many(("127.0.0.1", 0), Registry); threading.Thread(target=registry.serve_forever, daemon=True).start(); asked = {"original": [], "iii": []}
def heard(m, said):
    """What the registry was asked since the last time."""
    now = asked[m.kind][:]; del asked[m.kind][:]; return sorted(now, key=str)
def d(name, /, **a): return ["directory::" + name, a]
def mended(m, t): return re.sub(r"\bkp_[0-9a-f]+", "PLAN", t.replace(m.d, "HERE").replace(f":{registry.server_port}/{m.kind}", ":PORT"))
def files(m, said):
    out = {}
    for top, _, names in ((t, x, n) for t, x, n in os.walk(m.d + "/home") if "/home/.iii" not in t):
        for n in names:
            p = os.path.join(top, n); t = mended(m, open(p).read()); rel = os.path.relpath(p, m.d + "/home")
            out[re.sub(r"[0-9a-f-]{32,}", "ID", rel)] = json.loads(t) if t[:1] == "{" else t
    return {k: {x: y for x, y in v.items() if x not in ("installed_at", "updated_at", "applied_at", "downloaded_at")} if isinstance(v, dict) else v for k, v in out.items()}
def write(path, text):
    def go(m, said): p = f"{m.d}/home/{path}"; os.makedirs(os.path.dirname(p), exist_ok=True); open(p, "w").write(text); return None
    return go
def apply(**decisions):
    def go(m, said):
        which = (m.plan or {}).get("plan_id", "x"); said = m.call(*d("kits::apply", plan_id=which, decisions={k.replace("__", "/") + ".md": v for k, v in decisions.items()}))
        end = time.time() + 10
        while said.get("status") in ("applying", "pending") and time.time() < end: time.sleep(.1); said = m.call(*d("kits::plan", plan_id=which))
        return said
    return go
def plan(f, **a):
    """A plan, which the next `apply` applies."""
    def go(m, said): m.plan = None; return m.call(*d(f, **a))
    return go
def setup(**more): return lambda m, said: m.settings("iii-directory", m.settled | more)
S = {"skills_folder": "HERE/home/skills", "local_skills_folder": "HERE/home/local", "agents_folder": "HERE/home/agents", "global_agents_folder": "HERE/home/global", "agents_skills_folder": "HERE/home/.agents", "global_agents_skills_folder": "HERE/home/.all", "claude_skills_folder": None, "kit_agents_skills_folder": None,
     "registry_url": "REGISTRY", "registry_cache_ttl_ms": 0, "filter_unregistered": False, "auto_download": False, "inject_hint": False, "function_search_mode": "lexical", "function_search_model_download": False}
def before(m):
    # The Rust worker takes its folders and its model at the start only, and would ask real services before it has its settings.
    m.settled = json.loads(json.dumps(S).replace("HERE", m.d).replace("REGISTRY", f"http://127.0.0.1:{registry.server_port}/{m.kind}"))
    said = m.call("configuration::register", {"id": "iii-directory", "name": "x", "description": "x", "schema": {"type": "object"}, "initial_value": m.settled})
    if "erred" in said: print("no settings:", said)
C = {
 "iii": ["iii:http-client"], "ready": d("skills::list"), "most": 1, "vary": ["latency_ms", "plan_id", "modified_at", "created_at", "updated_at", "installed_at", "expires_at", "applied_at", "checked_at"],
 "before": before, "known": [{"original": None, "iii": "(nothing)"}, *[{"original": f"engine::functions::info proxy: {a}Function 'nobody::here' is not registered.", "iii": f"engine::functions::info proxy: {b}Function 'nobody::here' is not registered."} for a, b in [("remote error (NOT_FOUND): ", "")]]],
 "files": {"local/own/SKILL.md": md("own", "# Own\n\nMine.", description="My own"), "skills/shared/guide.md": "# Guide\n\nFirst words.\n\nMore.\n", ".all/far/SKILL.md": md("far", "Far away."), "agents/boss.md": md("Boss", "You lead.", description="Leads", model="a/b", functions="[x::*, y::z]"), "global/aide.md": md("Aide", "You help.")},
 "cases": {
  "the workers of the registry": [d("registry::workers::list"), d("registry::workers::list", search=" ma il&x=ü "), d("registry::workers::list", search="mail", cursor="c/2 +&"), d("registry::workers::list", search="broken"), d("registry::workers::list", search="busy"), heard,
    d("registry::workers::info", name="mail"), d("registry::workers::info", name="mail", version="1.2.3", readme=True), d("registry::workers::info", name="mail", tag="next"), d("registry::workers::info", name="nobody"), d("registry::workers::info", name="ill"), d("registry::workers::info", name="../admin"), d("registry::workers::info", name="mail", version="1", tag="a"), heard],
  "the kits of the registry": [d("registry::kits::list"), d("registry::kits::list", search="a b", cursor="x"), d("registry::kits::info", kit="acme/team"), d("registry::kits::info", kit="acme/team", version="^1"), d("registry::kits::info", kit="acme/team", version="~9"), d("registry::kits::info", kit="acme/team", version="next"), d("registry::kits::info", kit="acme/none"), d("registry::kits::info", kit="acme/new"), d("registry::kits::info", kit="Acme"), heard],
  "skills of a worker": [d("skills::download", worker="mail"), heard, files, d("skills::list"), d("skills::get", id="mail/SKILL"), d("agents::list"), d("skills::download_from_registry", worker="mail", version="1.2.3"), write("skills/mail/send/one.md", "# Mine\n"), d("skills::download", worker="mail", tag="latest"), files,
    d("skills::download", worker="evil"), d("skills::download", worker="other"), d("skills::download", worker="nobody"), d("skills::download", worker="ill"), d("skills::download", worker="A"), d("skills::download"), d("skills::download", repo="file:///x", skill="a"), d("skills::download", repo="https://127.0.0.1:1/x/y", skill="../a")],
  "skills": [d("skills::list", include_description=True), d("skills::list", search="guide"), d("skills::index"), d("skills::get", id="shared/guide"), d("skills::get", id="iii://shared/guide", raw=True), d("skills::get", id="own"), d("skills::get", id="far"), d("skills::get", id="none"), d("skills::get", id="../agents/boss"),
    d("skills::create", id="a/b", content="# B\n\nText.\n"), d("skills::create", id="a/b", content="# B"), d("skills::create", id="A B", content="# B"), d("skills::update", id="a/b", content="# C\n"), d("skills::update", id="far", content="# C\n"), d("skills::get", id="a/b"), d("skills::delete", id="a/b"), d("skills::delete", id="a/b"), files],
  "profiles and prompts": [d("agents::list"), d("agents::get", id="boss"), d("agents::get", id="aide", raw=True), d("agents::get", id="none"), d("agents::create", id="new", content=md("New", "You are new.")), d("agents::create", id="new", content="x"), d("agents::create", id="bad", content="x"), d("agents::update", id="aide", content=md("Aide", "You help more.")), d("agents::functions::add", id="boss", functions=["q::r"]), d("agents::functions::remove", id="boss", functions=["x::*", "no::no"]), d("agents::get", id="boss"), d("agents::delete", id="new"), d("agents::delete", id="new"),
    d("system-prompts::list"), d("system-prompts::create", name="mine", content=md("mine", "Be kind.", description="Kind")), d("system-prompts::get", name="mine"), d("system-prompts::get", name="mine", raw=True), d("system-prompts::update", name="mine", content=md("mine", "Be brief.")), d("system-prompts::delete", name="mine"), d("system-prompts::get", name="mine"), files],
  "a kit comes, changes and goes": [plan("download-kit", kit="acme/team@1.0.0"), heard, apply(), heard, files, d("kits::list"), d("kits::get", kit="acme/team", registry=True), d("agents::list"), d("skills::list"), heard, d("kits::check-updates"), d("kits::ignore", kit="acme/team", version="1.1.0"), d("kits::list"), d("kits::ignore", kit="acme/team", version="1.1.0", ignore=False),
    write("skills/acme/team/legacy/old.md", "# Mine now\n"), d("kits::diff", kit="acme/team", path="agents/planner.md"), plan("kits::plan-update", kit="acme/team", version="latest"), apply(), files, d("kits::get", kit="acme/team"), plan("kits::remove", kit="acme/team"), apply(), files, d("kits::list")],
  "plans": [d("download-kit", kit="acme/team", apply=True), d("download-kit", kit="acme/none"), d("download-kit", kit="acme/new"), d("download-kit", kit="nothing"), d("download-kit", kit="acme/team@9"), d("kits::plan", plan_id="none"), d("kits::apply", plan_id="none"), d("kits::discard", plan_id="none"), d("kits::get", kit="acme/other"), d("kits::remove", kit="acme/other"), d("kits::plan-update", kit="acme/other"), files],
  "no registry": [setup(registry_url="http://127.0.0.1:1"), d("registry::workers::list"), d("registry::workers::info", name="mail"), d("registry::kits::list"), d("registry::kits::info", kit="acme/team"), d("skills::download", worker="mail"), d("download-kit", kit="acme/team")],
  "functions": [d("engine::functions::info", function_id="configuration::get"), d("engine::functions::info", function_id="nobody::here"), d("search_functions", capabilities=[]), d("search_functions", capabilities=["read the settings of a worker by its id"]), d("search_functions", capabilities=["send a mail", "install a kit", "git"]), d("search_functions", capabilities=["directory::skills::get"]), d("search_functions", capabilities=[" "]), heard,
    setup(registry_search=False), d("search_functions", capabilities=["send a mail"]), heard],
 }}
Mesh.plan = None
_call = Mesh.call
def called(m, f, data):
    said = _call(m, f, data); m.plan = said if isinstance(said, dict) and "plan_id" in said else m.plan
    return json.loads(mended(m, json.dumps(said)))
Mesh.call = called
