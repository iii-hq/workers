# Testing and CI

How pull requests are gated for workers in this monorepo.

**Sources of truth:** [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml),
[`.github/scripts/discover_changed_workers.py`](../../.github/scripts/discover_changed_workers.py),
[`.github/scripts/validate_worker.py`](../../.github/scripts/validate_worker.py).

## Draft and ready pull requests

A draft pull request runs only the light checks: the script tests, terminology,
discovery, `pr-checks`, links, the dependency audit and the kits. Everything
that compiles, starts an engine or needs macOS or Windows waits for the pull
request to be marked ready (`gh pr ready`), which starts a run of its own, and
then runs on every push. In `ci.yml` the gate is `discover_changed_workers.py
--draft`, which selects none of the heavy jobs; `unused-code` and the other workflows
skip on `github.event.pull_request.draft`. A new workflow with a `pull_request`
trigger does the same, or its jobs join `LIGHT_JOBS` in
[`test_rust_ci_workflows.py`](../../.github/scripts/tests/test_rust_ci_workflows.py).

Re-running a run repeats the event that started it: one that started on a draft
stays a draft's. How agents work with this: [`AGENTS.md`](../../AGENTS.md).

## Pull request size

[`pr-size.yml`](../../.github/workflows/pr-size.yml) labels every open pull
request `size:XS` to `size:XXL` by its changed lines, twice an hour. Test files
don't count unless there is nothing else, and lock files never do; Rust tests
inside a source file do. The limits are in
[`pr_size.py`](../../.github/scripts/pr_size.py). A pull request that stands on
others counts their lines too, until they are merged.

## Discovery

`discover` runs `discover_changed_workers.py` comparing a PR to its base or a
trusted `main` push to the previous revision.
A directory is a **worker** when it is owned by a `source.path` entry in the
private `.deploy/workers.yaml` build catalog. Publishable worker directories
also retain `iii.worker.yaml` as the public worker contract that Compose reads.

Outputs:

| Key | Meaning |
|---|---|
| `all` | Every changed worker folder |
| `source_changed` | Workers with non-metadata file changes |
| `rust` / `node` / `python` | Language buckets from `.deploy/workers.yaml` artifact kinds |

**What already passed is not repeated.** On a pull request, `discover` leaves
out of `rust` every worker whose content passed its lint, tests and boot smoke
on a pull request in the last seven days, and the run's summary links the run
where each one passed. The content is everything those checks read: the worker
with its tests, its path dependencies, the files they name elsewhere, and the
CI itself (`ci.yml`, `.github/actions`, `.github/scripts`). The push to `main`
runs every changed worker, whatever passed before. To repeat a worker anyway,
rerun its job in the run the summary links: `discover` would skip it again.

**Harness fan-out:** when `harness/` changes, in-repo deps listed in
`harness/worker-compose.yaml` `dependencies` join the rust matrix (version-bump
gates still apply only to workers the PR author edited).

**Metadata-only PRs:** if a worker's only changes match
`.deploy/workers.yaml`, `iii.worker.yaml`, `README.md`, `Cargo.toml`, `Cargo.lock`, `AGENTS*.md`,
`screenshots/**`, version/tests/README gates downgrade to GitHub notices.

## pr-checks (one job for every changed worker)

[`validate_worker.py`](../../.github/scripts/validate_worker.py):

1. `README.md` exists and is non-empty
2. the `.deploy/workers.yaml` entry parses with required private build fields
3. `iii.worker.yaml` remains valid and agrees with the catalog on identity,
   package manifest, deploy shape and semver dependencies; `iii_engine_version`,
   when present, is a semver range such as `">=0.26.0"`
4. Package-manifest version ≥ version on base branch
5. `tests/` exists and is non-empty
6. `screenshots/screenshots.yaml`, when present, passes the Registry's limits
   (see [`../sops/screenshots.md`](../sops/screenshots.md))

[`new_for_home.py`](../../.github/scripts/new_for_home.py) warns, and never
fails, when the pull request adds a function that nobody has sorted for the chat
on the iii app's Dashboard (`cockpit/src/dashboard/chat/lines.rs`).

Skill documentation is optional and is not part of this validation gate.

## Language jobs

| Language | Lint | Test |
|---|---|---|
| Rust | `cargo fmt --check`, `cargo clippy --locked -D warnings` | `cargo test --locked --all-features` |
| Node | `biome ci` | `npm test` (if `tests/` exists) |
| Python | `ruff check`, `ruff format --check` | `pytest` (if `tests/` exists) |

Workers with a frontend (`web/`, `ui/` or `native-ui/`) pre-build it before
cargo. On a pull request the `rust` job ends with the interface boot smoke
below, on the binary its tests already compiled; the `interface-smoke` job
covers Go workers and Voice, which boots its release archive.

