#!/usr/bin/env python3
"""Check concurrent writes and, with Voice and Node 22, imports, edits and events.

python3 scripts/test_speech_configuration.py /path/to/iii [path/to/voice]
"""

import hashlib
import json
import os
import socket
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory

WRITERS = 6
ENTRY = "voice-integration-speech"


def record(version):
    return {"speech": {"version": version, "speed": 1.2}}


@contextmanager
def running(*args, home, env):
    process = subprocess.Popen(args, cwd=home, env=env, stdout=subprocess.DEVNULL)
    try:
        yield process
    finally:
        process.terminate()
        try:
            process.wait(timeout=4)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


@contextmanager
def isolated_engine(binary, home):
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

    with running(binary, "--no-update-check", "--config", "config.yaml", home=home, env=env) as engine:
        deadline = time.monotonic() + 10
        while True:
            if engine.poll() is not None or time.monotonic() >= deadline:
                raise RuntimeError("isolated engine did not start")
            try:
                with socket.create_connection(("127.0.0.1", port), timeout=0.3):
                    break
            except OSError:
                time.sleep(0.1)
        yield call, url, env


def check_writers(call):
    barrier = threading.Barrier(WRITERS, timeout=10)

    def write(version):
        barrier.wait()
        result = call("configuration::set", id=ENTRY, value=record(version))
        return version, result["old_value"]["speech"]["version"]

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


def check_edits(call, url, env, entry, version):
    subprocess.run(
        ["node", Path(__file__).with_name("observe_preset.mjs").resolve(), url, str(version)],
        cwd=env["HOME"],
        env=env,
        check=True,
        timeout=25,
    )

    def verify_saved():
        live = call("voice::settings::get")
        stored = call("configuration::get", id=entry, raw=True)["value"]["speech"]
        if (
            live != stored
            or stored["version"] != version + 1
            or stored["presets"]["test"]["chain"][0]["model"] != "test-model"
        ):
            raise AssertionError("saved preset missing from live or stored speech settings")
        return live

    verify_saved()
    try:
        call("voice::presets::remove", id="test", if_version=version)
    except subprocess.CalledProcessError as exc:
        if "read them again" not in exc.stderr:
            raise
    else:
        raise AssertionError("stale preset removal succeeded")
    current = call("voice::settings::get", with_instance=True)
    instance = current.pop("worker_instance")
    if not instance or current != verify_saved():
        raise AssertionError("the instance must be separate from the stored record")
    try:
        call("voice::presets::remove", id="test", if_version=version + 1, if_instance="previous")
    except subprocess.CalledProcessError as exc:
        if "Voice restarted" not in exc.stderr:
            raise
    else:
        raise AssertionError("a different instance removed a preset at the same version")
    settings = verify_saved()
    settings["speed"] = 1.5
    saved = call("voice::settings::set", settings=settings, if_version=version + 1, if_instance=instance)
    if saved["version"] != version + 2:
        raise AssertionError("settings write did not increment version")
    removed = call("voice::presets::remove", id="test", if_version=version + 2)
    final = call("configuration::get", id=entry, raw=True)["value"]["speech"]
    if not removed["removed"] or final["version"] != version + 3 or final["speed"] != 1.5 or final.get("presets"):
        raise AssertionError("preset removal did not preserve the speed edit")
    print("Verified preset notification, stale write refusal, settings save and removal")


def check_import(call, url, env, voice, preview):
    deployment = "test-voice"

    def seed(entry, name, version, speed):
        call(
            "configuration::ensure",
            id=entry,
            name=name,
            description="Voice import test",
            schema={"type": "object"},
            initial_value={"speech": {"version": version, "speed": speed}},
        )

    seed(deployment, "Voice", 3, 1.1)
    if preview:
        seed(f"{deployment}-speech", "Voice speech settings", 7, 1.25)
    expected = (7, 1.25) if preview else (3, 1.1)
    with running(voice, "--url", url, home=env["HOME"], env={**env, "III_CONFIG_NAME": deployment}) as worker:
        deadline = time.monotonic() + 20
        while True:
            if worker.poll() is not None:
                raise RuntimeError(f"Voice stopped during startup with status {worker.returncode}")
            try:
                settings = call("voice::settings::get")
                break
            except subprocess.CalledProcessError as exc:
                if time.monotonic() >= deadline:
                    raise RuntimeError(f"Voice unavailable: {exc.stderr}") from exc
                time.sleep(0.1)
        entry = "voice-speech-" + hashlib.sha256(deployment.encode()).hexdigest()[:48]
        stored = call("configuration::get", id=entry, raw=True)["value"]["speech"]
        for source, value in [("live", settings), ("stored", stored)]:
            actual = value["version"], value["speed"]
            if actual != expected:
                raise AssertionError(f"{source} record has {actual}, expected {expected}")
        print("Verified preview upgrade" if preview else "Verified inline import")
        if preview:
            check_edits(call, url, env, entry, settings["version"])


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve()
    with TemporaryDirectory() as directory, isolated_engine(binary, directory) as (call, _, _):
        check_writers(call)
    if len(sys.argv) > 2:
        voice = Path(sys.argv[2]).resolve()
        for preview in (False, True):
            with TemporaryDirectory() as directory, isolated_engine(binary, directory) as args:
                check_import(*args, voice, preview)
