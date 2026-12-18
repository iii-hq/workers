# Publishing a kit

A kit (`kits/<folder>/`: `iii.kit.yaml`, agent profiles, skills, `README.md`,
`CHANGELOG.md`) goes to the Registry on its own, never with a worker release:
[`publish-kits.yml`](../../.github/workflows/publish-kits.yml) publishes it when
its `version` on `main` is not in the Registry yet.

## Shipping a version

1. Change the kit, then raise `version` in `iii.kit.yaml` and add a
   `## <version>` section at the top of `CHANGELOG.md`. That section is the
   version's release notes on the Registry, so the workflow refuses a version
   without one.
2. Open a pull request. **Publish kits** runs on it without publishing
   anything: the kit's tests (`tests/`, pytest), `registry check` and the
   changelog section.
3. Merge. A push to `main` that changes a kit's `iii.kit.yaml` looks at every
   kit: each one whose `version` the Registry does not hold yet is tested
   again and published with `registry publish` (tag `latest`), then read back
   from the Registry. Kits publish one at a time. Because every kit is looked
   at, a run GitHub drops from its queue (it keeps one pending run) is caught
   up by the next push's run.

A version the Registry already holds is skipped, so a re-run, or a version
someone published by hand, is never sent twice. To publish a kit's current
version again after a failure, run **Publish kits** by hand
(Actions → Publish kits → Run workflow) with the kit's folder, e.g. `app-skills`.

## What it needs

- The `REGISTRY_API_KEY` repository secret: a Registry API key of the `iii`
  organization, allowed to publish kits.
- The registry CLI, installed by the workflow at the version in
  `REGISTRY_CLI_VERSION` (for 0.10.0,
  `https://workers.iii.dev/install/registry-cli/0.10.0.sh`).

## By hand

The same steps run on a machine with the registry CLI
(`curl -fsSL https://workers.iii.dev/install/registry-cli/latest.sh | sh`,
then `registry login`): in the kit's folder, `registry publish --dry-run`, then
`registry publish`. Publish from a clean export of `main`
(`git archive origin/main kits/<folder> | tar -x -C <dir>`), never from a branch.
