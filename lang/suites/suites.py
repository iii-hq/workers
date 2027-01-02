"""What there is to run: every suite of both repositories, as CI runs it, and how to say what came of it."""
import glob, json, os, re
from pathlib import Path

# Nobody uses these any more, or they only hold types for others.
LLAMA = {"judge-semif", "judge-decider", "judge-laya", "judge-clef"}
# An engine with nothing on it, for tests that want one to be there. Not at 49134: some start their own at that port.
ENGINE = "mkdir -p /tmp/engine && (cd /tmp/engine && printf 'workers:\\n  - name: iii-worker-manager\\n    config:\\n      port: 49555\\n' > c.yaml && exec $III_ENGINE_BIN -c c.yaml --no-update-check > engine.log 2>&1) & for i in $(seq 100); do (exec 3<>/dev/tcp/127.0.0.1/49555) 2>/dev/null && break; sleep .1; done; export III_ENGINE_WS_URL=ws://127.0.0.1:49555; "


def wants_engine(d):
    """Whether tests of this crate ask for an engine by III_ENGINE_WS_URL."""
    return any("III_ENGINE_WS_URL" in Path(f).read_text("utf-8", "replace") for k in ("src", "tests") for f in glob.glob(f"{d}/{k}/**/*.rs", recursive=True))


# Engine suites: CI's job "Engine Coverage", in pieces.
ENGINE_LIBS = "iii-engine iii-engine-base iii-engine-observability iii-cli iii-compose-base iii-sandbox-contract iii-fx-scan iii-fx-coverage"
SDK_RUST = "iii-sdk iii-sdk-macros iii-helpers iii-observability iii-filter"


def p(names):
    return " ".join("-p " + n for n in names.split())


def every(state, work):
    iii, workers, bins = work / "iii", work / "workers", work / "bins"
    return in_iii(iii, workers, bins, work) if state == "iii" else of_iii(iii, bins, work) + of_workers(workers, bins, work) + of_harness_e2e(work / "harness-e2e", work)


