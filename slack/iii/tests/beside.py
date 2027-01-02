# A stand-in for Slack: its Web API, its files, and the WebSocket of Socket Mode.
import base64, hashlib, http.server, struct, threading, urllib.parse
seen, sockets, lock = {}, {}, threading.Lock()
PNG = bytes(range(256)) * 300
KEPT = ("authorization", "content-type")
class Fake(http.server.BaseHTTPRequestHandler):
    """/tmp/<the folder of the mesh>/api/<method>, and /tmp/<the folder>/files-pri/.. for what is in a file."""
    protocol_version = "HTTP/1.1"
    def log_message(s, *a): pass
    def say(s, status, body=b"", kind="application/json", **h):
        s.send_response(status); s.send_header("content-type", kind)
        for k, v in h.items(): s.send_header(k.replace("_", "-"), v)
        s.send_header("content-length", str(len(body))); s.end_headers(); s.wfile.write(body)
    def do(s):
        body = s.rfile.read(int(s.headers.get("content-length", 0))); u = urllib.parse.urlsplit(s.path); _, tmp, folder, *rest = u.path.split("/"); rest = "/".join(rest); base = f"{FAKE}/{tmp}/{folder}"
        if rest == "link": return s.link(folder, u.query)
        kind = s.headers.get("content-type", ""); text = body.decode("latin1")
        if "boundary=" in kind: mark = kind.split("boundary=")[1]; text = re.sub("(?i)content-(disposition|length|type)", lambda m: m[0].lower(), text.replace(mark, "MARK")); kind = "form"
        with lock: seen.setdefault(folder, []).append([s.command, rest, {k: s.headers[k] for k in KEPT if k in s.headers and k != "content-type"} | {"type": kind}, json.loads(body) if body[:1] == b"{" else sorted(text.split("&"))])
        try: s.api(folder, base, rest[4:], dict(urllib.parse.parse_qsl(body.decode("latin1")))) if rest.startswith("api/") else s.file(base, rest)
        except OSError: s.close_connection = True
    do_GET = do_POST = do
    def api(s, folder, base, method, q):
        j = lambda v, status=200: s.say(status, json.dumps(v).encode())
        if method == "auth.test": return j({"ok": True, "team": "T", "team_id": "T1", "user_id": "UBOT", "bot_id": "B1"})
        if method == "apps.connections.open": return j({"ok": True, "url": base.replace("http", "ws") + "/link?ticket=1"})
        if method == "files.getUploadURLExternal": return j({"ok": True, "upload_url": base + "/up/" + ("no" if q.get("filename") == "no.txt" else "yes"), "file_id": "F9"})
        if method == "files.info":
            f = q["file"]; size = {"Fshort": len(PNG) + 1, "Fbig": 99999999}.get(f, len(PNG)); at = {"Felse": "http://localhost:1/x"}.get(f, f"{base}/files-pri/{f}/a.png")
            return j({"ok": True, "file": {"id": f, "name": "a.png", "mimetype": "image/png", "mode": "hosted", "size": size, "url_private_download": at}})
        if method == "conversations.info": return j({"ok": False, "error": "channel_not_found"})
        if method == "users.info": return s.say(200, b"<h1>no</h1>", "text/html")
        if method == "users.list": return s.say(429, b"", Retry_After="1")
        if method == "team.info": return j({"ok": True}, 503)
        if method == "emoji.list": time.sleep(3)
        j({"ok": True, "ts": "1.1", "channel": "C1", "method": method, "text": "ü"})
    def file(s, base, rest):
        if rest == "up/no": return s.say(500, b"no")
        if rest.startswith("up/"): return s.say(200, b"OK", "text/plain")
        f = rest.split("/")[1]
        if f == "Fmoved" and "to" not in s.path: return s.say(302, Location="/" + "/".join(base.split("/")[3:]) + "/files-pri/Fmoved/to")
        if f == "Faway": return s.say(302, Location="http://localhost:1/x")
        if f == "Fround": return s.say(302, Location="a.png")
        if f == "Flost": return s.say(302)
        if f == "Fsign": return s.say(200, b"<html>", "text/html; charset=utf-8")
        if f == "Fgone": return s.say(404)
        if f == "Fparts":
            s.send_response(200); s.send_header("content-type", "image/png"); s.send_header("transfer-encoding", "chunked"); s.end_headers()
            for i in range(0, len(PNG), 9999): b = PNG[i:i + 9999]; s.wfile.write(b"%x\r\n%s\r\n" % (len(b), b))
            return s.wfile.write(b"0\r\n\r\n")
        s.say(200, PNG, "image/png")
    def link(s, folder, query):
        key = s.headers["sec-websocket-key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        s.send_response(101); s.send_header("upgrade", "websocket"); s.send_header("connection", "Upgrade"); s.send_header("sec-websocket-accept", base64.b64encode(hashlib.sha1(key.encode()).digest()).decode()); s.end_headers()
        with lock: seen.setdefault(folder, []).append(["link", query, s.headers.get("authorization")]); sockets.setdefault(folder, []).append(s)
        s.frame(json.dumps({"type": "hello"}))
        try:
            while True:
                a, b = s.rfile.read(2); n = b & 127; n = struct.unpack(">H", s.rfile.read(2))[0] if n == 126 else n; mask = s.rfile.read(4); data = bytes(x ^ mask[i % 4] for i, x in enumerate(s.rfile.read(n)))
                if a & 15 == 8: break
                with lock: seen.setdefault(folder, []).append(["told", a & 15, data.decode()])
        except (ValueError, OSError): pass
        with lock: seen.setdefault(folder, []).append(["left"]); sockets[folder].remove(s)
        s.close_connection = True
    def frame(s, text, kind=1): b = text.encode(); s.wfile.write(bytes([128 | kind]) + (bytes([len(b)]) if len(b) < 126 else b"\x7e" + struct.pack(">H", len(b))) + b); s.wfile.flush()
class Many(http.server.ThreadingHTTPServer): daemon_threads = True; request_queue_size = 64
fake = Many(("127.0.0.1", 0), Fake); threading.Thread(target=fake.serve_forever, daemon=True).start(); FAKE = f"http://127.0.0.1:{fake.server_port}"
def name(m): return os.path.basename(m.d)
def until(what, secs=10):
    end = time.time() + secs
    while not what() and time.time() < end: time.sleep(.05)
def asked(m, said):
    """What Slack was asked. The one in Rust also sends Slack the id of the worker that called, asks who it is after each change of the settings, and opens a socket with a body that is empty."""
    time.sleep(.3); out = []
    for x in json.loads(json.dumps(seen.pop(name(m), [])).replace(m.d, "HERE")):
        if len(x) > 1 and x[1] == "api/auth.test" and "xoxp" not in str(x): continue
        if len(x) > 1 and x[1] == "api/apps.connections.open": x = x[:2] + [x[2]["authorization"]]
        if isinstance(x[-1], dict): x[-1].pop("_caller_worker_id", None)
        if isinstance(x[-1], list): x[-1] = [p for p in x[-1] if p and not p.startswith("_caller_worker_id=")]
        out.append(x)
    return out
def sends(*frames, kind=1):
    """Slack says it on the socket, and waits until each of them that has an id is acknowledged."""
    def go(m, said):
        until(lambda: sockets.get(name(m)))
        if not sockets.get(name(m)): return {"never": "a socket"}
        for f in frames:
            sockets[name(m)][-1].frame(f if isinstance(f, str) else json.dumps(f), kind)
            if isinstance(f, dict) and "envelope_id" in f: until(lambda: any(x[0] == "told" and f["envelope_id"] in x[2] for x in seen.get(name(m), [])))
        time.sleep(1); return asked(m, said)
    return go
def breaks(m, said): sockets[name(m)][-1].connection.shutdown(2); time.sleep(.5); until(lambda: sockets.get(name(m))); return [x for x in asked(m, said) if x[0] != "told"]
def leaves(m, said): until(lambda: not sockets.get(name(m))); return asked(m, said)
def event(id, **e): return {"type": "events_api", "envelope_id": id, "payload": {"team_id": "T1", "event_id": "E" + id, "event": {"type": "message", "channel": "D1", "channel_type": "im", "user": "U1", "ts": "5." + id, **e}}}
def down(f, **more): return ["slack::files::download", {"file": f, **more}]
C = {
 "both": ["state"], "env": {"SLACK_BOT_TOKEN": "xoxb-bot", "SLACK_ALLOW_LOOPBACK_API": "1", "SLACK_HOSTS": "http://127.0.0.1:*"}, "ready": ["slack::config-status", {}],
 "settings": {"bot_token": "xoxb-bot", "user_token": "xoxp-me", "api_base_url": FAKE + "HERE/api", "timeout_ms": 2000},
 "cases": {
  "calls": [["slack::chat::post-message", {"channel": "C1", "text": "hé \"you\""}], ["slack::conversations::list", {"limit": 5, "types": "public_channel"}], ["slack::auth::test", {"use_user_token": True}], ["slack::call", {"method": "team.info", "params": {"a": [1, {"b": None}]}}], asked],
  "calls that fail": [["slack::conversations::info", {"channel": "C"}], ["slack::users::info", {"user": "U"}], ["slack::users::list", {}], ["slack::call", {"method": "emoji.list"}], asked],
  "up": [["slack::files::upload", {"filename": 'a "b".txt', "content": "hé\r\n", "channel_id": "C1"}], ["slack::files::upload", {"filename": "b.bin", "content_base64": base64.b64encode(PNG[:300]).decode(), "title": "B"}], ["slack::files::upload", {"filename": "no.txt", "content": "x"}], asked],
  "down": [down("Fone"), down("Fparts"), down("Fmoved"), asked],
  "down, and refused": [down(f) for f in ["Faway", "Fround", "Flost", "Fsign", "Fgone", "Fshort", "Fbig", "Felse"]] + [down("Fone", max_bytes=100), down("Fparts", max_bytes=100), asked],
  "a socket": [{"settings": {"app_token": "xapp-1"}}, sends({"type": "slash_commands", "envelope_id": "1"}, "no json", {"type": "x"}), sends("\x01", kind=9), sends(event("2", text="hi", bot_id="B9")), sends({"type": "interactive", "envelope_id": "3", "payload": {"type": "block_actions", "actions": []}}), breaks, sends({"type": "disconnect"}), {"settings": {}}, leaves],
  "a message": [{"settings": {"app_token": "xapp-1"}}, sends(event("7", text="hello")), {"settings": {}}, leaves],
 },
 "known": [
  {"original": "slack json users.info: error decoding response body", "iii": "slack json users.info: the answer is no JSON"},
  {"original": "slack http emoji.list: error sending request", "iii": "slack http emoji.list: no whole answer after 2000 ms"},
  *[{"original": f'--MARK\r\ncontent-disposition: form-data; name="file"; filename="a {o}b{o}.txt"\r\n\r\nh\u00c3\u00a9\r\n\r\n--MARK--\r\n', "iii": f'--MARK\r\ncontent-disposition: form-data; name="file"; filename="a %22b%22.txt"\r\n\r\nh\u00c3\u00a9\r\n\r\n--MARK--\r\n'} for o in ['\\"']],
 ]}
