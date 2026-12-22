"""Content keys and storage of the CI binary cache (ci_cache.py)."""
from __future__ import annotations

import http.client
import io
import json
import pathlib
import subprocess
import tarfile

import pytest

import ci_cache

LOCK = """\
lockfileVersion: '9.0'

settings:
  autoInstallPeers: true

importers:

  alpha/ui:
    dependencies:
      '@iii-dev/shared':
        specifier: workspace:*
        version: link:../../packages/shared
      react:
        specifier: ^19.0.0
        version: 19.0.0

  beta/ui:
    dependencies:
      left-pad:
        specifier: ^1.0.0
        version: 1.0.0

  packages/shared:
    dependencies:
      '@scope/dep':
        specifier: ^2.0.0
        version: 2.0.0(react@19.0.0)

packages:

  '@scope/dep@2.0.0':
    resolution: {integrity: sha512-DEP}

  left-pad@1.0.0:
    resolution: {integrity: sha512-LEFT}

  react@19.0.0:
    resolution: {integrity: sha512-REACT}

  tiny@3.0.0:
    resolution: {integrity: sha512-TINY}

snapshots:

  '@scope/dep@2.0.0(react@19.0.0)':
    dependencies:
      react: 19.0.0
      tiny: 3.0.0

  left-pad@1.0.0: {}

  react@19.0.0: {}

  tiny@3.0.0: {}
"""


@pytest.fixture
def repository(tmp_path: pathlib.Path, monkeypatch: pytest.MonkeyPatch) -> pathlib.Path:
    files = {
        "rust-toolchain.toml": '[toolchain]\nchannel = "1.97.1"\n',
        ".cargo/config.toml": "",
        "package.json": "{}",
        "pnpm-workspace.yaml": "packages: []\n",
        "pnpm-lock.yaml": LOCK,
        "README.md": "docs\n",
        "alpha/Cargo.toml": '[package]\nname = "alpha"\n[dependencies]\nlib = { path = "../crates/lib" }\n',
        "alpha/src/main.rs": '//! Like [`harness`](../../harness).\n#[path = "../../beta/src/borrowed.rs"]\nmod borrowed;\nfn main() {}\n'
                             'const S: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../gamma/schema.json"));\n',
        "gamma/schema.json": "{}",
        "alpha/tests/e2e.rs": 'const X: &str = include_str!("../../gamma/fixture.txt");\n',
        "alpha/ui/package.json": '{"name": "@iii-workers/alpha-ui", "dependencies": {"@iii-dev/shared": "workspace:*"}}',
        "alpha/ui/src/index.ts": 'import icon from "../../../gamma/icon.svg?raw"\n',
        "beta/Cargo.toml": '[package]\nname = "beta"\n',
        "beta/src/main.rs": "fn main() {}\n",
        "beta/src/borrowed.rs": "pub fn f() {}\n",
        "beta/ui/package.json": '{"name": "@iii-workers/beta-ui"}',
        "gamma/icon.svg": "<svg/>",
        "gamma/fixture.txt": "fixture",
        "crates/lib/Cargo.toml": '[package]\nname = "lib"\n[dependencies]\nleaf = { path = "../leaf" }\n',
        "crates/lib/src/lib.rs": "",
        "crates/leaf/Cargo.toml": '[package]\nname = "leaf"\n',
        "crates/leaf/src/lib.rs": "",
        "packages/shared/package.json": '{"name": "@iii-dev/shared"}',
        "packages/shared/src/index.ts": "export {}\n",
        "harness/Cargo.toml": '[package]\nname = "harness"\n[workspace]\nmembers = ["tests/integration"]\n',
        "harness/src/main.rs": "fn main() {}\n",
        "harness/tests/integration/Cargo.toml": '[package]\nname = "harness-integration"\n[dependencies]\nharness = { path = "../.." }\n',
        "harness/tests/integration/src/main.rs": "fn main() {}\n",
    }
    for name, text in files.items():
        path = tmp_path / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    monkeypatch.chdir(tmp_path)
    for command in (["init", "-q"], ["config", "user.email", "ci@example.com"], ["config", "user.name", "ci"]):
        subprocess.run(["git", *command], check=True)
    commit()
    return tmp_path


