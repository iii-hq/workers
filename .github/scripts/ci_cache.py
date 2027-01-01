#!/usr/bin/env python3
"""Content-addressed CI cache on Cloudflare R2: prebuilt worker binaries, and
which workers' checks already passed.

One entry per worker, keyed by what that worker is built from and nothing
else, so a change to one worker (or one line of the shared pnpm lockfile)
leaves every other worker's entry in use:

    <repo>/v1/bin/<trust>/<profile>/<worker>/<key>.tar.gz

A key covers the git trees of:
  - the worker's folder and, transitively, its Cargo path dependencies;
  - every file its sources name outside those folders (`include_str!`,
    `#[path]`, a UI's relative imports), found by reading the string literals;
  - its frontends' workspace packages and, of pnpm-lock.yaml, only the
    importers those frontends and packages resolve through;
  - the toolchain, the build recipe and profile, and the runner image.

It reads committed trees (`git ls-tree`), never the working copy: a dirty
checkout must not publish under a clean key, so `store` refuses one. It also
refuses a binary whose dep-info (the files Cargo says it was built from) names
a tracked file its key does not cover.

A worker's checks are keyed the same way, with its tests, the files they name,
and the CI itself (ci.yml, the actions and scripts) added:

    <repo>/v1/passed/<trust>/<job>/<worker>/<key>.json

`unpassed` prints the workers without such a record from the last seven days.
Only pull requests ask: the push to main runs every changed worker.

Trust: a push to main reads and writes `main`; anything else reads `main`
and `pr` and writes `pr`. Without credentials (a fork's pull request) every
lookup is a miss and every store is a no-op: the build is slower, never red.
Release builds (_deploy-build.yml) do not read this cache.

Usage:
    ci_cache.py key    --profile ci queue state
    ci_cache.py fetch  --profile ci --bin-dir DIR queue state   (misses on stdout)
    ci_cache.py store  --profile ci --bin-dir DIR --target-dir DIR queue state
    ci_cache.py unpassed --job rust queue state                 (to run, on stdout)
    ci_cache.py passed   --job rust queue
"""
from __future__ import annotations

import argparse
import concurrent.futures
import datetime
import functools
import hashlib
import hmac
import http.client
import io
import json
import os
import pathlib
import posixpath
import re
import subprocess
import sys
import tarfile
import time
import tomllib
import urllib.error
import urllib.parse
import urllib.request
import zlib

from discover_changed_workers import CRATE_FIXTURE_PREFIXES, SHARED_TEST_SUPPORT

SCHEMA = "v1"
# A binary whose crate is not a worker's folder: (worker folder, crate folder).
CRATE_OF = {"harness-integration": ("harness", "harness/tests/integration")}
FRONTENDS = ("web", "ui", "native-ui", "cursor")
# Inputs of every build, whatever the worker: the compiler and the recipe.
COMMON = ("rust-toolchain.toml", ".cargo/config.toml",
          ".github/scripts/harness_stack.mk", ".github/scripts/harness_stack_build.sh")
# Inputs of every build that has a frontend; pnpm-lock.yaml goes in by closure.
FRONTEND_COMMON = ("package.json", "pnpm-workspace.yaml")
# What runs a worker's checks: any change to it runs them all again.
CHECKS = (".github/workflows/ci.yml", ".github/actions", ".github/scripts", ".deploy/workers.yaml")
PASS_LASTS = 7 * 24 * 3600
SOURCES = (".rs", ".ts", ".tsx", ".js", ".mjs", ".jsx", ".css", ".json", ".html")
# Never compiled into a binary: a string in a test must not widen a key.
NOT_BUILT = re.compile(r"(^|/)(tests?|e2e|__tests__|benches|examples|stories)/|\.(test|spec|stories)\.[a-z]+$")
# The leading slash: concat!(env!("CARGO_MANIFEST_DIR"), "/../other/file").
ESCAPES = re.compile(r"""["'`(]/?((?:\.\./)+[^"'`)\n?]+)""")