def of_iii(root, bins, work):
    out = []

    def add(name, run, cwd=root, **more):
        out.append({"name": "iii/" + name, "group": "iii", "cwd": cwd, "run": run, **more})

    engine = str(bins / "iii-debug")
    start = f"bash {root}/scripts/start-iii.sh --binary {engine} --config {root}/sdk/fixtures/config-test.yaml --port 49199 && "
    bridges = "".join(f"bash {root}/scripts/start-iii.sh --binary {engine} --config {root}/sdk/fixtures/config-{c}.yaml --port {n} --pid-file /tmp/iii-{i}.pid --log-file /tmp/iii-{i}.log && " for c, n, i in (("bridge-backend", 49198, "backend"), ("bridge", 49197, "bridge")))
    live = {"III_URL": "ws://localhost:49199", "III_HTTP_URL": "http://localhost:3199"}
    cargo = "cargo test --locked --offline --no-fail-fast "
    add("engine: unit", cargo + "-p iii --all-features --bins", build=["cargo test --locked --no-run -p iii --all-features --bins"], limit=1800)
    tests = sorted(Path(t).stem for t in glob.glob(f"{root}/engine/tests/*.rs"))
    fx = sorted((t for t in tests if t.startswith("fx_")), key=lambda t: t != "fx_generate_e2e")
    rest = [t for t in tests if not t.startswith("fx_") and t != "compose_sandbox_e2e"]
    tests_of = lambda names: " ".join("--test " + t for t in names)
    # All of them at once are some 20 GB, so each suite builds its own and takes them away.
    once = lambda names: {"build": ["cargo test --locked --no-run -p iii --all-features " + tests_of(names)], "clean": [f"rm -f target/debug/deps/{t}-*" for t in names]}
    for i in range(4):
        add(f"engine: end to end {i + 1} of 4", cargo + "-p iii --all-features " + tests_of(rest[i::4]), limit=1800, **once(rest[i::4]))
    add("engine: effects", cargo + "-p iii --all-features " + tests_of(fx[1:]), limit=1800, **once(fx[1:]))
    add("engine: effects, generate", cargo + "-p iii --all-features --test fx_generate_e2e -- --nocapture", **once(fx[:1]), limit=1800, network=True, env={"III_FX_E2E_WORKERS": str(work / "workers")})
    add("engine: compose in a sandbox", cargo + "-p iii --test compose_sandbox_e2e -- --ignored --nocapture", needs=["/dev/kvm"], limit=1800)
    add("engine: libraries", cargo + p(ENGINE_LIBS) + " --all-features", build=[f"cargo test --locked --no-run {p(ENGINE_LIBS)} --all-features"], limit=1800)
    add("compose", cargo + "-p iii-compose", build=["cargo test --locked --no-run -p iii-compose"], limit=1800)
    others = "iii-registry iii-fx-policy scaffolder-core iii-clap-docs"
    add("other crates", cargo + p(others), build=[f"cargo test --locked --no-run {p(others)}"], limit=1800)
    add("proofs", "sh proofs/check.sh", env={"LEAN": str(work / "tools/lean/bin/lean")}, silent=True, network=True, limit=1800)
    add("sdk: rust", start + cargo + p(SDK_RUST) + " --all-features", build=[f"cargo test --locked --no-run {p(SDK_RUST)} --all-features"], env=live, network=True, alone=True, needs=[engine], limit=1800)
    node = ["corepack pnpm --filter @iii-dev/observability build && corepack pnpm --filter @iii-dev/helpers build && corepack pnpm --filter iii-sdk build && corepack pnpm --filter iii-browser-sdk build"]
    add("sdk: node", start + bridges + "corepack pnpm --filter iii-sdk test:coverage", build=node, env=live, network=True, alone=True, needs=[engine])
    add("sdk: node helpers", "corepack pnpm --filter @iii-dev/helpers test")
    add("sdk: browser", "corepack pnpm --filter iii-browser-sdk test")
    add("sdk: browser, on an engine", start + "corepack pnpm --filter iii-browser-sdk test:integration", env=live, network=True, alone=True, needs=[engine])
    py = root / "sdk/packages/python/iii"
    add("sdk: python", start + "cd " + str(py) + " && uv run --offline pytest -q", build=[f"cd {py} && uv sync --extra dev"], env=live, network=True, alone=True, needs=[engine])
    add("sdk: python helpers", "uv run --offline pytest -q", cwd=root / "sdk/packages/python/helpers", build=["uv sync --extra dev"])
    go = root / "sdk/packages/go/iii"
    add("sdk: go", "go test -race -v ./...", cwd=go, build=["go vet ./..."])
    add("sdk: go, on an engine", start + f"cd {go} && go test -v -tags integration ./tests/...", env=live, network=True, alone=True, needs=[engine], build=[f"cd {go} && go vet -tags integration ./tests/..."])
    add("sdk: kova", "kova test", cwd=root / "sdk/packages/kova/iii", silent=True)
    add("sdk: blood", "blood test", cwd=root / "sdk/packages/blood/iii", build=["blood pkg fetch"], silent=True)
    add("node security patches", "node --test scripts/security-dependencies.test.mjs")
    add("website", "corepack pnpm test", cwd=root / "website")
    add("website: docs assistant", "corepack pnpm test", cwd=root / "website/docs-ai")
    add("website: redirects", "node --test infra/terraform/website/cloudfront_functions/redirects.test.js")
    add("service: subscribe", "bun test", cwd=root / "services/subscribe/workers/subscribe", build=["bun install"])
    add("release scripts", "uv run --offline --no-project --python /usr/bin/python3 --with pytest --with pyyaml python -m pytest -q", cwd=root / ".github/scripts", build=["uv run --no-project --python /usr/bin/python3 --with pytest --with pyyaml python -c ''"])
    add("fx release proof driver", "uv run --offline --no-project --python /usr/bin/python3 --with pytest --with pyyaml python -m pytest -q .github/fx-release-proof/driver", build=["uv run --no-project --python /usr/bin/python3 --with pytest --with pyyaml python -c ''"])
    add("repository scripts", "uv run --offline --no-project --python /usr/bin/python3 --with pytest --with pyyaml python -m pytest -q scripts", build=["uv run --no-project --python /usr/bin/python3 --with pytest --with pyyaml python -c ''"])
    add("installer: unit", "bats --tap engine/tests/install_sh_unit.bats engine/tests/registry_install_sh.bats .github/scripts/test_validate_rust_release_version.bats", network=True)
    add("installer: windows, under pwsh", "node --test engine/tests/registry_install_ps1.test.mjs")
    add("docs: go reference tool", "go test -v ./...", cwd=root / "docs/scripts/godoc-json", build=["go vet ./... || true"])
    lang = {"III_TOOLCHAIN": str(work / "tools/lang/toolchain"), "III_LLVM": str(work / "tools/lang/llvm"), "IIIC": str(bins / "iiic"), "III": str(bins / "iii"), "III_RELEASE": "1"}
    at = root / "lang"
    add("lang: compiler", "cargo test --release --locked --offline --no-fail-fast", cwd=at, build=["cargo test --release --locked --no-run"], env=lang, needs=[lang["III_LLVM"]], limit=1800)
    for t, a in (("refused", "examples"), ("same", "30 1"), ("editions", ""), ("with", ""), ("mesh", ""), ("busy", "")):
        add(f"lang: {t}", f"python3 tests/{t}.py {a}", cwd=at, env={k: v for k, v in lang.items() if k != "III_RELEASE"}, needs=[lang["IIIC"]], silent=True, limit=1800)
    return out


