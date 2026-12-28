# Add a worker

Use this checklist for every first-party worker. Binary implementation details
are in [`binary-worker.md`](binary-worker.md) for Rust and
[`go-binary-worker.md`](go-binary-worker.md) for Go.

## Identity and files

- Choose a root folder and catalog slug matching
  `^[a-z0-9][a-z0-9_-]*$`.
- Add the package manifest that owns the version: `Cargo.toml`, `package.json`,
  or `pyproject.toml`.
- Add a consumer-facing `README.md` and a non-empty `tests/` directory, or
  adjacent `*_test.go` files for Go workers.
- Add `iii.worker.yaml` for local development, scaffolding and Compose.
- Add an entry to the private
  [`.deploy/workers.yaml`](../../.deploy/workers.yaml) build catalog.
- Optionally add `screenshots/` with the images the Worker Store shows and
  their list, `screenshots/screenshots.yaml`; see
  [`screenshots.md`](screenshots.md).

The private entry contains exactly `source`, `artifact`, and `publish`. Public
runtime and Registry metadata stay in `iii.worker.yaml`.
See [`worker-compose.md`](../architecture/worker-compose.md) for the boundary.
Release Control reads only the compiled descriptor index and never either
source document.

## Registry metadata

For a first-party package, set private `publish: true` and put its non-empty
license, description, dependency ranges, configuration, and discovery tags in
the public manifest. Fixtures use private `publish: false` and are never
deployment targets.

Set `iii_engine_version: ">=0.26.0"` in the public manifest of every worker
built on the 0.26 SDK. Any other worker that needs a minimum iii engine
declares it the same way: a semver range like Node's `engines` (e.g.
`">=0.26.0"`; no `v`, prerelease, wildcard or hyphen range). The schema keeps
the field optional; CI rejects
any other shape.

Never put API keys, tokens, `III_*` connection settings, or mutable external
references in public defaults; the compiler rejects them before producing the
immutable Registry projection.

Interface capture is enabled by default. CI checks it from source, and release
prepare captures it again from the immutable prepared artifact for Registry
publication. Set
`registry_interface: false` in `iii.worker.yaml` only for a worker that cannot
expose a collectable interface, such as a stdio-only process. This setting does
not skip behavior tests: it compiles to `interface_capture: skipped` in the
immutable descriptor and explicitly permits an empty Registry interface.

## Local checks

```bash
python3 .github/scripts/validate_worker.py \
  --worker <slug> --base-ref origin/main --source-changed '["<slug>"]'

python3 .github/scripts/deployment_compiler.py compile-index \
  --source-sha "$(git rev-parse HEAD)" \
  --compiler-repository iii-hq/workers \
  --output-dir /tmp/deployment-descriptor-index
```

Check the warnings from `validate_worker.py` against
[`DOCUMENTATION_GUIDELINES.md`](../../DOCUMENTATION_GUIDELINES.md) for an optional
`skills/SKILL.md` and [`worker-readme.md`](../../worker-readme.md) for the README.
These structure checks are advisory. A missing or empty README still fails
validation when the worker source changes.

Run the language suite that CI will select:

- Rust: `cargo fmt --all -- --check`, clippy, and locked tests.
- Go: `gofmt` checks, `go vet -mod=readonly ./...`,
  `go test -mod=readonly ./...`, and `make build` with `CGO_ENABLED=0`.
- JavaScript: Biome and package tests.
- Python: Ruff and pytest.

Handlers published as interface metadata must have typed request and response
schemas. Capture only observes registration; it never invokes a worker function
or external backend. Add a focused schema/catalog test for the worker and a
dedicated E2E workflow when behavior, sidecars, or external protocols need
coverage.

Give each public function a `metadata.title`: what a person calls it, where the
description is for agents. It is 1 to 40 characters on one line, without a
period, and begins with a verb ("Skip only the next run"); an event's says what
happened ("A run ended"). In Rust, test them with
[`crates/function-titles`](../../crates/function-titles/src/lib.rs), as `cron`
and `state` do in `tests/titles.rs`.

When agents call the worker and it has a console page, word their calls too:
`rowSummary` says what happened, in the right tense, and links the thing it
happened to (`ade/skills/injectable-ui.md` › Say what happened).

## Events and watches

A worker whose data can change announces it: a private
`<worker>::on-<what>` function that it calls after every change and anyone
observes. A worker that reads something a person follows also has `watch`,
`unwatch` and `watch-status`, so that a chat can be told when that one thing
needs it. [`events-and-watches.md`](events-and-watches.md) has the names, the
fields, and the rules for when a watch notifies and when it ends.

## Startup defaults and screenshots

If registration needs safe startup defaults, add `config.collect.yaml` beside
`iii.worker.yaml`. The compiler records its SHA-256 in the immutable descriptor;
release prepare reads those exact bytes from the selected source SHA and passes
the file only to the isolated interface-capture process.

When the worker has `screenshots/screenshots.yaml`, both commands above check
it against the Registry's limits (format, pixel size, file size, counts,
captions) and name each entry that fails; see [`screenshots.md`](screenshots.md).

## Release readiness

Commit the source metadata in `source.package_manifest`. The descriptor index
workflow records its version at the merged source SHA, while Release Control
selects the exact deployment target version independently. Prepare never edits
the manifest. Ensure each declared
bundle file exists, every binary target is supported, and OCI Docker inputs are
fully pinned before requesting a release.

New release policy belongs in Release Control. Do not add another tag-triggered
or repository-local release orchestrator.
