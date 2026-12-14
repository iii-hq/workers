# push-client

Sends push notifications to the owner's phones and computers through a push
relay. Any worker on the engine can call `push-client::send` (agents need an
approval); the harness does it for "Needs you" (a permission card, a question,
a held call). The iii app
registers each device with this engine: the relay it uses, its handle there,
a sender id and secret this engine posts with, and a key only the device and
this engine know. push-client encrypts every message for each device
(AES-256-GCM), so the relay, Apple and Google see only ciphertext, queues one
delivery per device, and posts it over HTTPS to the relay, only to hosts its
configuration allows. A rate limit or an outage delays a message until its TTL;
it never loses it. A device the relay no longer knows is marked dead until the
app registers it again.

## Install

```bash
iii call compose::add worker=push-client
```

It needs `state` (registrations) and `queue` (deliveries), and reads its
configuration from the engine's `configuration` worker.

## Quickstart

```typescript
import { registerWorker } from 'iii-sdk'

const iii = registerWorker('ws://localhost:49134')

// What the iii app does once per device and engine (after registering the
// device at the relay and making a sender for this engine):
await iii.call({
  function_id: 'push-client::devices::register',
  payload: {
    device_id: 'C3A1-phone',
    label: 'Demo iPhone',
    platform: 'ios',                      // ios | ipados | macos | android
    relay_url: 'https://push.iii.dev',
    handle: 'h1_…',                       // from the relay's POST /v1/devices
    sender_id: 's1_…',                    // from POST /v1/devices/{handle}/senders
    sender_secret: 'ss1_…',
    kid: 'k1_…',                          // the key's id
    key: '<base64 of 32 random bytes>',
  },
})
// → { device_id: 'C3A1-phone', revision: 1765630000000 }
// Registering the same device_id again with another sender needs
// current_sender_secret: the sender secret it holds now.

// What any worker does to notify the owner:
await iii.call({
  function_id: 'push-client::send',
  payload: {
    collapse: 'ses_root_demo',             // one notification per collapse
    kind: 'alert',                         // alert | update | clear
    ttl_s: 3600,
    payload: { item: { id: 'ny_demo', summary: 'Run npm test in acme-web', count: 1 } },
  },
})
// → { queued: 1 }
```

## Functions

| Function | Request → response | Notes |
|---|---|---|
| `push-client::devices::register` | `{device_id, label, platform, relay_url, handle, sender_id, sender_secret, kid, key, current_sender_secret?}` → `{device_id, revision}` | `observable: false` (secrets and key). Replacing an active registration of a `device_id` needs `current_sender_secret`, the sender secret it holds (not needed when `sender_secret` is unchanged), else `NOT_AUTHORIZED`. A new `device_id`, a dead or a corrupt registration needs none. The same registration again changes nothing. At most 64 active devices. |
| `push-client::devices::list` | `{}` → `{devices: [{device_id, label, platform?, state: active\|dead\|corrupt, dead_reason?, last_ok_ms?, revision}]}` | No secret in it. `dead_reason`: `sender_revoked` (relay 401), `handle_unknown` (404 `handle_unknown`), `token_dead` (410). `corrupt`: a registration this version can't read (no `platform`, empty label, revision 0); remove it or register it again. Devices dead for 30 days are removed. |
| `push-client::devices::remove` | `{device_id}` → `{removed}` | Idempotent; removes a corrupt registration too. |
| `push-client::send` | `{collapse, kind, ttl_s, payload, devices?}` → `{queued}` | `observable: false` (the plaintext). `collapse` 1–256 bytes; `ttl_s` 0–86400 (0: now or never, 30 s); `payload` an object; `devices` limits it to those ids. Only active devices. `payload.quick` is checked (below). When some deliveries can't be queued: `QUEUE_UNAVAILABLE` naming those devices (the others stay queued). |
| `push-client::test` | `{device_id}` → `{queued}` | `observable: false`. "Notifications work" to one device: an `alert` with collapse `push-client-test` and payload `{test: true, item: {id: "push-client-test", kind: "test", summary: "Notifications work", count: 1}}`. |
| `push-client::stats` | `{}` → `{sent, requeued, expired, dropped, dead, superseded}` | Delivery outcomes since the worker started. |
| `push-client::deliver` | queue target | Internal. |
| `push-client::on-device-changed` | `{device_id, revision}` | Event, `private`: after a device is registered, replaced, marked dead or removed. Read `devices::list` for the rest. |