def of_workers(root, bins, work):
    out = []
    env = {"III_ENGINE_BIN": str(bins / "iii"), "III_BIN": str(bins / "iii"), "CHROME": str(work / "bin/chromium"), "MESH_TEST_CHROMIUM_BIN": str(work / "bin/chromium"), "III_PLUGIN_SOURCE": str(work / "tools/claude-plugin")}
    env |= {f"III_{w.upper().replace('-', '_')}_BIN": str(bins / w) for w in ("state", "secrets", "rbac-proxy", "queue", "session-manager", "ide", "http", "harness")}

    def add(name, run, worker, cwd=root, **more):
        more["env"] = env | more.get("env", {})
        out.append({"name": "workers/" + name, "group": "workers", "worker": worker, "cwd": cwd, "run": run, **more})

    for c in sorted(glob.glob(f"{root}/*/Cargo.toml") + glob.glob(f"{root}/crates/*/Cargo.toml")):
        d = Path(c).parent; n = str(d.relative_to(root))
        if n == "sandbox-libkrun":
            f = "--workspace --features embed-init,embed-libkrunfw"
        else:
            # iii-directory for musl has no ONNX Runtime, which comes from a host that not every network lets through.
            f = "" if n == "browser" else "--all-features" + " --target x86_64-unknown-linux-musl" * (n == "iii-directory")
        more = {"build": [f"cargo test --locked --no-run {f}"], "clean": [f"find target/debug -maxdepth 1 -type f -executable -exec cp --update=none {{}} {bins}/ \\;", "rm -rf target"], "limit": 2400, "cwd": d}
        if n == "sandbox-libkrun":
            more["build"].insert(0, "BUILD_TARGET=x86_64-unknown-linux-gnu scripts/build-init.sh")
        if n == "voice":  # its build script does not use the proxy
            more["env"] = {"SHERPA_ONNX_ARCHIVE_DIR": str(work / "tools/sherpa")}
        if n == "state":
            more["env"] = {"III_REDIS_REQUIRE": "1", "III_REDIS_URL": "redis://localhost:6379"}
        redis = "redis-server --daemonize yes --dir /tmp >/dev/null; " if n in ("state", "eval") else ""
        if n == "canvas":
            more["env"] = {"CANVAS_TEST_REQUIRE_CHROMIUM": "1"}
        if n == "sentinel":
            more["env"] = {"III_URL": "ws://127.0.0.1:49555"}
        more["engine"] = wants_engine(d) or n == "sentinel"
        add(n + ": rust", f"{redis}cargo test --locked --offline --no-fail-fast {f}", n, **more)
    for j in sorted(subjects(root, "package.json")):
        d = Path(j).parent; n = str(d.relative_to(root)); t = json.loads(Path(j).read_text())
        if "test" not in t.get("scripts", {}):
            continue
        new_git = {"env": {"PATH": f"{work}/tools/git/bin:/usr/bin:/bin:/opt/node22/bin"}} if n == "ide/ui" else {}  # `git replay` is from 2.44 on
        alone = (d / "package-lock.json").exists()
        add(n + ": node", "npm test" if alone else "corepack pnpm test", n.split("/")[0], cwd=d, build=["npm ci --no-audit --no-fund"] if alone else ["test -d node_modules || corepack pnpm install --frozen-lockfile"], **new_git)
    py = "uv run --offline --no-project --python /usr/bin/python3 --with pytest --with pytest-xdist --with pyyaml python -m pytest -q "
    got = ["uv run --no-project --python /usr/bin/python3 --with pytest --with pytest-xdist --with pyyaml python -c ''"]
    add("repository scripts", py + "-n 4 .github/scripts/tests ade/web/e2e/test_namespaced_provider_ports.py", None, build=got)
    add("kits", py + "-n 4 " + " ".join(sorted({str(Path(t).parent.relative_to(root)) for t in glob.glob(f"{root}/kits/*/tests/test_*.py")})), None, build=got)
    add("workflow files", "actionlint", None, silent=True)
    add("terminology", "scripts/check-terminology.sh --self-test && scripts/check-terminology.sh", None, silent=True)
    add("queue: proofs", "queue/proofs/check.sh", "queue", env={"LEAN": str(work / "tools/lean/bin/lean")}, silent=True, network=True, limit=1800)
    add("template: python", "uv run --offline --no-project --python /usr/bin/python3 --with pytest --with ruamel.yaml --with pyyaml python -m pytest -q tests", "template", cwd=root / "template", build=["uv run --no-project --python /usr/bin/python3 --with pytest --with ruamel.yaml --with pyyaml python -c ''"])
    add("hermes: python", "uv run --offline --with pytest --with pytest-asyncio pytest -q", "hermes", cwd=root / "hermes", build=["uv run --with pytest --with pytest-asyncio python -c ''"])
    for n in ("mesh", "whatsapp"):
        add(n + ": go", "go test -v ./...", n, cwd=root / n, build=["go vet ./... || true"], limit=1800)
    scripts(add, root, bins, work, "target/release", {})
    return out


