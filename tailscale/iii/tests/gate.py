"""A token goes to api.tailscale.com only, or with III_TAILSCALE_API_LOOPBACK to 127.0.0.1, which a seal closes. So a sealed one is asked
what needs no tailnet."""
import http.server, json
def gate(m):
    if m.held:
        m.set("tailscale", env={"TAILSCALE_API_HOSTS": "https://api.tailscale.com"})
        m.ask("tailscale::configuration", {}, lambda r: isinstance(r, dict)); return
    class Site(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        def log_message(self, *_): pass
        def do_GET(self):
            if "tskey-gate" not in str(self.headers): return self.send_error(401)
            b = json.dumps({"devices": [{"id": "1", "nodeId": "nHub", "name": "hub.example.ts.net", "hostname": "hub", "user": "me@example.com", "os": "linux", "addresses": ["100.64.0.1"], "authorized": True, "tags": ["tag:hub"]}]}).encode()
            self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)
    at = f"http://127.0.0.1:{m.service(Site, '127.0.0.1')}"
    m.set("tailscale", env={"TAILSCALE_API_HOSTS": at, "III_TAILSCALE_API_LOOPBACK": "1"}, config={"api": {"base_url": at}})
    m.stand_in("auth", {"auth::get_token": {"access_token": "tskey-gate"}})
    m.ask("tailscale::devices::list", {}, lambda r: "nHub" in json.dumps(r))
