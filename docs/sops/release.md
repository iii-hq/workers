# Deployment operations

Release Control is the exclusive operator interface. This repository builds; it
never publishes. Do not move Registry channels directly, and do not retag GHCR
by hand.

## Before starting

The selected source commit must contain the worker's `.deploy/workers.yaml`
entry and public `iii.worker.yaml`. Release Control owns the exact version
being released, but the build compiles the package-manifest version into the
bytes (Rust `CARGO_PKG_VERSION`, Go `main.version`), and Release Control does
not compare the two. A bump publishes one past the highest published or claimed
version, while the source manifest holds at most the last published one, so a
worker that registers with its manifest version (most Rust workers pass
`env!("CARGO_PKG_VERSION")`) and is built from an unprepared commit reports the
previous release's version.

So prepare a release first: run [`prepare-release.yml`](../../.github/workflows/prepare-release.yml)
with the worker and the exact version `X.Y.Z` it will publish. It runs
`manifest_version.py prepare <worker> X.Y.Z`, which refuses a version that is
already published, behind the worker's published history or behind its
manifest, and writes `X.Y.Z` into the worker's manifest and every `Cargo.lock`
and `uv.lock` that records it, including those of workers that depend on it by
path (`sync-lock` alone would leave `cargo --locked` failing in them). It
commits that to main as `chore(release): prepare <worker> vX.Y.Z` (nothing, when
the manifest and its locks already carry it), waits for a usable descriptor index run on exactly
the commit it names in the run's summary, and fails, saying to run it again,
when main moved on before that commit was indexed. Deploy that commit with the
exact version `X.Y.Z`, and discard a failed deployment before
deploying a fixed commit at the same version: a new bump while it is live
claims the next one. After publishing, `sync-manifest-versions.yml` finds the
manifest already at the published tag.
For Go binaries, `package.json` owns that metadata version while `go.mod`
declares the toolchain and module dependencies. The release build stamps
`main.version` from the descriptor's package version; see
[`go-binary-worker.md`](go-binary-worker.md).

[`deploy-descriptor-index.yml`](../../.github/workflows/deploy-descriptor-index.yml)
compiles every worker at the source SHA with the Workers-owned compiler. Its
artifact contains `deployment-descriptor-index.json` and exact
`descriptors/<worker>.json` files. Release Control verifies the workflow,
source SHA, compiler commit/digest, artifact and descriptor digest before
planning.

## What a build does

[`build.yml`](../../.github/workflows/build.yml) runs for one worker and one
exact source SHA, with `correlation_id` carrying the Release Control
deployment it belongs to:

1. `resolve` downloads the descriptor checkpoint, verifies that the checkout is
   exactly `source_sha`, and emits the build matrix from the descriptor's
   `build_units`.
2. `build` runs one job per unit through
   [`_deploy-build.yml`](../../.github/workflows/_deploy-build.yml).
3. `assemble` packages the prepared inventory and captures registered functions
   by booting the artifact against an isolated engine. Interface
   capture is a publication-integrity step: it never calls a worker function or
   an external backend, and it is not a smoke test.
4. `upload` creates the worker's `build-<worker>-<source_sha>` prerelease if it
   does not exist and uploads each asset once. It is one release per worker,
   not one shared by every worker of the SHA: GitHub caps a release at 1000
   assets, which a shared release reached at ~60 workers. An asset already present with identical
   bytes is skipped; one present with different bytes fails the job, because
   these bytes are immutable. When the descriptor declares an image, the OCI
   index is pushed under the `build-<source_sha>` tag of the worker's own image
   repository, or verified if it is already there.
5. `manifest` writes `manifest.json` (assets with URL and SHA-256, image
   digest, descriptor, interface, evidence), attests it with
   `actions/attest-build-provenance`, and uploads it as the `build-manifest`
   artifact with 90-day retention.

A worker with `screenshots/screenshots.yaml` has its images in the descriptor's
top-level `screenshots`. `assemble` copies them from the source SHA, checked
byte for byte against the descriptor; `upload` puts each on `build-<worker>-<source_sha>`
as `<worker>-screenshot-<name>`, under the same identical-bytes rule; and
`manifest` lists them in the manifest's `screenshots`, present exactly when the
descriptor has it. See [`screenshots.md`](screenshots.md).

Rerunning a build is safe and is the normal recovery: it converges on the same
bytes and produces the same manifest.

## What Release Control does with it

Release Control reads the manifest from the run, publishes the immutable
Registry version, moves the requested channel by compare-and-swap, creates the
versioned GitHub release pointing at the same assets, and tags the image. It
then reads every surface back and only calls the deployment converged when they
all match. Versions, channels and retries are decided there, never here.

Screenshots travel with the version: when the manifest has `screenshots`,
Release Control registers each image on the version's Registry release, lists
them in `POST /publish`, and reads the version's list back. An absent field
lets the version keep the previous version's list; `[]` clears them.
Versions already published keep theirs, so a new or changed list ships with
the next version.

## Capacity

Intel macOS (`x86_64-apple-darwin`) builds use the standard GitHub-hosted
`macos-15-intel` runner. Do not restore or depend on the retired
`workers-release-macos-12core` pool. Apple Silicon (`aarch64-apple-darwin`)
continues to use `workers-release-macos-arm-5core`.

If the dedicated Apple Silicon pool cannot schedule three independent jobs,
stop and fix external capacity first. The diagnostic
[`macos-runner-capacity.yml`](../../.github/workflows/macos-runner-capacity.yml)
tests that pool; it does not gate the standard Intel runner. This repository
does not provision EC2 Mac hosts.

The binary target policy lives in `.github/scripts/deployment_targets.py`, and
each worker's actual matrix lives in `.deploy/workers.yaml`. Keep any explicit
public `targets` list in `iii.worker.yaml` identical to the catalog. Intel macOS
is included for binary workers except `sandbox-code-runner`, whose microVM
backend is unsupported there. Bundle and OCI workers are unaffected.

After merging a matrix change, use the descriptor index from the new source SHA
and Release Control to build and publish new versions of the affected workers.
Existing Registry versions and immutable assets keep their original target set.