# A whole line: a doc link to another worker is not an input.
COMMENT = re.compile(r"^\s*//.*$", re.M)


# What a request can fail with: URLError and timeouts are OSErrors, and a
# response cut short is an HTTPException.
UNREACHABLE = (OSError, http.client.HTTPException)


def git(*args: str) -> str:
    return subprocess.run(["git", *args], check=True, capture_output=True, text=True).stdout


class Tree:
    """The committed files of HEAD, and their contents, read in one go each."""

    def __init__(self, ref: str = "HEAD") -> None:
        self.ref = ref
        self.blobs: dict[str, str] = {}
        for entry in git("ls-tree", "-r", "-z", "--full-tree", ref).split("\0"):
            if entry:
                meta, path = entry.split("\t", 1)
                self.blobs[path] = meta.split()[2]
        self._under: dict[str, list[str]] = {}
        for path in self.blobs:
            parts = path.split("/")
            for depth in range(1, len(parts)):
                self._under.setdefault("/".join(parts[:depth]), []).append(path)

    def exists(self, path: str) -> bool:
        return path in self.blobs or path in self._under

    def files(self, path: str) -> list[str]:
        return [path] if path in self.blobs else self._under.get(path, [])

    def read(self, paths: list[str]) -> dict[str, str]:
        """Contents by path, through one `git cat-file --batch`."""
        if not paths:
            return {}
        request = "".join(f"{self.blobs[path]}\n" for path in paths).encode()
        out = subprocess.run(["git", "cat-file", "--batch"], input=request, check=True, capture_output=True).stdout
        contents, at = {}, 0
        for path in paths:
            end = out.index(b"\n", at)
            size = int(out[at:end].split()[2])
            contents[path] = out[end + 1 : end + 1 + size].decode("utf-8", "replace")
            at = end + 1 + size + 1
        return contents

    @functools.cache
    def text(self, path: str) -> str:
        return self.read([path])[path]


def cargo_path_dependencies(tree: Tree, folder: str) -> set[str]:
    """Folders `folder`'s manifest reaches by path, build and dev included."""
    manifest = f"{folder}/Cargo.toml"
    if manifest not in tree.blobs:
        return set()
    found: set[str] = set()

    def walk(value: object) -> None:
        if isinstance(value, dict):
            path = value.get("path")
            if isinstance(path, str) and path.startswith(".."):
                found.add(posixpath.normpath(posixpath.join(folder, path)))
            for child in value.values():
                walk(child)
        elif isinstance(value, list):
            for child in value:
                walk(child)

    walk(tomllib.loads(tree.text(manifest)))
    return {path for path in found if tree.exists(path)}


def built_files(tree: Tree, folder: str) -> list[str]:
    """`folder`'s files that a build of it can read. A crate's tests/, benches/
    and examples/ are left out, but for their manifests (Cargo loads every
    workspace member's) and the files its own sources name in there."""
    files = tree.files(folder)
    if f"{folder}/Cargo.toml" not in tree.blobs:
        return files
    kept, left_out = [], []
    for path in files:
        aside = path[len(folder) + 1 :].split("/", 1)[0] in ("tests", "benches", "examples")
        (left_out if aside and posixpath.basename(path) != "Cargo.toml" else kept).append(path)
    if left_out:
        named = set()
        for path, text in tree.read([path for path in kept if path.endswith(".rs")]).items():
            for match in re.findall(r"""["'(]((?:\.\./)*(?:tests|benches|examples)/[^"')\n]+)""", text):
                named |= {posixpath.normpath(posixpath.join(base, match)) for base in (posixpath.dirname(path), folder)}
        kept += [path for path in left_out if any(path == name or path.startswith(f"{name}/") for name in named)]
    return kept


