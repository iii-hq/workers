# control-plane

What is running on this machine, who started it, what it uses and what needs you.

The worker keeps one inventory of **activities** (agent sessions, workflow runs, shell jobs, browser
sessions, workers), their owners and relations, the resources they use and the items that need a person,
and one gateway to act on them (preview, then execute). It coordinates and never runs anything: each action
goes to the worker that owns the activity. It is never a required path: no worker depends on it, and
the only call a provider makes to it, admission, falls back to "go on" when it is missing.

Providers publish activities through the contract of [`crates/activity`](../crates/activity/README.md).
The worker finds them by the metadata of `<p>::activities::snapshot`, observes their events, then reads
their snapshots.

## Status of this version

This is the skeleton: the database, the configuration entry, the console page and every function of the
API are in place and answer from the (still empty) database. Provider ingestion, the command gateway,
resources, attention, admission and federation land in the following phases; until then their functions
answer an empty shape, and the command, remote and admission paths refuse with the code `not_ready`.

## Functions

All `control-plane::…`, with schemas generated from the Rust types (`src/types.rs`).

| Group | Functions |
| --- | --- |
| Inventory | `activities::list`, `::get`, `::graph`, `::history`, `::explain`, `relations::add`, `::remove`, `projects::list` |
| Control | `commands::preview`, `::execute`, `::get`, `::list` |
| Resources | `resources::summary`, `::usage`, `::reservations`, `::request`, `::release` |
| Attention | `attention::list`, `::get`, `::respond` |
| State | `providers::list`, `::snapshot`, `policies::get`, `status`, `configuration-id`, `ui-content` |
| Federation | `federation::get`, `::set`, `::view`, `::history`, `::budgets`, `remote::execute` |
| Events (private) | `on-activity-created`, `on-activity-changed`, `on-activity-finished`, `on-health-changed`, `on-resource-pressure`, `on-resources-sampled`, `on-attention-required`, `on-command-completed`, `on-federation-changed` |

`control-plane::status` is also the reference function of the "only the control plane may call this"
check that providers and `system::processes::stop` apply.

## Configuration

* `data_dir` (worker `config:` block, default `./data/control-plane`): where `control-plane.db` (SQLite,
  WAL) lives. The machine id (a UUID v4) is made on the first start.
* The `control-plane` entry of the `configuration` worker (`contract: 1`): priorities, admission classes,
  budgets (empty by default: no limit), policies (notify only by default), retention and the grants given to
  iii cloud (all off). An entry without `contract: 1` is the old control plane's and is replaced by the
  defaults at the first start, with a log line.

The first start also deletes the old worker's `summary:*` and `controller:*` keys from the `state`
worker's scope `control-plane` (best effort, once).

## Privacy

Nothing that can hold a secret is stored: no command lines beyond the executable name, environment, stdin,
output, prompts, URLs, paths, file contents or credentials.

## Development

```
cd control-plane/ui && pnpm install && pnpm build      # the console page (build.rs does it when needed)
cargo test --locked --all-features                      # III_ENGINE_WS_URL=ws://… runs tests/engine.rs
```