Errors are `{code, message}`: `INVALID`, `RELAY_NOT_ALLOWED`,
`TOO_MANY_DEVICES`, `NOT_AUTHORIZED`, `DEVICE_UNKNOWN`, `DEVICE_DEAD`,
`DEVICE_CORRUPT`, `TOO_LARGE`, `STATE_UNAVAILABLE`, `QUEUE_UNAVAILABLE`,
`CONFLICT`, `RETRY`.

### Quick actions

`payload.quick` is what a notification's buttons run from the lock screen
("Allow once", "Deny"), so `send` takes only the two answer calls, in the
shapes the harness writes; anything else is `INVALID` (the apps check again):

- `{allow, deny}`, each `{function_id, payload}`, both the same function and
  the same request;
- `harness::ask::answer`: `{session_id, question_id, answers: [{header,
  choice}] (1–8), dismissed: false}`;
- `approval::resolve`: `{session_id, function_call_id, decision, namespace?}`,
  `decision` `allow` in `allow` and `deny` in `deny`.

Neither carries `by`: the app adds who answered.

### Who can call what

The permission file (`iii-permissions.yaml`, here and at the repo root)
guards agents: it allows `devices::list` and `stats`, leaves `send` and `test`
to an approval, and denies `devices::register`, `devices::remove`,
`deliver`, `on-device-changed`, `on-config-change` and the state accessors
below. The app calls `register` and `remove` over its own connection.

Other workers on an engine are trusted. A worker can always add a device of
its own (a new `device_id`) and so receive what the harness sends; that is
no escalation, since it can read the harness already. It can't replace an
active device without that device's sender secret.

Registrations live in state scopes this worker claims with
`state::claim-namespace` (`push-client`; `push-client-posted` and
`push-client-delayed` for delivery), so they never show in the public
`state::*` functions or `state::on-changed`. The claim registers
`push-client::state::{get, list, compare-and-set}`: ordinary, trace-hidden
functions any worker can call, which return the registrations with their
secrets and keys. The state worker (0.28) offers no scope only the claimant's
connection can read; the permission file denies these to agents. Queue
messages carry the ciphertext and the device id, never a secret.

## Encryption

Per device (permission-requests contract §10.2):

- **Collapse id**: the first 16 bytes of `SHA-256(kid + "\n" + collapse)`, in
  hex. The relay can't link one conversation across devices.
- **Plaintext**: canonical JSON (keys sorted at every level, no spaces) of
  `payload` with `v: 1`, `kind` and `at_ms` set by push-client, at most 2,560
  bytes. `item.title` is cut to 120 characters and `item.subagent.name` to 60
  (with `…`); when still longer, `item.summary` is cut first, then `quick` is
  dropped; still longer is `TOO_LARGE`.
- **Cipher**: AES-256-GCM, a random 12-byte nonce per message, AAD
  `"iii-push/1\n" + kid + "\n" + kind + "\n" + collapse_id`.
- **Envelope**: `{v: 1, kid, n: base64(nonce), c: base64(ciphertext + tag)}`.