def outside_references(tree: Tree, folder: str, tests: bool = False) -> set[str]:
    """What `folder`'s sources name by a relative path that leaves it.

    A path in Rust is relative to its file (`include_str!`, `#[path]`) or to
    the crate (a build script); both readings are tried, and one that exists
    counts. Too much only costs a rebuild; the repository's root itself is
    left out (a script that finds it is not reading all of it).
    """
    sources = [path for path in tree.files(folder)
               if path.endswith(SOURCES) and (tests or not NOT_BUILT.search(path[len(folder) :]))]
    found: set[str] = set()
    for path, text in tree.read(sources).items():
        for match in ESCAPES.findall(COMMENT.sub("", text)):
            literal = match.split("*", 1)[0].rstrip("/")
            for base in {posixpath.dirname(path), folder}:
                target = posixpath.normpath(posixpath.join(base, literal))
                if target.startswith("..") or target == "." or target == folder or target.startswith(f"{folder}/"):
                    continue
                for candidate in (target, f"{target}.ts", f"{target}.tsx", f"{target}.js", f"{target}/index.ts"):
                    if tree.exists(candidate):
                        found.add(candidate)
                        break
    return found


def workspace_packages(tree: Tree) -> dict[str, str]:
    """The folder of each package of the root pnpm workspace, by npm name."""
    names = {}
    for path in tree.blobs:
        if path.endswith("/package.json") and path.count("/") <= 2:
            try:
                name = json.loads(tree.text(path)).get("name")
            except ValueError:
                continue
            if name:
                names[name] = posixpath.dirname(path)
    return names


def frontend_projects(tree: Tree, folders: set[str], names: dict[str, str]) -> set[str]:
    """The pnpm projects under `folders`, and the workspace packages they use."""
    queue = [f"{folder}/{sub}" for folder in folders for sub in FRONTENDS]
    queue += [folder for folder in folders if folder.startswith("packages/")]
    seen: set[str] = set()
    while queue:
        project = queue.pop()
        if project in seen or f"{project}/package.json" not in tree.blobs:
            continue
        seen.add(project)
        manifest = json.loads(tree.text(f"{project}/package.json"))
        for section in ("dependencies", "devDependencies", "optionalDependencies", "peerDependencies"):
            queue += [names[name] for name in manifest.get(section) or {} if name in names]
    return seen


def split_lock(text: str) -> dict[str, dict[str, str]]:
    """pnpm-lock.yaml as {section: {entry: its text}}, without a YAML parser.

    pnpm writes it: sections at column 0, entries at two spaces, the rest
    deeper. Text is what the key hashes, so parsing further buys nothing.
    """
    sections: dict[str, dict[str, str]] = {}
    section = entry = ""
    for line in text.splitlines():
        if line and not line.startswith(" "):
            section, _, value = line.partition(":")
            sections[section] = {"": value.strip()}
            entry = ""
        elif line.startswith("  ") and line[2:3] not in ("", " "):
            entry = line.strip()
            # `  'name@1.0.0': {}` holds its value on the key's line.
            entry = entry.removesuffix(" {}").removesuffix(":").strip("'\"")
            sections[section][entry] = line + "\n"
        elif section:
            sections[section][entry] = sections[section].get(entry, "") + line + "\n"
    return sections


DEPENDENCY = re.compile(r"^ {6}'?((?:@[^/\s']+/)?[^\s':]+)'?: (\S.*)$")
IMPORTED = re.compile(r"^ {6}'?((?:@[^/\s']+/)?[^\s':]+)'?:\n(?: {8}specifier: .*\n) {8}version: (\S.*)$", re.M)


def lock_closure(lock: dict[str, dict[str, str]], projects: set[str]) -> str:
    """The part of the lockfile the projects install: their importers and
    every package reachable from them, plus the sections about the whole."""
    importers, snapshots, packages = (lock.get(name, {}) for name in ("importers", "snapshots", "packages"))
    out = [f"{name}\n{''.join(entries.values())}" for name, entries in sorted(lock.items())
           if name not in ("importers", "snapshots", "packages")]
    queue: list[str] = []
    for project in sorted(projects):
        text = importers.get(project, "")
        out.append(text)
        queue += [_snapshot(name, version) for name, version in IMPORTED.findall(text)]
    seen: set[str] = set()
    while queue:
        entry = queue.pop()
        if entry in seen or entry not in snapshots:
            continue
        seen.add(entry)
        for line in snapshots[entry].splitlines():
            match = DEPENDENCY.match(line)
            if match:
                queue.append(_snapshot(*match.groups()))
    for entry in sorted(seen):
        # `packages` is keyed without the peer suffix: name@1.0.0(react@19).
        out += [snapshots[entry], packages.get(entry.split("(", 1)[0], "")]
    return "".join(out)


