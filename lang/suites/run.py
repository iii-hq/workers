#!/usr/bin/env python3
"""Runs every test suite of iii-hq/iii and iii-hq/workers, and writes what passed, what failed and why.

    python3 lang/suites/run.py                        all suites, on the original workers
    python3 lang/suites/run.py --state iii            the suites that can stand on the workers written in iii
    python3 lang/suites/run.py -k memory --failed     only what failed last time, by name
    python3 lang/suites/run.py --report               RESULTS.md again, from results.json

Each suite is built with the network and run without it, as a plain user, in its own /tmp, home, ports and processes: two
suites can not meet, and what one leaves behind ends with it. `setup.sh` makes the machine ready.
"""
import argparse, contextlib, json, os, re, resource, shlex, shutil, subprocess, sys, threading, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
WORK = Path(os.environ.get("SUITES_WORK", "/work"))
sys.path.insert(0, str(HERE))
import suites  # noqa: E402

lock, host, building = threading.Lock(), threading.Lock(), threading.Semaphore(int(os.environ.get("SUITES_BUILDS", "2")))


def shell(s, command, log, isolated, limit):
    """Runs one command of a suite as the user `ci`; the answer is its exit code, or 124 when it took too long.
    `isolated`: "own" for a network, processes and /tmp of its own, "apart" for the last two alone."""
    place = WORK / "run" / re.sub(r"[^\w.-]+", "_", s["name"])
    for d in ("home", "tmp"):
        (place / d).mkdir(parents=True, exist_ok=True)
    env = {"HOME": str(place / "home"), "III_E2E_REQUIRE": "1", **s.get("env", {})}
    inner = f". {WORK}/env.sh; " + "".join(f"export {k}={shlex.quote(str(v))}; " for k, v in env.items())
    inner += f"cd {shlex.quote(str(s['cwd']))} || exit; {command}"
    user = ["setpriv", "--reuid", "ci", "--regid", "ci", "--init-groups", "env", "-i", "TERM=dumb", "LANG=C.UTF-8", "USER=ci"]
    proxy = {k: v for k, v in os.environ.items() if k.lower() in ("https_proxy", "http_proxy", "no_proxy")}
    if isolated != "own":
        user += [f"{k}={v}" for k, v in proxy.items()]
    run = user + ["bash", "-c", inner]
    if isolated:
        up = "set -e; " + ("ip link set lo up; " if isolated == "own" else "")
        up += f"mount --bind {place}/tmp /tmp; set +e; "
        run = ["unshare", *(["--net"] if isolated == "own" else []), "--mount", "--pid", "--fork", "--kill-child", "--mount-proc", "bash", "-c", up + shlex.join(run) + "; exit $?"]  # bash stays as process 1: it takes in whoever lost its parent
    shutil.chown(place, "ci", "ci"); [shutil.chown(place / d, "ci", "ci") for d in ("home", "tmp")]
    (place / "tmp").chmod(0o1777)
    with open(log, "ab") as out:
        out.write(f"\n$ {command}\n".encode()); out.flush()
        p = subprocess.Popen(run, stdout=out, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, start_new_session=True)
        try:
            return p.wait(limit)
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, 9); p.wait()
            return 124


ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")


def counts(text):
    """(passed, failed, skipped, names of the failed) of what cargo, vitest, node, pytest, go, bats, iiic and Playwright say."""
    text = ANSI.sub("", text)
    ok = bad = skip = 0
    names = []
    for m in re.finditer(r"^test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", text, re.M):
        ok += int(m[1]); bad += int(m[2]); skip += int(m[3])
    names += re.findall(r"^test (.+?) \.\.\. FAILED", text, re.M)
    for m in re.finditer(r"^\s*Tests\s+(.*)\(\d+\)\s*$", text, re.M):  # vitest
        g = {k: int(n) for n, k in re.findall(r"(\d+) (passed|failed|skipped|todo)", m[1])}
        ok += g.get("passed", 0); bad += g.get("failed", 0); skip += g.get("skipped", 0) + g.get("todo", 0)
    names += re.findall(r"^\s*FAIL\s+(.+)$", text, re.M)
    for a, b in (("pass", 0), ("fail", 1), ("skipped", 2)):  # node --test
        n = sum(int(x) for x in re.findall(rf"^(?:#|ℹ) {a} (\d+)$", text, re.M))
        ok += n * (b == 0); bad += n * (b == 1); skip += n * (b == 2)
    names += re.findall(r"^not ok \d+ (?:- )?(.+)$", text, re.M) + re.findall(r"^\s*✖ (.+?) \([\d.]+ms\)$", text, re.M)
    for m in re.finditer(r"^=*\s*((?:\d+ (?:subtests )?(?:passed|failed|skipped|errors?|xfailed|xpassed|deselected|warnings?),? ?)+) ?in [\d.]+s?.*$", text, re.M):  # pytest
        g = {k: int(n) for n, k in re.findall(r"(\d+) (passed|failed|skipped|error|xfailed)", m[1])}
        ok += g.get("passed", 0) + g.get("xfailed", 0); bad += g.get("failed", 0) + g.get("error", 0); skip += g.get("skipped", 0)
    names += re.findall(r"^(?:FAILED|ERROR) (\S+)", text, re.M)
    ok += len(re.findall(r"^\s*--- PASS", text, re.M)); skip += len(re.findall(r"^\s*--- SKIP", text, re.M))  # go -v
    go = re.findall(r"^\s*--- FAIL: (\S+)", text, re.M); bad += len(go); names += go
    if re.search(r"^1\.\.\d+$", text, re.M):  # bats, TAP
        ok += len(re.findall(r"^ok \d+", text, re.M)); bad += len(re.findall(r"^not ok \d+", text, re.M))
    for a, b in re.findall(r"^(\d+) of (\d+) passed in \d+ ms", text, re.M):  # iiic test
        ok += int(a); bad += int(b) - int(a)
    for a, b in re.findall(r"^[\w-]+: (\d+) of (\d+) the same$", text, re.M):  # scripts/beside
        ok += int(a); bad += int(b) - int(a)
    ok += len(re.findall(r"^INT-\d+: pass", text, re.M)); odd = re.findall(r"^(INT-\d+): (?!pass|skip)", text, re.M); bad += len(odd); names += odd  # the harness's scenarios
    for n, k in re.findall(r"^ (\d+) (pass|fail)$", text, re.M):  # bun
        ok += int(n) * (k == "pass"); bad += int(n) * (k == "fail")
    ok += len(re.findall(r"^\s*\[PASS\]", text, re.M)); odd = re.findall(r"^\s*\[FAIL\] (.+)$", text, re.M); bad += len(odd); names += odd  # the workers' end-to-end scripts
    names += re.findall(r"^(?:DIFFER|FAILED|failed|NO)\s+(.+)$", text, re.M)
    return ok, bad, skip, list(dict.fromkeys(names))


