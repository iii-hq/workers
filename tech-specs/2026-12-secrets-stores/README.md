# Where `secrets` keeps values: backends behind the vault

Status: proposed 2026-12-08. The design only; the code follows in its own pull requests.

The `secrets` worker keeps each vault secret's value encrypted in `vault.json`
(`secrets/src/vault.rs`, `SecretRecord.nonce` and `ciphertext`). A team that
already keeps credentials in a password manager or a cloud secret manager
(1Password, Bitwarden, HashiCorp Vault, AWS Secrets Manager, GCP Secret
Manager) has to copy each value in, and keep the copies in step by hand. This
proposes a seam so a value can stay where it already lives, while everything
workers and the console rely on stays as it is.

"Backend" here means where a vault secret's value is kept. It is not the
existing `store: "vault" | "env"` of the `secrets::*` requests, which this
proposal leaves alone.

## Why

- **Two copies drift.** A key rotated in the password manager keeps the old
  value in `vault.json` until someone notices; a token a worker refreshes with
  `secrets::compare-and-set` never reaches the password manager.
- **What workers use is already right.** Workers hold `secret://NAME`;
  `secrets` resolves it for the consumers listed on the secret and announces
  changes on `secrets::on-changed`. None of that needs to know where the bytes
  are.

## Shape

The hub-and-provider pattern of `judge` / `judge-<provider>` and
`llm-router` / `provider-<id>`:

```text
worker ──secrets::resolve──▶ secrets ──secrets::backend::<id>::get──▶ secrets-<id>
                             (names, consumers, hints,              (holds the value,
                              caller checks, events)                 talks to the manager)
```

- `secrets` keeps what it owns today: names, references, consumer lists, the
  masked `hint` and the `fingerprint` (a hash keyed by the master key, so the
  master key stays), `last_resolved_by`, `get`/`list`/`detect`, the
  `on-changed` event and the console's forms.
- A backend is a worker `secrets-<id>` that registers the functions below,
  like any other worker; it can live in this repository beside `judge-*` and
  `provider-*`, or anywhere else.
- `file` is today's `vault.json` encryption and stays the default. The env
  store (`env://NAME`) is not affected.

## Configuration and discovery

- **Discovery, as `llm-router` does it.** A backend calls
  `secrets::backend::register {id}` when it starts and gets a token; `secrets`
  lists registered backends in `secrets::status` and in its settings form, as
  `judge` lists its running providers.
- **One new setting:** `backend` (default `file`), the backend new secrets go
  to. Each secret records its own backend, so switching the default affects
  only new secrets, and moving one is explicit:
  `secrets::backend::move {name, to}` (a manager's call, like `access`).
- **Per record:** `SecretRecord` gains optional `backend` and `backend_ref`
  (opaque to `secrets`), and `nonce`/`ciphertext` become optional for records
  whose value lives elsewhere. That changes the file's shape, so
  `VAULT_VERSION` goes to 2; a worker that only knows version 1 already refuses
  a newer file rather than misreading it.

## The backend contract

Each `observable: false`, with `III_DISABLE_TRACE_PAYLOADS=1` on the process,
as `secrets` does:

| Function | Request → response |
| --- | --- |
| `secrets::backend::<id>::get` | `{name, backend_ref}` → `{value, version}` |
| `secrets::backend::<id>::put` | `{name, value, backend_ref?, expected_version?}` → `{backend_ref, version}`; refuses when `expected_version` no longer matches |
| `secrets::backend::<id>::remove` | `{name, backend_ref}` → `{removed}` |
| `secrets::backend::<id>::status` | `{}` → `{ready, reason?}`, `reason` a fixed code (`unauthenticated`, `unreachable`, …), never free text that could name an account or a vault |

And one function of `secrets`'s:

| Function | Request |
| --- | --- |
| `secrets::backend::changed` | `{name, token}`: a value changed on the backend's side |

On `changed`, `secrets` checks that `token` is the token of the backend that
holds `name`, calls `get`, recomputes `hint` and `fingerprint`, and emits
`secrets::on-changed` with action `rotated` only when the fingerprint changed.
A worker that is not that backend cannot make consumers refetch.

## Rules

- **Only `secrets` calls a backend's `get`.** A backend checks the
  engine-stamped caller is the worker `secrets` in its namespace, as
  `secrets::resolve` checks a consumer (`secrets/src/access.rs`). It inherits
  that check's limit: whoever registers as `secrets` while it is down passes.
  The check could be a small shared crate rather than written in each backend.
- **`secrets` decides who may read.** Consumer lists, caller checks and
  `last_resolved_by` stay in `vault.json`; a backend never learns the consumer.
- **Remote calls run outside `secrets`'s lock** (the single `State` mutex in
  `src/store.rs`), with a timeout, so a slow backend stalls only the calls that
  need it.
- **`compare-and-set`** reads with `get` and writes with `put` and the
  `expected_version` from that read, so a change made in the password manager
  between the two is refused like any other lost race.
- **Errors.** One new code, `SECRET_BACKEND_UNAVAILABLE` (backend not
  registered, not ready, or timed out). A missing item maps to
  `SECRET_NOT_FOUND`, a refusal to `SECRET_FORBIDDEN`; a backend's own message
  is never passed through.
- **Delete order.** `delete` removes the record, then calls `remove`; a failed
  `remove` is logged with the name and the backend, and leaves an orphaned
  item rather than a secret that resolves to nothing.
- **Agents.** The new ids are added to `iii-permissions.yaml` as denied, like
  the rest of `secrets::*`.

## What stays the same

- Every existing `secrets::*` id, request and response, and `secret://`
  references.
- The console's key forms: a key typed in goes to `secrets::set`, which puts it
  in the default backend.
- `backend: file` behaves exactly as `secrets` does today.

## Not in this proposal

- Searching a password manager's items, or choosing which item backs a secret
  from the console: each backend's own functions.
- Keeping the env store's values elsewhere.

## Decisions

1. **A backend reports changes, it does not create secrets.** A secret is
   created with `secrets::set` (the console's forms) or `compare-and-set`, as
   today, so who created it and who may read it is always decided in
   `secrets`. An item added on the password manager's side becomes a secret
   when someone names it there; a backend may offer its own function that
   lists its items for that.
2. **`move` copies, checks, switches, then deletes.** `secrets` reads the
   value from the old backend, `put`s it in the new one, reads it back and
   compares fingerprints, switches the record, and only then removes the old
   copy (`file`: drops `nonce` and `ciphertext`). A failure before the switch
   leaves the secret where it was.
3. **`secrets::status` reports backends.** It gains
   `backends: [{id, ready, reason?, count}]`, one entry per registered backend
   and per backend that still holds secrets but is not registered
   (`ready: false`, `reason: "unregistered"`), so a health check reads one
   answer. The `file` backend's own problems keep their existing field
   (`key_error`).

## First implementation

A 1Password backend using 1Password's official SDK with a service account:
one item per secret in a vault the operator names, `version` from the item's
version, and `changed` driven by polling item versions. Built as a separate
worker against this contract first; if the contract holds, the seam lands in
`secrets` with `file` as the only built-in backend.
