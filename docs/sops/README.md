# Standard operating procedures

Step-by-step guides for adding and shipping workers. On conflict with workflow
YAML, **the workflow wins** — update these docs.

| SOP | When to use |
|---|---|
| [`new-worker.md`](new-worker.md) | First read when adding any worker — naming, repo wiring, CI, release checklist |
| [`binary-worker.md`](binary-worker.md) | Scaffolding a Rust `deploy: binary` daemon (layout, functions, event functions, tests) |
| [`go-binary-worker.md`](go-binary-worker.md) | Shipping a Go binary with explicit version metadata, cross-compilation, and interface capture |
| [`configuration.md`](configuration.md) | Integrating a worker with the `configuration` worker (schema-validated, hot-reloadable, shared config). Workers on the configuration worker do not ship a `config.yaml`; the registry and console own live config. |
| [`events-and-watches.md`](events-and-watches.md) | Announcing changes as events, and letting a chat watch one thing (`on-…`, `watch`, `unwatch`, `watch-status`): names, fields, when a watch notifies and when it ends |
| [`items-for-pages.md`](items-for-pages.md) | Giving a page a list of pull requests, issues or tickets (`<worker>::items::*`): one shape for every service, with a JSON Schema and vectors for a worker in any language |
| [`trace-hidden-functions.md`](trace-hidden-functions.md) | Marking a function's spans hidden-by-default in trace UIs (`trace_hidden: true` registration metadata) — for per-turn bookkeeping and dispatch machinery that drowns timelines |
| [`injectable-console-ui.md`](injectable-console-ui.md) | The Rust worker side of injectable console UI — linking the `iii-console-ui` crate, `build.rs` freshness, `include_str!` embedding and registration in `src/ui.rs`, the hot-reload watcher, the three embedding tests. What the UI contains (slots, build driver, lint, scoped CSS, UX, tokens) lives in [`ade/skills/`](../../ade/skills/) |
| [`native-ui.md`](native-ui.md) | Shipping a worker's native app to the iii mobile and desktop app — the TSX project on `@iii-dev/native-ui`, its build and size limits, `build.rs` freshness, registering `<ns>::native-ui` with the `iii-native-ui` crate, hot reload, and tests in the QuickJS harness. The browser worker's `native-ui/` is the reference app |
| [`release.md`](release.md) | Cutting a version, re-running a failed release, troubleshooting publish |
| [`kits.md`](kits.md) | Shipping a kit (`kits/<folder>/`): raise `version` and add its `## <version>` changelog section; `publish-kits.yml` checks it on the pull request and publishes it on merge |
| [`screenshots.md`](screenshots.md) | Shipping the screenshots the Worker Store shows: `<worker>/screenshots/screenshots.yaml`, inherit and clear, the Registry's limits, how a release publishes them |

## Typical flow

1. Read [`new-worker.md`](new-worker.md) §1–§6 and pick a deploy mode.
2. Follow the language-specific scaffold:
   - Rust binary → [`binary-worker.md`](binary-worker.md)
   - Go binary → [`go-binary-worker.md`](go-binary-worker.md)
   - Node bundle → [`harness/`](../../harness/) (monorepo pattern)
3. Open a PR; CI runs per [`architecture/testing-and-ci.md`](../architecture/testing-and-ci.md).
4. Ship via [`release.md`](release.md).