def of_harness_e2e(root, work):
    """The tests of the harness-e2e worker itself, from iii-hq/harness-e2e. What it measures needs a model: see README.md."""
    board = "pnpm --dir dashboard --pm-on-fail=ignore install --frozen-lockfile"
    build = [board, "cargo test --locked --all-targets --no-run && mkdir -p ../bins && cp target/debug/harness-e2e ../bins/"]
    all = [("rust", "cargo test --locked --offline --no-fail-fast --all-targets", {"build": build, "limit": 2400}),
           ("dashboard", "pnpm --dir dashboard --pm-on-fail=ignore test && node --test tests/dashboard/*.test.cjs", {"build": [board]}),
           ("python", "uv run --offline --no-project --python /usr/bin/python3 --with pytest --with pyyaml python -m pytest -q tests/python", {"build": [*build, "uv run --no-project --python /usr/bin/python3 --with pytest --with pyyaml python -c ''"], "limit": 1800})]
    return [{"name": "harness-e2e/" + n, "group": "harness-e2e", "worker": "harness-e2e", "cwd": root, "run": run, "env": {"HARNESS_E2E_BIN": str(work / "bins/harness-e2e")}, **more} for n, run, more in all]


def subjects(root, name):
    for d, dirs, files in os.walk(root):
        dirs[:] = [x for x in dirs if x not in ("node_modules", "target", "dist", ".git", "fixtures", "examples", "iii")]
        if name in files:
            yield os.path.join(d, name)


