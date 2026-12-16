# Harness quickstart validator

This check exercises the published installation path in an isolated temporary
home and project:

```bash
iii project init quickstart --template quickstart
cd quickstart
printf 'workers: []\n' > config.yaml
iii -c config.yaml
iii compose --engine ws://127.0.0.1:49134 --namespace default \
  --file worker-compose.yaml --up
iii call compose::add --json '{"file":"worker-compose.yaml","worker":"harness"}'
iii call compose::add --json '{"file":"worker-compose.yaml","worker":"ade"}'
```

The `quickstart` project template seeds `worker-compose.yaml` with the
namespace, engine URL, and empty `containers: {}`. Each `compose::add` then
resolves the worker's registry graph, pins every container to an exact version
in the file, and restarts the project. It accepts the legacy synchronous
`status: ok` response and, for newer CLIs, follows an admitted `status: accepted`
operation through
`compose::operation` until it succeeds. A failed, cancelled, or timed-out
operation stops the quickstart before it inspects a partially reconciled stack.

It verifies that:

- the published installer provides a working `iii` CLI;
- a clean engine starts;
- the core harness and ADE functions register;
- `ANTHROPIC_API_KEY` exposes exactly `anthropic/claude-sonnet-5-5` and
  `OPENAI_API_KEY` exposes exactly `openai/gpt-5.6-luna`;
- `ade::status` and the ADE HTTP root respond;
- a user can complete a message with Claude Sonnet 5.5, switch to GPT-5.6 Luna
  in the same chat, and complete another message without changing sessions;
- a user can create a new chat and complete a third message with GPT-5.6 Luna;
- both successful conversations survive a browser reload and reach durable
  terminal Harness states;
- in a separate chat, a user can invoke one real `shell::exec` capability,
  observe its successful Console card and exact output, and recover the same
  conversation after a reload;
- the capability call and its exact output are present in the durable session
  transcript; and
- `worker-compose.yaml` declares harness and ADE with pinned versions.

Run it locally with:

```bash
export ANTHROPIC_API_KEY='<your-anthropic-api-key>'
export OPENAI_API_KEY='<your-openai-api-key>'
make -C harness quickstart-validate
```

The machine needs `curl`, `jq`, `ffmpeg`, the `ade/web` dependencies, and
Chromium for Playwright. The validator invokes the repository's local
Playwright binary directly, so Corepack cannot silently select a different
pnpm version while the quickstart is running.
The default engine and ADE ports (`49134` and `3113`) must be available.
The CLI installer and Registry worker selectors are independent:
`III_CLI_CHANNEL` chooses `latest` or `rc` for `iii` (default `rc`; the CLI's
`next` channel is dead, and `iii compose` needs 0.23.0-rc or newer — the
validator refuses a CLI without the `compose` command). `III_WORKER_TAG` is
restricted to `latest`, so `harness`, `ade`, and their Registry dependency
graph always resolve from the stable channel before the generated compose file
pins exact versions. Release-triggered validation can still replace the one
worker under test with an explicit immutable candidate version. The old
combined `III_CHANNEL` variable is rejected to prevent a silent test against
the wrong side of the split.

After Registry resolution, the validator declares literal
`${ANTHROPIC_API_KEY}` and `${OPENAI_API_KEY}` references only on `llm-router`
and restarts the compose project. The provider values remain in the process
environment of the compose daemon and the `llm-router` it starts; the installer,
engine, CLI calls, other workers, and Playwright do not inherit them. They are
never written to the compose file or artifacts. Before installing anything,
the validator asks each provider's models endpoint once whether it accepts its
key (the headers reach `curl` on stdin, never as an argument): a refusal (HTTP
401 or 403) stops the run and names the repository secret to replace, while an
outage or a timeout only warns. `router::provider` only says a key is present,
and `provider-anthropic` answers a refused key with an empty catalog, so
without this check a revoked key looked like a missing model three minutes
later. A `router::provider::list` check then proves both providers received
their configuration before model discovery and browser validation begin.
Set `HARNESS_QUICKSTART_TRACE=1` to print only the important external commands
(`iii call compose::add` and the other `iii call` reads, installer, engine, and compose
daemon) and save the list as `commands.log`. Polling attempts, assignments,
cleanup, and other shell internals are omitted.

The CI workflow preserves `result.json`, the generated project files, sanitized
browser, terminal, and first-capability evidence, raw Playwright output, the
command trace, and the provider-switch MP4. It scans every artifact for the
literal Anthropic and OpenAI credentials before upload. Release-triggered runs
re-pin the released worker to its exact candidate version and verify the pin in
`worker-compose.yaml`.

After a successful `deploy_harness`, Release Control dispatches this check as a
child observation. Its result and MP4 are appended to the release Slack thread,
but cannot change the already successful deployment result. A manually created
quickstart operation gets its own Slack root. Slack delivery retries through the
notification outbox and does not fail the test operation.
