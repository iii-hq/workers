# An MCP client: what it sends through the http worker, and what comes back. Each step gives the status, the headers and all messages.
import http.client
def free():
    with socket.socket() as x: x.bind(("127.0.0.1", 0)); return x.getsockname()[1]
def before(m):
    m.port = free(); m.sid = None; m.streams = {}
    m.call("configuration::register", {"id": "http", "name": "http", "description": "", "schema": {"type": "object"}, "initial_value": {"host": "127.0.0.1", "port": m.port, "webhook_listener": {"port": free()}}})
    m.in_iii("http", "secrets"); m.wait_for("http", "http::status", {}); m.wait_for("secrets", "secrets::status", {})
def messages(text):
    """An event stream as a list, and anything else as it is."""
    def one(block):
        e = dict(l.split(": ", 1) for l in block.split("\n") if ": " in l)
        if "data" in e: e["data"] = json.loads(e["data"])
        for c in (e.get("data", {}).get("result") or {}).get("content", []):
            try: c["text"] = json.loads(c["text"])
            except ValueError: pass
        return e
    return [one(b) for b in text.split("\n\n") if b] if "data: " in text or "retry: " in text else text
def send(method, body=None, sid="mine", path="/mcp", **headers):
    """One request. `mine` is the session that the first `initialize` opened."""
    def step(m, _):
        c = http.client.HTTPConnection("127.0.0.1", m.port, timeout=20); h = {k.replace("_", "-"): v for k, v in headers.items()}
        if sid: h["mcp-session-id"] = m.sid or "none" if sid == "mine" else sid
        c.request(method, path, body if isinstance(body, (str, type(None))) else put(m, json.dumps(body)), h | ({"content-type": "application/json"} if body is not None else {}))
        r = c.getresponse(); text = r.read().decode()
        if m.sid is None: m.sid = r.getheader("mcp-session-id")
        return {"status": r.status, "headers": {k: r.getheader(k) for k in ("content-type", "cache-control", "mcp-session-id") if r.getheader(k)}, "says": messages(text)}
    return step
def rpc(method, params=None, id=1, **more): return send("POST", {"jsonrpc": "2.0", "id": id, "method": method} | ({"params": params} if params is not None else {}), **more)
def tool(name, /, **args):
    """A call of a tool. `OBS` in an argument is the observer that the last `iii_observe` made."""
    def step(m, last):
        out = rpc("tools/call", {"name": name, "arguments": json.loads(json.dumps(args).replace("OBS", getattr(m, "obs", "")))})(m, last)
        try: m.obs = out["says"][0]["data"]["result"]["content"][0]["text"]["observer_id"]
        except (KeyError, TypeError, IndexError): pass
        return out
    return step
def listen(name, **headers):
    """Opens the stream of the session, and keeps what comes."""
    def step(m, _):
        c = http.client.HTTPConnection("127.0.0.1", m.port, timeout=30); c.request("GET", "/mcp", headers={"mcp-session-id": m.sid} | {k.replace("_", "-"): v for k, v in headers.items()})
        r = c.getresponse(); m.streams[name] = got = {"text": "", "over": False, "close": lambda: c.sock and c.sock.shutdown(socket.SHUT_RDWR)}
        def read():
            try:
                while b := r.read1(65536): got["text"] += b.decode()
            except OSError: pass
            got["over"] = True
        threading.Thread(target=read, daemon=True).start(); time.sleep(.5)
        return {"status": r.status, "type": r.getheader("content-type")}
    return step
def came(name, close=False):
    def step(m, _):
        time.sleep(1); s = m.streams[name]
        if close: s["close"]()
        return {"over": s["over"], "says": messages(s["text"])}
    return step