def scripts(add, root, bins, work, _, more):
    """The suites that start an engine, a worker program and a harness of their own; `more` names other programs."""
    def script(w, before="", flag=" --no-build", harness=True, needs=(), **more_of):
        at = more.get(w, bins / w)
        build = [f"cd {root / w}/tests/e2e/workers/harness && npm ci --no-audit --no-fund"] if harness else []
        env = {"WORKER_BIN_TARGET": str(at), "WORKER": str(at)} | more_of.pop("env", {})
        add(f"{w}: end to end", f"{before}bash tests/e2e/run-tests.sh{flag}", w, cwd=root / w, build=build, needs=[str(at), *needs], silent=True, limit=1200, env=env, **more_of)

    script("rbac-proxy")
    script("storage")
    script("ide")
    script("browser", needs=["/proc/net/if_inet6"], env={"SCRAPLING_CHROMIUM_EXECUTABLE": str(work / "bin/chromium")})
    script("database", needs=["/var/run/docker.sock"], network=True)
    script("iii-directory", harness=False, legacy="It starts its worker from config.yaml, which the engine refuses since workers moved to worker-compose.yaml.")
    # It always builds its worker: a cargo that does nothing leaves the one that is there.
    script("code-runner", 'mkdir -p /tmp/t/release /tmp/bin && cp "$WORKER" /tmp/t/release/code-runner && ln -sf /bin/true /tmp/bin/cargo && PATH=/tmp/bin:$PATH ', "", env={"CARGO_TARGET_DIR": "/tmp/t"})
    stack = Path(more.get("stack", bins))
    add("harness: scenarios", f"make -C harness integration-run III_BIN={bins}/iii INTEGRATION_BIN_DIR={stack} INTEGRATION_JOBS=4", "harness", needs=[str(stack / "harness-integration")], silent=True, limit=2400)


def starts_its_program(d):
    """The test files of a crate that start its program, themselves or in a module that they share."""
    says = lambda f: "CARGO_BIN_EXE" in f.read_text()
    shared = {f.relative_to(d / "tests").parts[0].removesuffix(".rs") for f in (d / "tests").rglob("*.rs") if says(f)}
    # `manifest` is about `--manifest`, by which a Rust program is published. What is in iii has its interface.json for that.
    return [f.stem for f in sorted((d / "tests").glob("*.rs")) if f.stem != "manifest" and (says(f) or any(re.search(rf"^\s*(pub )?mod {m};", f.read_text(), re.M) for m in shared))]


