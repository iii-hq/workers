# Changelog

## 0.1.0

### Added

- **`push::apns::send`**: one notification to APNs over HTTP/2 with token-based
  authentication. The ES256 provider token is signed from the `.p8` key, reused
  for 50 minutes and signed again once when APNs answers
  `ExpiredProviderToken`. Production and sandbox hosts; `apns-push-type`,
  `apns-priority`, `apns-topic`, `apns-collapse-id` and `apns-expiration`
  headers. `observable: false`.
- **`push::fcm::send`**: one message to FCM HTTP v1. The OAuth access token comes
  from a service-account JWT bearer grant, is cached until 5 minutes before it
  expires and is fetched again once after a 401. `validate_only` passes
  through. `observable: false`.
- **Outcomes** `sent`, `unregistered`, `retry` and `rejected`, with the provider's
  status, reason and `Retry-After`. APNs 410, `BadDeviceToken` and
  `DeviceTokenNotForTopic`, and FCM `UNREGISTERED`, `SENDER_ID_MISMATCH` and
  `INVALID_ARGUMENT` on the token are `unregistered`. Setup problems are the
  errors `NOT_CONFIGURED`, `CREDENTIALS_UNAVAILABLE` and `CREDENTIALS_INVALID`.
- **`push::on-token-dead`**: a `private: true` event after every `unregistered`
  outcome, naming the token by its SHA-256.
- **`push::status`**: the mode, which providers are configured and the age of
  their tokens.
- **Mock mode** (`mode: mock`): nothing is sent; `push::mock::sent` lists what
  would have been, `push::mock::script` queues the next outcomes.
- **Configuration entry `push`**, hot-reloaded: `mode`, `request_timeout_ms`,
  `apns` and `fcm`, with credentials as `secret://` or `env://` references only.
  A changed secret (`secrets::on-changed`) is read again at the next send.
