# storage

Object storage for the iii engine over S3, GCS, R2, a native local
filesystem backend, and buckets served by another worker. Streamed uploads,
signed downloads, and observable object-created / object-deleted events — all
behind one `bucket:` name regardless of the cloud underneath.

## S3 multipart controls

`storage::multipartCapabilities` takes only `{ "bucket": "<configured name>" }`
and returns `{ "provider": "s3", "contract": "sha256-composite-v2-list-optional" }`
for an `s3` bucket, `{ "provider": "r2", "contract": "sha256-payload-etag-v1" }`
for an `r2` bucket, or `contract: null` for unsupported backends. Unknown or
unavailable buckets fail normally. Before returning a supported contract, this
metadata-only operation sends `HeadBucket` using the live configured backend:
404, denied credentials and a disconnected provider fail the call. It requires
bucket-scoped `s3:ListBucket` permission for HEAD, not account-wide ListBuckets.
It neither lists object contents nor creates uploads/objects, and returns no
credentials.
The `s3` contract identifies checksum-bound signing, optional listing checksums,
mandatory checksums on every Complete part and SHA256/COMPOSITE HEAD support;
[the `r2` contract](#r2-sha256-payload-etag-v1) is described below.
A contract is independent of the package version and does not certify a provider's
multipart implementation or write/checksum permissions. Consumers must still
validate the actual provider's complete multipart contract before rollout.


The S3 backend supports multipart create, checksum-bound part signing, list,
complete and abort, plus checksum-enabled object HEAD. These controls require a
provider that implements the matching SHA-256 composite checksum contract;
validate against the actual provider and version before enabling an application.
Other backends return unsupported for these operations. Browser part bytes travel
directly to storage; the caller owns authorization, session lifecycle and cleanup.
Configure an incomplete-multipart lifecycle rule or an approved equivalent.

ListParts returns each part's number, size and opaque ETag; `checksum_sha256` is
optional and is omitted when the provider does not report it. A present checksum
must be valid SHA-256. This does not relax UploadPart signing or Complete:
completion parts still require their authorized SHA-256 checksums. Callers must
compare listed identity, size and ETag (and checksum when present) against the
closed manifest, then require the exact checksum-enabled SHA256 COMPOSITE HEAD
before publishing, including recovery after a lost completion response.

### R2: `sha256-payload-etag-v1`

R2 answers `501 NotImplemented` to `x-amz-checksum-sha256` on UploadPart and
keeps no SHA-256 of a part or of the object. An `r2` bucket takes the same
requests as an `s3` bucket; these answers differ:

- `storage::presignUploadPart` returns the part's SHA-256 as a signed
  `x-amz-content-sha256` header, in hex, instead of `x-amz-checksum-sha256`.
  R2 compares it with the bytes it receives: other bytes get
  `400 XAmzContentSHA256Mismatch`, and a request without the header gets `403`.
  Send every returned header unchanged.
- `storage::listMultipartParts` never returns `checksum_sha256`.
- `storage::completeMultipartUpload` returns only `etag`. Every part still
  needs a well-formed `checksum_sha256`, which R2 has nothing to compare with.
- `storage::headObject` with `checksum_mode` returns no `checksum_sha256` and
  no `checksum_type`.

The evidence for the object is its ETag. A part's ETag is the MD5 of the part,
in hex; the object's ETag is the MD5 of those digests in part order, in hex,
then `-` and the number of parts. Compare the listed size and ETag of each part
against the closed manifest, then require that ETag from Complete and from HEAD
before publishing. Completion fails with `PreconditionFailed` when the key
already holds an object (`OBJECT_EXISTS` with
[`if_none_match`](#create-only-writes-if_none_match-)). For browser uploads the bucket's CORS policy must allow
the `x-amz-content-sha256` request header and expose `ETag`.

Worker release versions are selected and published by Release Control from a
verified source SHA and build manifest; see [deployment operations](../docs/sops/release.md).
The version in Cargo.toml is source metadata, not proof that this code is published.

## Install

```bash
iii call compose::add worker=storage
```

`iii call compose::add` resolves the worker and its dependencies, writes
exact declarations to `worker-compose.yaml`, and reconciles the Compose project.
The worker depends on `configuration` (where its settings live) and `secrets`
(which resolves `secret://` / `env://` credentials, see
[Credentials](#credentials-and-the-secrets-worker)).

## Quickstart

Use inline RPCs only for genuinely small values. Normal files should go
directly between the client and object storage through a signed upload or
download endpoint.

```ts
import { registerWorker } from 'iii-sdk'

const iii = registerWorker(process.env.III_URL ?? 'ws://127.0.0.1:49134')

await iii.call({
  function_id: 'storage::putObject',
  payload: {
    bucket: 'uploads',
    key: 'u/1/profile.jpg',
    body_base64: tinyValueBase64,    // small values only; 10 MiB hard limit
    content_type: 'image/jpeg',
  },
})

const { url, expires_at } = await iii.call({
  function_id: 'storage::presignUrl',
  payload: {
    bucket: 'uploads',
    key: 'u/1/next.jpg',
    method: 'PUT',
    expires_in_seconds: 600,
    content_type: 'image/jpeg',      // pinned into the signature
  },
})

await fetch(url, {
  method: 'PUT',
  headers: { 'Content-Type': 'image/jpeg' },
  body: file,
})

const { body_base64, content_type } = await iii.call({
  function_id: 'storage::getObject',
  payload: {
    bucket: 'uploads',
    key: 'u/1/profile.jpg',
  },
})

await iii.call({
  function_id: 'storage::deleteObject',
  payload: {
    bucket: 'uploads',
    key: 'u/1/profile.jpg',
  },
})                                  // idempotent: returns { deleted: false } if absent

const { content_type, etag, size, last_modified, uri } = await iii.call({
  function_id: 'storage::headObject',
  payload: {
    bucket: 'uploads',
    key: 'u/1/profile.jpg',
  },
})                                  // fetches metadata only — no body download
// uri: 'iii://storage/uploads/u/1/profile.jpg', what to show the person
```

For a multipart upload to a native local bucket, use `presignPost`:

```ts
const { url, fields } = await iii.call({
  function_id: 'storage::presignPost',
  payload: {
    bucket: 'scratch',
    key: 'videos/demo.mp4',
    content_type: 'video/mp4',
    expires_in_seconds: 600,
  },
})

const form = new FormData()
for (const [name, value] of Object.entries(fields)) form.append(name, value)
form.append('file', file)
await fetch(url, { method: 'POST', body: form })
```

> `putObject` and `getObject` serialize bytes as base64 inside an engine
> message. They buffer the complete value and base64 adds roughly 33% overhead.
> Both enforce a 10 MiB decoded hard limit per call, but they are intended for
> truly small values, not general file transfer. Use `presignPost`/a signed PUT
> for uploads and a signed GET from `presignUrl` for downloads. A client that
> cannot reach the provider (a phone outside the LAN of a local bucket, a GCS
> bucket without signing credentials) can read any object through `getObject`
> in ranges: `{ offset, length }`, see [Ranged reads](#storagegetobject--ranged-reads).

From a Rust worker:

```rust
use iii_sdk::{register_worker, CallRequest, InitOptions};
use serde_json::json;

let iii = register_worker("ws://localhost:49134", InitOptions::default());

iii.call(CallRequest {
    function_id: "storage::putObject".into(),
    payload: json!({
        "bucket": "uploads",
        "key": "u/1/profile.jpg",
        "body_base64": file_b64,
        "content_type": "image/jpeg",
    }),
    action: None,
    timeout_ms: Some(5_000),
}).await?;
```

## Configuration

The storage worker gets its live configuration from the `configuration` worker,
not from a local file. On startup it:

1. Registers its config schema with the `configuration` worker
   (`configuration::register`, id `storage`).
2. Fetches the live, env-expanded config (`configuration::get`).
3. Observes `configuration::on-updated` (its entry's `configuration:updated`
   events) and hot-reloads.

`--config <path>` is an **optional seed**: when given, the file is loaded and
sent as `initial_value` the first time the schema is registered (no stored value
yet). It is not the live source of truth — once a value exists in the
`configuration` worker, that value wins.

### Hot-reload scope

On a `configuration:updated` event the worker re-fetches the authoritative
config from the `configuration` worker (it does **not** trust the event
payload). Every setting is live: bucket additions/removals, providers,
credentials, underlying names, notification sources, local data directory,
and the local HTTP listener/public URL all apply without restarting the worker.

Buckets are applied one by one. A bucket whose backend cannot be built — a
`secret://` reference that does not resolve, a malformed field, a credentials
JSON that does not parse — stays listed by `storage::listBuckets` with
`error` / `error_stage`, and every call on it answers `BUCKET_UNAVAILABLE
{bucket, stage, message}`; every other bucket keeps working. A failed bucket is
retried every 15 s (a secrets worker that came up late), and right away when a
secret it references changes. A reload rebuilds only the buckets whose entry or
resolved credentials changed: the others keep their clients, and notification
pollers whose source did not change keep running. A notification source that
cannot be prepared (a Cloudflare token the queue refuses) leaves its buckets
working without object events and is reported as `notifications_error`.

The native-local listener stays transactional: the worker binds a new
`bind_address` before publishing anything, and a port that is taken rejects the
whole update, leaving the previous configuration serving requests.

A fresh install with no configured buckets runs with zero backends until a
bucket is configured.

### Config shape

`latest_max_files` (default 50,000) is how many files of a bucket
[`storage::latestObjects`](#the-newest-files) reads; `0` turns it off.

Each bucket pins a `provider` (`s3` | `gcs` | `r2` | `local` | `worker`) and
the credentials for that provider (a `worker` bucket has none, see
[Worker buckets](#worker-buckets)). Buckets without `notifications:` work fine for
RPCs; they produce no object events, and an observer of one is refused.

```yaml
providers:
  local:
    data_dir: data/storage             # relative to III_COMPOSE_DIR
    http:
      bind_address: 0.0.0.0:49200      # omit `http` to disable direct transfers
      public_url: http://10.0.0.42:49200 # browser-visible LAN/VPN/proxy URL

buckets:
  uploads:
    provider: s3
    bucket: my-app-uploads             # underlying cloud bucket
    region: us-east-1
    notifications:
      sqs_queue_url: https://sqs.us-east-1.amazonaws.com/123/my-app-uploads-events

  documents:
    provider: gcs
    bucket: my-app-documents
    # credentials_file: /etc/iii/gcs-sa.json   # required for presignUrl

  avatars:
    provider: r2
    bucket: avatars
    account_id: env://R2_ACCOUNT_ID
    access_key_id: secret://STORAGE_AVATARS_ACCESS_KEY_ID
    secret_access_key: secret://STORAGE_AVATARS_SECRET_ACCESS_KEY
    display: { icon: image, color: "#F38020" }

  photos:
    provider: s3                       # S3-compatible: MinIO, B2, Wasabi, Spaces…
    region: us-east-1
    endpoint_url: https://minio.example.com
    force_path_style: true
    access_key_id: secret://STORAGE_PHOTOS_ACCESS_KEY_ID
    secret_access_key: secret://STORAGE_PHOTOS_SECRET_ACCESS_KEY

  reports:
    provider: gcs
    credentials_json: secret://STORAGE_REPORTS_CREDENTIALS_JSON   # the service-account JSON itself

  scratch:
    provider: local
    bucket: scratch
    display:
      icon: hard-drive                 # a Lucide icon name
      color: "#3B82F6"                 # #RRGGBB

  drive:
    provider: worker                   # served by another worker
    worker: example-drive              # calls example-drive::storage::*
    bucket: Shared/Reports             # sent as `bucket` in every call
```

The map key (`uploads`) is the worker-facing bucket name handlers
reference: `[a-z0-9][a-z0-9_-]{0,62}`. The nested `bucket:` is the underlying
cloud bucket (default: the map key). They can differ. `display` is read only by
clients (the console, the app) to draw the bucket. `read_only: true` makes the
worker refuse every write to the bucket ([read-only
buckets](#read-only-buckets-read_only-true)).

### Credentials and the secrets worker

Every credential field — `access_key_id`, `secret_access_key`,
`session_token`, r2's `account_id`, gcs's `credentials_json` and r2's
`notifications.api_token` — takes, besides a literal or a `${VAR}` template:

- `secret://NAME` — a value in the `secrets` worker's encrypted vault;
- `env://NAME` — an environment variable the `secrets` worker reads (the
  project's `.env`, else its own environment).

`NAME` matches `^[A-Za-z_][A-Za-z0-9_.-]{0,127}$`. The worker resolves them with
`secrets::resolve` as consumer **`storage`**: the secret must list `storage` in
its `consumers` (`secrets::set {name, value, consumers: ["storage"]}`), else the
bucket is unavailable with `error_stage: "secrets"` and a message saying so.
Resolved values never appear in the configuration, a reply, logs or traces,
and every error message is scrubbed of the credentials used.

Resolved values are cached. The worker observes the secrets worker's
`secrets::on-changed` with its internal `storage::on-secret-change`: a
rotated, deleted or re-shared secret is re-read at once and only the buckets
that use it are rebuilt (deleted → those buckets report the error; re-created →
they come back). Without the event a cached value is re-read every 5 minutes,
and a failed one every 10–15 seconds.

`secret_access_key`, `session_token`, `credentials_json` and
`notifications.api_token` are **sensitive**: `storage::getBucket` shows their
literals as `"__redacted__"`, and `storage::saveBucket` / `storage::testBucket`
refuse a literal inside `bucket` (it goes as a reference or in `credentials`).
Literals and `${VAR}` templates that are already stored keep working.

### Per-provider notes

- **S3** — defaults to the AWS credential chain (env, `~/.aws`, IMDS,
  IRSA). Override with `access_key_id` / `secret_access_key` /
  `session_token` only if the default chain doesn't fit.
- **GCS** — defaults to ADC (`GOOGLE_APPLICATION_CREDENTIALS`, GCE
  metadata, `gcloud auth application-default login`). `credentials_json`
  (the service-account JSON itself, usually `secret://…`) takes precedence over
  `credentials_file` (a path on the engine host). `presignUrl` requires a
  service-account key (or the metadata server's identity on Google Cloud);
  without one, or with an `endpoint_url` override, GCS presigns return
  `PRESIGN_UNSUPPORTED` and `listBuckets` reports `direct_downloads: false`.
  Pub/Sub notifications still authenticate through ADC.
- **R2** — required: `account_id`, `access_key_id`, `secret_access_key`.
  Endpoint URL is derived automatically as
  `https://{account_id}.r2.cloudflarestorage.com`.
- **local** — implemented directly by the worker. Object bytes and JSON
  metadata are persisted under `data_dir`; no sidecar or external binary is
  required. `http` is optional: omit it when only the small inline RPCs are
  needed. When enabled, `bind_address` controls the listener and `public_url`
  controls the base URL returned to clients. Set `public_url` whenever clients
  reach the worker through a LAN address, VPN, container port mapping, or
  reverse proxy. With port `0` and no `public_url`, the worker chooses a free
  loopback port and returns that address. The native listener includes browser
  CORS support for these signed transfers; cloud buckets need equivalent CORS
  rules on the provider when uploads originate in the Console.

- **worker** — served by another worker, which keeps the service and its
  credentials; see [Worker buckets](#worker-buckets).

> Existing rustfs data directories are not imported automatically: the native
> backend uses its own object/metadata layout under `data_dir`. Export or copy
> existing objects before upgrading, then upload them into the native bucket.

### Custom endpoints

S3, R2, and GCS bucket configs accept an optional `endpoint_url` field
for self-hosted S3-compatible stores (MinIO, Ceph, SeaweedFS), staging
environments, or local testing against fake-gcs-server.

```yaml
buckets:
  scratch-self-hosted:
    provider: s3
    region: us-east-1
    endpoint_url: https://s3.internal.example.com
    bucket: scratch
```

R2 with `endpoint_url` set emits a `tracing::warn!` at startup — the
field is fully functional but production R2 should omit it and let the
worker derive the endpoint automatically.

### Wiring notifications

| Provider | Config field(s) | Setup |
|---|---|---|
| S3 | `notifications.sqs_queue_url` | SQS queue + bucket event config for `s3:ObjectCreated:*` / `s3:ObjectRemoved:*` + `sqs:ReceiveMessage,DeleteMessage` IAM on the queue ARN. |
| GCS | `notifications.pubsub_subscription` | `gsutil notification create -t TOPIC -e OBJECT_FINALIZE,OBJECT_DELETE gs://<bucket>` + `roles/pubsub.subscriber` on the subscription. |
| R2 | `notifications.queue_id` + `notifications.api_token` | Cloudflare Queue + R2 event notifications on the bucket + API token scoped `queue:consume`. |
| local | (none) | The worker calls the object functions immediately after a native local write/delete commits. |
| worker | (none) | Not supported: a worker bucket has no notifications source, and an observer of one is refused. |

Other config keys and their defaults live in
[`src/config.rs`](src/config.rs); wire-stable error codes returned by
every RPC live in [`src/error.rs`](src/error.rs).

## Worker buckets

A bucket with `provider: worker` is served by another worker: a drive, a
document store, anything that can hold named objects. `storage` forwards every
object call on the bucket as an iii function call to that worker, the way
`judge` forwards to `judge-<provider>::*`. A worker that writes through
`storage::putObject` lands in that service without knowing it, and the bucket
moves between providers with a configuration change.

```yaml
buckets:
  drive:
    provider: worker
    worker: example-drive     # storage calls example-drive::storage::<function>
    bucket: Shared/Reports    # sent as `bucket`; default: the bucket's name here
    timeout_ms: 25000         # per forwarded call, 1000 to 600000 (default 25000)
```

A caller of `storage::*` waits for its own call timeout (30 s by default in
the SDKs), a copy through `storage` chains up to four forwarded calls and a
move five:
a bucket whose `timeout_ms` is raised needs callers whose timeout exceeds it,
or they give up while the write may still land.

The entry holds no credentials. The serving worker keeps its own (its
configuration, the `secrets` worker) and decides what `bucket` means: a folder
path, a drive id, an account and a folder. One worker can serve many buckets.

### Provider contract

A provider worker registers these functions. Mark them `metadata.internal:
true` so default discovery shows only `storage::*`. They are ordinary functions
any worker can call directly, without passing through `storage`'s checks or its
`iii-permissions.yaml`: validate every field yourself, and ship permission
rules that deny agents (or hold for approval) `putObject`, `deleteObject` and
`copyObject`, as `storage` does for its own writes.

| Function | Request | Reply |
|---|---|---|
| `<worker>::storage::putObject` | `{ bucket, key, body_base64, content_type, cache_control?, metadata }` | `{ etag, size, version_id? }` |
| `<worker>::storage::getObject` | `{ bucket, key, version_id?, offset?, length?, max_bytes }` | `{ body_base64, content_type, etag, last_modified, size, offset? }` |
| `<worker>::storage::headObject` | `{ bucket, key, version_id? }` | `{ content_type, etag, last_modified, size, metadata?, cache_control? }` |
| `<worker>::storage::deleteObject` | `{ bucket, key, version_id? }` | `{ deleted }` |
| `<worker>::storage::listObjects` | `{ bucket, prefix, delimiter?, cursor?, limit }` | `{ objects: [{ key, etag, size, last_modified, content_type? }], common_prefixes, next_cursor? }` |
| `<worker>::storage::copyObject` (optional) | `{ bucket, key, source_bucket, source_key, content_type?, cache_control?, metadata? }` | `{ etag, size, version_id? }` |

- `bucket` is the entry's `bucket`; `key` and `source_key` have passed
  `storage`'s [key rule](#object-keys), which refuses only `.` and `..`
  segments: a key may still start with `/`, hold empty segments or control
  characters, so a worker that maps keys onto paths normalises them itself.
  `prefix`, `delimiter`, `cursor`,
  `version_id`, `content_type`, `cache_control` and `metadata` come from the
  caller unchecked: a worker that maps them onto
  paths or queries validates them itself. Optional request fields are omitted
  when unset, never `null`. `metadata` is a string-to-string map; `size` and
  `offset` are byte counts as JSON numbers (not strings); `last_modified` is
  RFC 3339; `body_base64` is standard base64 (`+/`, padded, no line breaks).
- `etag` names one version of the object: `getObject` and `headObject` answer
  the same one until the object is written again. A copy or move through
  `storage` whose two reads disagree writes nothing (`SOURCE_CHANGED`).
- `cache_control` in `headObject`'s reply is what `putObject` was given: a
  move, or a copy that sets no header, writes it to the new object. Without
  it the new object has none.
- `putObject` replaces the object. `content_type` is always set. The reply's
  `size` is the length of the body written; any other size is `INVALID_REPLY`.
- `getObject` without `offset` and `length` returns the whole object; with
  them, the bytes from `offset` (default 0), at most `length`, clamped to the
  end. The body is exactly that span: `storage` refuses a shorter or longer
  one. `size` is the object's total size; `offset`, when the reply carries it,
  equals the requested offset. When the span is longer than `max_bytes`,
  answer `OBJECT_TOO_LARGE` with the span's `size` instead. An `offset` past
  the end is `INVALID_RANGE` with the object's `size`; an offset equal to it
  returns an empty body.
- `deleteObject` on a missing object answers `{ deleted: false }`, not an
  error.
- `listObjects` lists keys starting with `prefix`, in ascending order of
  their UTF-8 bytes. With `delimiter`, keys holding it after the prefix roll
  up into `common_prefixes`, each ending with the delimiter, taking the place
  of the first key they cover; no page repeats a prefix an earlier page
  returned. At most `limit` entries, objects and prefixes counted together
  (`storage` refuses more, or an entry outside `prefix`). A prefix nothing
  matches is an empty page.
  `next_cursor` is present while more remain; `storage` sends it back as
  `cursor` unchanged and never reads it, so it can be any string (a page
  token, an offset), but never empty and never the `cursor` the page was asked
  from. When `bucket` names nothing the worker can serve, answer
  `OBJECT_NOT_FOUND`:
  `storage::testBucket` then reports `bucket_missing`.
- `copyObject` copies inside the worker. `storage` calls it only when both
  buckets name the same worker. Setting any of `content_type`, `cache_control`
  and `metadata` replaces all three on the copy; an unset content type or
  metadata is the source's, an unset cache control is dropped. A worker that
  does not register it, or answers
  `COPY_UNSUPPORTED` for a pair it cannot copy between (two accounts), is
  copied through `storage` (`getObject`, `headObject`, `putObject`).
- `headObject` returns no checksums: `checksum_mode` gets none back.

**Failures are replies.** An expected failure is the reply
`{ "error": { "code", "message", "size"?, "cap"? } }`. Failures travel in the
reply because SDKs differ in how a thrown error's code reaches the caller (the
Node SDK sends every thrown error as `invocation_failed`); a reply reads the
same from every language. `storage` answers its caller with its own code when
the reply is consistent with the request:

- `OBJECT_NOT_FOUND`: the object is missing. From `deleteObject` it is
  `{ deleted: false }`; from `copyObject` it means the source is missing and is
  reported against the source. A write creates its object, so from
  `putObject` it is `PROVIDER_ERROR`: answer a `bucket` or destination the
  worker cannot write to with a code of your own (`BUCKET_NOT_FOUND`).
- `PROVIDER_AUTH_FAILED`: the service refused the worker's credentials.
- `OBJECT_TOO_LARGE` with `size`, from `getObject`, `putObject` or
  `copyObject` only (`storage::putObject` answers it as its own
  `BODY_TOO_LARGE`): the size of what was asked (the body a
  `putObject` sent; for a `getObject`, the span, no more than its `length`),
  over the cap. The cap is `max_bytes` for a read and 10 MiB for a write; send
  `cap` when the service's own limit is lower. `copyObject` is held to no
  limit by `storage`, so its `OBJECT_TOO_LARGE` needs `cap`.
- `INVALID_RANGE` with `size`: the object's size, which the requested
  `offset` is past.

Any other code, and any of these that does not hold as described, reaches the
caller as `PROVIDER_ERROR` with that code as `inner_code` (`RATE_LIMITED`,
`QUOTA_EXCEEDED`). A thrown error is `PROVIDER_ERROR` with the engine's code as
`inner_code`; a reply outside this contract is `PROVIDER_ERROR` with
`inner_code: INVALID_REPLY` naming the field; no answer in `timeout_ms` is
`PROVIDER_ERROR` with `inner_code: TIMEOUT`.

**When the worker is not running**, the engine has no function to call and
every call on the bucket answers `BUCKET_UNAVAILABLE { bucket, stage:
"endpoint", message }` naming the missing function. Only the engine's
`function_not_found` for the called function counts: a running worker that
passes on another function's `function_not_found` is a `PROVIDER_ERROR`. It
is checked on each call, so the bucket works again as soon as the worker
registers;
`storage::listBuckets` does not report it, `storage::testBucket` does (it
lists one object, `stage: endpoint`).

### Bytes

Bodies travel as base64 inside the call, as they do through
`storage::putObject` and `storage::getObject`, and one call carries at most
10 MiB decoded. `putObject` bodies are capped there already; `getObject` asks
for at most `max_bytes`, and `storage` checks what comes back before
decoding it: a span (from the reply's `size`) over `max_bytes` is
`OBJECT_TOO_LARGE`, and a body whose encoded length (with its padding) implies
any other length than the span is `INVALID_REPLY`; the decoded bytes are then
checked exactly. Read a larger
object through `storage::getObject` in ranges. A copy through `storage` from or
to a worker bucket is limited to 10 MiB (`OBJECT_TOO_LARGE`, before anything
is read past it), not 64 MiB.
Base64 keeps the contract the same as the inline functions callers already use,
needs no stream support in the provider's SDK, and stays well inside the
engine's message limit.

### Not supported

- Through `storage`, a worker bucket takes at most 10 MiB per object:
  `putObject` carries at most 10 MiB, and so does a copy that goes through
  `storage`. Only a copy inside the serving worker (`copyObject` within or
  between its buckets) can be larger, when it supports one. Larger objects the
  serving worker holds can be read in ranges.
- `storage::presignUrl` and `storage::presignPost` answer `PRESIGN_UNSUPPORTED`,
  and `storage::listBuckets` reports `direct_downloads: false`: there is no URL
  to sign. Clients read through ranged `storage::getObject`.
- Create-only writes: the contract has no conditional write, and a provider
  that ignored the condition would replace the object, so `storage` never
  forwards one. `if_none_match` on a write into a worker bucket is
  `PROVIDER_ERROR` with `inner_code: IF_NONE_MATCH_UNSUPPORTED` and nothing is
  written (`copyObject` and `moveObject` look the key up first: a taken one is
  `OBJECT_EXISTS`).
- Relay uploads: `storage::uploadStart` answers `PRESIGN_UNSUPPORTED`.
  `storage::moveObject` and `storage::deleteObjects` work: a move is a copy
  through `storage` (at most 10 MiB) and a delete, a batch one `deleteObject`
  per key.
- Multipart uploads: `storage::multipartCapabilities` answers `contract: null`
  and the other multipart functions `PRESIGN_UNSUPPORTED`.
- Object events: a worker bucket has no notifications source, so an observer
  of `storage::on-object-created` / `on-object-deleted` for it is refused.
- `storage::saveBucket` refuses `create_bucket`; the serving worker creates
  what `bucket` names.

## The newest files

`storage::latestObjects` answers the newest files of every bucket, or of the
ones named, newest first: what arrived last, or what an agent made last.
`listObjects` goes by key and cannot answer that.

```bash
iii call storage::latestObjects limit=20
iii call storage::latestObjects --json '{ "buckets": ["renders"], "refresh": true }'
```

| Field | Default | Meaning |
|---|---|---|
| `buckets` | all of them | The buckets to answer for. |
| `limit` | 60 | How many objects, 1 to 200. |
| `per_bucket` | none | At most this many of each bucket, for one row a bucket. |
| `before` | the newest | The `next_cursor` of the answer before. |
| `refresh` | `false` | Read the buckets again now, whatever is known. |

```json
{
  "objects": [
    { "bucket": "renders", "key": "nightly/021.log", "size": 1840, "etag": "\"5d41…\"",
      "last_modified": "2026-12-29T02:11:40Z", "content_type": "text/plain",
      "uri": "iii://storage/renders/nightly/021.log",
      "rest": { "prefix": "nightly/", "files": 18 } }
  ],
  "buckets": [
    { "bucket": "renders", "state": "ready", "files": 1204, "all": true,
      "read_at": "2026-12-29T02:10:02Z", "latest_at": "2026-12-29T02:11:40Z",
      "folders": [{ "prefix": "nightly/", "files": 21, "latest_at": "2026-12-29T02:11:40Z" }] },
    { "bucket": "archive", "state": "failed",
      "error": { "code": "PROVIDER_AUTH_FAILED", "message": "…" } }
  ],
  "next_cursor": null
}
```

**What it knows.** Providers list by key only, so the worker reads a bucket the
first time somebody asks for it and keeps its newest files in memory: 40 of each
folder, 5,000 of each bucket, and the count of all. An answer never waits for a
reading more than a second and a half. Until a bucket's first reading ends its
`state` is `reading` and the answer has what was found so far; while it is read
again, what was known. A question reads a bucket again when the last reading is
older than five minutes (or than ten times what it took), and `refresh` does so
at once. Nothing is read while nobody asks.

What this worker writes, copies, moves or deletes enters at once, and so does
what a [notifications source](#wiring-notifications) reports, by the time it
happened: a message that comes late, or twice, changes nothing newer. What
somebody else sends straight to a cloud bucket without one, a signed upload
included, shows at the next reading. A bucket whose entry changes is forgotten,
and so is one whose `secret://` or `env://` references come to hold other
values: they may name another account.

The next reading also puts right:

- a file whose last version was deleted by its id, which stays: a delete of an
  old version looks the same;
- a file of an S3 bucket with versions whose `null` version, the one from before
  it had versions, is deleted by its id: it goes, though a newer version is
  there. The notification may look like that of a bucket without versions;
- two writes of one key at the same time, which enter in the order the provider
  answered them: the `size` and `etag` may be those of the one that lost, and if
  one of the two is a delete the file may show when it went, or not when it is
  there.

**Runs.** More than 24 pictures and videos in a row from one folder, or more
than 4 of anything else, become the first 23 (or 3) and one more whose `rest`
counts the older ones behind it: list them with `listObjects` and
`rest.prefix`. A page may end inside a run; the next one goes on with it.
Between two pages a folder may receive more files than the 40 kept of it: the
older ones then leave the pages that follow, and `rest` counts them again when
asked from the newest.

**Failures.** A bucket that cannot be read is an entry with `state: "failed"`
and an `error`, never a failed call. What was known of it stays, unless the
provider refused the credentials or the bucket is gone.

**The limit.** `latest_max_files` at the top of the configuration is how many
files of a bucket a reading goes through (default 50,000, at most 1,000,000).
Past it, or after ten minutes, the reading ends and `all` is `false`: the
provider's list goes by key, so the newest files may be among the ones not
read. Each file costs about 16 bytes of memory while its bucket is known. `0`
turns the function off for everybody, with `LATEST_OFF`: use it when listing
costs money or a service limits it.

`storage::on-latest-changed` tells an observer when to ask again (see
[Object events](#object-events)).

## Finding a file

`storage::findObjects` finds the files and folders of a bucket by name.

```bash
iii call storage::findObjects bucket=renders text="kyoto map"
```

| Field | Default | Meaning |
|---|---|---|
| `bucket` | | The bucket to look in. Ask once for each. |
| `text` | | Words, at most 200 characters. |
| `cursor` | the beginning | The `next_cursor` of the answer before, for the same bucket and text. |

```json
{
  "objects": [
    { "key": "postcards/kyoto-map.png", "size": 48211, "etag": "\"9a0b…\"",
      "last_modified": "2026-12-29T02:11:40Z", "content_type": "image/png",
      "uri": "iii://storage/renders/postcards/kyoto-map.png" }
  ],
  "folders": ["trips/kyoto-map/"],
  "deeper": false,
  "looked": 12000,
  "next_cursor": "…"
}
```

- **What it finds.** Every word is somewhere in the path, and at least one is in
  the name itself: `kyoto map` finds `kyoto/map.png`, and `kyoto` finds the folder
  `kyoto/` but not all that is in it. Capitals and accents don't count. What is
  inside a file isn't looked at.
- **How.** No provider searches, so the bucket's list is gone through from its
  beginning, and nothing is kept between two calls. A call works for about a second,
  or until it found 200 files and folders, and answers what it found, the files
  newest first within the answer; `folders` may name one again that an earlier
  answer named.
- **What an answer leaves out.** Nothing silently. An answer never has much more than
  1,000 files and folders: it ends there, or when its time is up, and `next_cursor`
  goes on after the last file it looked at, so what it didn't get to comes with the
  next. Only folders more than 64 folders deep are never in `folders`, as each is
  answered with all of its path: `deeper: true` says that at least one of them has the
  words. A file is found however deep it is.
- **When it is over.** `next_cursor` is `null` only at the end of the bucket. An
  answer with nothing and a `next_cursor` found nothing *yet*: say "nothing" only
  after the last one, and "no folder" only when no answer said `deeper`. `looked` is
  how many files that call went through. A `cursor` that no answer gave for the bucket
  is refused.
- **What it costs.** A cloud bucket answers about a thousand files to a request, so
  100,000 files are about 100 of its list requests, each time. Nothing goes on when
  nobody asks for the next part.
- A bucket that can't be read fails the call, as `listObjects` does. The cursor of
  the answer before still goes on from its place.

## Thumbnails

`storage::thumbnail` `{ bucket, key, edge? }` answers a light copy of a picture,
inline: `{ content_type, body_base64, width, height, source_width,
source_height, etag }`. `edge` is the longest side at most: 320, 640 (default)
or 1280, and never more than the picture's own.

- It reads PNG, JPEG, GIF and WebP (the first frame of an animation), told
  apart by their bytes and not by the key or the content type. It answers a
  JPEG, or a PNG when the picture has transparency.
- The copy is upright (the EXIF orientation is applied) and in sRGB, and has
  none of the original's metadata: no position, no camera, no profile. The
  colours come from the picture's profile: a PNG that has none and only tells
  its gamma (`gAMA`) is read as sRGB.
- `THUMBNAIL_UNSUPPORTED {bucket, key, reason}` when there is none to make: not
  such a picture, broken, over 40 MB or 64 megapixels, or one that takes more
  memory than it may. Asking again for the same `etag` changes nothing.
- The pictures being made take 640 MB together at most. What one needs is read
  from its headers before anything of it is opened, and counted while it is: a
  small file that opens to hundreds of megabytes (a compressed colour profile
  over 4 MB, a frame larger than its picture) is refused.
- Two are made at a time. A call that waited 8 seconds for its turn is
  `THUMBNAIL_BUSY {retry_after_seconds}`; one that took over 20 seconds is
  `THUMBNAIL_TIMEOUT`. The same picture asked for by many is made once, and
  asking again after a timeout waits for the same work.
- They are kept in `data/storage/thumbnails` under the engine's directory, up to
  256 MB, the ones used longest ago leaving first. Each belongs to one version of
  the object in one bucket, told by its provider, endpoint, region and name there:
  a bucket entry that comes to mean another one starts afresh, and a new key for
  the same one does not. The folder can be deleted at any time.
- The object is asked for (a HEAD) before a kept one is answered, so who can no
  longer read it gets nothing. A HEAD does not take the right to decrypt: of an
  object encrypted with a key of AWS KMS or Google Cloud KMS one byte is read as
  well, each time, and so it is in a bucket another worker serves, which does not
  say how its objects are encrypted. The same goes for one that is being made for
  another call.

## Object events

| Function | Args | Called when | Event |
|---|---|---|---|
| `storage::on-object-created` | `{ bucket, handler_timeout_ms? }` | An object is written to a bucket with a notifications source (PUT, multipart complete, copy-in; every write to a `local` bucket). | `{ bucket, key, size, etag, content_type, created_at, raw_event_id }` |
| `storage::on-object-deleted` | `{ bucket, handler_timeout_ms? }` | An object is removed from such a bucket. | `{ bucket, key, deleted_at, raw_event_id }` |

Both functions are private: only this worker calls them, once per event its
notifications source reports, and any worker may observe them. An observer
names one worker bucket in `args.bucket`; `handler_timeout_ms` (default 60000)
bounds how long its target may take per event. `created_at` and `deleted_at`
are when it happened, by the provider's clock, not when the worker heard of
it. An observer of a bucket without a running notifications source is rejected
with `CONFIG_ERROR`. A configuration change that removes a bucket, or its
`notifications:`, rejects the observers of that bucket with `CONFIG_ERROR` as
well; observers of a bucket whose source is configured but fails to start
stay, and receive events once it runs again.

Delivery is custom and at-least-once. For each event, the worker calls the
target of every observer of its bucket whose filters match, concurrently, and
the target receives the event itself (the observer's `capture` does not
apply). A target acks by returning `null` or `{ ack: true }`. The upstream
message (SQS, Pub/Sub, Cloudflare Queues) is acked only when every target
acked; `{ ack: false }`, an error or a timeout leaves it for redelivery. A
call of either function answers its caller `{ acked }`. With no observer of
the bucket, the worker builds no event and acks the upstream message.

```typescript
iii.registerFunction('uploads::on-created', async (event) => {
  await thumbnails.queue(event.bucket, event.key)
  return { ack: true }
})

iii.observe(
  { function_id: 'storage::on-object-created', args: { bucket: 'uploads', handler_timeout_ms: 30000 } },
  'uploads::on-created',
)
```

```rust
use iii_sdk::Source;
use serde_json::json;

iii.observe(
    Source::function("storage::on-object-deleted").args(json!({ "bucket": "uploads" })),
    "uploads::on-deleted",
);
```

A third function says that what [`storage::latestObjects`](#the-newest-files)
answers for a bucket changed:

| Function | Args | Called when | Event |
|---|---|---|---|
| `storage::on-latest-changed` | none | A file of the bucket was written or deleted by this worker or by its notifications source, a reading ended or found the first files, or the bucket's configuration changed. | `{ event_id, bucket }` |

It works for every bucket, with or without a notifications source. It is called
at most once a second for each bucket, the last change always included, and
waits for no answer: observe first, then ask `latestObjects` once, and again
after each call. Filter by `input.bucket` to follow one bucket. It reads
nothing: files that somebody else sent straight to a cloud bucket are only told
by a reading, which a question begins.

```typescript
// The target gets the engine's observation, with the event in `input`.
iii.registerFunction('gallery::on-latest-changed', async ({ input }) => gallery.refresh(input.bucket))
iii.observe('storage::on-latest-changed', 'gallery::on-latest-changed')
```

Filters narrow an observer further, by the event's fields:
`{ "input.key": { "$prefix": "avatars/" } }` delivers only keys under
`avatars/`, and an event it filters out counts as acked.

The worker itself observes two functions with internal handlers (metadata
`internal: true`, denied to agents): `configuration::on-updated`, filtered to
its entry's `configuration:updated` events, with `storage::on-config-change`,
and the secrets worker's `secrets::on-changed` with
`storage::on-secret-change` (the observer stays pending while the secrets
worker is not running). Both ignore their payload's values and re-read the
authoritative state.

`storage::saveBucket` and `storage::testBucket` accept literal credentials in
their input, so they are registered with `observable: false`: observing one
fails with `NOT_OBSERVABLE`.

> **R2 notifications v1 caveat:** the Cloudflare Queues consume-from-outside
> REST API is the youngest of the four upstreams. The worker probes the
> consume endpoint at startup and surfaces `CF_QUEUE_AUTH_FAILED` for
> 401/403, so token misconfiguration is visible immediately. If you hit
> redelivery or auth-scope edge cases in production, file an issue —
> v1.1 will finalize the consume path.

## Console explorer

When the worker is connected, it injects a `storage` page into the Console.
Wide panels use three simultaneous levels—buckets, folders/objects, and object
details—while narrow panels show one level at a time. The explorer supports
folder breadcrumbs, pagination, metadata inspection, direct upload, signed
download, copy-key, and delete actions. Uploads and downloads use the direct
transfer endpoints instead of moving file bodies through an inline RPC. A
bucket without signed links (a worker bucket, GCS without signing credentials)
is read in ranges through `storage::getObject` and written through
`storage::putObject`, up to 10 MiB per file.

For native local uploads, enable `providers.local.http`. Cloud uploads also
require the provider bucket to permit the Console origin through CORS.

The page's **configure** action opens a storage-specific editor while the
Console continues to own validation, dirty tracking, save, reset, and the
unsaved-change guard. The editor separates native-local runtime settings from
bucket mappings and presents only the fields relevant to Local, S3, GCS, R2,
or another worker. Saved changes are applied live; no storage setting requires a worker
restart.

## In the Chat

Where a file was put in a bucket in a conversation of the iii app (`putObject`,
`uploadFinish`, `completeMultipartUpload`, `copyObject`, `moveObject`), by any
agent, also one that runs `iii call storage::putObject …` in its shell, the
Chat shows the file instead of the call: a picture, a video that plays, or its
name, with its size and bucket, "Copy link" (its `iii://storage/…` reference)
and "Open", which goes to it in Storage. All that one answer put is one
message. A file sent straight to the bucket with a signed URL is no call of
this worker's, so it has none.

It is built from `native-ui/` (`@iii-dev/native-ui`, "Messages of the Chat")
and served by `storage::native-ui`; what it draws is read through
`storage::readForMessage`, a file or a light copy of a picture in parts, for
the version that was put. Both are internal, and agents may call neither.

## Bucket management

Bucket editors (the console, the iii app) create and change buckets through
four functions instead of rewriting the whole configuration. All four are
denied to agents by `iii-permissions.yaml` (they rewrite which providers and
credentials the worker uses, or send credentials where a candidate points).
Their requests refuse unknown keys and wrong-typed fields with `CONFIG_ERROR`
naming the field (keys starting with `_` are the engine's own metadata and are
ignored).

### Where credentials may go

A save makes the live bucket send its credentials to its endpoint; a test sends
them at once. Neither may become a way to read a credential the caller cannot
read (the vault never returns values, stored literals come back
`"__redacted__"`, files on the engine host are not readable through the bus):

- A value kept from the stored entry — a `"__redacted__"` restored, a `${VAR}`
  template left unchanged — only goes to the same provider and destination (the
  `endpoint_url` as scheme, host and port; else AWS, Google, or the R2 account).
  Moving the endpoint, account or provider needs the value entered again.
- A `secret://` / `env://` reference or a `credentials_file` that a stored bucket
  uses, in any credential field, only goes in the same field to a destination a
  stored bucket sends it to (entries that do not parse count too). `testBucket`
  counts every stored bucket, and so does `saveBucket`, except that a bucket
  moved to a new provider, endpoint or account takes its own `access_key_id`,
  `secret_access_key` and `account_id` along in the same fields when no other
  bucket shares them (only an identifier and a signature leave; the access key
  id follows even as a `secret://` reference because it is an identifier sent in
  clear in every SigV4 request — storing it as a secret keeps it out of the
  configuration, not out of requests). Its `session_token`, `credentials_json`
  and `credentials_file`, sent in clear or as bearer credentials, must be
  entered again, and a value another bucket shares (a Duplicate) needs a new
  one. An r2 API token always goes to Cloudflare's API, so it follows. A value
  never changes field. A Duplicate to the same endpoint keeps working.
- A `credentials_file` is a file of the engine host: a regular JSON key file of
  at most 64 KiB (never a FIFO or device), of type `service_account` or
  `authorized_user`, whose `token_uri` is Google's; one no stored bucket uses
  only goes to Google. Every failure gives the same message, including a key the
  auth library or Google refuses.
- The engine host's ambient credentials — the AWS default chain for an s3 bucket
  without keys, Google ADC for a gcs bucket without credentials — only go to the
  provider itself or to an endpoint a stored bucket already uses them with.
- A request may not introduce a `${VAR}` template (it reads the engine's
  environment, which nothing gates; `env://NAME` goes through the secrets
  worker's access rules), nor userinfo in `endpoint_url`. An r2 `account_id`
  must be a 32-hex account id before it becomes a hostname.

`credentials` stores its values as literals in the configuration, where
`configuration::get {raw: true}` shows them; the secrets vault is the intended
store.

### `storage::listBuckets`

`{}` → `{ buckets: [...], count, config_id, local_data_dir? }`, sorted by name.
`local_data_dir` is the full path of the folder that holds the local buckets: after
a change of the configuration entry that it could not apply, for example because
the address of its local listener is taken, the entry names another. Each bucket:
`name`, `provider`, `bucket` (the provider-side bucket), `region?` (s3),
`endpoint_url?` (userinfo stripped), `account_id?` (r2: the literal or the
reference as stored), `worker?` (worker: the serving worker), `display?`,
`uses_secrets`, `read_only` (see
[read-only buckets](#read-only-buckets-read_only-true)), `direct_downloads`
(whether a presigned GET works for it: false for gcs without signing
credentials or with an `endpoint_url` override, and for worker buckets), and
for a bucket that could not be built
`error` + `error_stage` (`config` | `secrets` | `auth`). Stored entries that do
not parse are listed too (`error_stage: "config"`).

### `storage::getBucket`

`{ name }` → `{ name, bucket }`: the entry as stored (`${VAR}` templates and
references unexpanded), sensitive literals and keys that are not fields as
`"__redacted__"` (a save keeps the stored value of either when the placeholder
comes back).

### `storage::saveBucket`

```json
{
  "name": "photos",
  "previous_name": "photos",
  "bucket": {
    "provider": "s3", "region": "us-east-1", "bucket": "my-photos",
    "endpoint_url": "https://minio.example.com", "force_path_style": true,
    "access_key_id": "secret://STORAGE_PHOTOS_ACCESS_KEY_ID",
    "secret_access_key": "secret://STORAGE_PHOTOS_SECRET_ACCESS_KEY",
    "display": { "icon": "image", "color": "#3B82F6" }
  },
  "credentials": { "session_token": "…" },
  "create_bucket": true
}
```

→ `{ name, saved: true, created_bucket?, error?, error_stage? }`.

- No `previous_name` creates (a taken name is refused); `previous_name == name`
  updates; another `previous_name` renames (a taken name is refused). A rename
  of an entry without `bucket` keeps pointing at the same provider-side bucket.
- Keys that are not fields of the provider are refused by name, and so are
  literal sensitive values inside `bucket`. `credentials` (`access_key_id`,
  `secret_access_key`, `session_token`, `credentials_json`,
  `notifications_api_token`) is merged over `bucket` — trace redaction hides a
  key named `credentials` whole. `"__redacted__"` keeps the stored value.
- The save is a read-modify-write of the whole raw value through
  `configuration::set`: `providers`, the other buckets and their templates and
  references are written back untouched. `configuration::set` has no
  compare-and-set, but answers the value it replaced: when another writer got in
  between, the edit is applied again on top of that writer's value (best
  effort). The answer comes after the runtime reloaded; `error` /
  `error_stage` is the saved bucket's build error (the entry is saved anyway).
  Refusals are `CONFIG_ERROR`.
- Changing a local bucket's `bucket` points it at another directory under
  `data_dir/buckets/`; objects are not moved.
- Known limit: a writer that rewrites the whole value without re-applying (the
  console's configuration editor, a hand `configuration::set`) and read before
  a save overwrites it. Only a compare-and-set in `configuration::set` can fix
  that.
- `create_bucket: true` (s3, r2, S3-compatible) creates the provider-side
  bucket when it does not exist (`created_bucket: true`; already there →
  `false`), sending the region as `LocationConstraint` except for AWS's
  `us-east-1` and r2. A failure is reported in `error` with the entry saved.
  Local buckets always create their directory.

### `storage::deleteBucket`

`{ name }` → `{ deleted }`. Removes the entry only — never objects, local data
or secrets. Removing the last bucket is allowed.

### `storage::testBucket`

`{ bucket?, name?, credentials?, timeout_ms? }` →
`{ ok, provider, latency_ms, message?, stage?, bucket_missing?, direct_downloads? }`.

Builds a throwaway client (one attempt, no retries) with every reference
resolved fresh — never from the cache — and lists one object at the root.
Failures are data, not errors: `stage` is `config` (the entry), `secrets` (a
reference did not resolve), `endpoint` (DNS, connect, TLS, timeout; for a
worker bucket, no worker serves its functions), `auth`
(rejected keys or signature, no credentials at all), `bucket` (NoSuchBucket,
with `bucket_missing: true`; another region) or `list` (anything else).
`timeout_ms` defaults to 10000 (max 30000). Without `bucket` it tests the
stored bucket `name`; with both, `name` supplies the `"__redacted__"` values and
unchanged `${VAR}` templates — and those values, like a reference a stored bucket
already uses, are only sent to that bucket's endpoint. A local bucket checks
that its directory can be written.

## Write controls

Create-only writes, moves, batch deletes, relay uploads and read-only buckets.
A client detects each one from what the engine reports about the running
worker, never from its version:

| Control | Detect it by |
|---|---|
| Create-only writes | the function's request schema declares an `if_none_match` property (`engine::functions::info { function_id }` → `request_schema`): `putObject`, `copyObject`, `presignUrl`, `completeMultipartUpload`, `moveObject`, `uploadStart` |
| Moves | `storage::moveObject` is registered |
| Batch deletes | `storage::deleteObjects` is registered |
| Relay uploads | `storage::uploadStart`, `uploadChunk`, `uploadFinish` and `uploadAbort` are registered |
| Read-only buckets | each `listBuckets` entry carries `read_only` |

Agents are not given these writes: like every other write, they are left
unmatched in [`iii-permissions.yaml`](iii-permissions.yaml), so an agent's
call needs approval (a test parses the file, and the repository's default
one, and fails if any rule allows a write).

### Create-only writes: `if_none_match: "*"`

Add `"if_none_match": "*"` (the only value) to a `putObject`, `copyObject`,
`moveObject`, `uploadStart`, `presignUrl` (`PUT`) or `completeMultipartUpload`
request: the write happens only if the key holds no object. Otherwise nothing
is written and the call fails with

```json
{ "code": "OBJECT_EXISTS", "bucket": "uploads", "key": "reports/q1.pdf" }
```

The condition is checked when the object is committed, so two writers racing
for one key cannot both succeed:

| Backend | `putObject`, `uploadFinish` | `copyObject`, `moveObject` | `presignUrl` `PUT` | `completeMultipartUpload` |
|---|---|---|---|---|
| `local` | checked under the directory's commit lock | same | the signed URL carries the condition; a taken key answers `412` | unsupported |
| `s3`, `r2` | `If-None-Match: *` | a server-side multipart copy (`UploadPartCopy`) completed with `If-None-Match: *` | a signed `If-None-Match: *` header; the provider answers `412` | `If-None-Match: *` |
| `gcs` | `ifGenerationMatch=0` | `ifGenerationMatch=0` on every call of the copy | a signed `x-goog-if-generation-match: 0` header; the provider answers `412` | unsupported |
| `worker` | refused (`PROVIDER_ERROR`, `inner_code: IF_NONE_MATCH_UNSUPPORTED`; `uploadStart` is unsupported) | refused the same way | unsupported | unsupported |

`copyObject`, `moveObject` and `uploadStart` also look the key up first, so a
taken key is refused before any byte moves. On S3 and R2 a create-only copy
is a multipart copy because S3-compatible stores differ on `CopyObject`
(MinIO ignores `If-None-Match` there) while they honour it on
`CompleteMultipartUpload`; the copy is still server-side, in 1 GiB parts,
and its ETag is a multipart one (`"…-N"`). A copy without the condition stays
one `CopyObject` up to 5 GiB and is a multipart copy above. A copy between
providers is a conditional `putObject`. On a local bucket every name on one
directory (`bucket:` shared by two bucket names) shares one commit lock. That
lock is the worker process's: two worker processes must not share a
`data_dir` (their staging files are protected from each other's cleanup, their
commits are not serialized).

With `if_none_match`, a signed `PUT` answer lists the headers the upload
must send unchanged (they are part of the signature):

```json
{
  "url": "https://…",
  "expires_at": "2026-12-17T12:00:00Z",
  "headers": { "Content-Type": "application/pdf", "If-None-Match": "*" }
}
```

Every signed `PUT` answer has `headers` (`Content-Type` alone without
`if_none_match`); GCS names its condition `x-goog-if-generation-match: 0`.
GCS signs a `PUT` only with signing credentials and no `endpoint_url`
override.

S3 and R2 completion always sends `If-None-Match: *`. Without the field a
taken key still fails as before (`PROVIDER_ERROR`, `PreconditionFailed`);
with it the error is `OBJECT_EXISTS`.

### Read-only buckets: `read_only: true`

```yaml
buckets:
  archive:
    provider: s3
    bucket: company-archive
    region: us-east-1
    read_only: true
```

Any provider takes it, and so does `saveBucket`. `listBuckets` answers
`read_only` for every bucket (`false` when unset). Every write to the bucket
fails before it reaches the provider with

```json
{ "code": "BUCKET_READ_ONLY", "bucket": "archive" }
```

that is `putObject`, `copyObject` and `moveObject` into it, `deleteObject`,
`deleteObjects`, `presignUrl` `PUT`, `presignPost`, `uploadStart`,
`uploadChunk` and `uploadFinish` (a relay session open when the flag is set
ends), `createMultipartUpload`, `presignUploadPart` and
`completeMultipartUpload`. Reads, signed `GET`s and copies out of the bucket
work.

The flag comes into force when the configuration that sets it is published,
for every bucket at once. `uploadFinish` checks it once more after sending
everything but the request that commits, so only that request can race the
flag: on S3 and R2 `CompleteMultipartUpload` (or the single `PutObject` of a
body under one part), on GCS the last piece (at most 256 KiB, or the single
upload of a body of up to one piece). A local bucket checks it under the
commit lock, with no window. The same holds for a `completeMultipartUpload` already sent when
the flag is set.

URLs signed before the flag was set:

- `local`: refused. The worker's listener checks the flag when a signed
  `PUT` or `POST` arrives (`403`) and again under the commit lock, so an
  upload already running when the flag is set is not committed either.
- `s3`, `r2`, `gcs`: a signed URL cannot be revoked; it works until it
  expires. `presignUrl` and `presignPost` sign for 600 seconds unless the
  caller asks for longer (at most a day), and `presignUploadPart` for at most
  600. Give the bucket read-only credentials as well when the provider must
  refuse too.

A local bucket that shares its directory with a `read_only` one (two bucket
names, one `bucket:`) must be `read_only` too: otherwise it is unavailable
(`BUCKET_UNAVAILABLE`, stage `config`, naming both).

### `storage::moveObject`

```json
{ "bucket": "uploads", "source_key": "inbox/q1.pdf", "key": "reports/q1.pdf", "if_none_match": "*" }
```

```json
{
  "etag": "\"9b2cf535f27731c974343645a3985328\"",
  "size": 52133,
  "server_side": true,
  "source_deleted": true,
  "source_check": "conditional"
}
```

A rename inside one bucket: the object is copied to `key`, then the source is
deleted if it is still the object that was copied. `version_id` is added
when the provider versions objects. Once the copy is made the call succeeds:
when the source stays, `source_deleted` is `false` and `source_error` says
why, with the code a `deleteObject` would have answered or
`SOURCE_CHANGED` (the source was replaced after it was copied and is left
alone):

```json
{ "…": "…", "source_deleted": false, "source_check": "head",
  "source_error": { "code": "SOURCE_CHANGED", "message": "…" } }
```

`source_check` says how "still the object that was copied" was checked:

- `conditional`: by the delete itself, atomically. `local` (under the commit
  lock), `gcs` (`ifGenerationMatch` of the copied generation) and S3/R2
  stores that honour `If-Match` on `DeleteObject` (AWS S3). There the
  condition is the ETag, which an overwrite with the same bytes keeps: on a
  versioned bucket the version id is compared as well, by a HEAD right before
  the delete.
- `head`: the source's ETag is read right before an unconditional delete; a
  source replaced in between (a window of one round trip) is deleted. S3/R2
  stores that ignore `If-Match` on `DeleteObject` (MinIO). On a versioned
  bucket the replaced object is still there as the noncurrent version behind
  the delete marker.

On S3 and R2 the worker learns which one a bucket is the first time it moves
an object there (again after the worker restarts or the bucket is
reconfigured): it writes an object under `.iii-storage/probe/`, deletes it
with a wrong `If-Match`, expects `412`, and removes the probe. On a
versioned bucket it removes the probe's version and delete marker by id;
credentials without `s3:DeleteObjectVersion` leave one probe version (and
marker) behind each time. When the probe cannot be written (read-only
credentials) or its delete gets no clear answer (a timeout, a `503`), moves
use `head` and the probe is tried again after 10 minutes. Deletes never fall back to an unconditional delete without saying
so.

Keys under `.iii-storage/` are the worker's own: every call naming one is
`INVALID_KEY`, `listObjects` never shows them, and they raise no object
events.

Per backend:

- `local`: a hard link and a metadata write under the commit lock, at once
  whatever the size.
- `s3`, `r2`: the copy pinned to the source's ETag (`CopyObject` with
  `x-amz-copy-source-if-match`, or a multipart copy whose parts carry it),
  then the delete above. Any size.
- `gcs`: a server-side copy (`objects.rewrite`, as many calls as it needs)
  while the source's live generation is the one read, then a delete with
  `ifGenerationMatch` of that generation, at any size.

An empty object is copied to S3 and R2 with `if_none_match` as it was when its
metadata was read: a source replaced after that is not `SOURCE_CHANGED`, and a
move leaves it in place.

`server_side: false` means the bytes went through the worker (a backend
without its own move, up to 64 MiB, or 10 MiB in a worker bucket, like
`copyObject`): the worker reads the
body and then the metadata and writes nothing if the source's ETag changed in
between; the source's removal is then `head`. A missing source is
`OBJECT_NOT_FOUND` and a source replaced during the copy `SOURCE_CHANGED`
(nothing written), both naming it; moving a key onto itself is
`CONFIG_ERROR`.

### `storage::deleteObjects`

```json
{ "bucket": "uploads", "keys": ["a.txt", "b.txt", "../c.txt"] }
```

```json
{
  "deleted": ["a.txt", "b.txt"],
  "errors": [{ "key": "../c.txt", "code": "INVALID_KEY", "message": "…" }]
}
```

Up to 1000 different keys (more is `CONFIG_ERROR`); a key given twice is
deleted once.
`deleted` lists keys in request order, missing ones included (deleting
nothing is not an error, as with `deleteObject`). Each failed key is in
`errors` with the code a `deleteObject` of it would have answered. The call
itself fails only for the bucket (`UNKNOWN_BUCKET`, `BUCKET_READ_ONLY`) or a
malformed request. S3 and R2 send one `DeleteObjects` request; when that
request fails as a whole, every key it carried is in `errors` with its code
and a message saying so (some may be gone: list them to see). The other
backends delete eight keys at a time.

### Relay uploads

For a client that cannot reach the bucket's endpoint (an app over the engine
connection, a GCS bucket that cannot sign, a local bucket without `http`), or
a file over the 10 MiB `putObject` cap, the bytes go through the engine in
chunks:

| Call | Request | Answer |
|---|---|---|
| `storage::uploadStart` | `{ bucket, key, content_type?, size, if_none_match? }` | `{ upload_id, chunk_bytes, expires_at }` |
| `storage::uploadChunk` | `{ upload_id, offset, body_base64 }` | `{ received, expires_at }` |
| `storage::uploadFinish` | `{ upload_id, sha256? }` | `{ etag, size, version_id?, uri }` |
| `storage::uploadAbort` | `{ upload_id }` | `{ aborted }` |

```ts
const { upload_id, chunk_bytes } = await iii.call({
  function_id: 'storage::uploadStart',
  payload: { bucket: 'uploads', key: 'videos/demo.mp4', content_type: 'video/mp4', size: file.length, if_none_match: '*' },
})
for (let offset = 0; offset < file.length; offset += chunk_bytes) {
  const body_base64 = file.subarray(offset, offset + chunk_bytes).toString('base64')
  await iii.call({ function_id: 'storage::uploadChunk', payload: { upload_id, offset, body_base64 } })
}
const sha256 = createHash('sha256').update(file).digest('base64')
const { etag, uri } = await iii.call({ function_id: 'storage::uploadFinish', payload: { upload_id, sha256 } })
```

- The `upload_id` is a bearer capability: whoever holds it can send the
  session's chunks, finish or abort it, whichever caller started it. Keep it
  as private as the bytes.
- Chunks go in order: `offset` is the number of bytes sent so far and a
  chunk holds at most `chunk_bytes` (8 MiB, decoded). Another offset is
  `UPLOAD_OFFSET_MISMATCH` with `received`, where to resume. The last chunk
  sent again with the same bytes (an answer lost on the way) is answered
  again and not written twice; with other bytes it is
  `UPLOAD_OFFSET_MISMATCH`. Bytes past `size` are `BODY_TOO_LARGE`.
- Nothing is visible at `key` before the finish. `sha256` (base64 of the
  whole body's SHA-256) is checked before anything is committed:
  `CHECKSUM_MISMATCH` with `expected` and `actual` ends the session. A finish
  with fewer bytes than `size` is `UPLOAD_INCOMPLETE` and keeps the session.
  A finish sent again gets the same answer for 10 minutes, and waits for it
  while the first one runs; with another `sha256` than the committed bytes'
  it is `CHECKSUM_MISMATCH` (the object stays).
- `uploadAbort` answers `aborted: false` when there was no such session.
  Any other call naming a session that is gone is `UPLOAD_NOT_FOUND`, or, for
  10 minutes, why the worker ended it (below).
- A session ends, and what it staged is removed, when no byte arrived for
  5 minutes before its first byte or for an hour after it (`expires_at`;
  empty, repeated or refused chunks do not move it, and a call past it is
  `UPLOAD_NOT_FOUND`), when its bucket is removed or reconfigured
  (`UPLOAD_ABORTED` with `reason`) or made read-only (`BUCKET_READ_ONLY`),
  and when the worker stops (`UPLOAD_ABORTED`; `uploadStart` is then
  `BUCKET_UNAVAILABLE`). A configuration ends its sessions as it is
  published: putting the old one back does not revive them. Sessions live in
  the worker process, which waits up to 10 seconds for them to be removed
  before it stops. When the provider refuses to remove what a session staged,
  or does not answer, the session is over all the same and the worker asks
  again every 30 seconds for an hour (for the last 1024 of them); past that,
  or once the worker stops, it stays until the provider expires it (below).
- A bucket configured as before but unusable for now (a secret that did not
  resolve: `BUCKET_UNAVAILABLE`) is answered as such and its sessions stay:
  retry the chunk or the finish.
- At most 32 sessions are open at once (`--relay-max-sessions`,
  `STORAGE_RELAY_MAX_SESSIONS`, 1 to 10 000): past it `uploadStart` is `TOO_MANY_UPLOADS`
  with `retry_after_seconds`, when the first idle session can expire. The
  sessions' buffers share 512 MiB (`--relay-memory-mib`,
  `STORAGE_RELAY_MEMORY_MIB`, at least 80 so one S3/R2 session with the
  largest part fits; the worker does not start otherwise): each reserves what
  its backend buffers at once (below) and the 8 MiB of the one chunk it
  decodes at a time, and a start past the budget is `UPLOAD_BUSY` with
  `budget_bytes`, `needed_bytes` and `retry_after_seconds`.

Per backend:

- `local`: a staging file in the store (nothing buffered but the chunk), moved
  into place at the finish under the commit lock. A staging file is locked
  while its upload has it open; files left by a stopped worker are removed
  when the store opens again, after two hours, unless another process still
  holds them.
- `s3`, `r2`: a multipart upload with 8 MiB parts, larger when the size needs
  more than 10 000, up to 64 MiB: a relay upload is at most 10 000 × 64 MiB
  (625 GiB; larger is `OBJECT_TOO_LARGE` at the start). It buffers one part,
  and every part but the last has the same size, as R2 requires. The upload
  is created with the first full part; a body under one part is one
  `PutObject` at the finish. An abort sends
  `AbortMultipartUpload`; uploads left by a stopped worker, or that the
  provider refused to abort, need the bucket's incomplete-multipart lifecycle
  rule (R2 has one of 7 days by default).
- `gcs`: a resumable upload session, sent in 8 MiB pieces (one buffered, and
  up to 256 KiB more at the finish); what GCS says it did not keep of a piece
  is sent again. A body of up to one piece is one upload at the finish. An
  abort cancels the session; GCS expires one left behind after a week.

### Guarantees by provider

What holds after these fixes, as the e2e suite checks it (MinIO and
fake-gcs-server) and as the providers document it (AWS S3, R2, GCS):

| Guarantee | `local` | AWS S3 | R2 | GCS | MinIO | fake-gcs-server |
|---|---|---|---|---|---|---|
| Create-only `putObject`, `uploadFinish`, signed `PUT` | atomic | atomic | atomic | atomic | atomic | `putObject` atomic; relay finish: the start-time lookup only (resumable uploads ignore the condition); no signed `PUT` behind an `endpoint_url` |
| Create-only `copyObject`, `moveObject` | atomic | atomic (completion) | atomic where R2 honours `If-None-Match` on completion | atomic | atomic (completion), e2e races six writers | the lookup only (`rewriteTo` ignores the condition) |
| Move's source removal | `conditional` | `conditional` (documented; the probe checks) | `conditional` or `head`, as the probe finds | `conditional` | `head` | answers `conditional`, but the emulator ignores `ifGenerationMatch` on delete |
| A copy through the worker writes nothing when the source changed between its reads | yes | yes | yes | yes | yes | yes |
| `read_only` against URLs signed before it | refused | valid until expiry | valid until expiry | valid until expiry | valid until expiry | valid until expiry |

### Error codes

| Code | Fields | Meaning |
|---|---|---|
| `OBJECT_EXISTS` | `bucket`, `key` | A create-only write found the key taken. |
| `BUCKET_READ_ONLY` | `bucket` | A write to a `read_only` bucket. |
| `UPLOAD_NOT_FOUND` | `upload_id` | The relay session never existed, ended, failed or expired. |
| `UPLOAD_OFFSET_MISMATCH` | `upload_id`, `offset`, `received` | A chunk that does not start at `received` (and is not the last chunk again). |
| `UPLOAD_INCOMPLETE` | `upload_id`, `received`, `size` | A finish before `size` bytes arrived. |
| `UPLOAD_ABORTED` | `upload_id`, `reason` | The session's bucket was removed or reconfigured, or the worker is stopping. |
| `LATEST_OFF` | | `latestObjects` with `latest_max_files: 0` in the configuration. |
| `THUMBNAIL_UNSUPPORTED` | `bucket`, `key`, `reason` | No thumbnail can be made of this version of the object. |
| `THUMBNAIL_BUSY` | `retry_after_seconds` | Other thumbnails are being made; retry. |
| `THUMBNAIL_TIMEOUT` | `bucket`, `key`, `seconds` | Reading the object and making its thumbnail took too long. |
| `CHECKSUM_MISMATCH` | `upload_id`, `expected`, `actual` | The body's SHA-256 is not the one stated. |
| `SOURCE_CHANGED` | `bucket`, `key` (the source) | A `copyObject`, `moveObject` or `thumbnail` source was replaced while it was being read: nothing was written; retry. In a move's `source_error`, the source was replaced after the copy and was left in place. |
| `TOO_MANY_UPLOADS` | `limit`, `retry_after_seconds` | The worker's relay sessions are all open. |
| `UPLOAD_BUSY` | `budget_bytes`, `needed_bytes`, `retry_after_seconds` | The relay sessions' memory budget is held. |

## RPC reference notes

### Inline object calls are intentionally limited

`storage::putObject` and `storage::getObject` are convenience functions for
small configuration fragments, thumbnails, test fixtures, and similar values.
They are not streaming APIs: the full object crosses the iii engine as base64
and is held in memory. The decoded body is capped at 10 MiB. For files—even
when a file happens to fit below that cap—prefer direct transfer endpoints:

- upload: `storage::presignPost` for local multipart POST, or
  `storage::presignUrl` with `method: "PUT"`;
- download: `storage::presignUrl` with `method: "GET"`.

### `iii://storage/<bucket>/<key>` — the object reference

`listObjects`, `latestObjects` and `findObjects` (each object), `putObject`, `headObject` and `getObject` answer
`uri: "iii://storage/<bucket>/<key>"`, the engine-wide reference to an object:
the iii apps and the ADE open it in their own viewer, and it carries no token
and never expires. Show the person the `uri`; presign only for a browser or a
program outside iii.

`<bucket>` is the bucket's name in this worker's configuration (the one every
call takes). The bucket and each `/`-separated segment of the key are
percent-encoded as UTF-8 except `A-Z a-z 0-9 - . _ ~`, keeping the `/` between
segments, and the reference's final `.` is written `%2E` so it survives the end
of a sentence (a `.` ending an inner segment stays): `q4/raw data.csv` in
`acme-reports` is `iii://storage/acme-reports/q4/raw%20data.csv`, `notes.` is
`…/notes%2E`. An object whose key has an empty, `.` or `..` segment (a final
`/` aside) or a control character has no `uri`: no reference can name it, and
the apps refuse to open one.

### `storage::getObject` — ranged reads

`offset` (default 0) and `length` (default: to the end) read a byte range of
any object; the response adds `offset` and `length` (the bytes returned) while
`size` stays the object's total size. The 10 MiB cap applies to the bytes
returned, so `{ offset, length: 2097152 }` chunks read a 2 GB video. An
`offset` equal to the size returns an empty body; past it, `INVALID_RANGE
{offset, size}`. S3 and R2 send a `Range` GET, GCS a ranged download pinned to
the generation it read, local storage seeks.

### Object keys

Every call that takes a `key` (`putObject`, `getObject`, `headObject`,
`deleteObject`, `copyObject` (both keys), `presignUrl`, `presignPost`) refuses a key with a `.` or `..`
segment and returns `INVALID_KEY`. Segments are read the way a URL parser reads
them: `%2e` (any case) is a dot, a backslash separates segments like a slash,
and a tab, CR or LF is ignored, so `../escape`, `a/./b`, `%2e%2e/x` and
`a\..\x` are all refused. A path-style S3 endpoint and the presigned URLs of
S3, R2 and GCS carry the key in a URL path, where a literal `.` or `..` segment
would be resolved to another path or bucket; the GCS presigner also reads `%2e`,
a backslash and tab/CR/LF that way. One rule for every backend keeps a key that
works on one from failing on another, at the cost of refusing keys such as
`C:\dir\..\file` that the S3 SDK (which encodes `%` and `\`) and the local
backend (which hashes keys) would have stored safely. Dots inside a name
(`a.b`, `..a`, `...`) are fine. `listObjects` is unaffected: `prefix` is a
query parameter.

An object written before this rule with such a key (possible with the local
backend, GCS, S3 virtual-hosted endpoints, and S3 path-style endpoints for keys
like `%2e%2e/x` or `a\..\b`, which the SDK encoded) still shows in `listObjects`,
but this worker can no longer read or delete it: remove it with the
provider's own tools. An empty key keeps its earlier code (`CONFIG_ERROR`, and
`INVALID_PRESIGN_PARAMS` from `presignPost`).

### `storage::copyObject` — copy between keys and buckets

```ts
const { etag, size, server_side } = await iii.call({
  function_id: 'storage::copyObject',
  payload: {
    source_bucket: 'staging',
    source_key: 'uploads/1f/app.dmg',
    bucket: 'cdn',
    key: 'apps/app/1.0.0/app.dmg',
    // Optional. Without these three the copy keeps the source's headers.
    content_type: 'application/x-apple-diskimage',
    cache_control: 'public, max-age=31536000, immutable',
    metadata: { release: '1.0.0' },
  },
})
```

When the provider can reach both buckets with one set of credentials — S3 or
R2 buckets on the same endpoint, region and access key, or two `local`
buckets, GCS buckets on the same endpoint and credentials — it copies the
object itself (`server_side: true`): the bytes never pass through the worker
or the engine, whatever their size. S3 and R2 send a `CopyObject` pinned to
the source's ETag up to 5 GiB, and a multipart copy (`UploadPartCopy`, each
part pinned to that ETag) above it or when the copy is create-only; GCS
copies pinned to the source's generation; local storage streams the file to
a new one. Two buckets served by the same worker copy inside it when it can
([Worker buckets](#worker-buckets)). Any other pair is copied through the
worker (`server_side: false`): the object is read whole into memory and
written, up to 64 MiB, or 10 MiB when either bucket is a worker bucket
(`OBJECT_TOO_LARGE` above that, before anything is written); when the
source's ETag differs between the body and the metadata reads, nothing is
written (`SOURCE_CHANGED`: retry). `if_none_match: "*"` makes the copy
[create-only](#create-only-writes-if_none_match-).

Setting any of `content_type`, `cache_control` and `metadata` replaces all
three on the copy (S3's `REPLACE`): an unset content type or metadata is the
source's, an unset cache control is dropped. A missing source is
`OBJECT_NOT_FOUND` naming the source, a source replaced during the copy
`SOURCE_CHANGED` naming it (nothing written; retry); copying an object onto
itself is `CONFIG_ERROR`. Both keys follow the rule below.

### `storage::presignPost` — multipart upload

Returns `{ url, fields, expires_at }`. Add every returned field to a
`multipart/form-data` body before the `file` part. Native local storage streams
the file to disk and can enforce optional `max_size_bytes` without buffering.
Other providers currently return `PRESIGN_UNSUPPORTED`; use a signed PUT there
(a worker bucket has no signed URLs: write it through `storage::putObject`).

### `storage::presignUrl` — GET-only response-override params

Two optional fields are accepted only when `method` is `"GET"`. Passing
either on a `PUT` presign returns `INVALID_PRESIGN_PARAMS`.

| Field | Type | Description |
|---|---|---|
| `response_content_disposition` | `string` (optional) | Override `Content-Disposition` header on the served response (e.g. `"attachment; filename=\"report.pdf\""`). |
| `response_content_type` | `string` (optional) | Override `Content-Type` header on the served response (e.g. `"application/pdf"`). |

```ts
const { url } = await iii.call({
  function_id: 'storage::presignUrl',
  payload: {
    bucket: 'uploads',
    key: 'reports/q1.pdf',
    method: 'GET',
    expires_in_seconds: 300,
    response_content_disposition: 'attachment; filename="q1.pdf"',
    response_content_type: 'application/pdf',
  },
})
```

### Local signed downloads: Range and HEAD

The native local download route answers `HEAD` and honours `Range`, so a video
player can seek: `Accept-Ranges: bytes` on every answer; `bytes=a-b`, `bytes=a-`
and `bytes=-n` → `206 Partial Content` with `Content-Range`; a range that starts
at or past the end, `bytes=-0`, or any range of an empty object → `416` with
`Content-Range: bytes */size`. A request for several ranges (`bytes=0-1,5-6`),
another unit, or a malformed or inverted range is answered with the whole
object (`200`), which RFC 9110 allows; `If-Range` naming another version does
the same. Downloads carry `X-Content-Type-Options: nosniff` and
`Content-Security-Policy: sandbox`, so an HTML object never runs as a page of
the listener's origin. The signing key is per worker process: URLs issued
before a restart answer `401`. `presignUrl` refuses control characters in
`response_content_disposition` / `response_content_type`.

## Local development & testing

The committed `config.yaml` declares a single `scratch` bucket served directly
by the worker. Pass it as a seed so the `configuration` worker picks it
up on first boot — zero cloud credentials required.

```bash
# In one terminal: start the engine (must include the configuration worker)
iii --config config.yaml

# In another: build & run the worker, seeding config.yaml on first registration
cargo run --release -- --url ws://127.0.0.1:49134 --config ./config.yaml
```

The worker registers its schema with the `configuration` worker (seeding
`config.yaml` if no stored value exists), fetches the live config, initializes
the native store and optional direct-transfer HTTP listener, and registers
`storage::putObject`, `storage::getObject`, `storage::deleteObject`,
`storage::copyObject`, `storage::moveObject`, `storage::deleteObjects`,
`storage::presignUrl`, `storage::presignPost`, `storage::headObject`,
`storage::uploadStart`, `storage::uploadChunk`, `storage::uploadFinish`,
`storage::uploadAbort`, the multipart controls,
`storage::listBuckets`, `storage::listObjects`, `storage::findObjects`, `storage::getBucket`,
`storage::saveBucket`, `storage::deleteBucket` and `storage::testBucket`. Files land under
`data/storage/` under `III_COMPOSE_DIR` (configurable via
`providers.local.data_dir`).

Running `--manifest` prints the registry-publish JSON without touching the
engine — useful when testing CI flows:

```bash
cargo run -- --manifest | jq .
```

### Tests

```bash
cargo test --lib                # unit tests (config, manifest, handlers, object events)
cargo test --test schemas       # schema regression for every `storage::*` RPC
cargo test --test manifest      # `--manifest` subprocess contract
cargo test --test integration   # spec §9 pattern A: spawns engine + worker
cargo test --test worker_bucket # worker buckets through an in-memory provider
```

`tests/integration.rs` self-skips when the `iii` engine is not available on
`PATH`. Native local tests require no external storage dependency. The richer
per-provider e2e suite under `tests/e2e/`
is env-var-gated — see `tests/e2e/run-tests.sh` for the orchestrator. Its
harness covers bucket management, ranged reads and HTTP Range against every
selected provider (`--providers=local` needs nothing; `all` adds MinIO through
docker compose).

The write controls run against each backend directly in
`tests/e2e/writes.rs`: local always, S3 and GCS against the compose stack's
MinIO and fake-gcs-server:

```bash
cd tests/e2e && docker compose --profile cloud --profile gcs up -d --wait minio fake-gcs
STORAGE_E2E_S3_ENDPOINT=http://127.0.0.1:9000 STORAGE_E2E_GCS_ENDPOINT=http://127.0.0.1:4443 \
  cargo test --all-features --test schemas e2e::writes
docker compose --profile cloud --profile gcs down -v
```

### Verification before publishing

The full preflight checklist for binary workers
([`docs/sops/binary-worker.md`](https://github.com/iii-hq/workers/blob/main/docs/sops/binary-worker.md) §11):

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
./target/debug/storage --manifest | jq .
```

### S3 multipart provider contract (opt-in)

This check is for an **isolated test bucket**, never a production bucket. Set
`S3_TEST_ENDPOINT`, `S3_TEST_BUCKET`, `S3_TEST_REGION`, `AWS_ACCESS_KEY_ID`,
and `AWS_SECRET_ACCESS_KEY` in your environment (and `AWS_SESSION_TOKEN` if
needed), then run:

```sh
cargo test --manifest-path storage/Cargo.toml --test schemas e2e::multipart::multipart_contract -- --ignored --exact
```

Add `--nocapture` after `--exact` to display the conditional probe result.

The endpoint uses path-style addressing. The test creates a unique
`qa/multipart/<uuid>/` prefix, checks SHA256/COMPOSITE multipart uploads,
incorrect checksums, ETags, abort, metadata and ranged reads, and attempts to
remove only its own uploads and objects. A missing required variable fails the
explicit run. The conditional-completion probe reports whether an existing
object was rejected with `PreconditionFailed`, explicitly reports `NotImplemented`,
or reports that the precondition was ignored. Other errors fail the test.
A successful SDK test does not establish browser CORS, exposed ETag, signed
Content-Length enforcement, lifecycle cleanup, or provider/version compatibility:
verify those separately against the actual product before enabling uploads.
Never record credentials or signed URLs in test evidence.

### R2 multipart contract (opt-in)

This check is also for an **isolated test bucket**. Set `R2_ACCOUNT_ID`,
`R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` and `R2_TEST_BUCKET`, then run:

```sh
cargo test --manifest-path storage/Cargo.toml --test schemas e2e::r2::r2_multipart_contract -- --ignored --exact
```

The test drives the worker's own controls on one `qa/multipart/<id>/` key. A
signed part URL must refuse other bytes and a request without its signed
header; the part and object ETags must be the MD5 values of the R2 contract; a
swapped ETag and a completion onto the taken key must fail; abort must be
repeatable. It removes its uploads and its object, and it does not establish
browser CORS or lifecycle cleanup.
