"""The coding agents on the live gates (`lang/tests/gate.py`): a program in agents/fakes stands in for the real one, and writes down
when it begins and ends. Short turns run beside ones of three seconds. Each has an end that its caller hears, none runs twice, no
program is left behind, and no session stays `working`. RUST_BIN needs `ide`, which runs the programs."""
import os, shutil, socket, time
here = os.path.dirname(os.path.abspath(__file__)); WORD = "the-private-word"
# What runs in it ends with it.
RUNNERS = ("ide is", "taken away")
def alive(pid):
    try: return open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[0] != "Z"
    except OSError: return False
def stand_in(m, program, turn, real=None):
    """Puts `program` on the PATH of who runs it. `turn`: the word among its arguments that makes it a turn. Without one the program itself writes that down, in the file `TURNS`. `real`: what runs in place of the fake one. Gives (begun, whole) and the processes."""
    real = real or f"{here}/agents/fakes/{program}"; at = m.root + "/path"; log = m.root + "/ran"; open(log, "w").close(); os.makedirs(at, exist_ok=True); os.makedirs(m.root + "/home", exist_ok=True)
    open(f"{at}/{program}", "w").write(f"""#!/bin/sh
export TURNS={log}
case " $* " in *" {turn or "no word"} "*) ;; *) exec {real} "$@" ;; esac
echo "begun $$" >> {log}; {real} "$@"; end=$?; echo "whole $$" >> {log}; exit $end
"""); os.chmod(f"{at}/{program}", 0o755)
    if not shutil.which("sqlite3"): shutil.copy(here + "/agents/fakes/sqlite3", at)
    # The original runs it itself.
    for w in ("ide", m.worker): m.set(w, env={"PATH": f"{at}:{os.environ['PATH']}", "HOME": m.root + "/home", "HERMES_HOME": m.root + "/home", "PI_OFFLINE": "1"})
    m.beside("ide")
    said = lambda what: [l.split()[1] for l in open(log) if l.startswith(what)]
    return lambda: (len(said("begun")), len(said("whole"))), lambda: [p for p in said("begun") if alive(p)]
def agent(m, program, turn, asks={}, called=None, config=None, text="result", real=None):
    """`asks`: what each turn says beside its prompt. `text`: the field of an answer with what the agent said."""
    called = called or m.worker; m.served, left = stand_in(m, program, turn, real); m.beside("state"); m.seal("programs", "agent-base", "state"); m.attacks = "../../../agent-base/iii/tests/attack.mjs"; m.secrets += ["heard inside"]
    if config: m.set(m.worker, config=config)
    # Meshes beside this one have the page too.
    with socket.socket() as x: x.bind(("127.0.0.1", 0)); port = x.getsockname()[1]; m.set("ade", config={"http_port": port}, env={"ADE_LISTEN": f"127.0.0.1:{port}"})
    may_end = [False]; under = m.under_load
    def under_load(what, steps, refused=None, **more): may_end[0] = what.startswith(RUNNERS); return under(what, steps, refused or ("its programs end" if may_end[0] else None), **more)
    m.under_load = under_load
    def good(r): return bool(not r.get("is_error") and r.get(text) or may_end[0] and r.get("is_error") and r.get(text)) or r
    for kind in ("hi", "hi", "hi", "slow"): m.ask(f"{called}::run", {**asks, "session_id": f"{kind}-$n", "prompt": f"{WORD} {kind}"}, good)
    def then():
        for _ in range(40):
            if not left(): break
            time.sleep(.25)
        rows = m.call(f"{called}::sessions::list"); rows = rows.get("sessions") if isinstance(rows, dict) else rows
        stuck = [r["session_id"] for r in rows if r.get("status") == "working"] if isinstance(rows, list) else rows
        return {k: v for k, v in {"programs that still run": left(), "sessions that are still `working`": stuck}.items() if v}
    m.then = then; m.ready = lambda: isinstance(r := m.call(f"{called}::status", session_id="none"), dict) or r