The contract's test vector (key `0x00…0x1f`, kid `k1_testvector01`, nonce
`0x64…0x6f`, collapse `ses_root_demo` → `b7f96b57f1f9d2d39a9de559cbb46444`) is
a unit test. A `kid` is `k1_` and 1–52 lowercase letters or digits (the
relay's rule); a `key` is base64 of 32 bytes.

On iOS, an APNs `clear` is a background push without a collapse id header.
The relay puts the collapse id and kind beside the envelope in every APNs
payload (`cid`, `k`; FCM data carries them too), and the app opens it with
those.

## Delivery

One queue message per device on `push-client-deliveries` (standard,
concurrency 8). Each posts `{handle, sender_id, kind, collapse_id, ttl_s, e,
idempotency_key}` to `<relay_url>/v1/send` with the sender secret as the
bearer:

| Relay answers | Delivery | Device |
|---|---|---|
| `2xx` | sent | `last_ok_ms` |
| `400` | dropped, the code logged | — |
| `401` | dead | dead: `sender_revoked` |
| `404` with code `handle_unknown` | dead | dead: `handle_unknown` |
| any other `404` (a wrong relay URL) | requeued with backoff, logged | kept |
| `410` | dead | dead: `token_dead` |
| `429` or `503` with `Retry-After` | waited inline when 1 s or less, else requeued after it | — |
| `503` without, other `5xx`, no answer | requeued with backoff: 2 s, doubling, at most 5 min | — |
| other `4xx` | dropped | — |

A requeued message waits in a delayed set (state scope `push-client-delayed`,
swept every 5 s) and goes back on the queue when due, as often as needed,
until its TTL passes: then it is dropped with a log and counted as `expired`
(`push-client::stats`). A rate limit (a fresh device's small daily budget, a
sender's limit) or an outage never loses a message, and never holds a queue
slot for more than a second. The queue job itself fails only when this
worker's state can't be read or written; its 16 retries with backoff from 2 s
outlast a day, the longest TTL, so nothing reaches the dead-letter queue
before its TTL.

Order: every send takes a sequence number that grows (never behind the clock
in microseconds, so across restarts too). For each device and collapse id,
the newest sequence taken for posting is kept (`push-client-posted`); an
older message is superseded, so a delayed alert never lands after its clear.

Duplicates: `idempotency_key` is the device's copy's `message_id`, the same
on every retry, so a relay that dedupes per sender drops a copy posted twice.
A relay that refuses the field (`400 invalid` naming it: relays before it,
whose request body takes no unknown field) gets the message again without
it, and every later one; push-client logs it once per relay.

A message whose device was removed, registered again or marked dead since it
was queued is superseded; one past its TTL is not posted; one whose relay host
is no longer allowed is dropped. `ttl_s` sent is the time left. Devices dead
for 30 days and posted sequences older than 25 hours are swept every 10
minutes.

## Configuration

```yaml
allowed_relay_hosts:      # hosts relay_url may name: host (port 443) or host:port
  - push.iii.dev
request_timeout_ms: 10000 # per request to the relay, 1000–60000
```

`relay_url` must be `https://`, or `http://` to a loopback address only
(127.0.0.1, `[::1]`, localhost), with no credentials, query or fragment. A host
entry without a port allows port 443 only; a loopback entry must name its
port (`127.0.0.1:49666`). Changes apply at once
(`configuration::on-updated`); a delivery re-checks its relay's host.
`III_CONFIG_NAME` picks another configuration entry.

## Tests

```bash
cargo test                                   # unit, fake relay (wiremock), fake engine
./scripts/e2e-relay.sh                       # end to end, see below
```

`scripts/e2e-relay.sh` needs the push relay's dev compose (iii-hq/push-relay,
`scripts/dev.sh`, `push` in mock mode on `ws://127.0.0.1:49665` and
`http://127.0.0.1:49666`). It starts its own engine on `127.0.0.1:49663` with
state, queue, session-manager, the harness and push-client, and runs
`tests/e2e_relay.rs`: a device registered at the relay, a held approval-gate
call in the harness's Needs-you index, the alert in the mock (sha256(token)),
its body opened with the device's key (and the payload's `cid` and `k`) to the
expected JSON, then the clear and a token the provider reports dead, marked
dead in push-client. It prints whether the relay refused `idempotency_key`. It checks that
no token, secret or key reached a log, and stops everything it started.
