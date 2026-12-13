# Changelog

## 0.1.0

### Added

- **`push::apns::send`**: one notification to APNs over HTTP/2 with token-based
  authentication. The ES256 provider token is signed from the `.p8` key, reused
  for 50 minutes and signed again once when APNs answers
  `ExpiredProviderToken`. Production and sandbox hosts; `apns-push-type`,
  `apns-priority`, `apns-topic`, `apns-collapse-id` and `apns-expiration`
  headers; HTTP/2 PINGs every 30 seconds, also while idle, so a dropped
  connection is replaced before the next send. `observable: false`.
- **`push::fcm::send`**: one message to FCM HTTP v1. The OAuth access token comes
  from a service-account JWT bearer grant, is cached until 5 minutes before it
  expires and is fetched again once after a 401. `validate_only` passes
  through. `observable: false`.
- **Outcomes** `sent`, `unregistered`, `retry` and `rejected`, with the provider's
  status, reason and `Retry-After`. Only APNs 410 and FCM `UNREGISTERED` or
  `INVALID_ARGUMENT` on the token are `unregistered`; APNs `BadDeviceToken`
  and `DeviceTokenNotForTopic` are `rejected`. Checks before sending answer
  `rejected` with `status: 0` (a malformed token, a bad topic or collapse id,
  an `expiration_s` that is a duration or past, a payload too large).
- **Errors for the worker's own setup**, never outcomes: `NOT_CONFIGURED`,
  `CREDENTIALS_UNAVAILABLE`, `CREDENTIALS_INVALID`, and `SETUP_INVALID` when the
  provider refuses the setup (APNs 403 other than `ExpiredProviderToken`,
  `TopicDisallowed`; FCM `THIRD_PARTY_AUTH_ERROR`, `SENDER_ID_MISMATCH`, a 403,
  a 404 without `UNREGISTERED`). A queue keeps the message and no device is
  marked dead.
- **`push::on-token-dead`**: a `private: true`, fire-and-forget event after every
  `unregistered` outcome, naming the token by its SHA-256.
- **`push::status`**: the mode, which providers are configured, the age of their
  tokens, and `key_error` when a new key or service account does not parse.
- **Mock mode** (`mode: mock`): nothing is sent; `push::mock::sent` lists what
  would have been (the token only as its SHA-256 and last 6 characters),
  `push::mock::script` queues the next outcomes. Both exist only in mock mode;
  a mode switch empties the record and the script.
- **Configuration entry `push`**, hot-reloaded: `mode`, `request_timeout_ms`,
  `apns` and `fcm`, with credentials as `secret://` or `env://` references only
  and host overrides only to loopback (tests). A new timeout keeps the tokens.
  A changed secret (`secrets::on-changed`) is read again at the next send; a
  new value that does not parse leaves the previous key in use. A secret the
  `secrets` worker refuses is dropped at once; while the worker is down, the
  last value serves for at most an hour.
