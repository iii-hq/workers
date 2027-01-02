# The programs are in beside.json. Here are servers that speak HTTP, and who signs in for one.
import http.server, threading, urllib.parse
C = json.load(open(tests + "/beside.json"))
seen, state, lock = {}, {}, threading.Lock()
TOOL = {"description": "Says it", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}, "annotations": {"readOnlyHint": True}}
KEPT = ("accept", "content-type", "authorization", "mcp-session-id", "mcp-protocol-version", "last-event-id", "x-own")
class Fake(http.server.BaseHTTPRequestHandler):
    """/tmp/<the folder of the mesh>/<how it behaves>/.."""
    protocol_version = "HTTP/1.1"
    def log_message(s, *a): pass
    def say(s, status, body=b"", kind=None, **h):
        s.send_response(status)
        if kind: s.send_header("content-type", kind)
        for k, v in h.items(): s.send_header(k.replace("_", "-"), v)
        s.send_header("content-length", str(len(body))); s.end_headers(); s.wfile.write(body)
    def flow(s, *parts, **h):
        s.send_response(200); s.send_header("content-type", "text/event-stream; charset=utf-8"); s.send_header("transfer-encoding", "chunked")
        for k, v in h.items(): s.send_header(k.replace("_", "-"), v)
        s.end_headers()
        for p in parts: s.chunk(p)
    def chunk(s, text): b = text.encode(); s.wfile.write(b"%x\r\n%s\r\n" % (len(b), b)); s.wfile.flush()
    def over(s): s.wfile.write(b"0\r\n\r\n")
    def do(s):
        body = s.rfile.read(int(s.headers.get("content-length", 0))).decode()
        u = urllib.parse.urlsplit(s.path); _, tmp, folder, how, *rest = u.path.split("/"); rest = "/".join(rest); me = f"{folder}/{how}"; base = f"{FAKE}/{tmp}/{me}"
        with lock: st = state.setdefault(me, {}); n = st["n"] = st.get("n", 0) + 1; seen.setdefault(me, []).append([s.command, rest, {k: s.headers[k] for k in KEPT if k in s.headers}, json.loads(body) if body[:1] == "{" else sorted(body.split("&"))])
        try: s.mcp(how, base, st, n, json.loads(body or "null")) if rest == "mcp" else s.signs(base, st, rest, urllib.parse.parse_qs(body))
        except OSError: s.close_connection = True
    do_GET = do_POST = do_DELETE = do
    def signs(s, base, st, rest, q):
        j = lambda v, status=200: s.say(status, json.dumps(v).encode(), "application/json")
        if rest == "meta": return j({"resource": base + "/mcp", "authorization_servers": [base], "scopes_supported": ["read"]})
        if "oauth-authorization-server" in rest or "openid-configuration" in rest: return j({"issuer": base, "authorization_endpoint": base + "/authorize", "token_endpoint": base + "/token", "registration_endpoint": base + "/register", "code_challenge_methods_supported": ["S256"], "response_types_supported": ["code"]})
        if rest == "register": return j({"client_id": "c1", "redirect_uris": []}, 201)
        if rest == "token": return j({"access_token": "t0ken", "token_type": "Bearer", "expires_in": 3600, "refresh_token": "r1"}) if q.get("code") == ["good"] else j({"error": "invalid_grant", "error_description": "no such code"}, 400)
        s.say(404)
    def mcp(s, how, base, st, n, v):
        if how == "oauth" and s.headers.get("authorization") != "Bearer t0ken": return s.say(401, b"who?", WWW_Authenticate=f'Bearer resource_metadata="{base}/meta", scope="read"')
        if how == "key" and s.headers.get("authorization") != "Bearer my s3cret-value-1": return s.say(401, b"no: " + s.headers.get("authorization", "").encode())
        if how == "busy" and n < 3: return s.say(429, Retry_After="1")
        if how == "broken": return s.say(500, b"<h1>no my s3cret-value-1</h1>", "text/html")
        if how == "page": return s.say(200, b"<h1>hi</h1>", "text/html")
        if how == "moved" and "to" not in s.path: return s.say(307, Location=base + "/mcp?to=1")
        if s.command == "DELETE": return s.say(200)
        if s.command == "GET":
            if s.headers.get("last-event-id") == "e7": s.flow(f"id: e8\ndata: {json.dumps(st['late'])}\n\n"); return s.over()
            if how != "says": return s.say(405)
            s.flow(": hello\n\n"); end = time.time() + 20
            while not st.get("more") and time.time() < end: time.sleep(.02)
            s.chunk('data: {"jsonrpc":"2.0","method":"notifications/tools/list_changed"}\r\n\r\n'); time.sleep(3); return s.over()
        if v.get("id") is None or "method" not in v: return s.say(202)
        session = {"Mcp_Session_Id": f"s{n}"} if how in ("says", "forgets") and v["method"] == "initialize" else {}
        if how == "forgets" and v["method"] == "tools/call" and not st.get("forgot"): st["forgot"] = True; return s.say(404)
        m, p = v["method"], v.get("params") or {}
        r = {"initialize": {"protocolVersion": "2025-06-18", "serverInfo": {"name": "Fake", "version": "1"}, "instructions": "Be kind", "capabilities": {"tools": {"listChanged": True}}},
             "tools/list": {"tools": [{"name": x, **TOOL} for x in ["echo", "more", "error", "huge"] + (["new"] if st.get("more") else [])]},
             "tools/call": {"content": [{"type": "text", "text": "got " + json.dumps(p.get("arguments"))}]}}.get(m, {})
        whole = {"jsonrpc": "2.0", "id": v["id"], "result": r}
        if m == "tools/call" and p["name"] == "more": st["more"] = True
        if m == "tools/call" and p["name"] == "error": del whole["result"]; whole["error"] = {"code": -32602, "message": "not so"}; return s.say(400, json.dumps(whole).encode(), "application/json")
        if m == "tools/call" and p["name"] == "huge": r["content"][0]["text"] = "ü" * 90000
        if m == "tools/call" and how == "says": s.flow("id: e1\ndata:\n\n", 'event: message\ndata: {"jsonrpc":"2.0","method":"notifications/message","params":{}}\n\n', f"data: {json.dumps(whole, indent=1)}".replace("\n", "\ndata: ") + "\n\n"); return s.over()
        if m == "tools/call" and how == "later": st["late"] = whole; s.flow("id: e7\nretry: 50\ndata:\n\n"); return s.over()
        s.say(200, json.dumps(whole, indent=1).replace("\n", "\n\n").encode() if how == "says" else json.dumps(whole).encode(), "application/json", **session)