def _snapshot(name: str, version: str) -> str:
    version = version.strip("'\"")
    # An alias (`npm:`) already names its package: `real-name@1.0.0`.
    aliased = re.match(r"^(?:@[^/]+/)?[^@/(]+@\d", version)
    return version if aliased else f"{name}@{version}"


class Keys:
    """Content keys of the workers of one checkout: of their binaries, or with
    `checks` of everything their lint, tests and boot smoke read."""

    def __init__(self, tree: Tree, profile: str, environment: dict[str, str], checks: bool = False) -> None:
        self.tree = tree
        self.checks = checks
        self.names = workspace_packages(tree)
        self.lock = split_lock(tree.text("pnpm-lock.yaml")) if "pnpm-lock.yaml" in tree.blobs else {}
        self.context = {"schema": SCHEMA, "profile": profile, **environment}

    def inputs(self, worker: str) -> tuple[set[str], set[str]]:
        """(paths, pnpm projects) `worker` is built from."""
        folder, crate = CRATE_OF.get(worker, (worker, worker))
        paths: set[str] = set()
        projects: set[str] = set()
        queue = {folder}
        if crate != folder:
            queue |= cargo_path_dependencies(self.tree, crate) | outside_references(self.tree, crate) | {crate}
        while queue:
            path = queue.pop()
            if path in paths:
                continue
            paths.add(path)
            queue |= cargo_path_dependencies(self.tree, path)
            # Only a crate or a package is followed: a single file another
            # worker lends (an icon) does not bring that worker along.
            if path.startswith(("crates/", "packages/")) or f"{path}/Cargo.toml" in self.tree.blobs:
                queue |= outside_references(self.tree, path)
            projects |= frontend_projects(self.tree, {path}, self.names)
            queue |= {project for project in projects if project not in paths}
            if self.checks and path == worker:
                queue |= outside_references(self.tree, path, tests=True) | self.lent_to_tests(worker)
        return paths, projects

    def lent_to_tests(self, worker: str) -> set[str]:
        """What discover_changed_workers.py knows a worker's tests read."""
        lent = {path.rstrip("/") for path, workers in SHARED_TEST_SUPPORT.items() if worker in workers}
        crates = {path.split("/")[1] for path in cargo_path_dependencies(self.tree, worker) if path.startswith("crates/")}
        lent |= {path.rstrip("/") for crate in crates for path in CRATE_FIXTURE_PREFIXES.get(crate, ())}
        return {path for path in lent if self.tree.exists(path)}

    def files(self, worker: str) -> tuple[dict[str, list[str]], set[str]]:
        """(files by input path, pnpm projects) `worker` is built from."""
        paths, projects = self.inputs(worker)
        common = COMMON + (FRONTEND_COMMON if projects else ()) + (CHECKS if self.checks else ())
        paths |= {path for path in common if self.tree.exists(path)}

        def files(path: str) -> list[str]:
            whole = self.checks and path == worker
            return self.tree.files(path) if whole else built_files(self.tree, path)

        return {path: sorted(files(path)) for path in sorted(paths)}, projects

    def describe(self, worker: str) -> dict[str, str]:
        files, projects = self.files(worker)
        described = {}
        for path, names in files.items():
            digest = hashlib.sha256()
            for name in names:
                digest.update(f"{name}\0{self.tree.blobs[name]}\n".encode())
            described[path] = digest.hexdigest()[:16]
        if projects:
            described["pnpm-lock.yaml"] = hashlib.sha256(lock_closure(self.lock, projects).encode()).hexdigest()[:16]
        return described

    def uncovered(self, worker: str, dep_info: str) -> list[str]:
        """Tracked files Cargo built `worker` from that its key leaves out."""
        files, projects = self.files(worker)
        covered = {name for names in files.values() for name in names}
        covered |= {"pnpm-lock.yaml"} if projects else set()
        root = f"{pathlib.Path.cwd().resolve()}/"
        # `target: file file ...`, a space inside a name escaped by a backslash.
        named = re.split(r"(?<!\\)\s+", dep_info.replace("\\\n", " "))
        used = {posixpath.normpath(name.replace("\\ ", " ").rstrip(":")) for name in named if name.startswith(root)}
        used = {name.removeprefix(root) for name in used if name.startswith(root)}
        return sorted({name for path in used for name in self.tree.files(path)} - covered)

    def key(self, worker: str) -> str:
        body = json.dumps({**self.context, "inputs": self.describe(worker)}, sort_keys=True)
        return hashlib.sha256(body.encode()).hexdigest()[:40]


