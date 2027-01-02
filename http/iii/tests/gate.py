"""Requests come over HTTP, from `client`, and go to `site`, which has a route that gives a value and one that streams."""
import json, socket
def gate(m):
    with socket.socket() as s: s.bind((m.host, 0)); port = s.getsockname()[1]
    m.set("http", env={"HTTP_LISTEN": f"{m.host}:{port}"}, config={"host": m.host, "port": port})
    m.node("site", "site.mjs"); m.node("client", "site.mjs", AT=f"http://{m.host}:{port}"); m.under.append("site")
    m.ready = lambda: m.call("client::ask", n=0, how="stream").get("status") == 202
    def echo(r): b = json.loads(r["text"]); return r["status"] == 201 and b == {"n": r["n"], "body": {"n": int(r["n"]), "text": "é"}, "q": "a b"}
    m.ask("client::ask", {"n": "$n", "how": "echo"}, echo)
    m.ask("client::ask", {"n": "$n", "how": "stream"}, lambda r: r["status"] == 202 and r["text"] == 'abc{"n":%s,"text":"é"}' % r["n"])
    m.ask("client::nothing", {}, lambda r: r == 404)
