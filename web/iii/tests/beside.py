# A site with pages of every kind, and a stand-in for a reader of pages.
import gzip, http.server, threading
PAGE = """<!doctype html><html><head><title>Guide</title><base href="/docs/"></head><body><nav class="menu"><a href="/a">Home</a> <a href="/b">Tools</a></nav><main><h1>Set up</h1><p>The compiler reads <b>every</b> source file &amp; then writes <a href="one.html" title="t">one program</a> with all that it needs to run.</p>
<ul><li>first</li><li>second <code>x = 1</code></li></ul><pre><code class="language-js">let a = 1;\n</code></pre><table><tr><th>a</th><th>b</th></tr><tr><td>1</td><td>2</td></tr></table><p>An image: <img src="i.png" alt="I"></p><p><a href="https://other.example/x">Elsewhere</a> <a href="mailto:me@example.com">Mail</a></p></main><footer>Bye</footer><video src="v.mp4"></video></body></html>"""
PNG = bytes.fromhex("89504e470d0a1a0a0000000d4948445200000001000000010804000000b51c0c020000000b4944415478da6364f80f00010501012718e3660000000049454e44ae426082")
class Site(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(s, *a): pass
    def say(s, body=b"", status=200, kind="text/plain", **h):
        s.send_response(status)
        if kind: s.send_header("content-type", kind)
        for k, v in h.items(): s.send_header(k.replace("_", "-"), v)
        s.send_header("content-length", str(len(body))); s.end_headers()
        if s.command != "HEAD": s.wfile.write(body)
    def do(s):
        body = s.rfile.read(int(s.headers.get("content-length", 0))); p, _, q = s.path.partition("?")
        if p == "/echo": return s.say(json.dumps({"m": s.command, "p": s.path, "h": {k.lower(): v for k, v in sorted(s.headers.items()) if k.lower() not in ("host", "connection", "accept-encoding")}, "b": body.decode()}).encode(), kind="application/json")
        if p == "/page": return s.say(PAGE.encode(), kind="text/html; charset=utf-8")
        if p == "/long": return s.say(("<p>" + "Words äöü of a long page. " * 40 + "</p>").encode() * 40, kind="text/html")
        if p == "/image": return s.say(PNG, kind="image/png")
        if p == "/text": return s.say("äöü plain".encode())
        if p == "/json": return s.say(b'{"a":[1,2]}', kind="application/json")
        if p == "/empty": return s.say(status=204, kind=None)
        if p == "/twice": s.send_response(200); s.send_header("x-a", "1"); s.send_header("x-a", "2"); s.send_header("content-length", "0"); return s.end_headers()
        if p == "/to": return s.say(status=302, location=q or "/echo")
        if p == "/nowhere": return s.say(b"no location", 302)
        if p == "/loop": return s.say(status=301, location="/loop")
        if p == "/slow": time.sleep(2); return s.say(b"late")
        if p == "/broken": s.send_response(200); s.send_header("content-length", "99"); s.end_headers(); s.wfile.write(b"half"); s.close_connection = True; return
        if p == "/chunks":
            s.send_response(200); s.send_header("transfer-encoding", "chunked"); s.end_headers()
            for c in (b"one ", b"two ", b"three"): s.wfile.write(b"%x\r\n%s\r\n" % (len(c), c))
            return s.wfile.write(b"0\r\n\r\n")
        if p == "/browser": return s.say(b"prove it", 403, cf_mitigated="challenge") if "Mozilla" in s.headers["user-agent"] else s.say(b"<h1>in</h1>", kind="text/html")
        s.say(b"not here", 404)
    def safe(s):
        try: s.do()
        except OSError: s.close_connection = True
    do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = do_HEAD = do_OPTIONS = safe
class Many(http.server.ThreadingHTTPServer): daemon_threads = True; request_queue_size = 64
site = Many(("127.0.0.1", 0), Site); threading.Thread(target=site.serve_forever, daemon=True).start(); S = f"http://127.0.0.1:{site.server_port}"; L = f"http://localhost:{site.server_port}"
def get(path, **more): return ["web::fetch", {"url": path if ":" in path[:9] else S + path, **more}]
def setup(**v): return lambda m, said: m.settings("web", v)
PRUNE, BM = {"type": "pruning", "threshold": .3}, {"type": "bm25", "query": "compiler program"}
# The Rust worker names the block of addresses, and this one who is there.
def named(text, a, b): return {"original": text.replace("IN", a), "iii": text.replace("IN", b)}
HINT = " (set web.allow_loopback=true in config.yaml if loopback is intentional in this environment)"
# The other reader of HTML leaves `&amp;` in text.
SET_UP = "The compiler reads every source file IN then writes one program with all that it needs to run.\n\n"
KNOWN = [*[named(t, "&amp;", "&") for t in (f"GuideHome ToolsSet up\n{SET_UP}first\nsecond x = 1\n\nlet a = 1;\n\nab\n12\n\nAn image: \nElsewhere Mail\nBye", f"Guide{SET_UP}ab")],
 {"original": "expected value at line 1 column 1", "iii": "the body is not JSON"}, named("dns lookup failed for nobody.invalid: INName or service not known", "failed to lookup address information: ", ""),
 named("address 169.254.169.254 is in IN", "link-local (incl. AWS metadata)", "special"), named("address fe80::1 is in IN", "link-local fe80::/10", "special"), named("address 0.0.0.0 is in IN", "this-network", "special"),
 *[named(f"address {a} is in IN", "private rfc1918", "private") for a in ("10.1.2.3", "::ffff:a00:1", "192.168.0.1", "10.0.0.1")],
 *[named(t + HINT, "loopback", "this_machine") for t in ("address 127.0.0.1 is in IN", "address ::1 is in IN", "localhost resolves to 127.0.0.1 (IN); refusing to dial")],
 {"original": "error decoding response body", "iii": "the answer broke off after 4 bytes"},
 {"original": "error sending request for url (http://127.0.0.1:1/)", "iii": "error sending request for url (http://127.0.0.1:1/): 127.0.0.1:1 can not be reached: Connection refused"}]
C = {
 "both": ["test:reader"], "iii": ["iii:http-client"], "ready": ["web::fetch", {"url": "x"}], "vary": ["date", "server"],
 "cases": {
  "plain requests": [get("/echo"), get("/echo?a=1&b=ü#f", method="post", json={"a": [1]}), get("/echo", method="PUT", body="x", headers={"X-A": "1", "Content-Type": "text/x"}), get("/echo", method="DELETE"), get("/echo", method="HEAD"), get("/echo", method="OPTIONS"), get("/echo", method="GET", body="x"),
   get("/text"), get("/text", response_format="base64"), get("/json", response_format="json"), get("/text", response_format="json"), get("/text", max_bytes=3), get("/text", max_bytes=10), get("/text", max_bytes=12), get("/empty"), get("/twice"), get("/chunks"), get("/none"), get(f"{S.replace('//', '//me:p%40ss@')}/echo")],
  "headers that are not the caller's": [get("/echo", headers={"host": "a.example", "user-agent": "me", "accept": "a/b"}), get("/echo", headers={"a b": "1"}), get("/echo", headers={"a": "1\r\nb: 2"})],
  "redirects": [get("/to"), get("/to?/to?/text"), get("/to?/echo", method="POST", body="x", headers={"authorization": "s", "cookie": "c", "x-a": "1"}), get(f"/to?{L}/echo", headers={"authorization": "s", "cookie": "c", "x-a": "1"}), get("/to", follow_redirects=False), get("/nowhere"), get("/loop"), get("/to?mailto:a@b"), get("/to?http://10.0.0.1/"), get("/to?page", format="markdown")],
  "pages": [get("/page", format=f) for f in ("markdown", "text", "html")] + [get("/image", format="markdown"), get("/image", format="markdown", max_bytes=9), get("/text", format="text"), get("/none", format="markdown"), get("/browser", format="markdown"), get("/browser", format="markdown", headers={"user-agent": "Mozilla"}), get("/echo", format="text")],
  "parts of a page": [get("/page", format="markdown", include_links=True, include_media=True), get("/page", format="markdown", target_elements=["main"], excluded_tags=["ul", "pre"]), get("/page", format="markdown", content_filter=PRUNE), get("/page", format="text", content_filter=BM), get("/page", format="html", excluded_tags=["nav"])],
  "windows": [get("/long", format="text", max_bytes=100), *[get("/long", format="text", max_bytes=101, offset=o) for o in (0, 101, 90000)], get("/text", format="text", offset=1, max_bytes=3), get("/image", format="markdown", offset=0, max_bytes=9), get("/page", format="html", offset=10, max_bytes=40)],
  "wrong requests": [get("/x", method="TRACE"), get("/x", timeout_ms=0), get("/x", max_bytes=0), get("/x", include_links=True), get("/x", format="markdown", content_filter={"type": "pruning", "threshold": 2}), get("/x", format="text", target_elements=[" "]), ["web::fetch", {"url": ""}], ["web::fetch", {"url": "nothing"}], ["web::fetch", {"url": "ftp://a.example/"}], ["web::fetch", {"url": "http://"}]],
  "addresses": [["web::fetch", {"url": u}] for u in ("http://169.254.169.254/latest", "http://10.1.2.3/", "http://[fe80::1]/", "http://[::ffff:10.0.0.1]/", "http://0.0.0.0/", "http://192.168.0.1/", "http://0xa.1/", "http://nobody.invalid/")] + [get(f"{L}/text")],
  "what goes wrong": [get("/slow", timeout_ms=400), get("/broken"), ["web::fetch", {"url": "http://127.0.0.1:1/"}]],
  "no loopback": [setup(allow_loopback=False), get("/text"), get(f"{L}/text"), get("http://[::1]/"), setup(max_redirects=1, max_response_bytes=5, user_agent="u"), get("/to?/to"), get("/echo")],
  "a reader": [setup(page_reader="reader")] + [get(f"/{p}", format="markdown") for p in ("page", "page#secret", "pass", "reading", "broke", "odd", "inside", "way", "page?q=1")] + [get("/page", format="text", offset=7, fresh=True), get("/page", format="text", fresh=True, max_bytes=30), get("/broke", format="text", offset=7), get("/way", format="text", offset=2), get("/page", format="html"), get("/page"), get("/page", format="markdown", timeout_ms=4000), get("/late", format="markdown", timeout_ms=5000), get("http://10.0.0.1/", format="text"), get("/text", format="markdown", headers={"x-a": "1"})],
  "readers that are none": [setup(page_reader="nobody"), get("/text", format="text"), setup(page_reader="a::b"), get("/text", format="text"), setup(page_reader="web"), get("/text", format="text")],
 },
 "known": KNOWN,
}