def commit() -> None:
    subprocess.run(["git", "add", "-A"], check=True)
    subprocess.run(["git", "commit", "-qm", "change"], check=True)


def key(worker: str, profile: str = "ci", **environment: str) -> str:
    return ci_cache.Keys(ci_cache.Tree(), profile, environment).key(worker)


def change(repository: pathlib.Path, name: str, old: str = "", new: str = "\n// changed\n") -> None:
    path = repository / name
    text = path.read_text()
    assert old in text
    path.write_text(text.replace(old, new, 1) if old else text + new)
    commit()


@pytest.mark.parametrize("name", [
    "alpha/src/main.rs",               # its own source
    "crates/lib/src/lib.rs",           # a path dependency
    "crates/leaf/src/lib.rs",          # a path dependency's own
    "beta/src/borrowed.rs",            # a file it compiles from another worker
    "gamma/schema.json",               # a file it embeds by its manifest's folder
    "gamma/icon.svg",                  # a file its UI bundles from another worker
    "packages/shared/src/index.ts",    # a workspace package of its UI
    "rust-toolchain.toml",
    "pnpm-workspace.yaml",
])
def test_a_key_changes_with_everything_the_worker_is_built_from(repository, name):
    before = key("alpha")
    change(repository, name)
    assert key("alpha") != before


@pytest.mark.parametrize("name", [
    "README.md",
    "beta/src/main.rs",
    "gamma/fixture.txt",               # only a test reads it
    "alpha/tests/e2e.rs",              # its own test
    "harness/src/main.rs",
])
def test_a_key_survives_changes_the_binary_does_not_contain(repository, name):
    before = key("alpha")
    change(repository, name)
    assert key("alpha") == before


def test_one_changed_line_of_the_lockfile_only_moves_the_workers_that_install_it(repository):
    alpha, beta = key("alpha"), key("beta")
    change(repository, "pnpm-lock.yaml", "sha512-LEFT", "sha512-OTHER")
    assert key("alpha") == alpha
    assert key("beta") != beta


@pytest.mark.parametrize("package", ["REACT", "DEP", "TINY"])
def test_a_lockfile_change_reaches_through_workspace_packages_and_transitives(repository, package):
    alpha, beta = key("alpha"), key("beta")
    change(repository, "pnpm-lock.yaml", f"sha512-{package}", "sha512-OTHER")
    assert key("alpha") != alpha
    assert key("beta") == beta


def test_profile_and_environment_are_part_of_the_key(repository):
    keys = {key("alpha"), key("alpha", "release"), key("alpha", ImageOS="ubuntu24"), key("alpha", RUSTFLAGS="-Cx")}
    assert len(keys) == 4


def test_the_integration_runner_is_keyed_apart_from_the_harness(repository):
    harness, runner = key("harness"), key("harness-integration")
    change(repository, "harness/tests/integration/src/main.rs")
    assert key("harness") == harness
    assert key("harness-integration") != runner
    runner = key("harness-integration")
    change(repository, "harness/src/main.rs")
    assert key("harness") != harness
    assert key("harness-integration") != runner


def test_every_stack_binary_of_this_repository_is_keyed_by_its_own_sources(monkeypatch):
    root = pathlib.Path(__file__).parents[3]
    monkeypatch.chdir(root)
    keys = ci_cache.Keys(ci_cache.Tree(), "ci", {})
    listed = subprocess.run([".github/scripts/harness_stack_bundle.sh", "list"], check=True, capture_output=True, text=True)
    for worker in listed.stdout.split():
        inputs = keys.describe(worker)
        assert ci_cache.CRATE_OF.get(worker, (worker,))[0] in inputs
        assert "rust-toolchain.toml" in inputs
        assert "pnpm-lock.yaml" in inputs or not (root / worker / "ui").exists()
    # What build.rs lists by hand is found without being listed here.
    ade = keys.describe("ade")
    assert {"cursor/src/provider-icon.ts", "provider-xai/assets/icon.svg", "packages/traces-ui"} <= set(ade)


