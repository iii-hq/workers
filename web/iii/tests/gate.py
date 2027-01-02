"""An agent names the URLs that `web` asks, so it refuses each address that is not of the public web, and the service of this gate
needs one. Run it in a network of its own, where this machine has such an address: `web/iii/tests/alone.py lang/tests/gate.py web`."""
import http.server
TEXT = "é" * 500
def gate(m):
    count = [0, 0]
    class Site(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        def log_message(self, *_): pass
        def do_POST(self):
            count[0] += 1; b = (self.rfile.read(int(self.headers["content-length"])).decode() + TEXT).encode()
            self.send_response(200); self.send_header("content-type", "text/plain"); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b); count[1] += 1
    at = f"http://{m.host}:{m.service(Site)}"; m.served = lambda: tuple(count); m.set("web", env={"WEB_HOSTS": at})
    m.ask("web::fetch", {"url": at + "/a", "method": "POST", "body": "b"}, lambda r: r["ok"] and r["body"] == "b" + TEXT)
