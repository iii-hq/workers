"""The judges on the live gates (`lang/tests/gate.py`): a service on this machine that answers as TypeSafe's does."""
import http.server, json, threading, time
KEY = "key-of-the-gate"
def typesafe(m, function):
    """`function` evaluates, and the judge-typesafe of the mesh asks the stand-in."""
    count, lock = [0, 0], threading.Lock()
    class Service(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        def log_message(self, *_): pass
        def give(self, status, what):
            b = json.dumps(what).encode(); self.send_response(status); self.send_header("content-type", "application/json"); self.send_header("content-length", str(len(b))); self.end_headers(); self.wfile.write(b)
        def do_GET(self): self.give(200, {"models": [{"name": "jev-1.13.0", "description": "x", "release_date": "2026-01-01"}]})
        def do_POST(self):
            q = json.loads(self.rfile.read(int(self.headers["content-length"])))
            if KEY not in str(self.headers): return self.give(401, {"error": {"message": "no key"}})
            with lock: count[0] += 1
            time.sleep(.02); self.give(200, {"model": "jev-1.13.0", "answers": {"even": {"type": "noul", "noul": 1.0 if q["state"]["n"] % 2 == 0 else 0.0}}, "usage": {"input_tokens": 5, "output_tokens": 1}})
            with lock: count[1] += 1
    at = f"http://{m.host}:{m.service(Service)}"; m.beside("judge-typesafe"); m.secrets.append(KEY); m.served = lambda: tuple(count)
    m.set("judge-typesafe", env={"JUDGE_TYPESAFE_URL": at, "TYPESAFE_API_KEY": KEY})
    for n in (2, 3):
        m.ask(function, {"timeout_ms": 30000, "evaluations": [{"id": "e", "state": {"n": n}, "questions": {"even": {"type": "noul", "instructions": "Is n even?"}}}]},
            lambda r, n=n: r["status"] == "ok" and r["results"]["e"]["answers"]["even"]["noul"] == (1 if n == 2 else 0))