class Many(http.server.ThreadingHTTPServer): daemon_threads = True; request_queue_size = 64
fake = Many(("127.0.0.1", 0), Fake); threading.Thread(target=fake.serve_forever, daemon=True).start(); FAKE = f"http://127.0.0.1:{fake.server_port}"
def entry(how, **more): return {how: {"url": f"{FAKE}HERE/{how}/mcp", **more}}
def asked_by(how): return lambda m, said: sorted(re.sub(r"(code_verifier=)[\w-]+|(%2Ftmp)%2F\w+", r"\1\2", json.dumps(x, sort_keys=True)) for x in seen.pop(f"{os.path.basename(m.d)}/{how}", []))
def up(how, **more): return [{"settings": {"mcpServers": entry(how, **more)}}, ["mcp-client::servers::approve", {"server": how}]]
def call_(how, tool, **args): return [f"mcp::{how}::{tool}", args]
def ready(how): return {"until": call_(how, "echo", text="a"), "has": "got"}
def state_(how, *words): return {"until": ["mcp-client::servers::list", {}], "has": words[0]}
LIST = ["mcp-client::servers::list", {}]
def comes_back(code):
    """What a browser does: the provider sends it back with a code."""
    def go(m, said):
        q = {k: v[0] for k, v in urllib.parse.parse_qs(urllib.parse.urlsplit(said["authorize_url"]).query).items()}
        back = {"state": q["state"], "iss": f"{FAKE}{m.d}/oauth", **({"code": code} if code else {"error": "access_denied"})}
        return {"asked": {k: v for k, v in q.items() if k not in ("state", "code_challenge")}, "said": m.call("mcp-client::login::complete", {"callback_url": "http://127.0.0.1/mcp-client/oauth/callback?" + urllib.parse.urlencode(back)})}
    return go
C["vary"] += ["expires_at", "authorize_url", "redirect_uri"]
C["env"] = {"III_SECRETS_MANAGER_TOKEN": "the token of the tests, and of nothing else"}
def secret(v, **more): return ["secrets::set", {"name": "MY_KEY", "value": v, "manager_token": "the token of the tests, and of nothing else", **more}]
C["vary"] += ["created_at", "updated_at"]
C["cases"] |= {
 "plain answers": up("json", headers={"x-own": "1"}) + [ready("json"), call_("json", "error"), call_("json", "huge"), LIST, asked_by("json")],
 "streamed answers": up("says") + [ready("says"), call_("says", "more"), {"until": call_("says", "new", text="n"), "has": "got"}, LIST],
 "an answer that comes later": up("later") + [ready("later"), asked_by("later")],
 "a forgotten session": up("forgets") + [ready("forgets"), call_("forgets", "echo", text="b"), asked_by("forgets")],
 "a key": [secret("my s3cret-value-1", consumers=["mcp-client"])] + up("key", auth={"type": "bearer", "token": "secret://MY_KEY"}) + [ready("key"), LIST, secret("another s3cret-value"), state_("key", "auth_failed"), call_("key", "echo"), LIST],
 "busy, then not": up("busy") + [ready("busy")],
 "moved": up("moved") + [ready("moved"), asked_by("moved")],
 "broken": up("broken") + [state_("broken", "unavailable"), LIST],
 "no MCP": up("page") + [state_("page", "unavailable"), LIST],
 "a sign-in": up("oauth") + [state_("oauth", "needs_login"), call_("oauth", "echo"), ["mcp-client::login::start", {"server": "oauth"}], comes_back(None), ["mcp-client::login::start", {"server": "oauth"}], comes_back("bad"), ["mcp-client::login::start", {"server": "oauth"}], comes_back("good"), ready("oauth"), ["mcp-client::login::sign-out", {"server": "oauth"}], call_("oauth", "echo"), LIST, asked_by("oauth")],
}
