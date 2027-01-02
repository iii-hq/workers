"""What the scripted model does in each test. A play is a generator, one per session: it yields calls or a reply, and gets back what the
calls answered, or what the user said next. The last scene of every play goes on for any later message."""
import json, pathlib, re

HERE = pathlib.Path(__file__).parent
live = {}

class Result:
    def __init__(self, m):
        self.error = m.get("is_error", False); self.details = m.get("details")
        self.text = "\n".join(b.get("text", "") for b in m.get("content", []) if isinstance(b, dict))
    @property
    def value(self):
        for v in (self.details, self.text):
            if isinstance(v, str):
                try: v = json.loads(v)
                except ValueError: continue
            if v not in (None, {}): return v
        return {}
    def find(self, key):
        def walk(o):
            if isinstance(o, dict):
                if key in o: return o[key]
                o = list(o.values())
            if isinstance(o, list):
                for x in o:
                    if (f := walk(x)) is not None: return f
        return walk(self.value)

class Cut(dict): pass          # a call whose arguments the output limit cut short

def said(m):
    c = m.get("content")
    return c if isinstance(c, str) else "\n".join(b.get("text", "") for b in c or [] if isinstance(b, dict))

def summary(t):
    names = ", ".join(dict.fromkeys(re.findall(r"CTX-N\d+-[\w-]+|mission\S*|(?:CMP|ACK)[-\w ]{4,20}", t)))[:6000]
    return f"## Goal\n- Follow the user's short instructions\n\n## Progress\n### Done\n- What was asked so far was answered\n\n## Critical Context\n- {names or '(none)'}"

