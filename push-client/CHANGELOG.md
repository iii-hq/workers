# Changelog

## 0.1.0

### Added

- **`push-client::devices::register`**, **`::list`**, **`::remove`**: the owner's devices,
  as the iii app registers them (relay URL, handle, sender id and secret, `kid` and a 32-byte
  key, platform, label), kept in state scopes claimed with `state::claim-namespace`.
  Replacing an active registration needs `current_sender_secret` (the sender secret it holds;
  not needed when the sender is unchanged), else `NOT_AUTHORIZED`; a new device, a dead or a
  corrupt registration needs none. The same registration again changes nothing. At most 64
  active devices. `register` is `observable: false`; `list` shows no secret, and shows a
  registration this version can't read as `state: corrupt` (`remove` deletes it, `register`
  may overwrite it). Devices dead for 30 days are removed by a sweep.
- **`push-client::send`**: encrypts `payload` per active device (AES-256-GCM, random nonce,
  AAD binding kind and collapse id, canonical JSON of at most 2,560 bytes: `item.title` cut
  to 120 characters and `item.subagent.name` to 60, then `item.summary` cut, then `quick`
  dropped) and queues one delivery each on `push-client-deliveries`. The per-device collapse
  id is the first 16 bytes of `SHA-256(kid + "\n" + collapse)`. Matches the
  permission-requests contract's test vector. `payload.quick` may only hold `{allow, deny}`
  calls of `harness::ask::answer` or `approval::resolve` in their exact shapes (`INVALID`
  otherwise). A delivery that can't be queued answers `QUEUE_UNAVAILABLE` naming the devices
  left out. `observable: false`.
- **`push-client::test`**: "Notifications work" to one device. `observable: false`.
- **`push-client::stats`**: delivery outcomes since the worker started (`sent`, `requeued`,
  `expired`, `dropped`, `dead`, `superseded`).
- **Delivery** to `<relay_url>/v1/send` with the sender secret as the bearer and the
  message's stable `idempotency_key` (dropped, once per relay, for a relay that refuses the
  field): `2xx` sent and `last_ok_ms`; `400` dropped; `401`, `404` with `handle_unknown` and
  `410` mark the device dead (`sender_revoked`, `handle_unknown`, `token_dead`); any other
  `404` is a configuration error, retried and logged, the device kept. `429` or `503` with
  `Retry-After` wait inline only up to 1 s, else the message waits in a delayed set (swept
  every 5 s) and is queued again when due; `503` without it, other `5xx` and transport errors
  back off from 2 s, doubling, at most 5 minutes. Nothing is dropped or dead-lettered before
  its TTL; past it, a message is dropped with a log and counted as `expired`. A per-send
  sequence keeps the newest message per device and collapse id, so an older one (a delayed
  alert after its clear) is superseded; so is a message for a device changed since.
- **`push-client::on-device-changed`**: a `private`, fire-and-forget event after a device is
  registered, replaced, marked dead or removed.
- **Configuration** `allowed_relay_hosts` (default `push.iii.dev`; a bare host means port 443
  only, a loopback entry must name its port) and `request_timeout_ms`, hot-reloaded.
  `relay_url` is `https://`, or `http://` to loopback only. The HTTP client (rustls with
  aws-lc-rs, webpki roots, no redirects) talks only to allowed hosts.
- **Permissions**: the agent policy denies `devices::register`, `devices::remove` and the
  state accessors the namespace claim registers (`push-client::state::{get, list,
  compare-and-set}`: ordinary functions, as the state worker offers no claimant-only scope).
- An end-to-end test against the push relay's dev compose (`scripts/e2e-relay.sh`).
