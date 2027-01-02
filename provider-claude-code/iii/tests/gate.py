import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../provider-base/iii/tests")
from providers import *
def gate(m):
    provider(m, "claude-code", "/v1/messages", "claude-code/claude-opus-5", {"data": [{"id": "claude-opus-5"}]})
    # Who is signed in says tmux. The harness half, which runs the program `claude` through `ide`, is not under test here.
    m.without("ide"); m.stand_in("tmux", {"tmux::accounts::list": {"global": "ana"}, "tmux::accounts::credential": {"account": "ana", "access_token": KEY, "expires_at_ms": 4_000_000_000_000}})
