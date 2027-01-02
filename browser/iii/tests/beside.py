"""The browser in Rust and the one in iii, each with a Chromium of its own, on pages of a server in here. Nothing asks a real site.
III_ENGINE_BIN; III_BINS: a folder with `browser` (the original) and `ide`; CHROME: a Chromium. Names of cases run only those."""
import base64, http.server, json, os, re, struct, sys, threading, time, zlib
here = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, here + "/../../../scripts/beside")
from mesh import Mesh, both, plain, tell
PAGES = {
    "/": """<title>First</title><body style="margin:0"><h1>First page</h1><a id=go href=/second>To the second</a> <button id=b onclick="this.textContent='was clicked'; console.log('clicked', 3)">Click me</button>
<input id=i placeholder=Name aria-label=Name> <select id=s aria-label=Pick><option>one<option>two</select><p style="height:3000px">Much <b>text</b> here</p><p id=end>The end</p>""",
    "/second": "<title>Second</title><h1>Second page</h1><p>It is the second. Second to none.</p><script>localStorage.x = 1; fetch('/data.json').then(r => r.json()).then(d => { console.warn('got', d.n); setTimeout(() => { throw new Error('late') }, 50) })</script>",
    "/data.json": '{"n": 7}', "/script": "<title>Made</title><div id=r></div><script>r.innerHTML = '<p class=x>made by a script</p>'</script>",
    "/frames": "<title>Frames</title><p>outer</p><iframe src=/second></iframe>", "/upload": "<title>Up</title><input type=file id=f onchange=\"document.title = f.files[0].name\">",
}
# Or the browser asks for one at a moment of its own.
ICON = "<link rel=icon href=data:,>"
class Site(http.server.BaseHTTPRequestHandler):
    def do_GET(s):
        path = s.path.split("?")[0]; page = PAGES.get(path)
        if path == "/file.bin": s.send_response(200); s.send_header("content-disposition", 'attachment; filename="file.bin"'); s.send_header("content-length", "5"); s.end_headers(); return s.wfile.write(b"12345")
        if path == "/moved": s.send_response(302); s.send_header("location", "/second"); s.end_headers(); return
        s.send_response(200 if page else 404); s.send_header("content-type", "application/json" if path.endswith("json") else "text/html; charset=utf-8"); s.end_headers(); s.wfile.write((("" if path.endswith("json") else ICON) + (page or "nothing here")).encode())
    def log_message(s, *a): pass
site = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site); threading.Thread(target=site.serve_forever, daemon=True).start(); AT = f"http://127.0.0.1:{site.server_port}"
S = "SESSION"
def js(code): return ["evaluate", {"session_id": S, "expression": code}]
def to(path): return ["navigate", {"session_id": S, "url": "SITE" + path}]
def act(action, **more): return ["act", {"session_id": S, "action": action, **more}]
def of(f, **more): return [f, {"session_id": S, **more}]
HTML = "<html><head><style>h1{color:red}</style></head><body style='margin:0;width:300px'><h1>Drawn</h1><p>text</p></body></html>"
def picks(name): return {"ref_of": name}
# A step is a call, or milliseconds to wait. REF(words) is the ref of the element whose line in the last answer has these words.
cases = {
    "pages": [to("/"), js("document.title"), to("/second"), of("history", action="back"), js("location.pathname"), of("history", action="forward"), js("location.pathname"), of("history", action="reload"), of("history::list"), to("/nope"), to("/moved")],
    "wrong addresses": [["navigate", {"session_id": S, "url": "ftp://x/"}], ["navigate", {"session_id": S, "url": "http://127.0.0.1:1/"}], ["navigate", {"session_id": "nope", "url": "SITE/"}]],
    "reading": [to("/"), of("snapshot"), of("elements"), of("dom::read"), of("frame")],
    "acting": [to("/"), of("snapshot"), act("click", ref="REF(Click me)"), js("b.textContent"), of("snapshot"), act("type", ref="REF(textbox)", text="Ann"), js("i.value"), act("press", key="Backspace"), js("i.value"), of("snapshot"), act("select", ref="REF(combobox)", option="two"), js("s.value"), act("scroll", delta_y=500), 300, js("Math.round(scrollY)"), act("dance"), act("click", ref="e999"), act("click", x=5, y=5)],
    "scripts": [to("/"), js("1 + 1"), js("({a: [1, null, 'x']})"), js("new Promise(r => setTimeout(() => r('later'), 50))"), js("undefined"), ["evaluate", {"session_id": S, "expression": "new Promise(() => {})", "timeout_ms": 500}], ["execute", {"session_id": S, "code": "return document.title"}]],
    "what it heard": [to("/second"), 800, of("console::read"), of("console::read", level="error"), of("network::read"), of("network::read", pattern="data")],
    "finding": [to("/second"), of("find-in-page", query="second"), of("find-in-page", query="second", action="next"), of("find-in-page", query="Second", case_sensitive=True), of("find-in-page", query="zzz"), of("find-in-page", action="stop")],
    "cookies": [to("/"), of("cookies::set", cookies=[{"name": "a", "value": "1", "url": "SITE/"}]), of("cookies::list"), js("document.cookie"), of("cookies::clear"), of("cookies::list"), js("localStorage.y = 2"), of("clear-data", storage=True), js("localStorage.y")],
    "pictures": [to("/"), of("screenshot"), of("screenshot", full_page=True), of("resize", width=500, height=400), js("innerWidth"), of("zoom", action="set", level=150), js("innerWidth"), of("pdf")],
    "styles": [to("/"), of("dom::read"), of("styles::read", ref="DOM(button)"), of("styles::write", ref="DOM(button)", property="color", value="rgb(1, 2, 3)"), of("styles::write", ref="DOM(button)", property="nope", value="x"), js("getComputedStyle(b).color")],
    "downloads": [to("/"), to("/file.bin"), 500, of("downloads::list")],
    "a recording": [to("/"), of("recording::start", path="HERE/film.webm"), of("recording::start", path="HERE/film.webm"), js("new Promise(r => { let n = 0; const t = setInterval(() => { document.body.style.background = n % 2 ? 'red' : 'blue'; if (++n > 20) { clearInterval(t); r(n) } }, 50) })"), of("recording::stop"), ["film", "film.webm"], of("recording::stop"), of("recording::start", path="HERE/x.gif", format="gif")],
    "drawing": [["render-html", {"html": HTML, "width": 300, "height": 200}], ["render-html", {"html": "<script>throw new Error('no')</script>x", "width": 200, "height": 200}], ["render-html", {"html": HTML, "width": 0, "height": 200}]],
    "scraping": [["fetch", {"url": "SITE/second"}], ["dynamic-fetch", {"url": "SITE/script"}], ["dynamic-fetch", {"url": "SITE/script", "selectors": [{"name": "x", "css": "p.x"}]}], ["auto-fetch", {"url": "SITE/second"}]],
    "a scraping session": [["session-open", {"type": "dynamic"}], ["session-list", {}], ["session-fetch", {"session_id": "OPENED", "url": "SITE/script"}], ["session-close", {"session_id": "OPENED"}], ["session-list", {}]],
    "crawling": [["map", {"url": "SITE/"}], ["crawl", {"url": "SITE/", "max_pages": 3, "ignore_robots": True}], ["crawl", {"url": "SITE/", "max_pages": 2, "fetcher": "dynamic", "ignore_robots": True}], ["screenshot-url", {"url": "SITE/second"}]],
    "uploads": [to("/upload"), of("upload", selector="#f", files=[{"name": "note.txt", "data": "aGVsbG8="}]), js("document.title"), of("upload", selector="#nope", files=[{"name": "note.txt", "data": "aGVsbG8="}])],
    "a hidden tab": [["sessions::start", {"url": "SITE/second", "incognito": True}], ["evaluate", {"session_id": "STARTED", "expression": "localStorage.x"}], js("location.href"), ["sessions::stop", {"session_id": "STARTED"}]],
    # The program is killed, and the tab is there again when it is used.
    "a crash": [to("/second"), ["kill"], 1500, ["sessions::list", {}], js("document.title"), 1000, ["sessions::list", {}]],
    "the doctor": [["doctor", {}], ["chromium::status", {}]],
    "tabs": [["sessions::start", {"url": "SITE/second", "title": "named"}], ["sessions::stop", {"session_id": "STARTED"}], ["sessions::stop", {"session_id": "STARTED"}], ["sessions::stop", {"session_id": "nope"}]],
}
wanted = {n: cases[n] for n in (sys.argv[1:] or cases)}
def size_of(b):
    """A picture as its kind and size."""
    if b[:3] == b"\xff\xd8\xff":
        i = 2
        while i < len(b) - 9:
            if b[i + 1] in (0xC0, 0xC1, 0xC2): return "JPEG %d x %d" % struct.unpack(">HH", b[i + 5:i + 9])[::-1]
            i += 2 + struct.unpack(">H", b[i + 2:i + 4])[0]
    if b[:8] == b"\x89PNG\r\n\x1a\n": return "PNG %d x %d" % struct.unpack(">II", b[16:24])
    if b[:5] == b"%PDF-": return f"PDF, {len(re.findall(rb'/Type */Page[^s]', b))} pages"
