import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../provider-base/iii/tests")
from providers import *
def gate(m):
    """`agy` is the made-up one that the Rust worker is tested with. `programs` starts it, through the Rust `ide`."""
    agy = m.root + "/agy"; fake = os.path.abspath(m.top + "/../tests/fixtures/fake-agy.mjs")
    open(agy, "w").write(f"#!/bin/sh\nexport FAKE_AGY_HOME='{m.root}'\nexec node '{fake}' \"$@\"\n"); os.chmod(agy, 0o755)
    m.without("image-resize"); m.set(m.worker, env={"AGY_BIN": agy})
    ended = lambda r: r["message"]["stop_reason"] == "end" and len(r["message"]["content"]) > 0
    m.ask("router::complete", {"model": "fake-flash", "provider": "antigravity", "retry_max": 0, "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 1}]}, ended)
    def ready(): r = m.call("router::models::list", provider="antigravity"); return isinstance(r, dict) and "fake-flash" in [x["id"] for x in r.get("models", [])] or r
    m.ready = ready
