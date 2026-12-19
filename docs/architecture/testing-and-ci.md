# Testing and CI

How pull requests are gated for workers in this monorepo.

**Sources of truth:** [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml),
[`.github/scripts/discover_changed_workers.py`](../../.github/scripts/discover_changed_workers.py),
[`.github/scripts/validate_worker.py`](../../.github/scripts/validate_worker.py).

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

**Harness fan-out:** when `harness/` changes, in-repo deps listed in
`harness/worker-compose.yaml` `dependencies` join the rust matrix (version-bump
gates still apply only to workers the PR author edited).

**Metadata-only PRs:** if a worker's only changes match
`.deploy/workers.yaml`, `iii.worker.yaml`, `README.md`, `Cargo.toml`, `Cargo.lock`, `AGENTS*.md`,
`screenshots/**`, version/tests/README gates downgrade to GitHub notices.

## pr-checks (per changed worker)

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

Skill documentation is optional and is not part of this validation gate.

## Language jobs

| Language | Lint | Test |
|---|---|---|
| Rust | `cargo fmt --check`, `cargo clippy --locked -D warnings` | `cargo test --locked --all-features` |
| Node | `biome ci` | `npm test` (if `tests/` exists) |
| Python | `ruff check`, `ruff format --check` | `pytest` (if `tests/` exists) |

Workers with `web/package.json` (e.g. `ade`) pre-build the SPA before cargo
in both `rust` and `interface-smoke` jobs.

### Rust reproducibility and caches

- [`rust-toolchain.toml`](../../rust-toolchain.toml) pins the compiler used by
  local Cargo commands and every Rust workflow. Update it deliberately after
  the replacement version passes the workflow contract and Rust test suite.
- CI compilation and tests use committed lockfiles via `--locked`.
- Pull requests restore Rust caches but do not save branch-scoped copies. The
  trusted push after merge advances caches for changed Rust workspaces.
- The `rust` job also wraps rustc in [sccache](https://github.com/mozilla/sccache)
  on the GitHub Actions cache backend (`SCCACHE_GHA_VERSION` namespace
  `ci-rust-v1`). One compile cache serves every worker, so a dependency that
  resolves to the same crate, features and flags compiles once for all of
  them. Pull requests run it `READ_ONLY`; only the push after merge writes.
  GitHub scopes cache entries by ref, and release builds use their own S3
  cache (`_deploy-build.yml`), so pull request code can never place entries a
  release build reads. `rust-cache` still restores each worker's `target/`;
  sccache covers the jobs where that restore misses. When sccache cannot
  start (for example an unavailable cache service) the job compiles without
  it, and a lookup the cache service rate-limits (HTTP 429) compiles as a
  miss. Each job prints `sccache --show-stats` at the end.
- `rust-version` is a package-level MSRV promise, not an alias for the CI
  toolchain. Add or change it only when that package is actually tested on the
  claimed minimum compiler; the repository does not infer an MSRV from the
  pinned CI version.

## Interface registration checks and release capture (Rust)

**Why it exists:** Registry discovery is generated from the functions a worker
registers: their request and response schemas, and for its event sources the
`args_format` observers pass and the `private` flag. A successful build cannot
prove that this metadata is present or typed.

**Flow:**

1. `cargo build --locked` (default features — same as release binary)
2. Install `iii` CLI + start engine
3. Start worker from `./target/debug/<bin>` (with `--config config.collect.yaml` when shipped)
4. `collect_worker_interface.py` — 120 s wait; reads the worker's functions
   (`engine::functions::list|info`) and the observers it created
   (`engine::observers::list`); asserts a non-empty, typed interface and no
   observer in state `error` (a `pending` observer whose target is not
   registered is a warning)

**Opt-out:** `registry_interface: false` in `iii.worker.yaml` (for example `lsp`).
The release compiler records this as `interface_capture: skipped`; only that
explicit immutable policy permits empty `functions` in Registry.

Release prepare repeats registration collection from one immutable prepared
artifact and binds `deployment-interface.json` to the descriptor and prepared
inventory digests. This is publication evidence, not a deployment smoke: no
worker function or external backend is invoked. Behavioral coverage remains in
the dedicated E2E workflows below. When `config.collect.yaml` exists, its digest
is part of the descriptor and prepare verifies the same-source bytes before
using the file for capture-only startup defaults. When the worker source has a
committed `interface.json` (iii fx), prepare sets `III_INTERFACE` to it for a
binary or a bundle (not for an OCI image), so the SDK sends the effects of each
function. Each row then has `effects`, `grade` and `laws`; a function with no
effects has none of the three keys.

## Dedicated e2e workflows

Some workers have harness-level e2e beyond unit tests:

| Workflow | Worker |
|---|---|
| `ide-e2e.yml` | `shell` |
| `database-e2e.yml` | `database` |
| `storage-e2e.yml` | `storage` |
| `rbac-proxy-e2e.yml` | `rbac-proxy` |

Add a dedicated workflow when integration with the full harness stack is
release-blocking and too slow for the per-PR matrix.

## Runner pools

Runner labels identify one infrastructure pool. Do not reuse a label across
GitHub-hosted and self-hosted machines: routing must remain deterministic for
cost, isolation and performance measurements.

| Label | Infrastructure | Capacity | Current use |
|---|---|---:|---|
| `ubuntu-latest` | Standard GitHub-hosted Linux | GitHub-managed | PR checks, normal E2E, Harness validation/execution shards and PR stack builds |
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
and `manifest`. sandbox-libkrun's Linux build units ignore
`RELEASE_LINUX_BUILD_RUNNER` and stay on `workers-release-linux-8core`: the
signed door's release key signs only bytes built on fresh GitHub-hosted VMs
(`resolve` stops a run whose matrix puts a door unit on another pool).
The legacy `rust` self-hosted label is not part of the Workers routing contract.

### Harness integration recovery and benchmark

[`_harness-integration.yml`](../../.github/workflows/_harness-integration.yml)
builds the complete stack once. Pull requests and the trusted `main` push build
the stack on `ubuntu-latest` (see "Back to the standard runner" below). The
build produces a checksummed bundle tied to the
checked-out commit and containing the freshly downloaded latest `iii @rc` plus
every compiled stack binary. Independent Integration and Playwright jobs verify
that bundle and run in parallel on `ubuntu-latest`; scenario validation also
runs there while the stack builds. Callers can override `runner` for the build
or `execution-runner` for the other jobs without changing this dependency
graph.

The stack build keys its `rust-cache` entry on every installed toolchain, and
the larger-runner image ships a different preinstalled stable than
`ubuntu-latest`. The build therefore uninstalls every toolchain except the
pinned one before restoring the cache, so the entry the trusted `main` push
publishes from `ubuntu-latest` is the one PR builds restore, and a benchmark
build on `workers-ci-linux-8core` restores it too. A build that logs
`No cache found.` on a PR while `main` is publishing means the keys have
drifted again.

Use
[`harness-integration-benchmark.yml`](../../.github/workflows/harness-integration-benchmark.yml)
to compare `ubuntu-latest` with `workers-ci-linux-8core` for the single build
job while keeping execution on the standard runner:

1. Select one immutable `source-ref` SHA for the entire cohort.
2. Run ten candidate executions: seven `warm` and three `cold`. Run matched
   standard-runner baselines with both cache states on the same source SHA.
3. `warm` uses the production cache keys. Each `cold` run gets a unique key
   and cannot save it, so it neither restores nor pollutes the warm cache.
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