def shown(v):
    if isinstance(v, dict): return {k: shown(x) for k, x in v.items()}
    if isinstance(v, list): return [shown(x) for x in v]
    if isinstance(v, str) and "tile(s)" in v: return re.sub(r"\d+ KB", "SIZE", v)  # Chromium draws the tiles, and `image-resize` does in the original.
    if isinstance(v, str) and len(v) > 400 and re.fullmatch(r"[A-Za-z0-9+/=]+", v): return size_of(base64.b64decode(v)) or v
    return v
VARY = ("seq", "since_seq", "pid", "duration_ms", "elapsed_ms", "frames", "frame", "guid", "last_used_ms", "created_ms", "at_ms", "started_ms", "date", "created_at", "last_used", "idle_s", "size_bytes", "elapsed_s")
def play(kind, out):
    m = Mesh(kind); chrome = os.environ["CHROME"]
    # Chromium has no sandbox for root.
    if os.getuid() == 0: real, chrome = chrome, m.d + "/chrome"; open(chrome, "w").write(f'#!/bin/sh\nexec {real} --no-sandbox "$@"\n'); os.chmod(chrome, 0o755)
    try:
        if kind == "original": m.native("browser")
        else: m.native("ide"); m.in_iii("programs", "browser"); m.wait_for("programs", "programs::stop", {"name": "none"})
        m.wait_for("browser", "browser::sessions::list", {})
        m.settings("browser", {"scrapling": {"allow_loopback": True, "chromium_executable": chrome}, "executable": chrome, "origin_policies": {}} | json.loads(os.environ.get("SETTINGS", "{}")))
        def one(name, steps):
            out[name] = []; opened = started = ""; last = {}
            s = m.call("browser::sessions::start", {}) ; session = s.get("session_id", "no session"); out[name].append(s if "session_id" not in s else sorted(s))
            def put(v):
                t = json.dumps(v).replace("SESSION", session).replace("SITE", AT).replace("HERE", m.d).replace("OPENED", opened).replace("STARTED", started)
                def ref(x):
                    for l in re.split(r"\n", "\n".join(strings(last))):
                        r = re.search(r"\b(ref=)?(e\d+)\b", l)
                        if x[1] in l and r: return r[2]
                    return f"no ref for {x[1]}"
                t = re.sub(r"DOM\((\w+)\)", lambda x: next((n["ref"] for n in nodes(last) if n.get("tag") == x[1]), "no ref"), t)
                return json.loads(re.sub(r"REF\(([^)]*)\)", ref, t))
            for step in steps:
                if isinstance(step, int): time.sleep(step / 1000); continue
                if step[0] == "kill": [os.kill(p, 9) for p in running(m.d, "--type=", False)]; continue
                if step[0] == "film": b = open(f"{m.d}/{step[1]}", "rb").read(); out[name].append([b[:4].hex(), len(b) > 1000]); continue
                a = m.call("browser::" + step[0], put(step[1]))
                if step[0] in ("snapshot", "dom::read"): last = a
                if step[0] == "session-open": opened = a.get("session_id", "")
                if step[0] == "sessions::start": started = a.get("session_id", "")
                out[name].append({step[0]: json.loads(re.sub(rf"\b({session}|[0-9a-f]{{32}})\b", S, json.dumps(plain(shown(a), VARY))).replace(AT, "SITE").replace(m.d, "HERE"))})
            m.call("browser::sessions::stop", {"session_id": session})
        for name, steps in wanted.items(): one(name, steps)
        m.ps[-1].terminate(); m.ps[-1].wait(20); time.sleep(1); out["nothing is left"] = {"programs": len(running(m.d, "chrome", True))}
    finally: m.end(); out["(logs)"] = m.logs()
def nodes(v):
    for x in v.values() if isinstance(v, dict) else v if isinstance(v, list) else []: yield from nodes(x)
    if isinstance(v, dict) and "ref" in v: yield v
def running(folder, word, has):
    """The processes that have a folder in their command, and a word or not."""
    found = []
    for p in filter(str.isdigit, os.listdir("/proc")):
        try: words = open(f"/proc/{p}/cmdline").read()
        except OSError: continue
        if folder in words and (word in words) == has and "chrome" in words: found.append(int(p))
    return found
def strings(v):
    if isinstance(v, str): return v.split("\n")
    if isinstance(v, dict): return [" ".join(f"{k}={x}" for k, x in v.items() if not isinstance(x, (dict, list)))] + [s for x in v.values() for s in strings(x)]
    return [s for x in v for s in strings(x)] if isinstance(v, list) else []
KNOWN = [{"original": "bad_request: width is 0, and goes from 200 to 3840", "iii": "bad_request: `width`: a value of the type WindowSide is needed, and this is 0"}]
a, b = both(play)
tell("browser", [*wanted, "nothing is left"], a, b, KNOWN)
