# Each case has an agent of its own, `fake-acp-agent` with a script, and mostly one chat of the same name.
# The fake agent is the one of the tests in Rust: `cargo build --features test-fixtures`.
def msg(t): return {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": t}}
def thought(t): return {"sessionUpdate": "agent_thought_chunk", "content": {"type": "text", "text": t}}
def called(id, title, kind="execute", **more): return {"sessionUpdate": "tool_call", "toolCallId": id, "title": title, "kind": kind, "status": "pending", **more}
def update(id, **more): return {"sessionUpdate": "tool_call_update", "toolCallId": id, **more}
def done(id, text, status="completed"): return update(id, status=status, content=[{"type": "content", "content": {"type": "text", "text": text}}])
def plan(*steps): return {"sessionUpdate": "plan", "entries": [{"content": c, "priority": "medium", "status": s} for c, s in steps]}
def select(id, current, values): return {"id": id, "name": id, "category": id, "type": "select", "currentValue": current, "options": [{"value": v, "name": v} for v in values]}
ASKS = {"toolCall": {"toolCallId": "c1", "title": "rm -r x", "kind": "execute", "rawInput": {"command": "rm -r x"}}, "options": [{"optionId": "yes", "name": "Allow", "kind": "allow_once"}, {"optionId": "ever", "name": "Always", "kind": "allow_always"}, {"optionId": "no", "name": "Reject", "kind": "reject_once"}]}
FORM = {"method": "elicitation/create", "params": {"mode": "form", "message": "Which database?", "requestedSchema": {"type": "object", "properties": {"question_0": {"type": "string", "title": "DB", "oneOf": [{"const": "Postgres", "title": "Postgres", "description": "relational"}, {"const": "Redis", "title": "Redis"}]}, "question_0_custom": {"type": "string", "title": "Other", "description": "Type your own answer, or add a note to the option you chose above (optional)."}}}}}
COUNT = {"method": "elicitation/create", "params": {"mode": "form", "message": "How many?", "requestedSchema": {"type": "object", "required": ["n"], "properties": {"n": {"type": "integer", "title": "Replicas", "minimum": 1, "maximum": 10}, "b": {"type": "boolean", "title": "Fast"}}}}}

agents, files, cases = {}, {"work/a.txt": "a", "other/b.txt": "b"}, {}
def turn(k, n=1, text="hi", **more): return [f"acp-{k}::harness::turn", {"session_id": k, "turn_id": f"{k}-t{n}", "harness": f"acp-{k}", "message": {"role": "user", "content": [{"type": "text", "text": text}], "timestamp": 0}, "user_entry_id": f"e_{k}{n}", "cwd": "HERE/home/work", **more}]
def is_over(k, n=1): return {"until": ["harness::state", {"session": k, "turn": f"{k}-t{n}"}], "has": "over"}
def asks(k, n=1, cards=1): return {"until": ["harness::state", {"session": k, "turn": f"{k}-t{n}"}], "has": f"asks {cards}"}
def answer(k, answers, card=1, **more): return [f"acp-{k}::harness::answer", {"session_id": k, "turn_id": f"{k}-t1", "question_id": f"q_{k}-t1_{card}", "answers": answers, "dismissed": False, **more}]
def picks(k, choice, header="Permission", **more): return answer(k, [{"header": header, "choice": choice}], **more)
of_case = {}
def case(name, k, script, *steps, prepared=True, **entry):
    of_case[name] = k
    files[f"{k}.json"] = script
    agents[k] = {"name": f"Agent {k}", "command": "BINS/fake-acp-agent", "args": [], "env": {"FAKE_ACP_SCRIPT": f"HERE/home/{k}.json", "FAKE_ACP_LOG": f"HERE/home/{k}.log", "SECRET": "topsecret1"}} | entry
    ready = {"until": [f"acp-{k}::harness::describe", {}], "has": '"state": "ready"'} if prepared else {"sleep": 500}
    cases[name] = [ready, ["session::ensure", {"session_id": k}], *steps, {"sleep": 400}, ["harness::said", {"session": k}], ["session::messages", {"session_id": k}], {"file": f"HERE/home/{k}.log"}]
def one(name, k, updates, n=None, **more): case(name, k, {"prompts": [{"updates": updates, **more}]}, turn(k), is_over(k))

TALK = [thought("Thinking"), msg("Hel"), msg("lo"), called("c1", "Run ls", rawInput={"command": "ls"}), done("c1", "a.txt"), msg("Done"), {"sessionUpdate": "usage_update", "used": 1200, "size": 200000}]
case("a turn", "a", {"prompts": [{"updates": TALK}]}, ["acp-a::harness::describe", {}], ["acp-a::harness::models", {}], turn("a"), is_over("a"), turn("a", 2, "again"), is_over("a", 2), ["acp-a::harness::commands", {}])
one("calls of every kind", "b", [called("r", "Read a", "read", locations=[{"path": "/a", "line": 3}]), done("r", "text"), called("e", "Edit a", "edit", content=[{"type": "diff", "path": "/a", "oldText": "x\ny\n", "newText": "x\nz\n"}]), update("e", status="completed"), called("s", "Search", "search"), done("s", "no", "failed"), called("f", "Fetch", "fetch", rawInput={"url": "u"}), update("f", title="Fetch u", rawOutput={"a": 1}, status="completed"), called("o", "left open", "other")])
one("output in meta", "c", [called("b1", "bash", content=[{"type": "terminal", "terminalId": "b1"}], _meta={"terminal_info": {"terminal_id": "b1", "cwd": "/w"}}), update("b1", title="ls", status="in_progress"), update("b1", status="in_progress", _meta={"terminal_output": {"terminal_id": "b1", "data": "a.txt\n"}}), update("b1", status="completed", _meta={"terminal_exit": {"terminal_id": "b1", "exit_code": 2, "signal": None}}), msg("Done")])
one("plans and commands", "d", [plan(("Read", "completed"), ("Test", "in_progress")), msg("Working"), plan(("Read", "completed"), ("Test", "completed")), {"sessionUpdate": "available_commands_update", "availableCommands": [{"name": "compact", "description": "Shorter"}, {"name": "x", "description": "", "input": {"hint": "what"}}]}, {"sessionUpdate": "session_info_update", "title": " A name "}, msg("Done")])
cases["plans and commands"][4:4] = [["acp-d::harness::commands", {}], ["acp-d::harness::describe", {}]]
one("nothing said", "e", [])
one("a refusal", "f", [msg("I")], stop_reason="refusal")
one("too many tokens", "g", [msg("I")], stop_reason="max_tokens")
one("an error", "h", [msg("half")], error={"code": -32603, "message": "Internal", "data": {"details": "out of cheese"}})
one("an exit", "i", [msg("half")], then="exit", exit_code=3)
case("what it says before it dies", "j", {"stderr": ["warming up", "key topsecret1 is bad"], "exit_on_start": 4}, ["acp-j::harness::describe", {}], turn("j"), is_over("j"), prepared=False)
case("no such program", "k", {}, {"until": ["acp-k::harness::describe", {}], "has": "not found"}, ["acp-k::harness::describe", {}], turn("k"), is_over("k"), prepared=False, command="no-such-agent")
case("a stop", "l", {"prompts": [{"updates": [msg("partial")], "then": "stall"}]}, turn("l"), {"until": ["session::messages", {"session_id": "l"}], "has": "partial"}, ["acp-l::harness::cancel", {"session_id": "l", "turn_id": "l-t1"}], is_over("l"), ["acp-l::harness::cancel", {"session_id": "l", "turn_id": "l-t1"}])
case("a card", "m", {"prompts": [{"permission": ASKS, "updates": [called("c1", "rm -r x")]}]}, turn("m"), asks("m"), picks("m", "Allow", card=7), picks("m", "Allow"), is_over("m"), auto_allow=False)
case("a card that is refused", "n", {"prompts": [{"permission": ASKS}]}, turn("n"), asks("n"), picks("n", "Reject", note="use y"), is_over("n"))
case("a card and a stop", "o", {"prompts": [{"permission": ASKS, "then": "stall"}]}, turn("o"), asks("o"), ["acp-o::harness::cancel", {"session_id": "o", "turn_id": "o-t1"}], is_over("o"))
case("a question", "p", {"prompts": [{"permission": FORM}]}, turn("p"), asks("p"), answer("p", [{"header": "DB", "choice": "Postgres", "other": "the new one"}]), is_over("p"))
case("a question that is dismissed", "q", {"prompts": [{"permission": FORM}]}, turn("q"), asks("q"), answer("q", [], dismissed=True), is_over("q"))
case("a value that does not fit", "r", {"prompts": [{"permission": COUNT}]}, turn("r"), asks("r"), answer("r", [{"header": "Fast", "choice": "Yes"}, {"header": "Replicas", "other": "99"}]), asks("r", 1, 2), answer("r", [{"header": "Fast", "choice": "Yes"}, {"header": "Replicas", "other": "3"}], 2), is_over("r"))
case("options", "s", {"prompts": [{"updates": [msg("ok")]}]}, ["acp-s::harness::options::get", {"session_id": "s"}], ["acp-s::harness::options::set", {"session_id": "s", "id": "mode", "value": "auto"}], ["acp-s::harness::options::set", {"session_id": "s", "id": "mode", "value": "none"}], turn("s", options={"model": "fake-fast", "thinking_level": "high"}), is_over("s"), turn("s", 2), is_over("s", 2), ["acp-s::harness::options::get", {"session_id": "s"}], ["acp-s::harness::options::reset", {"session_id": "s"}], turn("s", 3), is_over("s", 3))
ROWS = [{"sessionId": "x1", "cwd": "HERE/home/work", "title": "One", "updatedAt": "2026-12-11T10:00:00Z"}, {"sessionId": "bad id", "cwd": "HERE/home/work"}, {"sessionId": "x2", "cwd": "/elsewhere"}]
case("its sessions", "t", {"answers": {"session/list": [{"result": {"sessions": ROWS, "nextCursor": "2"}}, {"result": {"sessions": []}}]}}, ["acp-t::harness::sessions", {"cwd": "HERE/home/work"}], ["acp-t::harness::sessions", {"cwd": "HERE/nowhere"}])
REPLAY = [{"sessionUpdate": "user_message_chunk", "content": {"type": "text", "text": "before"}}, thought("hm"), msg("yes"), called("c1", "ls"), done("c1", "a")]
case("a session from elsewhere", "u", {"before": {"session/load": REPLAY}, "prompts": [{"updates": [msg("on we go")]}]}, ["acp-u::harness::adopt", {"session_id": "u", "agent_session_id": "fake-7", "cwd": "HERE/home/work", "history": True}], ["acp-u::harness::adopt", {"session_id": "u", "agent_session_id": "fake-7", "cwd": "HERE/home/work"}], turn("u"), is_over("u"))
case("released", "v", {"prompts": [{"updates": [msg("ok")]}]}, turn("v"), is_over("v"), {"sleep": 300}, ["acp-v::harness::release", {"session_id": "v"}], turn("v", 2), is_over("v", 2))
case("another folder", "w", {"prompts": [{"updates": [msg("ok")]}]}, turn("w"), is_over("w"), turn("w", 2, cwd="HERE/home/other"), is_over("w", 2), turn("w", 3, cwd="HERE/nowhere"), is_over("w", 3))
case("not signed in", "x", {"answers": {"session/new": {"error": {"code": -32000, "message": "Authentication required"}}}, "auth_methods": [{"id": "login", "name": "Log in", "description": "With a browser"}]}, ["acp-x::harness::describe", {}], turn("x"), is_over("x"), prepared=False)
case("a list of agents", "y", {"prompts": [{"updates": [msg("ok")]}]}, {"sleep": 6000}, {"rows": ["acp-client::agents::list", {}], "key": "y"}, ["acp-client::agents::check", {"agent": "y"}], ["acp-y::harness::turn", {"session_id": "y"}], ["acp-y::harness::describe", {"a": 1}])
case("pieces in between", "z", {"prompts": [{"updates": [msg("ok")], "later": [msg("and more")], "later_delay_ms": 300}]}, turn("z"), is_over("z"), {"sleep": 1500}, turn("z", 2), is_over("z", 2))

# Pictures: in a message, behind a link, and from a tool. `GIF` is one whose bytes are text, so that a file can hold it.
import base64
PNG = base64.b64encode(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01").decode(); GIF = "GIF89a and more"
def says_it(**content): return {"sessionUpdate": "agent_message_chunk", "content": content}
def image(data=PNG, **more): return {"type": "image", "mimeType": "image/png", "data": data, **more}
def shows(path, name, **more): return says_it(type="resource_link", uri=f"file://HERE/home/pics/{path}", name=name, **more)
def of_tool(*items, status="in_progress", **more): return update("c1", status=status, content=[{"type": "content", "content": i} for i in items], **more)
files |= {"pics/a b.gif": GIF, "pics/snap": GIF, "pics/big.gif": "GIF89a" + "x" * 11534336, "pics/some.gif": "GIF89a" + "x" * 1500000, "pics/notes.txt": "hello", "pics/fake.gif": "a text", "pics/key": "a key"}
one("pictures", "pa", [msg("Before "), says_it(**image()), msg("after"), says_it(type="resource", resource={"uri": "file:///x/shot.png", "mimeType": "image/png", "blob": PNG}), says_it(type="resource", resource={"uri": "file:///x.md", "mimeType": "text/markdown", "text": "# x"}), says_it(**image(base64.b64encode(b"<svg/>").decode(), mimeType="image/svg+xml")), says_it(type="image", mime="image/png", data="PHN2Zy8+"), says_it(type="image", data=PNG), msg("end")])
one("links to pictures", "pb", [shows("a%20b.gif", "a b"), shows("snap", "snap"), shows("big.gif", "big"), shows("notes.txt", "notes [1]"), shows("fake.gif", "fake"), shows("key", "key", mimeType="image/png"), shows("none.gif", "none"), says_it(type="resource_link", uri="https://example.test/a (1).png", name=""), says_it(type="image", data="", uri="file://HERE/home/pics/snap"), says_it(type="image", mimeType="image/png", data="", uri="HERE/home/pics/key"), shows("notes.txt", "n", mimeType="image/png")])
one("a large picture", "pc", [shows("some.gif", "some")])
one("pictures of a tool", "pd", [called("c1", "Screenshot", "other"), of_tool(image()), of_tool({"type": "text", "text": "Two"}, image(), image("nothing", mimeType="image/bmp"), status="completed", rawOutput=[{"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": PNG}}]), of_tool(image()), called("c2", "Read", "read"), update("c2", status="completed", content=[{"type": "content", "content": image()}], rawOutput={"image": {"type": "image", "data": PNG}, "b": PNG, "c": 1}), called("c3", "Read", "read"), update("c3", status="completed", content=[{"type": "content", "content": image()}])])

# Signing in. The account is a file that the fake agent makes, or the command in a terminal.
DEVICE = {"id": "device", "name": "Device code", "description": "Open a page"}
def link(url, message="Sign in and enter this code: ABCD-EFGH"): return {"method": "elicitation/create", "params": {"mode": "url", "elicitationId": "e1", "requestId": 2, "url": url, "message": message}}
def signs(text, offset=None): return {"until": ["acp-client::sign_in::status", {"id": "LAST", "version": 0} | ({} if offset is None else {"output_offset": offset})], "has": text}
def sign(f, **more): return [f"acp-client::sign_in::{f}", {"id": "LAST"} | more]
def signing(name, k, script, *steps, v2=False, has='"state": "sign_in"', **entry):
    of_case[name] = k
    agents[k] = {"name": f"Agent {k}", "command": "BINS/fake-acp-agent", "args": [], "env": {"FAKE_ACP_SCRIPT": f"HERE/home/{k}.json", "FAKE_ACP_LOG": f"HERE/home/{k}.log", "ACCOUNT": f"HERE/home/{k}.account"}} | (V2 if v2 else {}) | entry
    files[f"{k}.json"] = {"account": f"HERE/home/{k}.account"} | (V2 if v2 else {}) | script
    describe = [f"acp-{k}::harness::describe", {}]
    cases[name] = [{"until": describe, "has": has}, describe, ["acp-client::sign_in::start", {"agent": k}], *steps, describe, ["acp-client::sign_out", {"agent": k}], describe, {"file": f"HERE/home/{k}.log"}]
def says(state): return signs(f'"state": "{state}"')
END = sign("status", version=0)
V2 = {"protocol": 2}
signing("sign in", "sa", {"logout": True}, says("done"), END)
signing("sign in with a link", "sb", {"ask_before": {"authenticate": link("https://example.com/device")}, "answers": {"authenticate": {"hang": True}}}, signs("ABCD-EFGH"), END, ["acp-client::sign_in::start", {"agent": "sb", "owner": "w"}], ["acp-client::sign_out", {"agent": "sb"}], sign("input", secret_data="x"), sign("start", agent="sb", owner=""), sign("cancel"))
signing("sign in with a choice", "sc", {"link_methods": [DEVICE]}, says("choose"), END, sign("choose", method="nope"), ["acp-client::sign_in::status", {"id": "nobody", "version": 0}], sign("choose", method="device"), says("done"), END)
signing("a link that is none", "sd", {"ask_before": {"authenticate": link("file:///etc/passwd")}, "answers": {"authenticate": {"hang": True}}}, says("failed"), END)
cases["a link that is none"].pop()  # Whether it still reads that nobody opens the link is a matter of time.
signing("a sign-in that the agent refuses", "se", {"answers": {"authenticate": {"error": {"code": -32603, "message": "the keyring said no"}}}}, says("failed"), END)
signing("a sign-in without an effect", "sf", {"answers": {"authenticate": {"result": {}}}}, says("failed"), END)
signing("no way to sign in", "sg", {"auth_methods": [{"id": "key", "name": "Key", "type": "env_var"}]}, says("failed"), END)
signing("an agent that dies as it signs in", "sh", {"stderr": ["oh no"], "answers": {"authenticate": {"exit": 3}}}, says("failed"), END)
signing("2: sign in", "si", {"ask_before": {"auth/login": link("https://example.com/device")}}, says("done"), END, v2=True)
signing("sign out without an effect", "sj", {"logout": True, "answers": {"logout": {"result": {}}}}, says("done"), END)
def terminal(name, k, login, *steps, opens=True, **script):
    signing(name, k, {"auth_methods": [{"id": "tty", "name": "Terminal", "type": "terminal", "args": ["--login"], "env": {"GREETING": "hello"}}]} | script, *([says("terminal"), END] if opens else []), *steps, command="/bin/sh", args=["-c", f"case \" $* \" in *' --login '*) {login} ;; *) exec BINS/fake-acp-agent ;; esac", "sh"])
terminal("sign in in a terminal", "ta", 'echo "$GREETING $TERM $(stty size)"; read -r x; echo "got $x"; : > "$ACCOUNT"', {"sleep": 300}, sign("status", version=0, output_offset=0), sign("input", secret_data="me\r", owner="w"), says("done"), sign("status", version=0, output_offset=0))
terminal("a command that fails", "tb", "echo no; exit 4", says("failed"), sign("status", version=0, output_offset=0), sign("input", secret_data="x"), opens=False)
terminal("a size", "tc", "trap 'stty size' WINCH; echo on; while :; do read -r x; done", {"sleep": 400}, sign("input", cols=100, rows=30), {"sleep": 400}, sign("input", cols=100, rows=30), {"sleep": 500}, sign("status", version=0, output_offset=0), sign("cancel"), END)
terminal("a command that stays open", "td", "trap 'echo bye; exit 5' TERM; echo in; : > \"$ACCOUNT\"; while :; do read -r x; done", says("done"), sign("status", version=0, output_offset=0))
terminal("a command that does nothing", "te", "exit 0", says("failed"), END, opens=False)

# The second version of the protocol.
def case2(name, k, prompts, *steps, **more): case(name, k, V2 | {"prompts": prompts} | more, *steps, **V2)
SHELL = [{"sessionUpdate": "terminal_update", "terminalId": "c1", "command": "ls", "cwd": "/tmp"}, update("c1", title="ls", kind="execute", status="in_progress", content=[{"type": "terminal", "terminalId": "c1"}], rawInput={"command": "ls"}), {"sessionUpdate": "terminal_output_chunk", "terminalId": "c1", "data": "YS50eHQNCmIudHh0DQo="}, {"sessionUpdate": "terminal_update", "terminalId": "c1", "exitStatus": {"exitCode": 0, "signal": None}}, update("c1", status="completed"), msg("Listed.")]
case2("2: a turn", "a2", [{"updates": TALK}], turn("a2"), is_over("a2"), turn("a2", 2), is_over("a2", 2))
case2("2: a command", "b2", [{"delay_ms": 20, "updates": SHELL}], turn("b2"), is_over("b2"))
case2("2: a card", "c2", [{"permission": {"method": "session/request_permission", "params": {"title": "Run command?", "description": "It lists the files.", "subject": {"type": "tool_call", "toolCall": {"toolCallId": "c1", "title": "ls -la", "kind": "execute"}}, "options": [{"optionId": "allow_once", "name": "Yes, proceed", "kind": "allow_once"}, {"optionId": "decline", "name": "No", "kind": "reject_once"}]}}}], turn("c2"), asks("c2"), picks("c2", "Yes, proceed"), is_over("c2"))
case2("2: a stop", "d2", [{"updates": [msg("partial")], "then": "stall"}], turn("d2"), {"until": ["session::messages", {"session_id": "d2"}], "has": "partial"}, ["acp-d2::harness::cancel", {"session_id": "d2", "turn_id": "d2-t1"}], is_over("d2"))
case2("2: options", "e2", [{"updates": [msg("ok")]}], turn("e2", options={"model": "fake-fast", "thinking_level": "high"}), is_over("e2"))
case("2: an agent that speaks only 1", "f2", {"prompts": [{"updates": [msg("ok")]}]}, turn("f2"), is_over("f2"), protocol=2)
# Sub-agents: the agent announces a child on its parent's session, and the child talks on its own.
import hashlib
def on(session, u): return u | {"session": session}
def told(child, state=None, **more): return {"sessionUpdate": "subagent_update", "sessionId": child, **more} | ({"state": state} if state else {})
RUNS = {"state": "running"}; WENT = {"state": "idle", "stopReason": "end_turn"}
def announce(child, title): return told(child, RUNS, title=title, description="Explore the code", capabilities={"cancel": {}})
def passed(id, text, **more): return {"sessionUpdate": "session_message", "messageId": id, **more} | ({} if text is None else {"content": [{"type": "text", "text": text}]})
def piece(id, text): return {"sessionUpdate": "session_message_chunk", "messageId": id, "content": {"type": "text", "text": text}}
def task(child, text): return on(child, passed(f"{child}-task", text, senderSessionId="fake-1", recipientSessionId=child))
def reply(child, text, to="fake-1"): return passed(f"{child}:reply:{text}", text, senderSessionId=child, recipientSessionId=to)
def of(k, child): return "s_" + hashlib.sha256(f"{k}\n{child}".encode()).hexdigest()[:32]
def child_ends(k, child, has='"status": "done"'): return {"until": ["session::get", {"session_id": of(k, child)}], "has": has}
def reads(k, *children): return [x for c in children for x in (["session::get", {"session_id": of(k, c)}], ["session::messages", {"session_id": of(k, c)}])]
def parent(name, k, updates, *children, steps=(), entry={}, **more): case(name, k, {"prompts": [{"updates": updates, **more}]}, turn(k), is_over(k), *steps, *reads(k, *children), **entry)
NOISE = [thought("hm"), called("c1", "ls"), done("c1", "a"), plan(("Read", "completed")), {"sessionUpdate": "notice", "title": "Low", "severity": "info"}, {"sessionUpdate": "compaction_update", "compactionId": "k", "status": "completed"}, {"sessionUpdate": "usage_update", "used": 1, "size": 2}, says_it(**image())]
parent("a sub-agent", "ua", [msg("Let me look."), announce("x", "Explore"), task("x", "Look around"), *[on("x", u) for u in NOISE], on("x", msg("Found")), msg("It works"), reply("x", "Found it"), told("x", WENT), on("stranger", msg("lost")), msg("All good.")], "x", "stranger")
parent("how sub-agents end", "ub", [u for i, end in enumerate([{"stopReason": "cancelled"}, {"stopReason": "error", "error": {"message": "boom\nbang"}}, {"stopReason": "error"}, {"stopReason": "max_tokens"}, {}]) for u in (announce(f"x{i}", f"Nr {i}"), on(f"x{i}", called("c", "ls")), told(f"x{i}", {"state": "idle"} | end))] + [announce("y", "Gone"), told("y", {"state": "unknown"}), told("z", RUNS), told("z", WENT)], "x0", "x1", "x2", "x3", "x4", "y", "z")
parent("a sub-agent that is lost", "uc", [announce("x", "Explore"), on("x", announce("y", "Deeper")), on("y", msg("half"))], "x", "y", then="exit")
parent("a sub-agent of a sub-agent", "ud", [announce("x", "Explore"), on("x", announce("y", "Deeper")), on("y", msg("deep")), on("x", reply("y", "Found it", "x")), on("x", told("y", WENT)), told("y", title="Not its parent"), told("x", WENT)], "x", "y")
parent("a sub-agent that works again", "ue", [announce("x", "Explore"), told("x", WENT), reply("x", "First"), told("x", RUNS), on("x", msg("again")), told("x", {"state": "requires_action"}), reply("x", "Second"), told("x", WENT)], "x")
parent("messages in pieces", "uf", [announce("x", "Explore"), on("x", passed("t1", None, senderSessionId="fake-1", recipientSessionId="x")), on("x", piece("t1", "Find ")), on("x", piece("t1", "the bug")), piece("r1", "In "), passed("r1", None, senderSessionId="x", recipientSessionId="fake-1"), piece("r1", "a.rs"), told("x", WENT)], "x")
parent("a task seen from both sides", "ug", [announce("x", "Count"), on("x", passed("m1", "Count them", recipientSessionId="x")), on("x", msg("Counting.")), passed("s1", "Count them", senderSessionId="fake-1", recipientSessionId="x", recipientMessageId="m1"), announce("y", "Check"), passed("s2", "Check it", senderSessionId="fake-1", recipientSessionId="y"), on("y", msg("Checking.")), on("y", passed("m2", "Check it", recipientSessionId="y", senderSessionId="fake-1", senderMessageId="s2")), reply("y", "Checking."), told("x", WENT), told("y", WENT)], "x", "y")
parent("a sub-agent with a new title", "uh", [announce("x", "Explore"), told("x", title="Explore auth")], "x", steps=[child_ends("uh", "x", "Reads")], later_delay_ms=300, later=[told("x", description="Reads the code"), told("x", title=None)])
ASK = {"toolCall": {"toolCallId": "c9", "title": "Run ls"}, "options": [{"optionId": "allow", "name": "Allow", "kind": "allow_once"}, {"optionId": "reject", "name": "Reject", "kind": "reject_once"}], "sessionId": "x"}
parent("a sub-agent after the turn", "ui", [announce("x", "Explore"), task("x", "Look around")], "x", steps=[{"until": ["acp-ui::harness::release", {"session_id": "ui"}], "has": "subagent"}, child_ends("ui", "x"), {"until": ["acp-ui::harness::release", {"session_id": "ui"}], "has": "released"}], later_delay_ms=900, later=[on("x", msg("still working")), {"jsonrpc": "2.0", "id": "bg", "method": "session/request_permission", "params": ASK}, reply("x", "All clear"), told("x", WENT)])
case("what a sub-agent asks", "uj", {"prompts": [{"updates": [announce("x", "Explore")], "permission": {"method": "session/request_permission", "params": ASK}}]}, turn("uj"), asks("uj"), picks("uj", "Allow"), is_over("uj"), *reads("uj", "x"))
case("sub-agents that are told again", "uk", {"after": {"session/resume": [told("x", WENT), told("y", {"state": "unknown"})]}, "prompts": [{"updates": [msg("one"), announce("x", "Explore"), told("x", WENT), announce("y", "Check"), told("y", {"state": "idle", "stopReason": "error", "error": {"message": "boom"}})], "exit_after_end": 0}]}, turn("uk"), is_over("uk"), {"sleep": 500}, turn("uk", 2), is_over("uk", 2), *reads("uk", "x", "y"))
def launch(id, **more): return update(id, status="in_progress", kind="think", title="List it", rawInput={"description": "List it", "prompt": "List every file.", "subagent_type": "explore"}, **more)
WAITS = called("c1", "task", "think", rawInput={})
parent("a task call", "ul", [WAITS, launch("c1"), launch("c1", content=[{"type": "content", "content": {"type": "text", "text": "listing"}}]), update("c1", status="completed", rawOutput={"output": "<task id=\"a\">\n<task_result>\na.txt\n</task_result>\n</task>"}), update("c1", status="completed"), called("c2", "task", "think", rawInput={}), {**launch("c2"), "toolCallId": "c2"}, done("c2", "It broke", "failed"), called("c3", "task", "think"), done("c3", "no input"), msg("Done.")], "call:ul-t1:c1", "call:ul-t1:c2")
case("a task call and a stop", "um", {"prompts": [{"updates": [WAITS, launch("c1"), msg("partial")], "then": "stall"}]}, turn("um"), {"until": ["session::messages", {"session_id": "um"}], "has": "partial"}, ["acp-um::harness::cancel", {"session_id": "um", "turn_id": "um-t1"}], is_over("um"), *reads("um", "call:um-t1:c1"))
def invoke(id, role): return [called(id, "Run it", "other", rawInput=(r := {"Prompt": "Count.", "Role": role, "TypeName": "self"})) | {"status": "in_progress"}, update(id, status="completed", rawInput=r)]
MINE = "2218a73e-49e5-47b4-9d92-fe08d64959f0:c"
parent("a sub-agent that is invoked", "un", [*invoke("i1", "Counter"), called(MINE, "ls | wc -l"), done(MINE, "3"), msg("It counts.")], "call:un-t1:i1")
parent("two that are invoked", "uo", [*invoke("i1", "A"), *invoke("i2", "B"), called(MINE, "ls | wc -l"), done(MINE, "3")], "call:uo-t1:i1", "call:uo-t1:i2")
case2("2: a sub-agent", "up", [{"updates": [announce("x", "Explore"), on("x", update("c1", title="ls", kind="execute", status="in_progress")), on("x", update("c1", status="completed")), on("x", msg("Found")), reply("x", "Found"), told("x", WENT), msg("ok")]}], turn("up"), is_over("up"), *reads("up", "x"))
# Limits hold the built-in Codex alone, whose rules let some commands past them.
MODES = [select("mode", "agent", ["read-only", "workspace-write", "agent"])]
CODEX = V2 | {"answers": {"session/new": {"result": {"sessionId": "fake-1", "configOptions": MODES}}, "session/set_config_option": {"result": {"configOptions": [select("mode", "workspace-write", ["read-only", "workspace-write", "agent"])]}}}, "prompts": [{"permission": ASKS}]}
case("limits", "codex", CODEX, ["acp-codex::harness::describe", {}], turn("codex", limited=True), asks("codex"), picks("codex", "Always allow this here"), is_over("codex"), turn("codex", 2, limited=True, cwd="HERE/home/work2"), is_over("codex", 2), turn("codex", 3, "/logout", limited=True), is_over("codex", 3))
del agents["codex"]
files["work2/.codex/rules/team.rules"] = 'prefix_rule(pattern=["bash"])\n'
files["bin/codex-acp"] = "#!/bin/sh\nFAKE_ACP_SCRIPT=HERE/home/codex.json FAKE_ACP_LOG=HERE/home/codex.log exec BINS/fake-acp-agent\n"

C = {"both": ["state", "session-manager", "test:harness"], "iii": ["ide", "iii:programs"], "ready": ["acp-client::agents::list", {}], "files": files, "env": {"PATH": "HERE/home/bin:/usr/bin:/bin"}, # The shell worker runs 64 programs at once, and each agent is started as soon as it is in the settings.
     "most": 40, "settings": lambda names: {"auto_allow": False, "login_shell_path": False, "agents": {k: a for k, a in agents.items() if k in [of_case[n] for n in names]}}, "cases": cases, "apart": True,
     "vary": ["created_at", "updated_at", "checked_at", "last_probe_at", "at", "probed_at", "pid"], "known": [{"original": "Not a turn request: missing field `turn_id`", "iii": "`turn_id` is missing"}]}