def one(s, out, keep):
    log = out / (re.sub(r"[^\w.-]+", "_", s["name"]) + ".log")
    log.unlink(missing_ok=True)
    began = time.time()
    r = {"name": s["name"], "group": s["group"], "worker": s.get("worker"), "command": s["run"], "log": log.name}
    if s.get("legacy"):
        r.update(status="legacy", why=s["legacy"])
        return r
    missing = [n for n in s.get("needs", []) if not Path(n).exists()]
    if missing:
        r.update(status="not run", why="needs " + ", ".join(missing))
        return r
    for b in s.get("build", []):
        with building:
            code = shell(s, b, log, False, 3600)
        if code:
            r.update(status="does not build", code=code, seconds=round(time.time() - began), failed=[])
            return r
    mark = log.stat().st_size if log.exists() else 0
    ran = time.time()
    with host if s.get("alone") else contextlib.nullcontext():  # fixed ports, on the machine's own network
        code = shell(s, (suites.ENGINE if s.get("engine") else "") + s["run"], log, "own" if not s.get("network") else "apart", s.get("limit", 900))
    text = log.read_bytes()[mark:].decode("utf-8", "replace")
    ok, bad, skip, names = counts(text)
    r.update(code=code, passed=ok, failing=bad, skipped=skip, failed=names, seconds=round(time.time() - began), ran=round(time.time() - ran))
    r["status"] = "took too long" if code == 124 else "passes" if code == 0 else "fails"
    if code == 0 and not ok and not s.get("silent"):
        r["status"] = "ran nothing"
    for c in s.get("clean", []):
        if not keep:
            shell(s, c, log, False, 300)
    shutil.rmtree(log.parent.parent.parent / "run" / log.stem, ignore_errors=True)
    return r


def report(out, state):
    rows = json.loads((out / "results.json").read_text())
    for r in rows:  # counted again, for what run.py has learned to read since
        if r.get("code") is not None and (out / r["log"]).exists():
            text = (out / r["log"]).read_text("utf-8", "replace")
            r["passed"], r["failing"], r["skipped"], r["failed"] = counts(text[max(text.rfind(r["command"] + "\n"), 0):])
    (out / "RESULTS.md").write_text(suites.markdown(rows, state))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--state", choices=("original", "iii"), default="original")
    p.add_argument("-k", action="append", help="only suites whose name has this (a regular expression)")
    p.add_argument("-j", type=int, default=4); p.add_argument("--failed", action="store_true")
    p.add_argument("--new", action="store_true", help="only what has no result yet")
    p.add_argument("--keep", action="store_true", help="leave what was built"); p.add_argument("--list", action="store_true")
    p.add_argument("--report", action="store_true"); a = p.parse_args()
    hard = resource.getrlimit(resource.RLIMIT_NOFILE)[1]; resource.setrlimit(resource.RLIMIT_NOFILE, (hard, hard))
    out = WORK / "results" / a.state
    out.mkdir(parents=True, exist_ok=True)
    kept = out / "results.json"
    rows = {r["name"]: r for r in json.loads(kept.read_text())} if kept.exists() else {}
    if a.report:
        return report(out, a.state)
    todo = [s for s in suites.every(a.state, WORK) if not a.k or any(re.search(k, s["name"]) for k in a.k)]
    if a.failed:
        todo = [s for s in todo if rows.get(s["name"], {}).get("status") != "passes"]
    if a.new:
        todo = [s for s in todo if s["name"] not in rows]
    if a.list:
        return print("\n".join(f"{s['name']:55} {s['run']}" for s in todo))
    left = len(todo)

    def go(s):
        nonlocal left
        try:
            r = one(s, out, a.keep)
        except Exception as e:
            r = {"name": s["name"], "group": s["group"], "command": s["run"], "status": "runner broke", "why": repr(e)}
        with lock:
            left -= 1
            rows[r["name"]] = r
            kept.write_text(json.dumps(sorted(rows.values(), key=lambda r: r["name"]), indent=1))
            print(f"{r['status']:15} {r['name']:50} {r.get('passed', 0)} ok, {r.get('failing', 0)} failed, {r.get('skipped', 0)} skipped, {r.get('seconds', 0)} s; {left} left", flush=True)

    with ThreadPoolExecutor(a.j) as pool:
        list(pool.map(go, todo))
    report(out, a.state)


if __name__ == "__main__":
    main()