class FakeBucket:
    def __init__(self) -> None:
        self.objects: dict[str, bytes] = {}

    def request(self, method: str, name: str, body: bytes | None = None) -> bytes | None:
        if method == "PUT":
            self.objects[name] = body or b""
            return b""
        return self.objects.get(name)


@pytest.fixture
def bucket(monkeypatch: pytest.MonkeyPatch) -> FakeBucket:
    fake = FakeBucket()
    monkeypatch.setattr(ci_cache.Bucket, "from_environment", classmethod(lambda cls: fake))
    monkeypatch.setenv("GITHUB_REPOSITORY", "iii-hq/workers")
    return fake


def as_pull_request(monkeypatch):
    monkeypatch.setenv("GITHUB_EVENT_NAME", "pull_request")
    monkeypatch.setenv("GITHUB_REF", "refs/pull/1/merge")


def as_main(monkeypatch):
    monkeypatch.setenv("GITHUB_EVENT_NAME", "push")
    monkeypatch.setenv("GITHUB_REF", "refs/heads/main")


def run(command: str, bin_dir: pathlib.Path, *workers: str) -> None:
    extra = ["--target-dir", str(bin_dir)] if command == "store" else []
    assert ci_cache.main([command, "--profile", "ci", "--bin-dir", str(bin_dir), *extra, *workers]) == 0


def binary(directory: pathlib.Path, worker: str, *sources: str) -> pathlib.Path:
    """A built binary, and the dep-info Cargo writes about it."""
    release = directory / "build/release"
    release.mkdir(parents=True, exist_ok=True)
    (directory / worker).write_bytes(b"\x7fELF")
    names = " ".join(str(pathlib.Path.cwd() / name) for name in sources or (f"{worker}/src/main.rs",))
    (release / f"{worker}.d").write_text(f"{release}/{worker}: {names}\n")
    return directory


def test_a_stored_binary_comes_back_executable(repository, bucket, monkeypatch, tmp_path_factory, capsys):
    as_pull_request(monkeypatch)
    out, back = tmp_path_factory.mktemp("out"), tmp_path_factory.mktemp("back")
    run("store", binary(out, "alpha"), "alpha")
    assert [name.split("/")[:5] for name in bucket.objects] == [["workers", "v1", "bin", "pr", "ci"]]
    run("fetch", back, "alpha", "beta")
    assert capsys.readouterr().out.split() == ["beta"]
    assert (back / "alpha").read_bytes() == b"\x7fELF"
    assert (back / "alpha").stat().st_mode & 0o111


def test_main_never_reads_what_a_pull_request_wrote(repository, bucket, monkeypatch, tmp_path, capsys):
    as_pull_request(monkeypatch)
    out = binary(tmp_path / "target", "alpha")
    run("store", out, "alpha")
    as_main(monkeypatch)
    run("fetch", tmp_path / "target/back", "alpha")
    assert capsys.readouterr().out.split() == ["alpha"]
    run("store", out, "alpha")
    as_pull_request(monkeypatch)
    run("fetch", tmp_path / "target/back", "alpha")
    assert capsys.readouterr().out.split() == []


def test_an_entry_that_is_not_what_its_key_names_is_a_miss(repository, bucket, monkeypatch, tmp_path, capsys):
    as_pull_request(monkeypatch)
    run("store", binary(tmp_path / "target", "alpha"), "alpha")
    name = next(iter(bucket.objects))
    other = ci_cache.pack(tmp_path / "target", "alpha", "0" * 40, {})
    listed = io.BytesIO()
    with tarfile.open(fileobj=listed, mode="w:gz") as archive:
        for member, data in (("manifest.json", b"[]"), ("alpha", b"\x7fELF")):
            info = tarfile.TarInfo(member)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    for corrupt in (b"not an archive", bucket.objects[name][:40], other, listed.getvalue()):
        bucket.objects[name] = corrupt
        run("fetch", tmp_path / "target/back", "alpha")
        assert capsys.readouterr().out.split() == ["alpha"]
        assert not (tmp_path / "target/back/alpha").exists()