class Bucket:
    """The three S3 calls this needs, signed with SigV4 (standard library
    only: the script runs before any dependency is installed)."""

    def __init__(self, endpoint: str, bucket: str, access_key: str, secret_key: str) -> None:
        parsed = urllib.parse.urlsplit(endpoint if "://" in endpoint else f"https://{endpoint}")
        self.host, self.scheme, self.bucket = parsed.netloc, parsed.scheme, bucket
        self.access_key, self.secret_key = access_key, secret_key

    @classmethod
    def from_environment(cls) -> Bucket | None:
        values = [os.environ.get(name, "").strip() for name in
                  ("CI_CACHE_ENDPOINT", "CI_CACHE_BUCKET", "CI_CACHE_ACCESS_KEY_ID", "CI_CACHE_SECRET_ACCESS_KEY")]
        return cls(*values) if all(values) else None

    def headers(self, method: str, path: str, payload: str, now: datetime.datetime) -> dict[str, str]:
        stamp, day = now.strftime("%Y%m%dT%H%M%SZ"), now.strftime("%Y%m%d")
        scope = f"{day}/auto/s3/aws4_request"
        signed = {"host": self.host, "x-amz-content-sha256": payload, "x-amz-date": stamp}
        names = ";".join(sorted(signed))
        canonical = "\n".join([method, path, "", *(f"{name}:{signed[name]}" for name in sorted(signed)), "", names, payload])
        to_sign = "\n".join(["AWS4-HMAC-SHA256", stamp, scope, hashlib.sha256(canonical.encode()).hexdigest()])
        key = f"AWS4{self.secret_key}".encode()
        for part in (day, "auto", "s3", "aws4_request"):
            key = hmac.new(key, part.encode(), hashlib.sha256).digest()
        signature = hmac.new(key, to_sign.encode(), hashlib.sha256).hexdigest()
        authorization = f"AWS4-HMAC-SHA256 Credential={self.access_key}/{scope}, SignedHeaders={names}, Signature={signature}"
        return {"x-amz-content-sha256": payload, "x-amz-date": stamp, "Authorization": authorization}

    def request(self, method: str, name: str, body: bytes | None = None, attempts: int = 3) -> bytes | None:
        """The body, or None when the object does not exist."""
        path = urllib.parse.quote(f"/{self.bucket}/{name}")
        payload = hashlib.sha256(body or b"").hexdigest()
        for attempt in range(1, attempts + 1):
            now = datetime.datetime.now(datetime.timezone.utc)
            request = urllib.request.Request(f"{self.scheme}://{self.host}{path}", data=body, method=method,
                                             headers=self.headers(method, path, payload, now))
            try:
                with urllib.request.urlopen(request, timeout=60) as response:
                    return response.read()
            except urllib.error.HTTPError as error:
                if error.code == 404:
                    return None
                if error.code < 500 and error.code != 429 or attempt == attempts:
                    raise
            except UNREACHABLE:
                if attempt == attempts:
                    raise
            time.sleep(attempt)
        return None


