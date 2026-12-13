# push

Sends push notifications to Apple devices through APNs and to Android devices
through Firebase Cloud Messaging (FCM HTTP v1). One call sends one
notification to one device token and answers what happened in four words:
`sent`, `unregistered` (the token is dead: forget it), `retry` (try again
later) or `rejected` (this message will never go through). The worker holds the
APNs auth key and the FCM service account as references to the
[`secrets`](https://github.com/iii-hq/workers/tree/main/secrets) worker, signs
and refreshes the provider tokens itself, and speaks HTTP/2 to Apple, so
callers need no push library. It carries no business rule: what to send, to
whom and how often to retry belongs to the caller (typically a queue). A
`mock` mode sends nothing and records every message, for the callers' tests.

## Install

```bash
iii call compose::add worker=push worker=secrets
```

`secrets` stores the APNs key and the FCM service account; without it, only
`mode: mock` works.

## Quickstart

```typescript
import { registerWorker } from 'iii-sdk'

const iii = registerWorker('ws://localhost:49134')

const apns = await iii.call({
  function_id: 'push::apns::send',
  payload: {
    token: '<64 hex characters from the app>',
    topic: 'com.example.app',          // the app's bundle id
    environment: 'production',         // 'sandbox' for development builds
    push_type: 'alert',
    priority: 10,
    collapse_id: 'order-42',           // optional: replaces an earlier one
    payload: { aps: { alert: { title: 'Order shipped', body: 'Arrives Friday' } } },
  },
})
// { outcome: 'sent', status: 200, apns_id: '…' }

const fcm = await iii.call({
  function_id: 'push::fcm::send',
  payload: {
    token: '<FCM registration token>',
    message: {
      data: { order: '42' },
      android: { priority: 'HIGH', collapse_key: 'order-42', ttl: '3600s' },
    },
  },
})
// { outcome: 'unregistered', status: 404, reason: 'UNREGISTERED' }
```

| Function | Input → output |
|---|---|
| `push::apns::send` | `{token, topic, environment: production\|sandbox, push_type, priority: 10\|5\|1, collapse_id?, expiration_s?, payload}` → `{outcome, status, reason?, retry_after_s?, apns_id?}`. `push_type` is any token-auth APNs type (`alert`, `background`, `voip`, `liveactivity`, …); `expiration_s` is the `apns-expiration` UNIX time, still ahead (or `0`: deliver once, don't store); `payload` at most 4096 bytes (5120 for `voip`) |
| `push::fcm::send` | `{message, token, validate_only?}` → `{outcome, status, reason?, retry_after_s?, name?}`. `message` is an FCM v1 `Message` without `token`, `topic` or `condition` |
| `push::status` | `{}` → `{mode, apns: {configured, jwt_age_s, key_error?}, fcm: {configured, token_age_s, key_error?}}`. `key_error` says why a new value behind `apns.key` or `fcm.service_account` is not used (it does not parse); the previous working one keeps serving meanwhile |

Both sends are `observable: false` (their inputs carry device tokens).

| Outcome | When | What the caller does |
|---|---|---|
| `sent` | APNs 200, FCM 200 | done |
| `unregistered` | APNs 410; FCM `UNREGISTERED`, or `INVALID_ARGUMENT` on the token itself | forget the token |
| `retry` | 429, 5xx, `IdleTimeout`, an unreachable provider (`status: 0`), a provider token refused again after one refresh | retry later; `retry_after_s` when the provider sent `Retry-After` |
| `rejected` | anything else: APNs `BadDeviceToken` and `DeviceTokenNotForTopic`, a token that can't be one, a bad topic, an `expiration_s` that is a duration or past (`InvalidExpiration`), a payload too large, a message FCM refuses | drop the message |

Only the provider's word that a token is gone makes it `unregistered`.
`BadDeviceToken` and `DeviceTokenNotForTopic` are `rejected` because the
environment and the topic come from the caller and may be the wrong ones; a
caller that sees them again and again for one token may decide it is dead.

The worker retries by itself only once, right after a provider says its token
expired (APNs `ExpiredProviderToken`, FCM 401): it signs a new token and sends
again. Durable retries are the caller's. A problem with the worker's own setup
is an error, not an outcome, so a queue keeps the message until it is fixed and
no device is marked dead for it:

| Error | When |
|---|---|
| `NOT_CONFIGURED` | live mode, and the provider is not in the configuration |
| `CREDENTIALS_UNAVAILABLE` | the secret can't be read (not set, `push` not among its consumers, the `secrets` worker down for over an hour) |
| `CREDENTIALS_INVALID` | the key or service account does not parse, or Google's token endpoint refused it |
| `SETUP_INVALID` | the provider refused this worker's setup: APNs 403 other than `ExpiredProviderToken` (`InvalidProviderToken`, `BadCertificateEnvironment`, …) or `TopicDisallowed`; FCM `THIRD_PARTY_AUTH_ERROR`, `SENDER_ID_MISMATCH`, a 403 (a missing role) or a 404 without `UNREGISTERED` (a wrong project) |

## Configuration

The configuration entry `push`, hot-reloaded:

```yaml
mode: live                              # live | mock
request_timeout_ms: 10000               # per request to a provider (1000–120000)
apns:
  team_id: ABCDE12345                   # Apple developer team
  key_id: KEY1234567                    # the auth key's id
  key: secret://APNS_KEY_P8             # the .p8 file's contents
  # base_url_production / base_url_sandbox: a test server on 127.0.0.1, [::1] or localhost
fcm:
  service_account: secret://FCM_SERVICE_ACCOUNT   # the service account JSON key
  project_id: my-firebase-project       # optional: defaults to the key's
  # base_url / oauth_url: a test server on 127.0.0.1, [::1] or localhost
```

Credentials are only accepted as `secret://NAME` (or `env://NAME`) references;
a literal key is refused. Store the `.p8` contents and the service account JSON
with the `secrets` worker (`secrets::set`, or `secrets::import` from a `.env`),
then let `push` read them:

```bash
iii call secrets::access --json '{"name": "APNS_KEY_P8", "consumers": ["push"]}'
iii call secrets::access --json '{"name": "FCM_SERVICE_ACCOUNT", "consumers": ["push"]}'
```

The host overrides only take loopback addresses, for tests: the credentials
go wherever the requests go, so production always talks to Apple's and
Google's own hosts.

A rotated secret is read again at the next send; a value that does not parse
leaves the previous key in use and shows in `push::status` as `key_error`. When
the `secrets` worker says a secret can't be read (deleted, access revoked), the
cached value goes at once; when the worker is down, the last value keeps
serving for up to an hour. The APNs provider token is reused for 50 minutes,
the FCM access token until 5 minutes before it expires, and a new
`request_timeout_ms` keeps both. With `mode: live` and no provider configured,
sends answer `NOT_CONFIGURED`.

## Mock mode

`mode: mock` sends nothing: it runs the same checks as live mode (a malformed
token or an oversized payload is still `rejected`), answers `sent` by default,
records the message, and registers two more functions. They exist only while
the mode is `mock`, and a mode switch empties the record and the script:

| Function | Input → output |
|---|---|
| `push::mock::sent` | `{provider?, clear?}` → `{sent: [{seq, at_ms, provider, token_sha256, token_tail, apns? \| fcm?, outcome, status, reason?}]}`, the last 1000, oldest first. `apns` / `fcm` is the send's input without the token, which is kept only as its SHA-256 and its last 6 characters. `clear: true` empties the record after reading (`observable: false`) |
| `push::mock::script` | `{provider, outcomes: [{outcome, status?, reason?, retry_after_s?}], replace?}` → `{apns, fcm}`: each send takes the next queued outcome; the counts left |

A scripted `unregistered` also calls `push::on-token-dead`, as in live mode.

## Event functions

| Function | Args | Called when | Event (what observers receive) |
|---|---|---|---|
| `push::on-token-dead` | none; filter on `input.provider` | After every `unregistered` outcome | `{ "provider": "apns" \| "fcm", "token_sha256": "<hex>", "reason": "Unregistered", "at_ms": 1765630000000 }` |

It is `private: true`: only `push` calls it. The event names the token by its
SHA-256, never the token itself. The call is fire-and-forget: if one is lost,
the next send to that token is `unregistered` again and announces it again.

```rust
iii.observe(
    Source::function("push::on-token-dead")
        .filters(json!({ "input.provider": { "$eq": "apns" } }))
        .capture([Capture::Output]),
    "my-worker::forget-token",
);
```
