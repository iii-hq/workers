import http.server, json, os
def gate(m):
    class Site(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        def log_message(self, *_): pass
        def do_GET(self):
            b = json.dumps({"workers": [{"name": "mail", "description": "Sends mail"}], "pagination": {"has_more": False, "page_size": 20}}).encode()
            self.send_response(200); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)
    os.makedirs(m.root + "/home"); m.set("iii-directory", env={"HOME": m.root + "/home"}, config={"registry_url": f"http://{m.host}:{m.service(Site)}"})
    def after(done, unknown):
        """Each skill that was written is there."""
        r = m.call("directory::skills::list", {}); ids = {s["id"] for s in r["skills"]}; lost = {f"gate-s{n}" for n in done} - ids; return lost and f"lost {sorted(lost)[:5]} of {len(lost)}"
    m.ask("directory::registry::workers::list", {}, lambda r: r["workers"][0]["name"] == "mail")
    m.ask("directory::skills::create", {"id": "gate-s$n", "content": "# One\n\né"}, lambda r: r["id"].startswith("gate-s"), after)