def sleep(ms): return {"sleep": ms}
set_ = lambda k, v: ["state::set", {"scope": "t", "key": k, "value": v}]
C = {
    "both": ["state", "iii:iii-directory"], "ready": ["mcp-server::observed", {"observer_id": "none"}], "env": {"SECRETS_DATA_DIR": "HERE/home/.config/iii/secrets", "III_MCP_DANGEROUSLY_RUN_WITHOUT_RBAC": "true"}, "before": before,
    "vary": ["worker_id", "activation_id", "invocation_id", "started_at_ms", "duration_ms", "pid", "uptime_ms", "version", "caller", "fingerprint"],
    "cases": {
        "begins": [sleep(1500), rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}, sid=None), rpc("ping"), rpc("tools/list"), send("POST", {"jsonrpc": "2.0", "method": "notifications/initialized"})],
        "wrong requests": [rpc("nothing/there"), send("POST", "{"), send("POST", [1]), send("POST", {"id": 1}), send("POST", {"jsonrpc": "2.0", "id": None, "method": "ping"}), rpc("ping", sid="other"), rpc("tools/list", sid=None), send("GET", sid=None), send("GET", sid="other"), send("DELETE", sid="other"), send("PUT", {}), rpc("tools/call", {"name": "no_tool"}), rpc("tools/call"), rpc("ping", origin="http://evil.example"), rpc("ping", origin="http://localhost:3000"), rpc("ping", id="words")],
        "calls": [set_("a", {"x": [1, "é"]}), tool("iii_call", function_id="state::get", payload={"scope": "t", "key": "a"}), tool("iii_call", function_id="no::one"), tool("iii_call"), tool("iii_call", function_id="state::set", payload={"scope": "t"}), tool("iii_call", function_id="state::set", payload={"scope": "t", "key": "v", "value": 1}, void=True), sleep(300), tool("iii_call", function_id="state::get", payload={"scope": "t", "key": "v"}), tool("iii_call", function_id="mcp-server::observed", payload={}), set_("long", "é" * 20000), tool("iii_call", function_id="state::get", payload={"scope": "t", "key": "long"}), tool("iii_call", function_id="state::get", payload="no"), tool("iii_call", function_id="state::get", payload={"scope": "t", "key": "a"}, timeout_ms=0)],
        "status": [tool("iii_status"), tool("iii_observers")],
        "secrets": [tool("iii_secret_store", name="KEY_A", value="hush", consumers=["w"]), tool("iii_secret_store", name="KEY_A"), tool("iii_secret_store", value="x"), tool("iii_secret_store", name="a b", value="x", consumers=["w"])],
        "the directory": [{"until": ["directory::skills::list", {}], "has": "\"id\""}, rpc("resources/list"), rpc("resources/read", {"uri": "iii://none"}), rpc("resources/read", {"uri": "x"}), rpc("resources/templates/list"), rpc("prompts/list"), tool("iii_get_agent", id="nobody"), tool("iii_get_agent")],
        "polls": [tool("iii_observe", function_id="state::set", filters={"input.scope": "t"}, capture=["input", "output"]), set_("p", 1), set_("p", 2), ["state::set", {"scope": "u", "key": "p", "value": 3}], sleep(400), tool("iii_observers"), tool("iii_observations_poll", observer_id="OBS", max=1), tool("iii_observations_poll"), tool("iii_observations_poll"), tool("iii_unobserve", observer_id="OBS"), tool("iii_unobserve", observer_id="OBS"), tool("iii_observers")],
        "ends after some": [tool("iii_observe", function_id="state::set", max_observations=1), set_("q", 1), set_("q", 2), sleep(400), tool("iii_observers"), tool("iii_observations_poll"), tool("iii_unobserve", observer_id="OBS")],
        "one that is refused": [tool("iii_observe", function_id="state::set", capture=["all"]), tool("iii_observe"), tool("iii_observe", function_id=" "), tool("iii_observe", function_id="mcp-server::handler"), tool("iii_observe", function_id="later::there"), tool("iii_observers"), tool("iii_unobserve", observer_id="OBS"), tool("iii_observe", function_id="state::set", target_function_id="no::one"), tool("iii_unobserve", observer_id="OBS"), tool("iii_observe", function_id="state::set", target_function_id=5), tool("iii_observations_sse", function_id="state::set", target_function_id="x")],
        "made up": [tool("iii_observe", function_id="state::set"), lambda m, _: m.call("mcp-server::observed", {"observer_id": m.obs, "function_id": "state::set", "input": "false"}), tool("iii_observations_poll"), tool("iii_unobserve", observer_id="OBS")],
        "a stream": [listen("a"), tool("iii_observations_sse", function_id="state::set", filters={"input.scope": "t"}), set_("s", 1), set_("s", "é"), came("a"), listen("b"), set_("s", 3), came("a"), came("b", close=True), sleep(1500), set_("s", 4), listen("c"), came("c"), listen("d", last_event_id="1"), came("d"), tool("iii_observations_poll", observer_id="OBS")],
        "ends": [send("DELETE"), came("d"), send("DELETE"), rpc("ping")],
    },
}
