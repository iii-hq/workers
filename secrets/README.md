# secrets

`secrets` keeps credentials such as provider API keys out of the files you
commit. Configuration stores a reference, which is safe to version, and the
value lives in one of two stores:

- **vault** — `secret://ANTHROPIC_API_KEY`: encrypted in a local vault. A
  pasted key goes here by default.
- **env** — `env://ANTHROPIC_API_KEY`: an environment variable, read from the
  project's env file — `.env` unless `env_file` names another, which this
  worker can also write — or, when it is not there, from this worker's own
  environment. For people who prefer keeping
  keys in `.env`, and for deploys that inject them as variables.

Either way the value is handed only to the workers you allow, such as
[`llm-router`](https://github.com/iii-hq/workers/tree/main/llm-router).
Listing, inspecting and detecting secrets returns masked hints and
fingerprints, never a value.

## Install

```bash
iii call compose::add worker=secrets
```

Compose starts the worker with its `configuration` dependency. `llm-router`
depends on `secrets`, so adding the router from the registry adds it too.
Wait for `secrets::status` to register before calling it.

## Quickstart

Find a key you already have. `secrets::detect` looks in the worker's own
environment, the project's `.env` and your login shell, and reports where it
found each name:

```bash
iii call secrets::detect --json '{"names":["ANTHROPIC_API_KEY"]}'
```

```json
{"results": [{"name": "ANTHROPIC_API_KEY", "stored": false, "sources": [
  {"kind": "dotenv", "location": "/home/me/project/.env",
   "hint": "sk-ant…9f2c", "matches_stored": false}
]}]}
```

Import it and allow the router to read it. The worker re-reads the value from
the source itself; it never passes through the caller or your shell history:

```bash
iii call secrets::import --json '{
  "name": "ANTHROPIC_API_KEY", "source": "dotenv", "consumers": ["llm-router"]
}' manager_token="$(cat ~/.config/iii/secrets/manager.token)"
```

`manager_token` proves that you, and not some worker, make the change; the
Console adds it for you. See [Who may change a secret](#who-may-change-a-secret).

```json
{"name": "ANTHROPIC_API_KEY", "ref": "secret://ANTHROPIC_API_KEY",
 "consumers": ["llm-router"], "hint": "sk-ant…9f2c",
 "fingerprint": "3f9a0c1d2e4b5a67",
 "created_at": "2026-10-02T18:04:11.532Z", "updated_at": "2026-10-02T18:04:11.532Z"}
```

Then put the reference, not the key, in the provider's configuration
(**Settings → Workers → llm-router**, stored in `./config`):

```yaml
providers:
  anthropic:
    api_key: secret://ANTHROPIC_API_KEY
```

To keep the key in `.env` instead, pass `"store": "env"`. With a value,
`secrets::set` writes `ANTHROPIC_API_KEY=…` to the project's `.env`, replacing
an existing definition in place (or an empty `# ANTHROPIC_API_KEY=`
placeholder) and leaving every other line as it was. A variable already in
`.env` is shared as it is with `secrets::access`:

```bash
iii call secrets::access --json '{
  "name": "ANTHROPIC_API_KEY", "consumers": ["llm-router"], "store": "env"
}' manager_token="$(cat ~/.config/iii/secrets/manager.token)"
```

```json
{"name": "ANTHROPIC_API_KEY", "ref": "env://ANTHROPIC_API_KEY", "store": "env",
 "consumers": ["llm-router"], "hint": "sk-ant…9f2c",
 "location": "/home/me/project/.env",
 "created_at": "2026-10-06T12:04:11.532Z", "updated_at": "2026-10-06T12:04:11.532Z"}
```

and the provider's configuration gets `api_key: env://ANTHROPIC_API_KEY`.

The Console's onboarding wizard and every key field are built on the same
calls: pasting a key calls `secrets::set`, picking a detected one calls
`secrets::import`, and keeping a variable as it is calls `secrets::access`
with `store: "env"`. Fingerprints and timestamps above are illustrative.

## References

A reference is `secret://NAME` (the vault) or `env://NAME` (the env store),
where `NAME` matches `^[A-Za-z_][A-Za-z0-9_.-]{0,127}$`; the scheme is
case-insensitive. Provider keys reuse their environment variable name:
`secret://OPENAI_API_KEY`, `env://TYPESAFE_API_KEY`. `secrets::resolve` also
accepts the bare `NAME`, as a vault secret. The two stores are separate: the
same `NAME` can be in the vault and in `.env`, and each reference reads its
own. `III_SECRETS_KEY` is reserved and cannot be stored, and no secret can be
made under a name that starts with `once.`, which [one-use
values](#one-use-values) have; one that was stored under such a name before
stays an ordinary secret.

## Where values and the key live

| What | Where | Why it is not committed |
|---|---|---|
| Encrypted values | `<data_dir>/vault.json`, default `data/secrets/vault.json` in the project | `data/` is gitignored by the project template; even if copied, every value is XChaCha20-Poly1305 ciphertext |
| Master key | `III_SECRETS_KEY` (base64, 32 bytes) when set; otherwise `${XDG_CONFIG_HOME:-~/.config}/iii/secrets/<vault_id>.key` | It never lives in the project. A `key_file` inside the project directory is refused |
| One-use values | `<data_dir>/once.json`, never `vault.json` and never another worker ([One-use values](#one-use-values)) | Beside the vault, and sealed with the same master key |
| Values another worker keeps | That worker's own store, when `backend` names one ([Worker backends](#worker-backends)); the vault keeps the record, not the value | The record holds the worker's name and its id for the value, nothing more |
| Env store values | The configured `env_file` (default `<III_COMPOSE_DIR>/.env`), else this worker's environment | `.env` is gitignored by the project template. It is plain text: the vault records only who may read each variable |
| References and settings | `./config/<entry>.yaml` | Paths and `secret://` / `env://` references only |

The vault and the key file are written atomically, owner-only (files `0600`,
directories `0700`). The key file is created the first time a value is stored.
Each value is sealed with a fresh nonce and bound to its name, so a ciphertext
moved to another record fails to open. The vault header records a check of the
key that sealed it: a different key is refused with `KEY_MISMATCH`, and a
missing key file is reported, never silently replaced. A header without that
check (written before it had one, or edited by hand) gets one only once the
key has opened a value sealed in vault.json, so a wrong key is never pinned
over values a key could open; until then `secrets::status` checks the key the same way,
without writing. A vault with no value a key could open (all kept by another
worker with `backend: worker`, or sealed values that are malformed or
truncated) has nothing to check the key against, so it opens and the first key
used is recorded; a corrupt record then fails on its own when read. If every
value a key could open is damaged, the right key cannot be told from a wrong
one and is refused too: restore `vault.json`, or, once you are sure of the key,
delete the damaged secrets (that takes no key) and store them again with their
consumers.

Back up the key file, or use `III_SECRETS_KEY` from your CI or container
secret store. Without the key, stored values cannot be recovered and must be
entered again.

`secrets::status` answers whatever state the key is in, and its `key` says
whether the vault can be used now. When it cannot, `reason` names the cause
and a `KEY_UNAVAILABLE` error ends its message with the same value, as
`(reason: inside_project)`:

| `reason` | Cause | `fix` |
|---|---|---|
| `inside_project` | The key file would sit inside the project directory | when `key_file` points inside it and the vault's default key file is outside: create that file owner-only, then point `key_file` at it (below) |
| `no_location` | No `HOME`, no `XDG_CONFIG_HOME` and no `key_file` | none: set one of them for the engine, or `III_SECRETS_KEY` |
| `missing` | The vault was sealed with a key file that is gone | none: restore the file, or set the key it was sealed with |
| `malformed` | `III_SECRETS_KEY` or the key file is not a base64 32-byte key | none |
| `no_master_key` | Nothing is stored yet; the first value creates the key file. Not a fault | none |

```json
"key": {"ok": false, "reason": "inside_project",
        "key_file": "/home/me/project/.iii/secrets.key",
        "env_var": "III_SECRETS_KEY",
        "fix": "(umask 077 && mkdir -p '/home/me/.config/iii/secrets' && set -C && openssl rand -base64 32 > '/home/me/.config/iii/secrets/8fda.key' && chmod 600 '/home/me/.config/iii/secrets/8fda.key') # then set the secrets worker's key_file to '/home/me/.config/iii/secrets/8fda.key' and restart the engine"}
```

`fix` is one shell line for the engine's host, present only when it repairs
the cause safely: the vault has never sealed a value (a new key cannot open
values sealed under another), and the vault's default key file, named
literally, lies outside the project. The line creates it in a subshell,
owner-only, and never replaces a file that exists; the key stays in that
file, not only in an environment variable. A home inside the project puts
the default file there too, so there is no `fix`: set `key_file` to a path
outside the project, or `III_SECRETS_KEY` from a secret store. `status`
reads the key without changing anything, permissions included. A key that
does not match the vault, or a key file that cannot be read, gives `ok: false`
with no `reason`.

The env store reads `.env` each time a variable is resolved, so an edit made
by hand applies at once. It never polls the file: the operating system
reports changes to the project directory (inotify, FSEvents or
ReadDirectoryChangesW), and an event naming `.env` re-reads the shared
variables and reports what changed on `secrets::on-changed`. Where the platform
cannot watch, an edit made by hand still applies on the next resolution but
is not announced. A value it writes must fit on one line; `.env` is written
atomically and left owner-only (`0600`).

## Functions

| Function | Purpose | Agents |
|---|---|---|
| `secrets::set` | Create or rotate `{name, value, consumers?, description?, store?}`; omitted `consumers` keep the current list. `store: "env"` writes the value to `.env`. Takes `manager_token` | denied |
| `secrets::compare-and-set` | Worker-only vault update `{name, expected, value, consumers?}`. `expected: null` creates only if absent; otherwise matches the exact current value. The caller must be an authorized consumer; creation requires the caller as the only consumer, or `manager_token` to name others. Existing consumers are preserved. Returns only `{swapped}`; successful writes call `secrets::on-changed` | denied |
| `secrets::import` | Store a value from `process_env`, `dotenv` or `login_shell`, re-read by the worker. With `store: "env"`, a value already in `.env` or the worker's environment is shared as it is, and one from the login shell is copied into `.env`. Takes `manager_token` | denied |
| `secrets::access` | Replace a secret's `consumers`; `[]` revokes everyone. With `store: "env"`, shares the variable, whether or not it is set yet. Takes `manager_token` | denied |
| `secrets::delete` | Delete a secret and revoke all access. With `store: "env"`, stops sharing the variable; it stays in `.env`. Takes `manager_token`, except from the only consumer of a vault secret | denied |
| `secrets::resolve` | Return `{name, value}` for `secret://NAME` or `env://NAME` to a listed consumer, or for `secret://once.<id>` once to its reader, with the same `for` | denied |
| `secrets::once::set` | Save one-use values `{request_id, reader, expires_in_s?, fields: [{name, value or from, for?, open?}]}`; returns `{refs, expires_at}`. Takes `manager_token` | denied |
| `secrets::once::status` | What became of a `{request_id}`: `{state, refs?, expires_at?}`, never a value | denied |
| `secrets::once::forget` | Remove the values of a `{request_id}` that nobody has read, or refuse them if they arrive later; returns `{forgotten}`, whether that changed anything | denied |
| `secrets::once::handed-out` | Which saved secrets went to a worker once: `{handed_out: [{name, ref, worker, at}]}`, for each the last ten times, the newest first | denied |
| `secrets::once::on-handed-out` | Private: the worker calls it with `{name, ref, worker, at}` after a worker read a saved secret that the person let it have once | denied |
| `secrets::backend-references` | Current item references for the configured backend worker alone | denied |
| `secrets::get` / `secrets::list` | Metadata: `ref`, `store`, masked `hint`, `fingerprint` (vault), `location` (env), `consumers`, timestamps, last resolver, `created_by` for a secret a worker created for itself. `get` takes `store` too | allowed |
| `secrets::status` | Vault path, key source (`env` or `file`) and key path, count, vault format version, the `.env` the env store uses and how many variables it shares, and the master key's health as `key {ok, reason, key_file, env_var, fix}` (below), and where the manager token is as `manager {token_source, token_file}` | allowed |
| `secrets::detect` | Where existing values of the given names are, with masked hints and whether each equals the stored value | approval |
| `secrets::on-changed` | Private: the worker calls it with every change event (below); other workers observe it | denied |

`secrets::resolve` errors with `INVALID_REFERENCE`, `SECRET_NOT_FOUND` or
`SECRET_FORBIDDEN`. For `env://NAME`, a variable shared with nobody (or not
with the caller) is `SECRET_FORBIDDEN`, and one that is shared but not set is
`SECRET_NOT_FOUND`. A one-use value adds `SECRET_USED` and `SECRET_EXPIRED`,
and saving one `ONCE_EXISTS` and `ONCE_FULL`. Other codes are
`INVALID_REQUEST`, `SOURCE_NOT_FOUND`
(import), `KEY_UNAVAILABLE`, `KEY_MISMATCH`, `VAULT_ERROR`, `DECRYPT_FAILED`,
`CALLER_LOOKUP_FAILED`, and with a worker backend `SECRET_BACKEND_UNAVAILABLE`,
`BACKEND_AUTH_FAILED` and `BACKEND_ERROR`. No error message contains a value. Schemas are
available through `iii call <function> --help`.

Every function above except `secrets::on-changed` and
`secrets::once::on-handed-out` is registered with `observable: false`: observing one fails with
`NOT_OBSERVABLE`. An observer would get a copy of each input and output, a value
or a key pasted into any other field.

The "Agents" column is the default in
[`iii-permissions.yaml`](https://github.com/iii-hq/workers/blob/main/secrets/iii-permissions.yaml).
The Console calls these functions on the person's behalf.

## Access scope

`consumers` lists the worker names allowed to resolve a secret. An empty list
admits nobody, which is the default for a new secret. The same holds for the
env store: an `env://NAME` reference resolves only for the workers its grant
lists, never for every worker that asks. The caller is the
connection the engine names in the invocation's `caller`, outside the payload,
mapped to its worker name through `engine::workers::list`. A caller id inside
the payload is ignored, a request that is not a JSON object is
`INVALID_REQUEST`, and a call an observer makes has no caller. A worker
registered in another namespace never matches, even with the same name. Each successful resolution records
`last_resolved_at` and `last_resolved_by`.

## One-use values

For a value one worker needs once, such as a token for a single command.
`secrets::once::set` saves it and answers with a reference, the reader
resolves that reference, and the value is gone:

```json
{"request_id": "b3b1c0de-6d1f-4c1e-9a57-0f6f2f8f4a10", "reader": "ide",
 "expires_in_s": 3600,
 "fields": [{"name": "token", "value": "…",
   "for": {"command": "npm", "args": ["publish"], "cwd": "/home/me/project"}}]}
```

```json
{"refs": {"token": "secret://once.5f0c1e9a7b3d4c2e8a6f1b0d9c7e5a31"},
 "expires_at": "2026-12-24T19:04:11.532Z"}
```

- **One reader, one purpose.** Only the worker named in `reader` gets the
  value, and only when `secrets::resolve` brings the same `for` as its field,
  compared as JSON; left out (or `null`) when saving, it must be left out there
  too. Anything else is `SECRET_FORBIDDEN` and does not use the value up. For
  any other secret, `secrets::resolve` ignores `for`.
- **Once.** The file is saved without the value before the value is handed
  out; if it cannot be written, the call fails and the value stays. If it was
  written but the folder cannot be synced, the call fails too and the value is
  gone. Of two calls at once, one gets the value and the other `SECRET_USED`.
  A reader that loses the answer cannot ask again.
- **Open text.** A field with `open: true` holds something that is not secret,
  such as a user name: `secrets::resolve` answers `open: true` with it, and
  leaves `open` out for everything else. With every one-use value it answers
  `once: true`, so that a reader knows that it can't read it again.
- **A saved secret.** In place of `value`, a field can have
  `from: {name, store?}`: a secret that `secrets::list` has. The reader gets its
  value once, as it is when it reads it, and becomes no consumer. It needs a
  `for`: without one, whatever the reader runs would get it. Who the
  consumers are makes no difference: the person's choice counts. Only the name is
  kept until then, so there is no copy. A secret that a worker made for itself is
  refused, where `created_by` says so; one from before 0.2.7 doesn't. If the
  secret was deleted meanwhile, or a variable is no longer shared, the answer is
  `SECRET_NOT_FOUND`, also when there is a new one under the name. To take a
  choice back, use `secrets::once::forget`. If the worker that keeps the value
  can't be reached, the answer is `VAULT_ERROR`, the log says why, and the
  reference stays good. When and to which worker a secret
  went is written down before the value is handed out, the last ten times;
  `secrets::once::handed-out` says it, and `secrets::once::on-handed-out` is
  called. Neither the reader's answer nor the metadata says that a value was a
  saved one.
- **For a time.** `expires_in_s` is 1 to 86400 seconds, 3600 by default. After
  that the answer is `SECRET_EXPIRED` and the value is erased, at the next
  start if the worker was off.
- **`request_id`** (`^[A-Za-z0-9_-]{16,128}$`) is chosen by the caller and
  works once, also after its values were read or forgotten: a second save is
  `ONCE_EXISTS`. Make it at random: any worker that knows it can ask what became
  of the request and forget it. After a lost answer, `secrets::once::status` says whether the
  first one arrived: `saved`, `used`, `expired`, `forgotten` or `unknown`. A
  request is known until a day after its time is up.
- **Forgotten first.** `secrets::once::forget` for a `request_id` nothing was
  saved under yet marks it as `forgotten` for 24 hours, so a save that lands
  after it is `ONCE_EXISTS`. At most 1024 such marks are kept; one more drops
  the oldest. They take no room from requests.
- **Limits.** 1 to 8 `fields` (names `^[A-Za-z_][A-Za-z0-9_]{0,31}$`), each
  value 1 byte to 64 KB and kept as typed, each `for` at most 16 KB, and 256
  requests whose time is not up (`ONCE_FULL`).

The values and their `for` are sealed in `<data_dir>/once.json` with the
vault's master key, each bound to its id. A typed value has no hint and no
fingerprint, is in no list, calls no `secrets::on-changed`, and is never sent
to a [worker backend](#worker-backends); of a saved secret only the name is
there. While one waits to be read, a missing
key file is reported and no other one is made. If the file as a whole can't be
read, every call that needs it fails with `VAULT_ERROR` and the file is left as
it is; move it aside to start with an empty one. If a single value is damaged,
only reading that one fails (`DECRYPT_FAILED` or `VAULT_ERROR`): leave the file,
the others still work. The vault is not affected. Pointing `data_dir` elsewhere
leaves the values in the old folder, as it does the vault: they are erased when
the worker uses that folder again.

## Who may change a secret

A worker writes only its own secrets, with `secrets::compare-and-set`: it
creates one with itself as the only consumer, and may delete a vault secret it
is the only consumer of. Any other change takes the **manager token** in
`manager_token`: storing, importing or sharing a secret, deleting one,
creating one for other workers, and saving a one-use value. Without it the answer is `SECRET_FORBIDDEN`,
so a worker cannot add itself to a secret's consumers and then resolve it, nor
give another worker a value of its choosing.

The token is the content of `manager.token` in
`${XDG_CONFIG_HOME:-~/.config}/iii/secrets`, next to the key files, created
(0600) when the worker starts. `secrets::status` says where it is. Whoever can
read that file can read the master key too, so it gives nobody new power.
Delete the file to replace the token; no restart is needed.

- **The Console** needs nothing: the `ade` worker reads the file and adds the
  token to the page's calls. `harness-tui`, `mcp-server`'s `iii_secret_store`
  and `tailscale` read it too.
- **A terminal** passes it, as in [Quickstart](#quickstart). Arguments are
  visible to other users of the machine while the command runs; on a shared
  one, put the token and the value in `III_CALL_DEFAULTS`
  (`iii call --help`).
- **Programs that cannot read the file**, because they run on another machine
  or in another container, get the token as `III_SECRETS_MANAGER_TOKEN` (at
  least 32 characters). Set the same value for this worker, which then uses it
  instead of the file.

A secret a worker created for itself carries `created_by`. Nobody can write
into it or share it with more workers, token or not: the worker could have
taken the name before you stored a key under it. Delete it first, or use
another name. Every check is made on the secret as it is under the vault lock.

## Detection sources

| `kind` | Reads |
|---|---|
| `process_env` | The `secrets` worker's own environment |
| `dotenv` | `<III_COMPOSE_DIR>/.env` (`KEY=VALUE`, comments, `export`, single or double quotes, inline ` #` comments) |
| `login_shell` | `$SHELL -ilc` printing a marker and `env -0`, with stdin closed, stderr discarded and a 4 s limit. The shell runs in its own session, with `III_RESOLVING_ENVIRONMENT=1` set so a shell profile can skip slow setup |

A source that is missing, broken or slow contributes nothing; it never fails
the call. Only the requested names are kept from a source, and only masked
hints leave the worker. Login-shell detection is Unix-only.

## Observing changes

| Function | Args | Delivery | Called when |
|---|---|---|---|
| `secrets::on-changed` | none; filter on `input.name` or `input.ref` | iii delivers each call to every observer whose filters match, fire-and-forget | A secret is created, rotated, deleted or its consumers change; for the env store, also when an edit to `.env` sets, changes or removes a shared variable |
| `secrets::once::on-handed-out` | none; filter on `input.name` or `input.ref` | the same | A worker read a saved secret that the person let it have once. The secret is the same as before, so its consumers have nothing to load again |

Both are private: only this worker calls them, and any worker may observe them.
Their handlers return the event they are called with, for `secrets::on-changed`:

```json
{ "name": "ANTHROPIC_API_KEY", "ref": "secret://ANTHROPIC_API_KEY",
  "action": "created", "fingerprint": "9f2c…", "updated_at": "2026-10-29T12:00:00Z" }
```

`action` is `created`, `rotated`, `deleted` or `access_changed`. `ref` names
the store (`secret://NAME` or `env://NAME`); env store events carry no
`fingerprint`. The event never carries a value: a target that needs the new
value calls `secrets::resolve`.

Select secrets with filters: `input.name` for a name in both stores,
`input.ref` for one store. Without filters, an observer receives every change.

```rust
use iii_sdk::{Capture, Source};
use serde_json::json;

iii.observe(
    Source::function("secrets::on-changed")
        .filters(json!({ "input.ref": { "$eq": "secret://ANTHROPIC_API_KEY" } }))
        .capture([Capture::Output]),
    "my-worker::on-secret-change",
);
```

```typescript
iii.observe(
  {
    function_id: 'secrets::on-changed',
    filters: { 'input.name': { $in: ['OPENAI_API_KEY', 'ANTHROPIC_API_KEY'] } },
    capture: ['output'],
  },
  'my-worker::on-secret-change',
)
```

## Keeping values out of observers and traces

The `secrets::*` functions above refuse observers, but the function that
*calls* them does not unless you say so. A function is observable by default,
and for an observable function:

- every observer that captures `input` or `output` gets the call's payload;
- the engine stores the payload in the call's trace span, as the
  `iii.invocation.input` and `iii.invocation.output` events (attribute
  `iii.payload.json`). Traces are kept for the configured trace retention
  (`trace_storage.retention_seconds`, 30 days by default), and nothing redacts
  them.

So a `myapp::connect-stripe { api_key }` that passes the key on to
`secrets::set` leaks it, even though `secrets::set` itself does not. A
non-observable function's span carries no payload events.

Register every function whose input or output can hold a credential with
observable off:

```rust
iii.register_function(
    "myapp::connect-stripe",
    RegisterFunction::new_async(handler).observable(false),
);
```

```typescript
iii.registerFunction('myapp::connect-stripe', handler, { observable: false })
```

```python
iii.register_function("myapp::connect-stripe", handler, observable=False)
```

Better still, keep the value out of your function entirely:

- When the key is already in the environment, `.env` or the login shell, call
  `secrets::import`. This worker reads the value from the source itself, so
  only the name passes through your function.
- Pass references (`secret://NAME`, `env://NAME`) between functions, never
  values. A consumer resolves the reference with `secrets::resolve` when it
  needs the value.
- Do not echo the value in an error message or a returned object. Return the
  reference, or the masked `hint` that `secrets::set` returns.

## How llm-router uses it

`llm-router` depends on this worker. A provider slice whose `api_key` is
`secret://NAME` or `env://NAME` makes the router resolve it through
`secrets::resolve` instead of reading a literal key. Add `llm-router` to that
secret's consumers. The router caches the value, observes `secrets::on-changed` to
refetch it and refresh that provider's model list (an edit to `.env` included),
and reports `credential_source: "secret"` with `credential_ref` (and
`credential_error` when it cannot resolve) in `router::provider::list`.
Other workers can adopt the same pattern, for example `judge-typesafe` with
`secret://TYPESAFE_API_KEY` (it reads `secret://` references only for now).

## Configuration

```yaml
data_dir: data/secrets   # vault folder; relative paths resolve against the project
key_file: null           # master key file; absolute or ~/, outside the project
env_file: .env           # the env file env:// references read and the console writes
# backend:               # where new vault secrets keep their values; absent: vault.json
#   provider: worker
#   worker: vault-keeper # serves vault-keeper::secrets::put, get, delete
#   timeout_ms: 8000     # per forwarded call, 1000 to 9000 (a compare-and-set's whole budget)
```

Every Compose namespace has its own `secrets` entry (`<namespace>-secrets`),
so each environment or namespace can keep its keys in its own env file. Set it
in that entry's file, `./config/<namespace>-secrets.yaml` (an edit applies
without a restart), with `iii call configuration::set`, or per container in
`worker-compose.yaml` (the ADE has no settings form for this worker yet):

```yaml
containers:
  secrets:
    worker: package://secrets
    config_override:
      env_file: .env.staging
```

`env_file` is relative to the project unless it is absolute or starts with
`~/`. A missing file is not an error: references then read this worker's
environment, and the first key saved through the console creates the file
(owner-only). Pointing `env_file` at another file takes effect at once: the
worker follows the new file, and every shared variable whose value differs
there is reported on `secrets::on-changed`, so consumers stop using the old
file's values. Keep every env file out of Git (the project template ignores
`.env` and `.env.*`).

`III_SECRETS_KEY` overrides `key_file`. The worker reads it once at startup
and removes it from its own environment, so shells started by `secrets::detect`
do not inherit it.

## Worker backends

With `backend: {provider: worker, worker: <name>}`, a new vault secret's value
is kept by that worker instead of in `vault.json`: a password manager, a cloud
secret manager, anything a worker can reach. `secrets` keeps the record (name,
`consumers`, `hint`, `fingerprint`, last resolver), so `secret://NAME`, every
`secrets::*` function, the consumer check, `secrets::on-changed` and the
Console's key forms work as before. `get` and `list` show the worker as
`backend`, and never call it.

- **A secret stays where it was created.** Changing `backend` applies to secrets
  created from then on; a rotation (`set`, `compare-and-set`, `import`) writes
  to the worker that already holds the value.
- **A write never overwrites a live item.** Every value, a rotated one
  included, goes to a new item. The record moves to it only once the vault
  has saved it; until then the old item stays live, so a write that fails,
  or that the worker finishes after `timeout_ms`, can leave only an item no
  record points at, never change the value a secret resolves to.
- **The vault file.** A worker-held record has empty `nonce` and `ciphertext`
  and a `backend: {worker, reference}`; the master key still fingerprints every
  value. While any record is worker-held the file is written as version 2,
  which an older `secrets` refuses rather than loading it and dropping those
  records' `backend` on its next write. Without one it stays version 1, byte
  for byte as before.
- **Dropping items.** Removing a secret drops its record first; a rotation
  saves the record that points at the new item first. Then the old item is
  dropped, in the background after the commit, not ordered against the reply:
  the reply and `secrets::on-changed` wait for no worker. Before it is
  dropped, the vault's directory is synced, so the saved record survives a
  crash; when that sync fails, the old item is left in the backend and logged
  (name, worker, code) instead. Windows cannot sync a directory, so there
  every item a rotation replaces or a delete removes is left in the backend's
  own store, and logged, for you to remove there. When the vault cannot save
  a record, the new item is dropped instead and the old one kept, and the
  caller gets the vault's error. A worker that cannot drop an item is logged
  (name, worker, code), and the secret is gone, or rotated, either way.
- **No worker is called while the vault lock is held.** A write (`set`,
  `import`, `compare-and-set`) reads the record under the lock, releases it,
  asks the worker, then takes the lock again to commit, so a slow worker
  delays only the calls for its own secrets. `set` and `import` apply to the
  record as it is by then: of two writes of a secret, the last to commit
  wins, and one that races a delete creates the secret again.
  `compare-and-set` commits only if the record still points at the item it
  compared and the caller is still a consumer; otherwise it answers
  `swapped: false`, so of concurrent swaps one wins. When the vault no longer
  keeps the value with the worker it asked by the time it commits (a reload
  changed the vault or `backend`, or the secret was made elsewhere
  meanwhile), a write starts over, three tries in all, a `compare-and-set`
  only within its budget; then it answers `SECRET_BACKEND_UNAVAILABLE`. An
  item written for a write that does not commit is dropped in the
  background, unless a record points at it. A value the vault keeps is
  sealed and committed under one lock, as before.

A backend serves three functions, each registered `observable: false` with
`III_DISABLE_TRACE_PAYLOADS=1` on its process, and answers only the worker
named `secrets` in its namespace (by the engine-stamped caller, as `resolve`
checks a consumer). A `reference` is never reused for another item, even after its item is
dropped: `secrets` reads without its lock, and a reused id could answer with
another secret's value. A `put` that answers with a reference the vault
already uses is refused (`BACKEND_ERROR`, `INVALID_REPLY_REFERENCE`) and
nothing is saved. `timeout_ms` (1000 to 9000, default 8000) bounds each call
forwarded to the backend; the vault lock is only ever held for local work.
For `compare-and-set` it is the whole budget: its waits for the lock, the
read it compares against and the write share one `timeout_ms`, counted from
when the request comes in, so looking up the calling worker counts too, and
each is given only what is left. Until the record is read, the wait for the
lock is bounded by the configured worker's `timeout_ms`, or with none
configured by the default, 8000, while the vault holds a value a worker
keeps (or has not been read yet). When the time runs out, or less is
left than the write needs, the call answers `SECRET_BACKEND_UNAVAILABLE`
without starting the write. What a write needs is a guess: as long as the
read took, or for a create, with nothing to read, half of `timeout_ms`,
1000 ms at most either way. A write that times out all the same may still
be finished by the backend, and leaves an item no record points at, which
only the backend's own store lists. Local work, such as saving the vault
after the write, is not counted, and looking up the caller gives up after
5000 ms on its own, so with the cap of 9000 a compare-and-set answers a
caller that waits 10 seconds, such as `provider-openai-codex`'s credential
store, in time unless the disk stalls.
A backend takes its own credentials at startup.

| Function | Request | Reply |
|---|---|---|
| `<worker>::secrets::put` | `{name, value}`; always creates an item, never writes over one | `{reference}`, its own id for the new item |
| `<worker>::secrets::get` | `{name, reference}` | `{value}`; refuses a `reference` whose item is not `name`'s |
| `<worker>::secrets::delete` | `{name, reference}` | `{deleted}`, a boolean; `false` for an item already gone |

**Checking for unused items.** Only the configured backend worker in the
same namespace can call `secrets::backend-references` with `{}`. It returns
`{"references": [...]}` with just the current references to that worker's
items. This internal function refuses observers. If `vault.json` is missing
when the call reads it, or the index cannot be verified, the call fails.
The error says what to fix without naming a path or a secret; when the file
cannot be loaded or a record is incomplete, the `secrets` log has that detail.
Treat any error as an unknown result.

At startup, `secrets` can create an empty vault if `vault.json` is missing.
If the original file was lost or its volume was not mounted at startup,
the call can return `{"references": []}` even if the original vault
referenced backend items. A write in progress can also commit a reference
after this snapshot. Never delete an item just because its reference is
absent, even if the list is empty.

Before every call, `secrets` checks who would receive it:
`engine::functions::info` must name the worker `backend` names, and
`engine::workers::info` must list a connected worker registered under exactly
that name, in `secrets`' own namespace, with the function among its own;
otherwise nothing is sent. A put or get then fails with
`SECRET_BACKEND_UNAVAILABLE` and writes no record; a delete, whose record is
already removed, leaves the item in the backend and logs it. This stops a
connection that registered the
backend's function ids without that worker's name (on iii 0.27.1 the engine
otherwise names the id's first segment as its worker); it does not stop a
process that registers under the backend worker's own name while the real one
is down, nor a change of host in the milliseconds between the check and the
call, which includes the moment the real worker disconnects: the engine still
lists it then while another connection may already have taken its function
ids. A backend worker named `iii-cli:…` is refused, since the engine lets any
number of connections use such a name.

The lookups count against the call's `timeout_ms`. A put or get is not sent
once they took half of it or more, since it could time out and still land. A
delete is sent with whatever is left, since its record is already removed;
only when nothing is left is it not sent, and the item is left and logged.

A failure is the reply `{"error": {"code", "message"}}`. `BACKEND_AUTH_FAILED`
passes through as itself; any other code becomes `BACKEND_ERROR`. Its
`inner_code` is the backend's code only for `SECRET_NOT_FOUND` (the record
exists, or is being made, so a missing item is the backend's to have lost),
`CALL_FAILED` and `TIMEOUT`; any other code, thrown or replied, is
`UNRECOGNIZED`. A reply without the field the table names, or a `put` that
answers with a reference the vault already uses, is `secrets`' own
`INVALID_REPLY_REFERENCE`, `INVALID_REPLY_VALUE` or `INVALID_REPLY_DELETED`,
which a backend cannot send. No other code, and no
`message`, is ever passed on, since either could quote a value. A function no
worker serves, or a call that times out, is `SECRET_BACKEND_UNAVAILABLE`,
checked on every call, so the secret is usable again as soon as the worker
registers.

## Limits

This first version is a local protected store, not a hardware-backed vault.

- With a worker backend, no `secrets::*` call holds the vault lock while a
  worker answers: writes and resolves ask it without the lock, and dropping
  an item (a delete, a replaced item) runs in the background after the
  commit. A secret kept by a worker other than the one `backend` names now is
  called with the default `timeout_ms`, 8000. `compare-and-set` compares
  against the value the backend returns, so an edit made in the backend's own
  store between that read and the write is not detected. There is no move
  of an existing secret between backends yet.
- Items no record points at can be left in a backend's own store: one a
  write created after `secrets` stopped waiting for it (`timeout_ms`), one
  whose drop failed or was cut short by a restart, and one created for a
  write the vault could not save whose drop failed too, and on Windows every
  item a rotation or delete replaced. `secrets` never reads
  them, and does not find or remove them later; clean them up in the
  backend's own store.

- The env store is as protected as `.env` is: plain text, readable by your
  user account. Its grants decide who may resolve a variable over the engine,
  not who can read the file. Use the vault for keys that should be encrypted
  at rest.

- Anyone who can read both the vault and the key file can decrypt every
  value. By default that is your own user account and root. File permissions
  are the only barrier, and they are not narrowed on Windows.
- Consumer identity is a worker name. Any process that can connect to the
  engine and register as `llm-router` in this namespace while the real router
  is not connected is treated as the router.
- The manager token keeps a worker that only calls functions from changing
  secrets that are not its own. It does not stop a program that can act as you:
  one that reads your files, opens the ADE's own address, or runs in the
  Console's page. Any consumer of a shared secret can still rotate it for all
  of them with `secrets::compare-and-set`.
- A one-use value is handed out once from the file as it is. Putting an older
  copy of `once.json` back brings back what it held, until its time is up, and
  so can a power cut where the platform cannot sync a directory (Windows).
- One-use values need one `secrets` process per folder: run no second one on
  the same `data_dir`.
- The time of a one-use value goes by the computer's clock. If the clock is set
  back before the time is up, a value nobody has read waits that much longer.
- `backend` and the paths are settings: whoever can call `configuration::set`
  on the engine can point new values at another worker or folder.
- `III_SECRETS_KEY` stays readable in the process table entry for the
  worker (`/proc/<pid>/environ`) by the same user, even after the worker
  removes it from its environment.
- A resolved value is plaintext in the consumer's memory and crosses the
  local engine connection. This worker turns off the SDK's payload capture in
  traces for its own handlers, and every `secrets::*` function but
  `secrets::on-changed` and `secrets::once::on-handed-out` refuses observers (`NOT_OBSERVABLE`), which would get
  a copy of each input and output: a value, or a key pasted into another
  field. Follow changes by observing `secrets::on-changed`, whose events never
  carry a value. Each consumer is responsible for not logging
  the value it receives.
- There is no master-key rotation or OS keychain integration yet. Rotate an
  individual secret with `secrets::set`.
