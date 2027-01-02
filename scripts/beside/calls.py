#!/usr/bin/env python3
"""calls.py <worker> [case..]: the same calls to the worker that is released and to the one in iii, each on an engine of its own. Says where
they differ. The cases are in <worker>/iii/tests/beside.json, or are what `C` is in beside.py there:
  original   the command of the released worker, when it is not `<III_BINS>/<worker> --url <engine>`
  both, iii  the workers that it needs: for both, and for the one in iii alone. `name` is a released one, `iii:name` one in iii, and
             `test:name` one in iii in the folder of the tests
  ready      a call that works once the worker is there
  before     a function that gets the mesh before any worker is on it
  after      the same, once the worker is there
  files, env, settings, known   its home folder, its variables, its settings, and the differences that are meant
  most       at most so many cases on one engine. `settings` can then be a function of the names of the cases
  apart      true: no case has to do with another, so eight run at a time
  cases      by name a list of steps: [function, input], {"sleep": ms}, {"settings": ..}, {"until": [function, input], "has": text}, {"file": name}: the lines of JSON in it, {"rows": [function, input], "key": text}:
             the rows of the answer that have that text in a field.
             `LAST` in a step is the last `id` that a call answered. In beside.py a step can also be a function: it gets the mesh and what the
             last call answered, and what it gives is an answer too
"""
import concurrent.futures, json, os, shutil, sys, time
from mesh import *
worker = sys.argv[1]; tests = f"{workers}/{worker}/iii/tests"
if os.path.exists(tests + "/beside.py"): exec(open(tests + "/beside.py").read())
else: C = json.load(open(tests + "/beside.json"))
cases = {n: c for n, c in C["cases"].items() if len(sys.argv) < 3 or n in sys.argv[2:]}
def put(m, v): return json.loads(json.dumps(v).replace("SERVICE", HOST).replace("BINS", bins).replace("HERE", m.d).replace("TESTS", tests))
def play(kind, out):
    names = list(cases); logs = {}
    for i in range(0, len(names), C.get("most", len(names))): play_some(kind, out, names[i:i + C.get("most", len(names))]); logs |= {f"{i} {n}": l for n, l in out["(logs)"].items()}
    out["(logs)"] = logs
def play_some(kind, out, names):
    settings = C["settings"](names) if callable(C.get("settings")) else C.get("settings", {})
    m = Mesh(kind, C.get("files", {}), {}, lambda m, what: put(m, [what])[0]); m.env |= put(m, C.get("env", {}))
    try:
        if "before" in C: C["before"](m)
        for n in C.get("both", []) + (C.get("iii", []) if kind == "iii" else []): m.in_iii(n[4:]) if n.startswith("iii:") else m.start(n[5:], [f"{tests}/{n[5:]}/build/{n[5:]}"]) if n.startswith("test:") else m.native(n)
        if kind == "iii": m.in_iii(worker)
        else: m.start(worker, put(m, C["original"]) if "original" in C else [bins + "/" + worker, "--url", m.url])
        m.wait_for(worker, *put(m, C["ready"]))
        if settings: m.settings(worker, put(m, settings))
        if "after" in C: C["after"](m)
        def run(name):
            out[name] = []; last = "LAST"; said = None
            for s in cases[name]:
                if callable(s): said = s(m, said); out[name].append(plain(said, C.get("vary", []))); continue
                s = json.loads(json.dumps(s).replace("LAST", last))
                if isinstance(s, list): said = m.call(*put(m, s)); last = said.get("id", last) if isinstance(said, dict) else last; out[name].append(plain(said, C.get("vary", [])))
                elif "rows" in s:
                    said = m.call(*put(m, s["rows"])); out[name].append(plain({k: [r for r in v if s["key"] in r.values()] if isinstance(v, list) else v for k, v in said.items()}, C.get("vary", [])))
                elif "sleep" in s: time.sleep(s["sleep"] / 1000)
                elif "file" in s: out[name].append([plain(json.loads(put(m, [l])[0].replace(m.d, "HERE")), C.get("vary", [])) for l in (open(put(m, s["file"])) if os.path.exists(put(m, s["file"])) else [])])
                elif "settings" in s: m.settings(worker, put(m, settings | s["settings"]))
                else:
                    end = time.time() + 15
                    while s["has"] not in json.dumps(said := m.call(*put(m, s["until"]))) and time.time() < end: time.sleep(.2)
                    if time.time() >= end: out[name].append({"never": s["has"], "said": plain(said, C.get("vary", []))})
        with concurrent.futures.ThreadPoolExecutor(8 if C.get("apart") else 1) as pool: list(pool.map(run, names))
    finally: m.end(); out["(logs)"] = m.logs(); shutil.rmtree(m.d)
tell(worker, cases, *both(play), C.get("known", []))
