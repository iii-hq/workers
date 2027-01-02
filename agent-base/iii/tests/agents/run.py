#!/usr/bin/env python3
"""run.py <agent> [case..]: the same turns with the original of an agent and with the one in iii, each on an engine of its own, with a
program in fakes/ in place of the real agent. Says where they differ.
See scripts/beside/mesh.py; build the workers in iii first, with `iiic build`."""
import json, os, shutil, sqlite3, sys
here = os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0, here + "/../../../../scripts/beside")
from mesh import *
here = os.path.dirname(os.path.abspath(__file__)); CASES = json.load(open(here + "/cases.json"))
# Where the functions have another name than the worker.
CALLED = {"claude-code": "claude"}
ORIGINALS = {"hermes": ["sh", "-c", f"PYTHONPATH={workers}/hermes exec ${{PYTHON:-python3}} -m src.main"], **{w: ["node", f"{bins}/{w}.mjs"] for w in ("opencode", "pi", "cursor", "claude-code")}}
agent = sys.argv[1]; called = CALLED.get(agent, agent); settings = CASES["settings"].get(agent); cases = {n: c for n, c in CASES[agent].items() if len(sys.argv) < 3 or n in sys.argv[2:]}
def play(kind, out):
    m = Mesh(kind, CASES["files"].get(agent, {}), {"PATH": f"{here}/fakes:{env['PATH']}", "PI_OFFLINE": "1"}); m.env["HERMES_HOME"] = m.d + "/hermes"
    os.makedirs(m.d + "/hermes"); db = sqlite3.connect(m.d + "/hermes/state.db"); n = ("input_tokens", "output_tokens", "cache_read_tokens", "cache_write_tokens", "reasoning_tokens", "estimated_cost_usd", "actual_cost_usd", "cost_source")
    db.execute(f"CREATE TABLE sessions ({','.join(n)})"); db.execute("INSERT INTO sessions VALUES (3, NULL, 1, 2, 0, 0.5, 0, 'table')"); db.commit(); db.close()
    try:
        m.native("state"); m.start("probe", [here + "/probe/build/probe"])
        if kind == "iii": m.native("ide"); m.in_iii("programs", "agent-base", "http-client", agent)
        else: m.start(agent, ORIGINALS.get(agent, [bins + "/" + agent, "--url", m.url]))
        m.wait_for(agent, "probe::turn", {"agent": called, "request": {"session_id": "none"}, "do": "status"})
        if settings: m.settings(agent, settings)
        for name, c in cases.items():
            if settings and c[0].get("with"): m.settings(agent, settings | c[0]["with"])
            out[name] = [plain(m.call("probe::turn", {"agent": called, **turn, "request": {"session_id": name, **turn["request"]}})) for turn in c if "request" in turn]
    finally: m.end(); out["(logs)"] = m.logs(); shutil.rmtree(m.d)
tell(agent, cases, *both(play), CASES["known"])
