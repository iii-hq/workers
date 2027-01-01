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


DEPLOYMENT = "test-voice"


def speech_id(deployment):
    return "voice-speech-" + hashlib.sha256(deployment.encode()).hexdigest()[:48]


SPEECH = speech_id(DEPLOYMENT)
PREVIEW = DEPLOYMENT + "-speech"
NAME = "Voice speech settings"


def seed(call, entry, name, version, speed):
    call(
        "configuration::ensure",
        id=entry,
        name=name,
        description="Voice import test",
        schema={"type": "object"},
        initial_value={"speech": {"version": version, "speed": speed}},
    )


def check_cold_entry(call, entry):
    metadata = call("configuration::schema", id=entry)
    if metadata["name"] != NAME or metadata.get("schema") is not None:
        raise AssertionError("restart should keep the entry name but drop the schema")


def expect_refusal(voice, url, env, detail, *args):
    result = subprocess.run(
        [voice, "--url", url, *args],
        cwd=env["HOME"],
        env={**env, "III_CONFIG_NAME": DEPLOYMENT},
        timeout=20,
        text=True,
        capture_output=True,
    )
    if "private_seed_value" in result.stdout + result.stderr:
        raise AssertionError("startup printed an expanded seed value")
    if result.returncode == 0 or detail not in result.stderr:
        raise AssertionError(f"expected a startup refusal naming {detail}: {result.stderr}")


def check_repair(binary, home, voice):
    with isolated_engine(binary, home) as (call, url, env):
        expect_refusal(voice, url, env, "missing.yaml", "--config", "missing.yaml")
        Path(home, "bad.yaml").write_text("max_sessions: ${BAD_SESSION_COUNT}\n")
        bad = {**env, "BAD_SESSION_COUNT": "private_seed_value"}
        expect_refusal(voice, url, bad, "line 1, column", "--config", "bad.yaml")
        seed(call, DEPLOYMENT, "Voice", 3, 1.1)
        seed(call, SPEECH, NAME, 8, 99)
    with isolated_engine(binary, home) as (call, url, env):
        check_cold_entry(call, SPEECH)
        expect_refusal(voice, url, env, SPEECH)
        previous = call("configuration::set", id=SPEECH, value=record(9))["old_value"]
        if previous != {"speech": {"version": 8, "speed": 99}}:
            raise AssertionError("schema repair overwrote the broken value")
        check_startup(call, url, env, voice, (9, 1.2), "--config", "missing.yaml")
        print("Verified schema repair and restart without the original seed file")


def check_startup(call, url, env, voice, expected, *args, edit=False, deployment=DEPLOYMENT):
    worker_env = {**env, "III_CONFIG_NAME": deployment}
    with running(voice, "--url", url, *args, home=env["HOME"], env=worker_env) as worker:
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
        stored = call("configuration::get", id=speech_id(deployment), raw=True)["value"]["speech"]
        for source, value in [("live", settings), ("stored", stored)]:
            actual = value["version"], value["speed"]
            if actual != expected:
                raise AssertionError(f"{source} record has {actual}, expected {expected}")
        if edit:
            check_edits(call, url, env, speech_id(deployment), settings["version"])


def check_import(binary, home, voice, preview):
    with isolated_engine(binary, home) as (call, url, env):
        seed(call, DEPLOYMENT, "Voice", 3, 1.1)
        if preview:
            seed(call, PREVIEW, NAME, 7, 1.25)
            broken = {"speed": 1.5}
            original = call("configuration::set", id=PREVIEW, value=broken)["old_value"]
            expect_refusal(voice, url, env, "damaged speech wrapper")
            if call("configuration::set", id=PREVIEW, value=original)["old_value"] != broken:
                raise AssertionError("Voice changed the damaged preview")
    with isolated_engine(binary, home) as (call, url, env):
        if preview:
            check_cold_entry(call, PREVIEW)
        check_startup(call, url, env, voice, (7, 1.25) if preview else (3, 1.1), edit=preview)
        print("Verified preview upgrade" if preview else "Verified inline import")


def check_compose_overlay(binary, home, voice):
    # Compose injects execution values before either worker registers its name.
    with isolated_engine(binary, home) as (call, url, env):
        sibling = PREVIEW + "-speech"
        call("configuration::set", id=PREVIEW, value={"max_sessions": 7}, flush=False)
        call("configuration::set", id=sibling, value=record(8), flush=False)
        check_startup(call, url, env, voice, (0, 1.0), deployment=PREVIEW)
        if call("configuration::get", id=PREVIEW, raw=True)["value"]["max_sessions"] != 7:
            raise AssertionError("Voice lost the injected deployment setting")
        if call("configuration::get", id=sibling, raw=True)["value"] != record(8):
            raise AssertionError("Voice changed the neighboring deployment")
        print("Verified first startup with two unregistered Compose values")


if __name__ == "__main__":
    binary = Path(sys.argv[1]).resolve()
    with TemporaryDirectory() as directory, isolated_engine(binary, directory) as (call, _, _):
        check_writers(call)
    if len(sys.argv) > 2:
        voice = Path(sys.argv[2]).resolve()
        with TemporaryDirectory() as directory:
            check_compose_overlay(binary, directory, voice)
        for preview in (False, True):
            with TemporaryDirectory() as directory:
                check_import(binary, directory, voice, preview)
        with TemporaryDirectory() as directory:
            check_repair(binary, directory, voice)