def in_iii(iii, root, bins, work):
    out, built = [], bins / "in-iii"
    lang = {"IIIC": str(bins / "iiic"), "III": str(bins / "iii"), "III_ENGINE_BIN": str(bins / "iii"), "III_BIN": str(bins / "iii"), "III_BINS": str(bins), "WORKERS": str(root), "CHROME": str(work / "bin/chromium"), "STATE": str(bins / "state"), "STORES_PYTHON": str(work / "venv/bin/python"), "PYTHON": str(work / "venv/bin/python"), "GCS_SERVER": str(work / "tools/gcs/fake-gcs-server"), "III_STATE_BIN": str(bins / "state")}

    def add(name, run, worker, cwd=root, **more):
        more["env"] = lang | more.get("env", {})
        out.append({"name": "workers/" + name, "group": "workers", "worker": worker, "cwd": cwd, "run": run, **more})

    for m in sorted(glob.glob(f"{root}/*/iii/iii.worker.yaml")):
        d = Path(m).parent; w = d.parent.name
        add(f"{w}: own tests", "$IIIC test .", w, cwd=d, silent=True, limit=1200)
        if (d / "tests/run.sh").exists():
            add(f"{w}: own mesh tests", "sh tests/run.sh", w, cwd=d, silent=True, limit=1200)
        if (d / "tests/rust/Cargo.toml").exists():
            add(f"{w}: the original's rust suites", "cargo test --offline --no-fail-fast", w, cwd=d / "tests/rust", build=["cargo test --no-run"], clean=["rm -rf target"], limit=2400, needs=[str(d / "build")])
        b = d / "tests/beside.py"
        if b.exists() or (d / "tests/beside.json").exists():
            own = b.exists() and "scripts/beside" in b.read_text()
            add(f"{w}: compared with the original", "python3 tests/beside.py" if own else f"python3 scripts/beside/calls.py {w}", w, cwd=d if own else root, silent=True, limit=1200, needs=[str(d / "build")])
    for s in of_workers(root, bins, work):  # the tests of the Rust worker that start its program, with the one in iii in its place
        w = s["worker"]
        if not s["name"].endswith(": rust") or not (s["cwd"] / "iii/iii.worker.yaml").exists() or (s["cwd"] / "iii/tests/rust").exists() or w == "identity":
            continue
        tests = " ".join("--test " + t for t in starts_its_program(s["cwd"]))
        if tests:
            old, flags = f"$CARGO_TARGET_DIR/debug/{w}", s["build"][-1].split("--no-run")[1]
            put = f"touch -r {old} /tmp/when && cat {built / w} > {old} && touch -r /tmp/when {old} && "
            stayed = f"; code=$?; cmp {built / w} {old} || exit 98; exit $code"  # cargo may not have put its own back
            add(f"{w}: the original's tests of its program", f"{put}cargo test --locked --offline --no-fail-fast {flags} {tests}{stayed}", w, cwd=s["cwd"], build=[f"cargo test --locked --no-run {flags} {tests}"],
                clean=["rm -rf $CARGO_TARGET_DIR"], limit=1800, needs=[str(built / w)], engine=s["engine"], env=s["env"] | {"CARGO_TARGET_DIR": str(work / "in-place" / w)})
    add("identity: the original's end to end", "cp iii/tests/as_rust.sh target/debug/identity && cargo test --locked --offline --test e2e", "identity", cwd=root / "identity", build=["cargo test --locked --no-run"], clean=["rm -rf target"], limit=1800,
        env={f"III_{w.upper().replace('-', '_')}_BIN": str(bins / w) for w in ("secrets", "rbac-proxy")})
    more = {w: built / w for w in ("rbac-proxy", "storage", "ide", "browser", "iii-directory", "database", "code-runner")}
    scripts(add, root, bins, work, None, more | {"stack": built / "stack"})
    return out


def markdown(rows, state):
    """RESULTS.md: what does not pass first, with what failed, and then every suite in a line."""
    order = ["fails", "took too long", "does not build", "ran nothing", "runner broke", "not run", "legacy", "passes"]
    by = {o: [r for r in rows if r["status"] == o] for o in order}
    total = lambda k: sum(r.get(k) or 0 for r in rows)
    t = [f"# Every suite, {'the workers in iii' if state == 'iii' else 'the original workers'}", "",
         f"{len(by['passes'])} of {len(rows)} suites pass. Single tests: {total('passed')} pass, {total('failing')} fail, {total('skipped')} are skipped.", "", "| Result | Suites |", "|---|---|"]
    t += [f"| {o} | {len(by[o])} |" for o in order if by[o]] + [""]
    for o in order[:-1]:
        for r in by[o]:
            t += [f"## {r['name']}: {o}", "", f"`{r['command']}`" + (f", {r['failing']} of {r['passed'] + r['failing']} failed" if r.get("failing") else ""), ""]
            t += [r["why"], ""] if r.get("why") else []
            t += [f"- {n}" for n in r.get("failed", [])[:60]] + ([""] if r.get("failed") else [])
    t += ["## All", "", "| Suite | Result | Pass | Fail | Skipped |", "|---|---|---|---|---|"]
    t += [f"| {r['name']} | {r['status']} | {r.get('passed', '')} | {r.get('failing', '')} | {r.get('skipped', '')} |" for r in rows]
    return "\n".join(t) + "\n"
