# iii-cloud, in iii

The worker of `../src`, with the same ids, settings, records and errors. **It is a first part: most functions are not there yet.**
Keep using the worker in Rust until they are.

There: `connect`, `disconnect` (and a sign-in that goes on after a restart), `environments::options`, `api`, `api::write`,
`state::reset::dismiss`, `on-change` (kinds `connection` and `check`) and `on-config-change`. `state.json` is the same file: sections
that nothing here reads stay as they are.

Not there yet, and not registered:

- `status`, `folders`, `clone`, `project::*`, `check` and `check::*`, `secret` and `secret::*`, `values` and `values::*`,
  `config::import`, `problem::skip`, `override::choose`.
- `deploy`, `auto::*`, `promote`, `version::*`, `propose`, `watch`.
- `handoff`, `handoff::*`, `handoffs`, `agent::*`.
- `logs::*`, `stream::*`, `on-log`, `on-stream`, `alerts` and `alerts::dismiss`, `site::preview`.
- The pages (`ui-content`, `native-ui`): they need `status`.
- `identity-iii-cloud::token` and `identity-iii-cloud::verify`.

What is different:

- `api` refuses variables, configuration and log routes (PERSON_ONLY) to anybody but the person. The original answers them with the
  secrets hidden. Its description says so.
- `environments::options` is empty for an agent: hand-offs are not there. The teams are asked one after another, 8 seconds each.
- Calls go over HTTP only, and not first through `/_iii/ws`. A redirect is answered as it is, and not followed.
- A call that came from an observer, or from a caller with no name, may not do what is the person's. The original looks up who made
  the observer.
- A record leaves out a field that has no value. The original writes `null`.
- An input that does not fit, or has a field nobody knows, is refused with the language's own error, and not with INVALID_REQUEST.
- `state.json` is readable by its owner only.
- `--config`, `--url` and `--manifest` are not read: the settings are the entry `iii-cloud` of `configuration`.
