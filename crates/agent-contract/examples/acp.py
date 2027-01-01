"""Run the agent contract against fake-acp-agent, first on ACP v1 and then v2."""

import json
import os
import shlex
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def message(text):
    return {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}


def question():
    return {
        "method": "elicitation/create",
        "params": {
            "mode": "form",
            "message": "Which colour?",
            "requestedSchema": {
                "type": "object",
                "properties": {"colour": {"type": "string", "title": "Colour", "enum": ["Blue", "Red"]}},
                "required": ["colour"],
            },
        },
    }


def plan(protocol, first, second):
    entries = [
        {"content": "Read", "priority": "medium", "status": first},
        {"content": "Test", "priority": "medium", "status": second},
    ]
    if protocol == 2:
        return {"sessionUpdate": "plan_update", "plan": {"type": "items", "planId": "steps", "entries": entries}}
    return {"sessionUpdate": "plan", "entries": entries}


def fixture(protocol):
    permission = {
        "toolCall": {"toolCallId": "list", "title": "Run ls"},
        "options": [
            {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
            {"optionId": "reject", "name": "Reject", "kind": "reject_once"},
        ],
    }
    done = {"updates": [message("done")]}
    wait = {"delay_ms": 1200, "updates": [message("ready")]}
    listen = {"ready": True, "steer": {"after": [message("More")]}} if protocol == 2 else wait
    return {
        "protocol": protocol,
        "contract": {
            "Say hello": {"updates": [message("hello")]},
            "Late output": {"updates": [message("hello")], "later": [message("after the end")]},
            "Wait": wait,
            "/second": {"updates": [message("second")]},
            "Take your time": {"then": "stall"},
            "Listen": listen,
            "Finish": {"finish": True, "updates": [message("ready")]},
            "More": {"updates": [message("More")]},
            "Ask": {"questions": [question()]},
            "Twice": {"questions": [question(), question()]},
            "Close": {"open": question(), "delay_ms": 1200, "updates": [message("closed")]},
            "Stop asking": {"open": question(), "then": "stall"},
            "Permission": {"permission": permission},
            "Make a plan": {
                "before_wait": [plan(protocol, "in_progress", "pending")],
                "wait": "plan-seen",
                "updates": [plan(protocol, "completed", "in_progress")],
            },
            "Think": done,
            "Look": {"echo": True},
            "Stay busy": {"ready": True, "wait": "finish-release", **done},
            "Return": done,
            "Interrupt": {"ready": True, "then": "stall"},
            "Pick up": done,
            "/review": done,
            "Continue here": done,
            "One more": done,
        },
    }


def script(protocol, fake, root):
    cases = json.loads(Path(__file__).with_name("pine.json").read_text())
    # ACP reports context readings but lacks the quota reset time and chat key registration.
    del cases["usage"], cases["chat_key"]
    agent = {
        "name": "Pine",
        "command": sys.executable,
        "args": [str(Path(__file__).resolve()), "--agent", str(fake)],
        "protocol": protocol,
        "cwd": str(root),
        "env": {"FAKE_ACP_SCRIPT": str(root / "fixture.json")},
    }
    cases["settings"] = {
        "id": "acp-client",
        "value": {"agents": {"pine": agent}, "auto_detect": False, "login_shell_path": False, "iii_cli": False},
    }
    # A slash command always takes a turn of its own, even on v2.
    cases["queue"].update(next="/second", then="second")
    if protocol == 2:
        cases["steer"]["ready"] = True
    else:
        cases["steer"].update(expect="ready", then="More")
    cases["ask_stop"]["say"] = "Stop asking"
    cases["allow"]["answer"] = "Allow"
    cases["deny"]["answer"] = "Reject"
    return cases


def starting_message(home, session):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        for line in (home / "turns.jsonl").read_text().splitlines(keepends=True):
            if line.endswith("\n"):
                row = json.loads(line)
                if row["session"] == session:
                    return row["text"]
        time.sleep(0.01)
    raise RuntimeError("No observed turn for this session")


def agent(fake):
    # Probes have no chat. For a chat the runner's temporary home reaches
    # the child even when the entry doesn't pass on AGENT_CONTRACT_DIR.
    session = os.environ.get("III_SESSION_ID")
    if session:
        home = Path.home()
        say = starting_message(home, session)
        if say == "Refuse":
            failed = home / "refuse.json"
            data = json.loads(Path(os.environ["FAKE_ACP_SCRIPT"]).read_text())
            data["answers"] = {"session/new": {"error": {"code": -32603, "message": "Cannot start this session"}}}
            failed.write_text(json.dumps(data))
            os.environ["FAKE_ACP_SCRIPT"] = str(failed)
        elif say == "Cold start":
            # Pause before launching the agent. If Stop never reaches us,
            # launch normally so any delivery is recorded.
            def note(event):
                with (home / "receipts.jsonl").open("a") as out:
                    out.write(json.dumps({"session": session, "event": event}) + "\n")

            def stopped(_signum, _frame):
                note("closed")
                raise SystemExit(0)

            signal.signal(signal.SIGTERM, stopped)
            note("starting")
            time.sleep(2)
    os.execv(fake, [fake])


def main(runner, client, fake):
    command = shlex.quote(str(Path(client).resolve(strict=True)))
    fake = Path(fake).resolve(strict=True)
    env = dict(os.environ, III_URL="ws://127.0.0.1:9", III_ENGINE_WS_URL="ws://127.0.0.1:9")
    result = 0
    for protocol in (1, 2):
        print(f"ACP v{protocol}", flush=True)
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "fixture.json").write_text(json.dumps(fixture(protocol)))
            contract = root / "contract.json"
            contract.write_text(json.dumps(script(protocol, fake, root)))
            run = subprocess.run([runner, "--worker", command, "--id", "acp-pine", "--script", contract], env=env)
            result = result or run.returncode
    return result


if __name__ == "__main__":
    if sys.argv[1:2] == ["--agent"]:
        agent(sys.argv[2])
    else:
        raise SystemExit(main(*sys.argv[1:]))