def pack(bin_dir: pathlib.Path, worker: str, key: str, inputs: dict[str, str]) -> bytes:
    binary = (bin_dir / worker).read_bytes()
    manifest = {"schema": SCHEMA, "worker": worker, "key": key, "inputs": inputs,
                "sha256": hashlib.sha256(binary).hexdigest(), "run": os.environ.get("GITHUB_RUN_ID", "")}
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz", compresslevel=3) as archive:
        for name, data, mode in (("manifest.json", json.dumps(manifest, indent=2).encode(), 0o644), (worker, binary, 0o755)):
            info = tarfile.TarInfo(name)
            info.size, info.mode = len(data), mode
            archive.addfile(info, io.BytesIO(data))
    return out.getvalue()


def unpack(data: bytes, worker: str, key: str, bin_dir: pathlib.Path) -> bool:
    """Write the binary; False when the entry is not what the key names."""
    try:
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
            manifest = json.load(archive.extractfile("manifest.json"))  # type: ignore[arg-type]
            binary = archive.extractfile(worker).read()  # type: ignore[union-attr]
    except (tarfile.TarError, zlib.error, EOFError, KeyError, ValueError, OSError, AttributeError):
        return False
    if not isinstance(manifest, dict) or (manifest.get("worker"), manifest.get("key")) != (worker, key):
        return False
    if manifest.get("sha256") != hashlib.sha256(binary).hexdigest():
        return False
    bin_dir.mkdir(parents=True, exist_ok=True)
    target = bin_dir / worker
    target.write_bytes(binary)
    target.chmod(0o755)
    return True


def trusted() -> bool:
    # A push, and nothing else: a run dispatched from main can check out any ref.
    return os.environ.get("GITHUB_REF") == "refs/heads/main" and os.environ.get("GITHUB_EVENT_NAME") == "push"


def readable_scopes() -> list[str]:
    return ["main"] if trusted() else ["main", "pr"]


def writable_scope() -> str:
    return "main" if trusted() else "pr"


def object_name(kind: str, scope: str, group: str, worker: str, key: str) -> str:
    """`group` is the build profile of a binary, the job of a pass."""
    repository = os.environ.get("GITHUB_REPOSITORY", "iii-hq/workers").rsplit("/", 1)[-1]
    extension = {"bin": "tar.gz", "passed": "json"}[kind]
    return f"{repository}/{SCHEMA}/{kind}/{scope}/{group}/{worker}/{key}.{extension}"


def warn(text: str) -> None:
    print(f"::warning::{text}", file=sys.stderr)


def command_fetch(args: argparse.Namespace, keys: Keys) -> int:
    bucket = Bucket.from_environment()
    if bucket is None:
        print("no cache credentials: building everything", file=sys.stderr)
        print("\n".join(args.workers))
        return 0

    def fetch(worker: str) -> tuple[str, str | None]:
        key = keys.key(worker)
        for scope in readable_scopes():
            try:
                data = bucket.request("GET", object_name("bin", scope, args.profile, worker, key))
            except UNREACHABLE as error:
                warn(f"cache lookup of {worker} failed ({error}); building it")
                return worker, None
            if data is not None and unpack(data, worker, key, args.bin_dir):
                return worker, scope
        return worker, None

    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
        results = list(pool.map(fetch, args.workers))
    for worker, scope in results:
        print(f"{worker:24} {'prebuilt (' + scope + ')' if scope else 'to build'}", file=sys.stderr)
    print("\n".join(worker for worker, scope in results if scope is None))
    return 0


