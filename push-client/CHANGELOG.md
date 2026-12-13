# Changelog

## 0.1.0

### Added

- **`push-client::devices::register`**, **`::list`**, **`::remove`**: the owner's devices,
  as the iii app registers them (relay URL, handle, sender id and secret, `kid` and a 32-byte
  key, platform, label), kept in a private state scope claimed with `state::claim-namespace`.
  A new registration replaces the old one and revives a dead device; the same one again
  changes nothing. At most 64 devices. `register` is `observable: false`; `list` shows no
  secret.
- **`push-client::send`**: encrypts `payload` per active device (AES-256-GCM, random nonce,
  AAD binding kind and collapse id, canonical JSON of at most 2,560 bytes: `item.summary`
  cut first, then `quick` dropped) and queues one delivery each on `push-client-deliveries`.
  The per-device collapse id is the first 16 bytes of `SHA-256(kid + "\n" + collapse)`.
  Matches the permission-requests contract's test vector.
- **`push-client::test`**: "Notifications work" to one device.
- **Delivery** to `<relay_url>/v1/send` with the sender secret as the bearer: `2xx` sent and
  `last_ok_ms`; `400` dropped; `401`, `404`, `410` mark the device dead (`sender_revoked`,
  `handle_unknown`, `token_dead`); `429` or `503` with `Retry-After` wait it out (up to 30 s
  per attempt, then the queue's retries; never dropped before its TTL); other `5xx` and
  transport errors retry; a message for a device changed since is superseded.
- **`push-client::on-device-changed`**: a `private`, fire-and-forget event after a device is
  registered, replaced, marked dead or removed.
- **Configuration** `allowed_relay_hosts` (default `push.iii.dev`) and `request_timeout_ms`,
  hot-reloaded. `relay_url` is `https://`, or `http://` to loopback only. The HTTP client
  (rustls with aws-lc-rs, webpki roots, no redirects) talks only to allowed hosts.
- An end-to-end test against the push relay's dev compose (`scripts/e2e-relay.sh`).
