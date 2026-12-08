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
- **Per record:** `SecretRecord` gains optional `backend`, `backend_ref`
  (opaque to `secrets`) and `backend_version` (the version the backend last
  reported), and `nonce`/`ciphertext` become optional for records whose value
  lives elsewhere.

## The file format, and going back

- **Version 1 stays version 1.** A record without `backend` is a `file` record
  with its `nonce` and `ciphertext`, exactly as today, so a new worker reads
  every existing `vault.json` unchanged. It writes the file as version 2 only
  while at least one record's value lives in another backend, and as version 1
  otherwise. A vault that never uses a backend never changes format.
- **Version 2 is refused by an older worker** (`VAULT_VERSION` is checked
  exactly, `src/vault.rs`), rather than misread: a record without `ciphertext`
  would otherwise look corrupt.
- **Going back to an older worker:** `secrets::backend::move {name, to: "file"}`
  for every secret that lives elsewhere (`secrets::status` lists them). Once
  none does, the next write saves the file as version 1, and an older worker
  reads it, every change made since included. A backup of `vault.json` taken
  before the first move is the fallback, without the changes made after it.

## The backend contract

Each `observable: false`, with `III_DISABLE_TRACE_PAYLOADS=1` on the process,
as `secrets` does:

| Function | Request → response |
| --- | --- |
| `secrets::backend::<id>::get` | `{name, backend_ref}` → `{value, version}` |
| `secrets::backend::<id>::put` | `{name, value, backend_ref?, expected_version?}` → `{backend_ref, version}`. With `backend_ref` absent it creates a new item. With `expected_version`, it writes only while the item is still at that version |
| `secrets::backend::<id>::remove` | `{name, backend_ref, expected_version?}` → `{removed}`; with `expected_version`, removes only while the item is still at that version |
| `secrets::backend::<id>::status` | `{}` → `{ready, reason?}`, `reason` a fixed code (`unauthenticated`, `unreachable`, …), never free text that could name an account or a vault |

A refusal carries one of four codes: `version_mismatch` (the precondition did
not hold), `not_found`, `denied`, or `unavailable`.

And one function of `secrets`'s:

| Function | Request |
| --- | --- |
| `secrets::backend::changed` | `{name, token}`: a value changed on the backend's side |

On `changed`, `secrets` checks that `token` is the token of the backend that
holds `name`, calls `get`, and then, under its lock, commits the new `hint`,
`fingerprint` and `backend_version` only if the record still holds the
`backend_version` it held before the `get`. Otherwise another write landed
meanwhile, and it reads again. It emits `secrets::on-changed` with action
`rotated` only when the fingerprint changed. A worker that is not that backend
cannot make consumers refetch.

## Rules

- **Only `secrets` calls a backend.** On `get`, `put` and `remove` a backend
  checks the engine-stamped caller is the worker `secrets` in its namespace, as
  `secrets::resolve` checks a consumer (`secrets/src/access.rs`). It inherits
  that check's limit: whoever registers as `secrets` while it is down passes.
  The check could be a small shared crate rather than written in each backend.
- **`secrets` decides who may read.** Consumer lists, caller checks and
  `last_resolved_by` stay in `vault.json`; a backend never learns the consumer.
- **Remote calls run outside `secrets`'s lock** (the single `State` mutex in
  `src/store.rs`), with a timeout, so a slow backend stalls only the calls that
  need it.
- **One write per name at a time.** Every write to a secret held by a backend
  (`set`, `compare-and-set`, `changed`, `move`, `delete`) first takes a lease on
  that name under the lock, makes its backend calls, commits the record under
  the lock, and releases the lease. A second write of the same name waits for
  the lease, up to its timeout, then fails with `SECRET_BACKEND_UNAVAILABLE`. A
  lease left by a write that died expires after the backend call timeout.
- **`compare-and-set`** reads with `get` and writes with `put` and the
  `expected_version` from that read. A `version_mismatch` is a lost race and
  answers `swapped: false`, as today, so callers that retry on `false` keep
  working; a change made in the password manager between the two is one such
  race.
- **Creating is decided in `secrets`, under its lock.** A create (`set` of a
  new name, or `compare-and-set` with `expected: null`) takes the lease and adds
  the record, marked pending, under the lock; a second create of the same name
  sees it and answers as today (`swapped: false`). Then `put` without `backend_ref` creates
  the item, and the record takes its `backend_ref` and version. If `put` fails,
  the pending record is removed. A pending record resolves as
  `SECRET_NOT_FOUND`.
- **Errors.** One new code, `SECRET_BACKEND_UNAVAILABLE`: backend not
  registered, not ready, timed out, or `unavailable`. `not_found` maps to
  `SECRET_NOT_FOUND` and `denied` (the password manager refused the backend)
  to `SECRET_FORBIDDEN`; `version_mismatch` is the lost race above. A
  backend's own message is never passed through.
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
2. **`move` copies, switches, then deletes, and loses no write.** The move
   holds the name's lease throughout, so no write through `secrets` is in
   flight when it starts (it waits for the one holding the lease) or lands
   during it. `secrets` reads the value and its version `v` from the old
   backend, `put`s it in the new one, reads it back to compare fingerprints,
   and switches the record under the lock. A change made in the password
   manager itself cannot be fenced, so it is reconciled instead: the old copy is
   removed with `expected_version: v`. A `version_mismatch` there means the old
   backend's value changed after it was read. The move then reads the newer
   value, `put`s it in the new backend as a rotation (`secrets::on-changed`,
   `rotated`), and removes the old copy again with the newer version, until a
   remove succeeds. So the newer value is never orphaned, and between the
   switch and that rotation the secret resolves to the value read at `v`, as
   any secret does until a rotation lands (`file`: the old copy is the
   record's own `nonce` and `ciphertext`, so there is nothing to reconcile). A
   failure before the switch leaves the secret where it was.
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
