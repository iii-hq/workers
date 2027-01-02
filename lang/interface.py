#!/usr/bin/env python3
"""Writes interface.json: what each function of `lang` touches, by hand, so its grade is self-declared."""
import json, pathlib
folder = {"folder": None, "env": "III_COMPOSE_DIR"}
touch = lambda kind: {"kind": kind, "name": "lang:Project", "place": folder, "evidence": "in code"}
call = lambda f: {"kind": "call", "function": f, "evidence": "in code"}
read, write = touch("read"), touch("write")
mesh = [read, call("engine::functions::list"), call("engine::functions::info")]
# The tests run the workers of the project, and those can be in any language.
programs = {"kind": "unknown", "function": "the programs of the project that the tests run", "evidence": "in code"}
functions = {
    "learn": [], "mesh-changed": [],
    "definition": [read], "references": [read], "symbols": [read],
    "check": mesh, "lint": mesh, "complete": mesh, "hover": mesh, "editor": mesh, "after-write": mesh,
    "rename": mesh + [write], "format": [read, write], "new": [read, write], "build": mesh + [write],
    "test": mesh + [write, programs],
    "plan": mesh + [write, call("engine::fx::needs"), call("compose::status"), programs],
}
out = {"worker": "lang", "source": {}, "functions": [{"id": f"lang::{f}", "grade": "self-declared", "laws": [], "effects": e} for f, e in sorted(functions.items())]}
(pathlib.Path(__file__).parent / "interface.json").write_text(json.dumps(out, indent=2) + "\n")
