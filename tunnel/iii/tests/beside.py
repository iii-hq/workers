"""The tunnel in Rust and the one in iii, each on an engine of its own, with the fake cloudflared of the tests in Rust.
III_ENGINE_BIN; III_BINS: a folder with `tunnel` (the original) and `ide`."""
import json, os, re, shutil, sys, time
here = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, here + "/../../../scripts/beside")
from mesh import Mesh, both, plain, tell
FAKE = here + "/../../tests/fixtures/fake-cloudflared.sh"
QUICK = {"provider": "cloudflared", "targets": {"webhooks": "http://127.0.0.1:3112"}, "startup_timeout_ms": 1500, "max_retries": 1, "retry_initial_ms": 100, "retry_max_ms": 200, "failed_cooldown_ms": 600000}
# What the fake does, and what the tunnel is to come to.
MODES = {"ready": "ready", "disconnect": "ready", "reconnect": "ready", "ignore-term": "ready", "url-only": "failed", "silent": "failed", "crash": "failed", "oversized": "failed"}
cases = [*MODES, "one lease, twice", "a lease ends", "wrong questions", "no cloudflared", "nothing is left"]
def soon(): return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + 600))
def alive(pid):
    try: return open(f"/proc/{pid}/stat").read().split(") ")[1][0] != "Z"
    except OSError: return False
def play(kind, out):
    m = Mesh(kind)
    try:
        d = m.d + "/fake"; os.makedirs(d); shutil.copy(FAKE, d + "/cloudflared"); os.chmod(d + "/cloudflared", 0o755)
        def does(mode): open(d + "/mode", "w").write(mode + "\n")
        def pids(): return open(d + "/pids").read().split() if os.path.exists(d + "/pids") else []
        def call(f, data={}): return json.loads(re.sub(r"fake-\d+", "fake-PID", json.dumps(plain(m.call("tunnel::" + f, data))).replace(d, "HERE")))
        def until(*wanted, within=12):
            end = time.time() + within
            while True:
                s = call("status")
                if s.get("status") in wanted: return s
                if time.time() > end: return {"never": wanted, "last": s}
                time.sleep(.05)
        does("ready")
        if kind == "original": m.native("tunnel")
        else: m.native("ide"); m.in_iii("programs", "tunnel"); m.wait_for("programs", "programs::stop", {"name": "none"})
        m.wait_for("tunnel", "tunnel::status", {})
        def uses(cloudflared):
            """Settings count from the next start."""
            m.settings("tunnel", QUICK | {"cloudflared": cloudflared})
            m.ps[-1].terminate(); m.ps[-1].wait(10); m.ps.pop(); time.sleep(.5)
            m.native("tunnel") if kind == "original" else m.in_iii("tunnel"); m.wait_for("tunnel", "tunnel::status", {})
            # The other provider would ask a real service.
            if "provider" in m.call("tunnel::status", {}): raise RuntimeError("it is not on cloudflared")
        uses(d + "/cloudflared")
        for mode, end in MODES.items():
            does(mode); before = len(pids())
            lease = m.call("tunnel::acquire", {"consumer_id": "one", "expires_at": soon()}); steps = [until(end)]
            if mode == "disconnect": steps.append(until("reconnecting", "failed"))
            if mode == "reconnect": time.sleep(.6); steps.append(call("status"))
            started = len(pids()) - before
            steps += [call("release", {"lease_id": lease["lease_id"]}), until("stopped")]; time.sleep(.3)
            out[mode] = {"steps": steps, "started": None if mode == "disconnect" else started, "left": sum(map(alive, pids()))}
        does("ready")
        a = m.call("tunnel::acquire", {"consumer_id": "one", "expires_at": soon()}); b = m.call("tunnel::acquire", {"consumer_id": "one", "expires_at": soon()}); c = m.call("tunnel::acquire", {"consumer_id": "two", "expires_at": soon()})
        out["one lease, twice"] = [a["lease_id"] == b["lease_id"], a["lease_id"] == c["lease_id"], until("ready"), call("release", {"lease_id": a["lease_id"]}), call("release", {"lease_id": a["lease_id"]}), call("status"), call("release", {"lease_id": c["lease_id"]}), until("stopped")]
        m.call("tunnel::acquire", {"consumer_id": "short", "expires_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + 4))})
        out["a lease ends"] = [until("ready"), until("stopped")]
        ask = {"consumer_id": "x", "expires_at": soon()}
        out["wrong questions"] = [call("status", {"tunnel_id": "nope"}), call("release", {"lease_id": "nope"}), *(call("acquire", ask | w) for w in ({"tunnel_id": "nope"}, {"consumer_id": ""}, {"consumer_id": "a b"}, {"expires_at": "2020-01-01T00:00:00Z"}, {"expires_at": "2040-01-01T00:00:00Z"}))]
        uses("/nonexistent/cloudflared")
        call("acquire", ask); out["no cloudflared"] = [until("failed")]
        uses(d + "/cloudflared")
        out["no cloudflared"].append(until("ready"))
        was = (pids() or ["0"])[-1]; m.ps[-1].terminate(); time.sleep(2)
        out["nothing is left"] = {"alive": alive(was), "folders": [f for f in os.listdir(m.d + "/work/data/tunnel") if f.startswith("cloudflared-")]}
    finally: m.end(); out["(logs)"] = m.logs()
a, b = both(play)
tell("tunnel", cases, a, b, [])
