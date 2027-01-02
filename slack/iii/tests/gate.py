"""Tokens go to Slack's own hosts only, or with SLACK_ALLOW_LOOPBACK_API to 127.0.0.1, which a seal closes. So a sealed one is asked what
needs no Slack."""
import collections, http.server, json, urllib.parse
def gate(m):
    m.without("harness", "session-manager")
    if m.held:
        m.set("slack", env={"SLACK_HOSTS": "https://slack.com"}, config={"bot_token": "xoxb-gate"}); m.secrets.append("xoxb-gate")
        m.ask("slack::config-status", {}, lambda r: isinstance(r, dict)); return
    posted, lock = collections.Counter(), __import__("threading").Lock()
    class Site(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        def log_message(self, *_): pass
        def do_POST(self):
            b = self.rfile.read(int(self.headers["content-length"])).decode(); text = json.loads(b).get("text") if b[:1] == "{" else dict(urllib.parse.parse_qsl(b)).get("text")
            with lock: posted[text] += 1
            b = json.dumps({"ok": True, "ts": "1.1", "channel": "C1", "user_id": "U0", "team_id": "T1"}).encode()
            self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)
    at = f"http://127.0.0.1:{m.service(Site, '127.0.0.1')}"
    m.set("slack", env={"SLACK_HOSTS": at, "SLACK_ALLOW_LOOPBACK_API": "1"}, config={"bot_token": "xoxb-gate", "api_base_url": at + "/api"})
    def after(done, unknown):
        """Each message that Slack's caller was told of came to Slack, and none came twice."""
        odd = [n for n in done if posted[f"n{n}"] != 1]; return odd and f"{len(odd)} of {len(done)} came {posted[f'n{odd[0]}']} times"
    m.ask("slack::chat::post-message", {"channel": "C1", "text": "n$n"}, lambda r: r["ok"], after)
