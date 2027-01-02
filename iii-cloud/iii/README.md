# iii-cloud, in iii

The worker of `../src`, with the same ids, settings, records and errors. **It is not whole yet**: nothing runs the project on this
machine, and logs, hand-offs, alerts and the pages are missing. Keep using the worker in Rust until they are there. It was checked and
its tests pass; it has never run with an engine, `shell`, GitHub or iii cloud.

`./build.sh` first: it copies what is embedded from the original (`skills/plan-codes.md`, and the pages once they are built).

There: `connect`, `disconnect`, `status`, `folders`, `clone`, `project::*`, `environments::options`, `api`, `api::write`, `check`,
`check::get`, `secret`, `secret::provide`, `secret::generate`, `values`, `values::save`, `values::skip`, `problem::skip`,
`override::choose`, `deploy`, `watch`, `propose`, `promote`, `state::reset::dismiss`, `on-change`, `on-config-change`.

Not there, and not registered:

- `check::read`, `check::cancel`: they are about the run here.
- `config::import`, `version::changes`, `version::file`, `site::preview`.
- `auto::*`, `handoff`, `handoff::*`, `handoffs`, `agent::*`.
- `logs::*`, `stream::*`, `on-log`, `on-stream`, `alerts`, `alerts::dismiss`.
- `identity-iii-cloud::token`, `identity-iii-cloud::verify`.
- `ui-content` and the native pages: the original's `dist` folders are empty here, so there is nothing to embed.

## What is missing in what is there

- `check` runs nothing: `run: true` and `force: true` are refused (NOT_IN_THIS_VERSION). So `ready` is never true, and `deploy` goes by
  `deployable`.
- `check` does not look for SDK_TOO_OLD, RUN_COMMAND_NOT_IN_IMAGE, RUNTIME_LOCK_MISSING, RELEASE_IN_CI, OLD_ATTEMPT_COMMITS,
  BROUGHT_FILES and BROUGHT_FILES_COMMIT, nor for files that a run left. The page's check does not bring the copy up to the person's
  folder first. iii cloud's own plan is read whole.
- `check` and `values` do not read the names of a committed `.env.example`.
- `deploy` does not switch an environment to another compose file: refused (NOT_IN_THIS_VERSION) before anything changes.
- `status`: no `handoff_brief`, no `check_baseline`, an empty list for production. Hand-offs are shown as the worker in Rust last
  wrote them.
- `project::forget` refuses while an agent works on the project: it can't stop the agent.

## What is different

- `api` refuses the log routes (`/logs`, `/events`, `/diagnoses`) to anybody but the person: PERSON_ONLY. Its description says so.
  Variables and configuration are answered with the secrets hidden, and more is hidden than in the original.
- When a `.env` of the project can't be read, an agent gets no log line of a deployment.
- An env file that is a pipe (1Password's) is never opened. `values` names it in `unopened`, also without `unasked`.
- Deployments are followed by asking every 5 s (3 s right after a push), not by iii cloud's event stream. The line about a missing
  route is looked for in the logs.
- `values::save` writes one value after another; the original writes four at once.
- `environments::options` is empty for an agent. The teams are asked one after another, 8 seconds each.
- Calls go over HTTP only, and not first through `/_iii/ws`. A redirect is answered as it is, and not followed.
- A record leaves out a field that has no value. The original writes `null`.
- `state.json` is readable by its owner only.
- `--config`, `--url` and `--manifest` are not read: the settings are the entry `iii-cloud` of `configuration`.