def test_a_run_dispatched_from_main_does_not_publish_to_it(repository, bucket, monkeypatch, tmp_path):
    # The benchmark checks out any ref it is given.
    as_main(monkeypatch)
    monkeypatch.setenv("GITHUB_EVENT_NAME", "workflow_dispatch")
    run("store", binary(tmp_path / "target", "alpha"), "alpha")
    assert [name.split("/")[3] for name in bucket.objects] == ["pr"]


def test_a_response_cut_short_is_retried_and_then_a_miss(repository, monkeypatch, tmp_path, capsys):
    as_pull_request(monkeypatch)
    for name, value in (("ENDPOINT", "https://cache.invalid"), ("BUCKET", "b"), ("ACCESS_KEY_ID", "a"), ("SECRET_ACCESS_KEY", "s")):
        monkeypatch.setenv(f"CI_CACHE_{name}", value)
    attempts = []

    class CutShort(io.BytesIO):
        def read(self, *_):
            attempts.append(1)
            raise http.client.IncompleteRead(b"half")

    monkeypatch.setattr(ci_cache.urllib.request, "urlopen", lambda *_, **__: CutShort())
    monkeypatch.setattr(ci_cache.time, "sleep", lambda _: None)
    run("fetch", tmp_path / "bin", "alpha")
    assert len(attempts) == 3
    assert capsys.readouterr().out.split() == ["alpha"]


def test_without_credentials_everything_is_built_and_nothing_stored(repository, monkeypatch, tmp_path, capsys):
    for name in ("ENDPOINT", "BUCKET", "ACCESS_KEY_ID", "SECRET_ACCESS_KEY"):
        monkeypatch.setenv(f"CI_CACHE_{name}", "")
    run("fetch", tmp_path / "bin", "alpha", "beta")
    assert capsys.readouterr().out.split() == ["alpha", "beta"]
    run("store", tmp_path / "bin", "alpha")


def test_a_dirty_checkout_does_not_publish_under_a_clean_key(repository, bucket, monkeypatch, tmp_path):
    as_pull_request(monkeypatch)
    (repository / "alpha/src/main.rs").write_text("fn main() { panic!() }\n")
    run("store", binary(tmp_path / "target", "alpha"), "alpha")
    assert bucket.objects == {}


def test_a_binary_built_from_a_file_its_key_leaves_out_is_not_published(
    repository, bucket, monkeypatch, tmp_path, capsys
):
    as_pull_request(monkeypatch)
    covered = ("alpha/src/main.rs", "crates/leaf/src/lib.rs", "gamma/schema.json", "packages/shared/src", "pnpm-lock.yaml")
    # A walked directory counts for its files; a missing or generated one for none.
    run("store", binary(tmp_path / "target", "alpha", *covered, "alpha/ui/dist/page.js"), "alpha")
    assert len(bucket.objects) == 1
    bucket.objects.clear()
    run("store", binary(tmp_path / "target", "alpha", *covered, "beta/src/main.rs"), "alpha")
    assert bucket.objects == {}
    assert "beta/src/main.rs" in capsys.readouterr().err


def test_a_failed_build_publishes_what_it_finished(repository, bucket, monkeypatch, tmp_path, capsys):
    as_pull_request(monkeypatch)
    run("store", binary(tmp_path / "target", "alpha"), "alpha", "beta")
    assert [name.split("/")[5] for name in bucket.objects] == ["alpha"]
    assert "beta was not built" in capsys.readouterr().err