**The ADE's cold start limits.** After its boot smoke, the `ade` row opens the
built console in Chromium with 129 worker page files installed and fails when
a visit asks for more files or bytes than
[`cold-start.spec.ts`](../../ade/web/e2e/stress/cold-start.spec.ts) allows. The
median of three rounds is compared with each limit, so one odd visit does not
fail a run. The limits are counts and sizes, which the machine hardly moves;
times are printed only. A change that makes opening the console cheaper lowers
them ([README](../../ade/web/e2e/stress/README.md#cold-start)).

### Rust reproducibility and caches

- [`rust-toolchain.toml`](../../rust-toolchain.toml) pins the compiler used by
  local Cargo commands and every Rust workflow. Update it deliberately after
  the replacement version passes the workflow contract and Rust test suite.
- CI compilation and tests use committed lockfiles via `--locked`.
- Pull requests restore Rust caches but do not save branch-scoped copies. The
  trusted push after merge advances caches for changed Rust workspaces.
- The `rust` and `interface-smoke` jobs and the harness stack also wrap rustc
  in [sccache](https://github.com/mozilla/sccache) on the CI bucket (see "The
  CI cache on Cloudflare R2" below). One compile cache serves every worker, so
  a dependency that resolves to the same crate, features and flags compiles
  once for all of them. `rust-cache` still restores each worker's `target/`;
  sccache covers the jobs where that restore misses. When sccache cannot
  start, the job compiles without it. Each job prints `sccache --show-stats`
  at the end.
- `rust-version` is a package-level MSRV promise, not an alias for the CI
  toolchain. Add or change it only when that package is actually tested on the
  claimed minimum compiler; the repository does not infer an MSRV from the
  pinned CI version.

### The CI cache on Cloudflare R2

The harness stack ([`_harness-integration.yml`](../../.github/workflows/_harness-integration.yml))
builds through a bucket shared by the organization's repositories; each one
keeps its entries under its own name (`workers/v1/...`). Two granular layers,
so a changed line costs what depends on it and nothing else:

| Layer | One entry per | Key |
|---|---|---|
| Prebuilt binaries ([`ci_cache.py`](../../.github/scripts/ci_cache.py)) | worker and build profile | The git content the worker is built from: its folder without its tests, its Cargo path dependencies, the files its sources name elsewhere, its UI's workspace packages and only the part of `pnpm-lock.yaml` they install, plus the toolchain, recipe and runner image |
| Compiled crates ([`.github/actions/sccache`](../../.github/actions/sccache/action.yml)) | rustc invocation | sccache's own: the crate's sources, dependencies, features and flags |

A worker whose content did not change is downloaded; a changed one recompiles
its own crates and takes every other crate from sccache. `python3
.github/scripts/ci_cache.py key --profile ci <worker>` prints a key and the
inputs behind it: compare two commits to see why a worker was rebuilt.

- **Trust.** The push to `main` reads and writes the `main` entries only. A
  pull request reads them, and writes its binaries under `pr` and its compiled
  crates to its own GitHub Actions cache. A fork's pull request has no
  credentials: it compiles everything and stores nothing. Release builds never
  read this bucket. The split is a convention of the scripts, not of the key:
  R2 limits a key to a bucket, not to a prefix, so a branch pushed to this
  repository could write to `main` on purpose. Enforcing it takes a second
  bucket whose write key only a GitHub environment limited to `main` holds.
- **Profiles.** Pull requests build the stack in the `ci` profile: the release
  profile without LTO and with sixteen codegen units, at the same optimization
  level. The push to `main` tests the `release` profile, the one that ships,
  and the `harness-stack-cache` job publishes the `ci` binaries the next pull
  requests start from.
- **Credentials.** Secrets `CI_CACHE_ENDPOINT`, `CI_CACHE_ACCESS_KEY_ID` and
  `CI_CACHE_SECRET_ACCESS_KEY`, and the variable `CI_CACHE_BUCKET`. To rotate
  the key, replace the two key secrets. The cache is an accelerator: with a
  missing, expired or unreachable one, jobs compile and stay green.
- **Expiry.** An entry is never updated, only replaced by another key. Keep a
  lifecycle rule on the bucket that deletes objects after 30 days.

## Unused files and exports

`unused-code` warns about the files and exports of the pnpm workspace that a
pull request leaves unused, new ones and ones that lost their last use. It
never fails and tells no old finding:
[`unused_code.py`](../../.github/scripts/unused_code.py) runs knip on the change
and on its base. What knip can't see as an entry point goes in
[`knip.jsonc`](../../knip.jsonc). Stylesheets and the folders outside the
workspace aren't looked at. On a branch: `python3 .github/scripts/unused_code.py
--base "$(git merge-base origin/main HEAD)"` (in a fork, the remote that is this
repository), with everything committed and the dependencies installed. It switches
the checkout to the base and back.

## Fixed ports

The engine's port, 49134, and the other fixed ports CI listens on (49200 for
rbac-proxy, 49234, 49271 and 49771 in the suites) are inside the range Linux
takes the port of an outgoing connection from (32768-60999). A download or a
test client may get the engine's, and holds it for another minute after it
closes (`TIME-WAIT`): the engine then logs `address 0.0.0.0:49134 is already in
use` and keeps running without it.

So the first step of every job that starts an engine on one of them is
"Reserve the fixed ports" (`net.ipv4.ip_local_reserved_ports`). It has to be the
first: a reservation keeps a port from new connections and doesn't free one
that is taken, so the step also prints who has the engine's port (`ss -tanp`;
nothing, as a rule). In a job container it is an option of the container
(`--sysctl`). Suites that pick a free port need none.

## Interface registration checks and release capture

**Why it exists:** Registry discovery is generated from the functions a worker
registers: their request and response schemas, and for its event sources the
`args_format` observers pass and the `private` flag. A successful build cannot
prove that this metadata is present or typed.

**Flow** ([`.github/actions/interface-smoke`](../../.github/actions/interface-smoke/action.yml)):

1. `cargo build --locked` (default features — same as release binary)
2. Install `iii` CLI + start engine; when its port is taken, the step fails at
   once and names who holds it
3. Start the worker's binary from a clean copy of its folder, so nothing its
   tests left behind hides a crash (with `--config config.collect.yaml` when
   shipped)
4. `collect_worker_interface.py` — 120 s wait; reads the worker's functions
   (`engine::functions::list|info`) and the observers it created
   (`engine::observers::list`); asserts a non-empty, typed interface and no
   observer in state `error` (a `pending` observer whose target is not
   registered is a warning)

**Opt-out:** `registry_interface: false` in `iii.worker.yaml` (for example `acp`).
The release compiler records this as `interface_capture: skipped`; only that
explicit immutable policy permits empty `functions` in Registry.

Release prepare repeats registration collection from one immutable prepared
artifact and binds `deployment-interface.json` to the descriptor and prepared
inventory digests. This is publication evidence, not a deployment smoke: no
worker function or external backend is invoked. Behavioral coverage remains in
the dedicated E2E workflows below. When `config.collect.yaml` exists, its digest
is part of the descriptor and prepare verifies the same-source bytes before
using the file for capture-only startup defaults.

## Dedicated e2e workflows

Some workers have harness-level e2e beyond unit tests:

| Workflow | Worker |
|---|---|
| `ide-e2e.yml` | `shell` |
| `database-e2e.yml` | `database` |
| `storage-e2e.yml` | `storage` |
| `rbac-proxy-e2e.yml` | `rbac-proxy` |
| `mesh-e2e.yml` | `mesh` (deprecated, manual runs only), with real `rbac-proxy`, `harness`, `fp`, `state`, `queue` and `session-manager` binaries from the CI cache |
| `router-writing-e2e.yml` | The titles and drafts of `llm-router`, with real `state` and `provider-openai` binaries and a made-up model server |
| `router-writing-prompts.yml` | The prompts of those titles and drafts, and of the check of a goal, with a real model, every Monday and on demand; not on pull requests |

The suites with live models
([`harness-e2e.yml`](../../.github/workflows/harness-e2e.yml): the harness `pr`
suite, and the `memory` ones when memory changed) spend LLM tokens. They run
when the label `e2e` is put on a pull request, never on a push, and gate
nothing. Remove the label and add it back to run them on a newer commit.

Add a dedicated workflow when integration with the full harness stack is
release-blocking and too slow for the per-PR matrix.

## Runner pools

Runner labels identify one infrastructure pool. Do not reuse a label across
GitHub-hosted and self-hosted machines: routing must remain deterministic for
cost, isolation and performance measurements.

| Label | Infrastructure | Capacity | Current use |
|---|---|---:|---|
| `ubuntu-latest` | Standard GitHub-hosted Linux | GitHub-managed | PR checks, normal E2E, Harness stack builds, validation and execution shards |
| `workers-ci-linux-8core` | Larger GitHub-hosted Linux | 2 concurrent | Manual Harness benchmark only |
| `workers-release-linux-8core` | Larger GitHub-hosted Linux | 8 concurrent | Linux release builds and, until migrated, release control jobs |
| `windows-latest` | Standard GitHub-hosted Windows | GitHub-managed | Windows release builds |
| `workers-release-macos-arm-5core` | Larger GitHub-hosted Apple Silicon | 3 concurrent | ARM macOS release builds |

The `workers-ci-linux-8core` group is restricted to the Harness integration
and benchmark workflows. Release pools stay in the release-only runner group
and must not be granted to pull-request workflows.

Two repository variables move the Linux release jobs off the paid
`workers-release-linux-8core` pool without a code change, and deleting them
moves the jobs back: `RELEASE_LINUX_BUILD_RUNNER` names the pool of the Linux
build units (the organization's Hetzner runners, `hetzner-8cpu-once`: a fresh
8-vCPU server per job, deleted after it, in the same release-only runner
group), and `RELEASE_LINUX_RUNNER` the pool of `resolve`, `assemble`, `upload`
and `manifest`. The legacy `rust`
self-hosted label is not part of the Workers routing contract.

### Harness integration recovery and benchmark

[`_harness-integration.yml`](../../.github/workflows/_harness-integration.yml)
builds the complete stack once, on `ubuntu-latest` unless the repository
variable `CI_LINUX_RUNNER` names another label. The build takes unchanged
workers from the CI cache, compiles the others side by side, and produces a
checksummed bundle tied to the checked-out commit and containing the freshly
downloaded latest `iii @rc` plus every stack binary. Independent
Integration and Playwright jobs verify
that bundle and run in parallel; scenario validation and the Workers settings
suite need no bundle and start with the build.

`CI_LINUX_RUNNER` moves the build and every execution job of this workflow to
a larger machine without a code change, and deleting it moves them back.
Parallelism follows the machine: the build uses every core, Integration runs
one scenario per core, the Workers settings suite one test per core, and the
Console suite one test per four cores (each boots a whole stack and a
browser). A pull request from a fork always runs on `ubuntu-latest`. Add the
label to `.github/actionlint.yaml` only when a workflow names it literally.

The Playwright suites are also split across machines (`--shard`): three parts
for the Console and two for the Workers settings. To change the number, edit
the job's `matrix.shard` and the total in its name and in its `--shard`.

Use
[`harness-integration-benchmark.yml`](../../.github/workflows/harness-integration-benchmark.yml)
to compare `ubuntu-latest` with `workers-ci-linux-8core` for the single build
job while keeping execution on the standard runner:

1. Select one immutable `source-ref` SHA for the entire cohort.
2. Run ten candidate executions: seven `warm` and three `cold`. Run matched
   standard-runner baselines with both cache states on the same source SHA.
3. `warm` uses the production cache. A `cold` run reaches no bucket, so it
   compiles everything and publishes nothing; the source SHA must contain
   `.github/actions/harness-stack`.
4. Record queue time and execution time from the job API, cache hits from the
   job summary, and billed minutes for the larger runner.
5. Keep the 8-core pool only when build p95 is below 10 minutes and the
   improvement over `ubuntu-latest` is at least 25%. Otherwise move the build
   back to `ubuntu-latest`; execution shards remain on that pool either way.

### Back to the standard runner (2026-12-10)

From 2026-11-10 to 2026-12-10 the trusted `main` push built the stack on
`workers-ci-linux-8core` 163 times: 102 successful builds at 14m30 p50 and
17m42 p95 against the 10-minute target, for 1 939 billed minutes
(US$ 42.66 at US$ 0.022). The same build on `ubuntu-latest` for pull requests
took 19m36 p50 (22 builds), and is free in this public repository. The pool kept
its 25% edge (26%) but missed the p95 target, so the `main` build moved back to
`ubuntu-latest`, as step 5 above says. The benchmark still offers both labels.

Initial service targets are CI queue p95 below 60 seconds, no job waiting more
than five minutes for a runner, Harness integration execution p95 below ten
minutes, release prepare p95 below ten minutes and publish p95 below four
minutes.

### Initial 8-core pilot (2026-09-01)

The first `workers-ci-linux-8core` pilot completed three cold and seven warm
executions successfully. Normal queue time was 2–3 seconds. The first cold
queue is excluded because it includes the one-time runner-group access repair.

| Cohort | Samples | p50 execution | p95 execution |
|---|---:|---:|---:|
| 8-core warm | 7 | 8m54 | 9m17 |
| 8-core cold | 3 | 17m32 | 19m11 |

A matched warm `ubuntu-latest` run took 11m11, so the 8-core warm p50 improved
the original monolithic job by about 20%, below the 25% retention threshold.
The ten 8-core jobs consumed 121 rounded billed minutes, approximately US$2.66
at the price used for the pilot. That result does not measure the current
topology: the larger runner is now billed only for one shared build, while the
two execution shards run concurrently on standard runners. Rebenchmark this
build-only topology after changes to the Harness workload or cache keys.

## Script tests

`.github/scripts/tests/` — pytest for release/discovery/workflow helpers. Runs
on every PR and trusted `main` push.

## Related

- New worker expectations: [`../sops/new-worker.md`](../sops/new-worker.md) §4–§5
- Release interface collection: [`../sops/release.md`](../sops/release.md)
