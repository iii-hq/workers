# Changelog

## 0.3.0

### Added

- **Create-only writes.** `if_none_match: "*"` on `putObject`, `copyObject`, `moveObject`,
  `uploadStart`, `presignUrl` (`PUT`) and `completeMultipartUpload` writes only when the key
  holds no object, checked when the object is committed; a taken key is `OBJECT_EXISTS
  {bucket, key}`. Clients detect it from the request schema (`engine::functions::info` →
  `request_schema` declares `if_none_match`).
- **`storage::moveObject`** `{ bucket, source_key, key, if_none_match? }` renames inside one
  bucket: a copy, then the source's delete if it is still the object copied. Once the copy is
  made the call succeeds: when the source stays (it was replaced, or its delete failed) the
  answer says `source_deleted: false` with `source_error {code, message}`, not an error.
  `source_check` says how the source was checked: `conditional` (local, GCS, S3 stores that
  honour `If-Match` on DeleteObject) or `head` (a HEAD right before an unconditional delete,
  e.g. MinIO). A source replaced during the copy is `SOURCE_CHANGED {bucket, key}` and nothing
  is written.
- **`storage::deleteObjects`** `{ bucket, keys }` deletes up to 1,000 keys and answers
  `{ deleted, errors[{key, code, message}] }`, per key even when the provider's request fails
  as a whole.
- **Relay uploads.** `uploadStart`, `uploadChunk`, `uploadFinish` (optional SHA-256) and
  `uploadAbort` send an object of any size through the engine in 8 MiB chunks. The
  `upload_id` is a bearer capability. A session ends after 5 minutes without its first byte or
  an hour without a new one, and when its bucket is removed, reconfigured (`UPLOAD_ABORTED`)
  or made read-only; at most `--relay-max-sessions` (32) are open (`TOO_MANY_UPLOADS`) and
  their buffers share `--relay-memory-mib` (512 MiB, `UPLOAD_BUSY`), both with
  `retry_after_seconds`.
- **Read-only buckets.** `read_only: true` on any bucket refuses every write with
  `BUCKET_READ_ONLY {bucket}`; `listBuckets` reports `read_only`. On a local bucket a PUT/POST
  URL signed before the flag is refused too; S3, R2 and GCS signed URLs stay valid until they
  expire (600 seconds unless the caller asks for longer).
- **Worker buckets** (`provider: worker`) take `read_only`, `moveObject` (through the worker,
  up to 10 MiB) and `deleteObjects`. Their provider contract has no conditional write, so
  `if_none_match` on a write into one is refused before anything is written (`PROVIDER_ERROR`,
  `inner_code: IF_NONE_MATCH_UNSUPPORTED`), and `uploadStart` is unsupported.
- New error codes: `OBJECT_EXISTS`, `BUCKET_READ_ONLY`, `SOURCE_CHANGED`, `UPLOAD_NOT_FOUND`,
  `UPLOAD_OFFSET_MISMATCH`, `UPLOAD_INCOMPLETE`, `UPLOAD_ABORTED`, `CHECKSUM_MISMATCH`,
  `TOO_MANY_UPLOADS`, `UPLOAD_BUSY`.

### Changed

- **Breaking:** keys under `.iii-storage/` are the worker's own (the S3 delete probe): every
  call naming one is `INVALID_KEY`, and `listObjects` and object events leave them out.
- `copyObject` on S3 and R2 copies objects over 5 GiB server-side, as a multipart copy whose
  parts are pinned to the source's ETag (the copy's ETag is a multipart one, `"…-N"`); a
  create-only copy is always one. Copies through the worker write nothing when the source
  changes between their reads (`SOURCE_CHANGED`).
- `copyObject` between two GCS buckets on the same endpoint and credentials is server-side
  (it went through the worker, capped at 64 MiB).
- Signed `PUT` answers carry `headers`: the headers the upload must send unchanged.
- Agents' writes stay approval-gated: every write function is left unmatched in
  `iii-permissions.yaml`, and a test fails if any rule allows one.

### Fixed

- A direct PUT to a local bucket dropped during the commit no longer leaves its staging file
  behind; staging files older than two hours are swept when the store opens, unless an
  upload (of this or another process) still holds them.
- Two bucket names on one local directory share its commit lock and its read-only flag.