def command_store(args: argparse.Namespace, keys: Keys) -> int:
    bucket = Bucket.from_environment()
    if bucket is None or not args.workers:
        return 0
    if git("status", "--porcelain", "--untracked-files=no").strip():
        warn("tracked files changed during the build; not publishing its binaries")
        return 0

    def store(worker: str) -> None:
        if not (args.bin_dir / worker).is_file():
            return warn(f"{worker} was not built; nothing to publish")
        key = keys.key(worker)
        reports = sorted(args.target_dir.glob(f"**/release/{worker}.d"), key=lambda path: path.stat().st_mtime)
        if not reports:
            return warn(f"{worker} has no dep-info under {args.target_dir}; not publishing it")
        left_out = keys.uncovered(worker, reports[-1].read_text())
        if left_out:
            return warn(f"{worker} is built from files its cache key does not cover "
                        f"({', '.join(left_out[:5])}); not publishing it. Fix ci_cache.py")
        try:
            data = pack(args.bin_dir, worker, key, keys.describe(worker))
            bucket.request("PUT", object_name("bin", writable_scope(), args.profile, worker, key), data)
            print(f"{worker:24} stored ({writable_scope()}, {len(data) >> 20} MB)", file=sys.stderr)
        except UNREACHABLE as error:
            warn(f"could not store {worker}: {error}")

    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
        list(pool.map(store, args.workers))
    return 0


def command_unpassed(args: argparse.Namespace, keys: Keys) -> int:
    bucket = Bucket.from_environment()

    def record(worker: str) -> dict | None:
        if bucket is None:
            return None
        key = keys.key(worker)
        for scope in readable_scopes():
            try:
                data = bucket.request("GET", object_name("passed", scope, args.job, worker, key))
                found = json.loads(data) if data else {}
            except (*UNREACHABLE, ValueError) as error:
                warn(f"could not look up {worker}'s last pass ({error}); running it")
                return None
            if not isinstance(found, dict) or not isinstance(found.get("at"), int):
                continue
            if found.get("key") == key and 0 <= time.time() - found["at"] < PASS_LASTS:
                return found
        return None

    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
        records = dict(zip(args.workers, pool.map(record, args.workers)))
    for worker, found in records.items():
        if not found:
            print(worker)
    passed = {worker: found for worker, found in records.items() if found}
    if passed and os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
            summary.write(f"### {args.job}: {len(passed)} of {len(records)} already passed with this content\n\n")
            summary.write("| Worker | Passed in |\n| --- | --- |\n")
            summary.writelines(f"| {worker} | {found.get('run', '')} |\n" for worker, found in sorted(passed.items()))
    return 0


def command_passed(args: argparse.Namespace, keys: Keys) -> int:
    bucket = Bucket.from_environment()
    if bucket is None:
        return 0
    server, repository, run = (os.environ.get(name, "") for name in ("GITHUB_SERVER_URL", "GITHUB_REPOSITORY", "GITHUB_RUN_ID"))
    for worker in args.workers:
        key = keys.key(worker)
        body = json.dumps({"key": key, "at": int(time.time()), "run": f"{server}/{repository}/actions/runs/{run}"})
        try:
            bucket.request("PUT", object_name("passed", writable_scope(), args.job, worker, key), body.encode())
        except UNREACHABLE as error:
            warn(f"could not record that {worker} passed: {error}")
    return 0


def command_key(args: argparse.Namespace, keys: Keys) -> int:
    for worker in args.workers:
        print(json.dumps({"worker": worker, "key": keys.key(worker), "inputs": keys.describe(worker)}))
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    for name, function in (("key", command_key), ("fetch", command_fetch), ("store", command_store),
                           ("unpassed", command_unpassed), ("passed", command_passed)):
        command = commands.add_parser(name)
        checks = function in (command_unpassed, command_passed)
        command.add_argument("--job" if checks else "--profile", required=True)
        command.add_argument("workers", nargs="*")
        if function in (command_fetch, command_store):
            command.add_argument("--bin-dir", type=pathlib.Path, required=True)
        if function is command_store:
            command.add_argument("--target-dir", type=pathlib.Path, required=True)
        command.set_defaults(function=function, checks=checks)
    args = parser.parse_args(argv)
    # The image decides the glibc and the C toolchain a binary is linked with.
    environment = {name: os.environ.get(name, "") for name in ("ImageOS", "RUNNER_ARCH", "RUSTFLAGS")}
    return args.function(args, Keys(Tree(), args.job if args.checks else args.profile, environment, args.checks))


if __name__ == "__main__":
    sys.exit(main())
