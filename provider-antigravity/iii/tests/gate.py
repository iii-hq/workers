import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../provider-base/iii/tests")
from providers import *
def gate(m):
    """`agy` is the made-up one that the Rust worker is tested with. `programs` starts it, through the Rust `ide`."""
    agy = m.root + "/agy"; fake = os.path.abspath(m.top + "/../tests/fixtures/fake-agy.mjs")
    open(agy, "w").write(f"#!/bin/sh\nexport FAKE_AGY_HOME='{m.root}'\nexec node '{fake}' \"$@\"\n"); os.chmod(agy, 0o755)
    m.without("image-resize"); [os.makedirs(m.root + f) for f in ("/home", "/tmp")]
    # A sealed worker has a /tmp of its own, where `programs` sees nothing.
    m.set(m.worker, env={"AGY_BIN": agy, "HOME": m.root + "/home", "TMPDIR": m.root + "/tmp"})
    ended = lambda r: r["message"]["stop_reason"] == "end" and len(r["message"]["content"]) > 0
    # A run ends with `programs`, which has started it. Then the router has it run again.
    m.ask("router::complete", {"model": "antigravity/fake-flash", "provider": "antigravity", "retry_max": 3, "messages": [{"role": "user", "content": [{"type": "text", "text": "hi"}], "timestamp": 1}]}, ended)
    def ready(): r = m.call("router::models::list", provider="antigravity"); return isinstance(r, dict) and "antigravity/fake-flash" in [x["id"] for x in r.get("models", [])] or r
    m.ready = ready
