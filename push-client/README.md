# push-client

Sends push notifications to the owner's phones and computers through a push
relay. Any worker on the engine can call `push-client::send`; the harness does
it for "Needs you" (a permission card, a question, a held call). The iii app
registers each device with this engine: the relay it uses, its handle there,
a sender id and secret this engine posts with, and a key only the device and
this engine know. push-client encrypts every message for each device
(AES-256-GCM), so the relay, Apple and Google see only ciphertext, queues one
delivery per device with retries, and posts it over HTTPS to the relay, only
to hosts its configuration allows. A device the relay no longer knows is
marked dead until the app registers it again.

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
| `push-client::devices::register` | `{device_id, label, platform, relay_url, handle, sender_id, sender_secret, kid, key}` → `{device_id, revision}` | `observable: false` (secret and key). A new registration for a `device_id` replaces the old one (and revives a dead one); the same one again changes nothing. At most 64 devices. |
| `push-client::devices::list` | `{}` → `{devices: [{device_id, label, platform, state: active\|dead, dead_reason?, last_ok_ms?, revision}]}` | No secret in it. `dead_reason`: `sender_revoked` (relay 401), `handle_unknown` (404), `token_dead` (410). |
| `push-client::devices::remove` | `{device_id}` → `{removed}` | Idempotent. |
| `push-client::send` | `{collapse, kind, ttl_s, payload, devices?}` → `{queued}` | `collapse` 1–256 bytes; `ttl_s` 0–86400 (0: now or never, 30 s); `payload` an object; `devices` limits it to those ids. Only active devices. |
| `push-client::test` | `{device_id}` → `{queued}` | "Notifications work" to one device: an `alert` with collapse `push-client-test` and payload `{test: true, item: {id: "push-client-test", kind: "test", summary: "Notifications work", count: 1}}`. |
| `push-client::deliver` | queue target | Internal. |
| `push-client::on-device-changed` | `{device_id, revision}` | Event, `private`: after a device is registered, replaced, marked dead or removed. Read `devices::list` for the rest. |

Errors are `{code, message}`: `INVALID`, `RELAY_NOT_ALLOWED`,
`TOO_MANY_DEVICES`, `DEVICE_UNKNOWN`, `DEVICE_DEAD`, `TOO_LARGE`,
`STATE_UNAVAILABLE`, `QUEUE_UNAVAILABLE`, `CONFLICT`, `RETRY`.

Registrations live in a private state scope (`push-client`, claimed with
`state::claim-namespace`): they never show in `state::on-changed` or another
worker's `state::get`. Queue messages carry the ciphertext and the device id,
never a secret.

## Encryption

Per device (permission-requests contract §10.2):

- **Collapse id**: the first 16 bytes of `SHA-256(kid + "\n" + collapse)`, in
  hex. The relay can't link one conversation across devices.
- **Plaintext**: canonical JSON (keys sorted at every level, no spaces) of
  `payload` with `v: 1`, `kind` and `at_ms` set by push-client, at most 2,560
  bytes: when longer, `item.summary` is cut (with `…`) first, then `quick` is
  dropped; still longer is `TOO_LARGE`.
- **Cipher**: AES-256-GCM, a random 12-byte nonce per message, AAD
  `"iii-push/1\n" + kid + "\n" + kind + "\n" + collapse_id`.
- **Envelope**: `{v: 1, kid, n: base64(nonce), c: base64(ciphertext + tag)}`.

The contract's test vector (key `0x00…0x1f`, kid `k1_testvector01`, nonce
`0x64…0x6f`, collapse `ses_root_demo` → `b7f96b57f1f9d2d39a9de559cbb46444`) is
a unit test. A `kid` is `k1_` and 1–52 lowercase letters or digits (the
relay's rule); a `key` is base64 of 32 bytes.

On iOS, an APNs `clear` is a background push without a collapse id: the app
opens it with the collapse id of a notification it shows (its
`threadIdentifier`).

## Delivery

One queue message per device on `push-client-deliveries` (standard,
concurrency 8, 4 retries with backoff from 2 s, then the dead-letter queue).
Each posts `{handle, sender_id, kind, collapse_id, ttl_s, e}` to
`<relay_url>/v1/send` with the sender secret as the bearer:

| Relay answers | Delivery | Device |
|---|---|---|
| `2xx` | sent | `last_ok_ms` |
| `400` | dropped, the code logged | — |
| `401` / `404` / `410` | dead | dead: `sender_revoked` / `handle_unknown` / `token_dead` |
| `429` or `503` with `Retry-After` | waits it out, up to 30 s per attempt, then the queue retries; never dropped, expired only past its TTL | — |
| `503` without, other `5xx`, no answer | the queue retries | — |
| other `4xx` | dropped | — |

A message whose device was removed, registered again or marked dead since it
was queued is superseded; one past its TTL is not posted; one whose relay host
is no longer allowed is dropped. `ttl_s` sent is the time left.

## Configuration

```yaml
allowed_relay_hosts:      # hosts relay_url may name; host or host:port
  - push.iii.dev
request_timeout_ms: 10000 # per request to the relay, 1000–60000
```

`relay_url` must be `https://`, or `http://` to a loopback address only
(127.0.0.1, `[::1]`, localhost), with no credentials, query or fragment. A host
entry without a port allows any port. Changes apply at once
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
its body opened with the device's key to the expected JSON, then the clear and
a token the provider reports dead, marked dead in push-client. It checks that
no token, secret or key reached a log, and stops everything it started.
