#!/usr/bin/env python3
"""Check configuration::set old_value on an isolated engine with concurrent writers.

Run with: python3 scripts/test_speech_configuration.py /path/to/iii
This exercises the engine's file adapter. Voice's conflict handling is tested in Rust.
"""

import json
import os
import socket
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from tempfile import TemporaryDirectory

WRITERS = 6
ENTRY = "voice-integration-speech"


def record(version):
    return {"speech": {"version": version, "speed": 1.2}}


def check(binary, home):
    env = {"HOME": home, "PATH": os.environ["PATH"], "III_TELEMETRY_ENABLED": "false", "NO_COLOR": "1"}

    def run(*args):
        return subprocess.run(
            [binary, *args], env=env, cwd=home, timeout=15, text=True, capture_output=True, check=True
        ).stdout

    print(run("--version").strip())
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    url = f"ws://127.0.0.1:{port}"
    Path(home, "config.yaml").write_text(
        f"workers:\n  - name: iii-worker-manager\n    config:\n      host: 127.0.0.1\n      port: {port}\n"
    )

    def call(fn, **data):
        if engine.poll() is not None:
            raise RuntimeError("isolated engine stopped")
        return json.loads(run("call", "--no-follow", "--engine", url, fn, "--json", json.dumps(data)))

    barrier = threading.Barrier(WRITERS, timeout=10)

    def write(version):
        barrier.wait()
        result = call("configuration::set", id=ENTRY, value=record(version))
        return version, result["old_value"]["speech"]["version"]

    engine = subprocess.Popen(
        [binary, "--no-update-check", "--config", "config.yaml"], cwd=home, env=env, stdout=subprocess.DEVNULL
    )
    try:
        deadline = time.monotonic() + 10
        while True:
            if engine.poll() is not None or time.monotonic() >= deadline:
                raise RuntimeError("isolated engine did not start")
            try:
                with socket.create_connection(("127.0.0.1", port), timeout=0.3):
                    break
            except OSError:
                time.sleep(0.1)
        call(
            "configuration::ensure",
            id=ENTRY,
            name="Speech",
            description="Concurrent writes",
            schema={"type": "object"},
            initial_value=record(0),
        )
        last = 0
        with ThreadPoolExecutor(max_workers=WRITERS) as pool:
            for i in range(3):
                versions = range(i * WRITERS + 1, (i + 1) * WRITERS + 1)
                previous = dict(pool.map(write, versions))
                latest = call("configuration::get", id=ENTRY, raw=True)["value"]["speech"]["version"]
                # Walk backwards. Every write must appear exactly once and lead
                # back to the value stored before this batch started.
                cursor = latest
                for _ in versions:
                    cursor = previous.pop(cursor)
                if previous or cursor != last:
                    raise AssertionError("old_value did not describe a single write order")
                print(f"{WRITERS} writers: verified chain from {last} to {latest}")
                last = latest
    finally:
        engine.terminate()
        try:
            engine.wait(timeout=4)
        except subprocess.TimeoutExpired:
            engine.kill()
            engine.wait()


if __name__ == "__main__":
    with TemporaryDirectory() as directory:
        check(Path(sys.argv[1]).resolve(), directory)
