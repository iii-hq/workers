"""Run the ACP v1 fixture without an account. Pass three binary paths."""
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile


def main(runner, client, fake):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        fixture = root / "fixture.json"
        update = {"sessionUpdate": "agent_message_chunk",
                  "content": {"type": "text", "text": "hello"}}
        fixture.write_text(json.dumps({"prompts": [
            {"delay_ms": 1200, "updates": [update]},
            {"updates": [update]},
        ]}))
        pine = {"name": "Pine", "command": str(Path(fake).resolve(strict=True)),
                "cwd": directory, "env": {"FAKE_ACP_SCRIPT": str(fixture)}}
        pair = {"say": "First", "next": "Second", "expect": "hello", "then": "hello"}
        script = root / "contract.json"
        script.write_text(json.dumps({
            "settings": {"id": "acp-client", "value": {
                "agents": {"pine": pine}, "auto_detect": False,
                "login_shell_path": False, "iii_cli": False,
            }},
            "discovery": {}, "reply": {"say": "Hello", "expect": "hello"},
            "queue": pair, "steer": pair,
        }))
        env = dict(os.environ, III_URL="ws://127.0.0.1:9", III_ENGINE_WS_URL="ws://127.0.0.1:9")
        command = shlex.quote(str(Path(client).resolve(strict=True)))
        return subprocess.run([runner, "--worker", command,
                               "--id", "acp-pine", "--script", script], env=env).returncode


if __name__ == "__main__":
    raise SystemExit(main(*sys.argv[1:]))