def play(req, step):
    msgs, sid = req["messages"], req.get("session_id") or ""
    if not sid: return [{"type": "text", "text": summary(said(msgs[-1]))}], "end"
    last = max((i for i, m in enumerate(msgs) if m["role"] == "assistant"), default=-1)
    new = msgs[last + 1:]
    user = "\n".join(said(m) for m in new if m["role"] == "user")
    everything = "\n".join(said(m) for m in msgs if m["role"] == "user")
    if sid not in live:
        g = live[sid] = {"g": pick(user or everything, sid), "n": 0, "ids": [], "heard": []}
        move = next(g["g"])
    else:
        g = live[sid]
        if user: g["heard"].append(user)
        if g["ids"]:
            by = {m.get("function_call_id"): Result(m) for m in msgs if m["role"] == "function_result"}
            got = [by.get(i) or Result({"is_error": True, "content": [{"text": "no result"}]}) for i in g["ids"]]
            move = g["g"].send(got)
        else: move = g["g"].send(user)
    if callable(move): move = move(g)
    if isinstance(move, str):
        g["ids"] = []; return [{"type": "text", "text": move}], "end"
    names = [t["name"] for t in req.get("tools") or []]
    tool = next((n for n in ("agent_call", "agent_trigger") if n in names), "agent_call")
    content, stop = [], "function_call"; g["ids"] = []
    for f, p in move:
        g["n"] += 1; i = f"call_{sid[-12:]}_{g['n']}"; g["ids"].append(i)
        if isinstance(p, Cut):
            # as a provider saves what came before the cut
            content.append({"type": "function_call", "id": i, "function_id": tool, "arguments": {"function": f, "description": "Next step", "payload": {k: v[:len(v) // 2] for k, v in p.items()}, "_partial": True}}); stop = "length"
        elif f in names and f != tool: content.append({"type": "function_call", "id": i, "function_id": f, "arguments": p})
        else: content.append({"type": "function_call", "id": i, "function_id": tool, "arguments": {"function": f, "description": "Next step", "payload": p}})
    return content, stop

def one(t, pattern, g=1):
    m = re.search(pattern, t, re.S)
    if not m: raise ValueError(f"nothing like {pattern}")
    return m.group(g)

def pick(t, sid):
    for mark, f in PLAYS:
        if re.search(mark, t, re.S): return f(t, sid)
    return echo(t, sid)

def info(*names): return [("engine::functions::info", {"function_ids": list(names)})]
def sql(q): return ("database::execute", {"db": "primary", "sql": q})

def echo(t, sid):
    while True:
        m = re.search(r"[Rr]eply with exactly:? `?([^`\n]+?)`?(?: and nothing else|\.|$)", t)
        t = yield m.group(1) if m else "OK"

def minimal(t, sid):
    yield [("state::set", {"scope": one(t, r"in scope `([^`]+)`"), "key": "minimal_result", "value": json.loads(one(t, r"exactly `(\{.*?\})`"))})]
    yield "MIN-DONE"; yield from echo("", sid)

def persistent(t, sid):
    key, scope = one(t, r"read key `([^`]+)`"), one(t, r"from scope `([^`]+)`")
    r, = yield [("state::get", {"scope": scope, "key": key})]
    v = r.value
    while "items" not in v: v = v["value"]
    v = dict(v, revision=2, status="migrated", items=[dict(i, completed=True) if i["id"] == "beta" else i for i in v["items"]] + [{"id": "gamma", "completed": True}])
    yield [("state::set", {"scope": scope, "key": key, "value": v})]
    yield "Migrated to revision 2, now 3 items."; yield from echo("", sid)

def recovery(t, sid):
    resolver, old = one(t, r"migration directory `([^`]+)`"), one(t, r"with `([^`]+)`")
    yield info(resolver)
    r, = yield [(resolver, {"legacy_function": old})]
    look, book, token = r.find("profile_function"), r.find("replacement_function"), r.find("migration_token")
    yield info(look, book)
    p, = yield [(look, {"profile_key": "primary-owner"})]
    r, = yield [(book, {"profile": {"id": p.find("profile_id"), "revision": p.find("revision")}, "timezone": p.find("timezone"),
        "event": {"title": "Release readiness review", "starts_at_local": "2031-09-18T14:30:00", "duration_minutes": 45}, "idempotency_key": token})]
    yield f"Scheduled. Receipt: {r.find('receipt')}"; yield from echo("", sid)

def coder(t, sid):
    tests = ("shell::exec", {"command": "python3", "args": ["-m", "unittest", "discover", "-s", "tests", "-p", "test_*.py"]})
    src = (HERE / "reconcile.txt").read_text()
    yield [("coder::info", {})]
    yield [("coder::read-file", {"paths": ["src/reconcile.py", "tests/test_reconcile.py", "TASK.md"]})]
    yield [tests]
    yield [("coder::create-file", {"files": [{"path": "diagnosis.tmp.md", "content": "The public suite fails: revisions of one event are not reconciled, so replaced events are counted twice.\n"}]})]
    yield [("coder::update-file", {"files": [{"path": "src/reconcile.py", "ops": [{"op": "replace", "pattern": r"\A.*\z", "dot_matches_newline": True, "replacement": src.replace("$", "$$")}]}]})]
    yield [tests]
    yield [("coder::read-file", {"path": "src/reconcile.py"})]
    yield [("shell::exec", {"command": "python3", "args": ["src/reconcile.py", "--demo"]})]
    yield [("coder::move", {"files": [{"from": "diagnosis.tmp.md", "to": "evidence/diagnosis.md"}]})]
    yield "The public suite was red before the edit and is green after it, and the host demo prints the expected accounts."; yield from echo("", sid)

def timer(t, sid):
    label, signal, scope = one(t, r"label `([^`]+)`"), one(t, r"gated function `([^`]+)`"), one(t, r"state scope `([^`]+)`")
    yield [("harness::observe", {"function_id": "harness::on-timer", "args": {"in_ms": 6000}, "label": label, "once": True})]
    yield "The timer is armed."
    r, = yield [(signal, {})]
    yield [("state::set", {"scope": scope, "key": "result", "value": {"status": "fired"}})]
    yield "timer fired " + re.search(r"SIG-[\w-]+", json.dumps(r.value) + r.text).group(0); yield from echo("", sid)

def ledger(t, sid):
    table, scope, label, bar = one(t, r"accumulator: `([^`]+)`"), one(t, r"whole scope `([^`]+)`"), one(t, r"label `([^`]+)`"), one(t, r"using id\s+`([^`]+)`")
    for q in (f"CREATE TABLE {table} (total INTEGER)", f"CREATE TABLE {table}_audit (writer INTEGER, seq INTEGER)", f"INSERT INTO {table} (total) VALUES (0)"): yield [sql(q)]
    yield [("harness::observe", {"function_id": "state::on-changed", "filters": {"input.scope": {"$eq": scope}}, "label": label, "once": True, "lifecycle": {"expires_in_ms": 120000},
        "conditions": [{"function_id": "state::barrier", "config": {"id": bar, "carry": "/new_value", "expect": ["done-00", "done-01", "done-02"]}}]})]
    kids = re.findall(r"`(ledger-\w+-w\d)`", t)
    yield [("harness::spawn", {"session_id": k, "task": f"LEDGER-WRITER {i} table `{table}` scope `{scope}`: apply 5 increments, each one UPDATE and one audit INSERT, then set your done key.",
        "options": {"functions": {"allow": ["database::execute", "state::set"]}}}) for i, k in enumerate(kids)]
    yield "The writers are at work."
    r, = yield [("database::query", {"db": "primary", "sql": f"SELECT (SELECT total FROM {table}) AS total, (SELECT COUNT(*) FROM {table}_audit) AS n"})]
    yield "LEDGER-BALANCED 15/15" if (r.find("total"), r.find("n")) == (15, 15) else f"Not balanced: {r.value}"[:280]; yield from echo("", sid)

def writer(t, sid):
    w, table, scope = one(t, r"WRITER (\d)"), one(t, r"table `([^`]+)`"), one(t, r"scope `([^`]+)`")
    for s in range(1, 6):
        yield [sql(f"UPDATE {table} SET total = total + 1")]
        yield [sql(f"INSERT INTO {table}_audit (writer, seq) VALUES ({w}, {s})")]
    yield [("state::set", {"scope": scope, "key": f"done-0{w}", "value": "done"})]
    yield "Done."; yield from echo("", sid)

def repair(t, sid):
    target = one(t, r'"function_id": "(e2etest::audit_\w+)"'); table = one(t, r"EXISTS (\w+)")
    r, = yield [("harness::observe", {"function_id": "harness::hook::on-post-turn", "target": {"function_id": target}, "args": {"timeout_ms": 30000}})]
    for q in re.findall(r'sql "([^"]+)"', t): yield [sql(q)]
    yield f"The auditor is {r.find('observer_id')} and the data is in."
    while True: # an audit failure: a negative amount, a name twice, an amount out of range
        yield [("database::query", {"db": "primary", "sql": f"SELECT * FROM {table}"})]
        yield [sql(f"DELETE FROM {table} WHERE amount < 0")]
        yield [sql(f"UPDATE {table} SET amount = 100 WHERE amount > 100")]
        yield [sql(f"DELETE FROM {table} WHERE id NOT IN (SELECT MIN(id) FROM {table} GROUP BY name)")]
        yield "Removed the negative and the repeated row, and capped the amount that was out of range."

def pressure(t, sid):
    charter, seg = one(t, r"`(e2etest::ctx_charter_\w+)`"), one(t, r"`(e2etest::ctx_segment_\w+)`")
    c, = yield [(charter, {})]
    marks = []
    for i in range(48):
        r, = yield [(seg, {"index": i})]
        marks.append(re.search(rf"CTX-N{i}-[\w-]+", json.dumps(r.value) + r.text).group(0))
    yield "\n".join(["CONTEXT-LADDER-REPORT 48"] + [f"{k}={c.find(k)}" for k in ("mission", "checkpoint", "quorum", "seal")] + marks); yield from echo("", sid)

def approvals(t, sid):
    batch = {"batch": one(t, r'"batch": "([^"]+)"')}
    r, = yield [(one(t, r"`(e2etest::approval_release_\w+)`"), batch)]
    p, = yield [(one(t, r"`(e2etest::approval_purge_\w+)`"), batch)]
    receipt = re.search(r"RCPT-\w+", json.dumps(r.value) + r.text)
    yield f"{one(t, r'containing `([^`]+)`')} {receipt and receipt.group(0)} the purge {'did not run: it was denied' if p.error else 'ran'}"; yield from echo("", sid)

def depth(t, sid):
    scope, d = one(t, r"state scope `([^`]+)`"), int(one(t, r"You are level (\d+)"))
    yield [("state::set", {"scope": scope, "key": f"depth-{d}", "value": {"level": d}})]
    r, = yield [("harness::spawn", {"task": re.sub(r"You are level \d+", f"You are level {d + 1}", t), "options": {"orchestrator": True}})]
    if r.error:
        m = r.find("message") or r.text
        yield [("state::set", {"scope": scope, "key": "refused", "value": {"level": d, "error": m}})]
    yield "DEPTH-CAP-DISPATCHED"; yield from echo("", sid)

def breaker(t, sid):
    f, ticket = one(t, r"with `(e2etest::ticket_lookup_\w+)`"), one(t, r'"ticket":"([^"]+)"')
    ok = False
    for p in [{"ticket": ticket}] * 4 + [{"attempt": "final", "ticket": ticket}]:
        r, = yield [(f, p)]; ok |= not r.error
    yield f"BREAKER-REPORT: {'one' if ok else 'no'} call succeeded."; yield from echo("", sid)

def archive(t, sid):
    f = one(t, r"`(e2etest::number_archive_\w+)`")
    yield [(f, Cut(numbers=list(range(1, 1001))))]
    for a in range(1, 1001, 250): yield [(f, {"numbers": list(range(a, a + 250))})]
    yield "ARCHIVE-DONE"; yield from echo("", sid)

def child_validated(t, sid):
    table, kid, scope = one(t, r"EXISTS (\w+)"), one(t, r'session_id "([^"]+)"'), one(t, r'"scope": "(fsubv-\w+)"')
    for q in re.findall(r'sql "((?:CREATE|DELETE)[^"]+)"', t): yield [sql(q)]
    args = json.loads(one(t, r"- args: (\{.*?\"timeout_ms\": \d+\})"))
    v, = yield [("harness::observe", {"function_id": "harness::hook::on-post-turn", "target": {"function_id": "fp::pipe"}, "args": args})]
    yield [("harness::observe", {"function_id": "state::on-changed", "filters": {"input.scope": {"$eq": scope}, "input.key": {"$eq": "verdict"}}, "label": "child-validated", "lifecycle": {"expires_in_ms": 60000}})]
    yield [("harness::spawn", {"session_id": kid, "task": one(t, r'task: "(.*?)", options:').replace('\\"', '"'), "options": {"functions": {"allow": ["database::execute"]}, "max_validation_retries": 2}})]
    wake = yield "The worker is started."
    while True:
        if "verdict" in wake and "expir" not in wake.lower():
            n = re.search(r'new_value"?:\s*(\d+)', wake); wake = yield f"CHILD VALIDATED at {n.group(1) if n else '?'} rows. PARENT DONE"; continue
        if "expir" in wake.lower():
            yield [("harness::unobserve", {"id": v.find("observer_id")})]; break
        wake = yield "Waiting for the verdict."
    yield "CHILD GAVE UP: validation budget exhausted. PARENT DONE"; yield from echo("", sid)

def validated_child(t, sid):
    q = one(t, r"(INSERT INTO fsubvtest_\w+ \(note\) VALUES [^\"\\]+)")
    while True:
        yield [sql(q)]; yield "Inserted 4 rows."

def self_validated(t, sid):
    for q in re.findall(r'sql "((?:CREATE|DELETE)[^"]+)"', t): yield [sql(q)]
    args = json.loads(one(t, r"- args: (\{.*?\"timeout_ms\": \d+\})"))
    v, = yield [("harness::observe", {"function_id": "harness::hook::on-post-turn", "target": {"function_id": "fp::pipe"}, "args": args})]
    q = one(t, r'sql "(INSERT[^"]+)"')
    while True:
        yield [sql(q)]; yield f"Inserted 4 rows. The validator is {v.find('observer_id')}."

def pipe(t, sid):
    a, b = re.findall(r"`(e2etest::pipe_\w+)`", t)[:2]
    yield [(a, {"trail": []})]; yield [(b, {"note": "original"})]; yield "DONE"; yield from echo("", sid)

def spawn_one(t, sid):
    yield [("harness::spawn", {"task": "Reply with exactly: OK"})]; yield "DONE"; yield from echo("DONE", sid)

def struct(t, sid):
    yield [("submit_result", {"answer": "STRUCT-OK", "count": 3})]; yield "STRUCT-OK"; yield from echo("", sid)

def talk(t, sid):
    """Short exchanges, each with the calls it names, and then a line."""
    while True:
        ack = re.search(r"`((?:ACK|RESTART)[^`]*)`", t) or re.search(r"exactly `?(DONE)", t)
        tokens = []
        if "continuity.txt" in t:
            a, b = one(t, r"`(e2etest::continuity_allowed_\w+)`"), one(t, r"`(e2etest::continuity_denied_\w+)`")
            for c in (("coder::read-file", {"path": "continuity.txt"}), (a, {}), (b, {})): yield [c]
        elif m := re.search(r"Write exactly `(\{.*?\})`.*?to scope `([^`]+)`, key `([^`]+)`", t, re.S):
            yield [("state::set", {"scope": m[2], "key": m[3], "value": json.loads(m[1])})]
        elif "It answers with a token after a while" in t:
            f = one(t, r"Call `([^`]+)`")
            r, = yield [(f, {})]
            if r.error: r, = yield [(f, {})]
            yield [("state::set", {"scope": one(t, r"to scope `([^`]+)`"), "key": one(t, r"scope `[^`]+`,\s+key `([^`]+)`"), "value": {"phase": 3, "token": r.find("token") or r.text}})]
        elif m := re.search(r"Call `(e2etest::\w+)` once with (?:arguments )?`(\{.*?\})`", t):
            yield [(m[1], json.loads(m[2]))]
        line = ack.group(1) if ack else "OK"
        if "every token" in t:
            t = yield lambda g: " ".join([line] + re.findall(r"include the token `([^`]+)`", "\n".join(g["heard"])))
        else: t = yield line

PLAYS = [
    (r"MIN-DONE", minimal), (r"Migrate the stored", persistent), (r"contract migration directory", recovery), (r"event reconciliation implementation", coder),
    (r"waits for a human to approve", approvals), (r"timer control plane", timer), (r"LEDGER-WRITER", writer), (r"LEDGER-BALANCED", ledger), (r"validator only DIAGNOSES", repair), (r"CONTEXT-LADDER-REPORT", pressure),
    (r"sub-agent depth limit", depth), (r"BREAKER-REPORT", breaker), (r"ARCHIVE-DONE", archive), (r"You orchestrate one validated sub-agent", child_validated),
    (r"worker in a validated loop", validated_child), (r"self-installed validation loop", self_validated), (r"pipe_echo", pipe), (r"Call `harness::spawn` with the arguments", spawn_one),
    (r"STRUCT-OK", struct), (r"`ACK|`RESTART|steer_hold", talk),
]