def unpassed(capsys, *workers: str) -> list[str]:
    capsys.readouterr()
    assert ci_cache.main(["unpassed", "--job", "rust", *workers]) == 0
    return capsys.readouterr().out.split()


def passed(*workers: str) -> None:
    assert ci_cache.main(["passed", "--job", "rust", *workers]) == 0


def test_a_push_repeats_only_the_workers_whose_content_changed(repository, bucket, monkeypatch, capsys, tmp_path):
    as_pull_request(monkeypatch)
    monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(tmp_path / "summary.md"))
    monkeypatch.setenv("GITHUB_RUN_ID", "42")
    assert unpassed(capsys, "alpha", "beta") == ["alpha", "beta"]
    passed("alpha", "beta")
    assert unpassed(capsys, "alpha", "beta") == []
    assert "| alpha | " in (tmp_path / "summary.md").read_text()
    assert "/actions/runs/42 |" in (tmp_path / "summary.md").read_text()
    change(repository, "beta/src/main.rs")
    assert unpassed(capsys, "alpha", "beta") == ["beta"]


@pytest.mark.parametrize("name", [
    "alpha/tests/e2e.rs",              # its tests
    "gamma/fixture.txt",               # what they read
    "crates/leaf/src/lib.rs",
    ".github/workflows/ci.yml",        # how they run
    ".github/scripts/check.py",
    ".github/actions/smoke/action.yml",
])
def test_a_pass_does_not_outlive_what_the_checks_read(repository, bucket, monkeypatch, capsys, name):
    path = repository / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(path.read_text() if path.exists() else "before\n")
    subprocess.run(["git", "add", "-A"], check=True)
    subprocess.run(["git", "commit", "-qm", "before", "--allow-empty"], check=True)
    as_pull_request(monkeypatch)
    passed("alpha")
    assert unpassed(capsys, "alpha") == []
    change(repository, name)
    assert unpassed(capsys, "alpha") == ["alpha"]


def test_a_pass_expires_and_a_broken_record_is_none(repository, bucket, monkeypatch, capsys):
    as_pull_request(monkeypatch)
    passed("alpha")
    name = next(iter(bucket.objects))
    fresh = json.loads(bucket.objects[name])
    for record in ({**fresh, "at": fresh["at"] - ci_cache.PASS_LASTS}, {**fresh, "key": "other"}, {**fresh, "at": fresh["at"] + 3600}):
        bucket.objects[name] = json.dumps(record).encode()
        assert unpassed(capsys, "alpha") == ["alpha"]
    for broken in (b"{", b"[]", b"{}", json.dumps({**fresh, "at": "now"}).encode()):
        bucket.objects[name] = broken
        assert unpassed(capsys, "alpha") == ["alpha"]


def test_an_unreachable_bucket_runs_every_check(repository, monkeypatch, capsys):
    import urllib.error

    class Down:
        def request(self, *_: object) -> bytes:
            raise urllib.error.URLError("unreachable")

    monkeypatch.setattr(ci_cache.Bucket, "from_environment", classmethod(lambda cls: Down()))
    as_pull_request(monkeypatch)
    passed("alpha")
    assert unpassed(capsys, "alpha", "beta") == ["alpha", "beta"]


def test_the_signature_is_sigv4(monkeypatch):
    # The published AWS example (GET Object, no Range), with R2's region.
    import datetime
    signer = ci_cache.Bucket("https://account.r2.cloudflarestorage.com", "bucket", "AKID", "secret")
    now = datetime.datetime(2026, 12, 21, tzinfo=datetime.timezone.utc)
    headers = signer.headers("GET", "/bucket/name", "e3b0c442", now)
    assert headers["x-amz-date"] == "20261221T000000Z"
    assert headers["Authorization"].startswith("AWS4-HMAC-SHA256 Credential=AKID/20261221/auto/s3/aws4_request, ")
    assert "SignedHeaders=host;x-amz-content-sha256;x-amz-date" in headers["Authorization"]
    assert "secret" not in json.dumps(headers)
