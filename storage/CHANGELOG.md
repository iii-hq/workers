# Changelog

## Unreleased

### Added

- **A message in the iii app's Chat** where a file was put in a bucket (`putObject`,
  `uploadFinish`, `completeMultipartUpload`, `copyObject`, `moveObject`), whichever agent put it:
  the picture, the video or the file by its name, with how big it is and where, its link, and
  Open, which goes to it in Storage. The files of one answer are one message. It needs an iii app
  that draws catalogue 10; an older one shows the calls as before.
- **Finding a file.** `storage::findObjects` `{ bucket, text, cursor? }` answers the files and folders
  of a bucket whose name has the words, newest first within an answer. No provider searches, so it goes
  through the bucket's list, about a second a call and at most about 1,000 files and folders an answer, and
  `next_cursor` says where to go on. Folders more than 64 deep aren't named: `deeper` says there are some.
  Agents may call it without asking.

### Fixed

- **A confirmed upload to a local bucket survives a power cut.** The worker had the disk write the
  bytes of a file before it answered, but not its metadata file nor the names of both. For some
  seconds a power cut could take an upload that was answered, and with an overwrite the version
  before it too. The same goes for `copyObject`, `moveObject`, `uploadFinish`, signed uploads and
  `deleteObject`, which also left an object that could be neither read nor deleted when it was
  interrupted halfway. An upload takes one write of the disk more for its metadata and one for its folder.

## 0.4.0

### Added

- **The newest files.** `storage::latestObjects` `{ buckets?, limit?, per_bucket?, before?,
  refresh? }` answers the newest files of every bucket together, newest first, with each
  bucket's state, count and first-level folders. The worker reads a bucket when somebody asks,
  keeps its newest files in memory, and adds its own writes and what a notifications source
  reports. Long runs of files of one folder are folded into `rest: { prefix, files }`.
  `latest_max_files` in the configuration (default 50,000 files a bucket) limits the reading;
  `0` turns it off (`LATEST_OFF`).
- **`storage::on-latest-changed`** `{ event_id, bucket }` is called, at most once a second for a
  bucket, when what `latestObjects` answers for it changed.
- **Thumbnails.** `storage::thumbnail` `{ bucket, key, edge? }` answers a light copy (320, 640 or
  1280) of a PNG, JPEG, GIF or WebP picture of any bucket: upright, in sRGB, without metadata, a
  PNG when it has transparency and else a JPEG. Kept on disk, up to 256 MB. New errors:
  `THUMBNAIL_UNSUPPORTED`, `THUMBNAIL_BUSY`, `THUMBNAIL_TIMEOUT`.
- Agents may call both without asking, like `listObjects` and `getObject`.

### Changed

- Listing a local bucket for the newest files goes through its folder once, not once a page.
- `created_at` and `deleted_at` of the events of GCS and R2 buckets are when it happened, as the
  provider says and as in S3's, no longer when the worker read the message.

## 0.3.1

### Changed

- Relay sessions end when the configuration that removes, changes or makes read-only their
  bucket is published, not at their next call: what they staged is removed at once, their slot
  is given back, and putting the old configuration back does not revive them. For 10 minutes
  every call naming one is told why (`UPLOAD_ABORTED`, `BUCKET_READ_ONLY`), not only the first.
- Relay sessions reserve what their backend buffers and the one chunk they decode at a time. S3,
  R2 and GCS sessions buffer one part, no longer a part and a chunk: over one part they
  reserve as much as before; local sessions now reserve up to 8 MiB.
- `deleteObjects` counts a repeated key once against its limit of 1,000.
- A worker bucket's provider may answer `cache_control` in `headObject`; copies and moves
  through the worker then keep it.

### Fixed

- R2 refused to complete relay uploads whose chunks were not the part size: every part but the
  last now has the same size.
- A GCS relay upload whose session kept only part of a piece went on as if it held it all, and
  failed later: the rest is sent again from where GCS stopped.
- A create-only copy or move between GCS locations or storage classes failed when it took more
  than one call; it is now one `objects.rewrite` with both conditions on every call. A refused
  one is told apart (`OBJECT_EXISTS` or `SOURCE_CHANGED`) by the source's generation, not by a
  later look at the destination.
- `read_only` on a local bucket took effect while its configuration was still being prepared,
  even if it was then rejected; it now does when the configuration is published.
- A write read a bucket's backend and its `read_only` flag at two moments, so a configuration
  published in between could be missed. A read-only bucket now answers `BUCKET_READ_ONLY` even
  while it is unavailable.
- A move on a versioned S3 bucket could remove a source overwritten with the same bytes: the
  version id is compared too.
- One timeout or `503` during the S3 delete probe made moves check with a HEAD until the worker
  restarted: the probe now runs again after 10 minutes. It also leaves no delete marker behind on
  a bucket whose versioning is suspended.
- Relay sessions: a call past `expires_at` is refused before the sweep comes by, and the sweep
  leaves a session whose chunk is being written; a repeated chunk answers the deadline it did
  not move; a finish sent again waits for the first one and checks its `sha256`; a bucket
  unavailable right before the commit keeps the session for a retry; and a worker that stops
  removes what unfinished finishes and starts staged.
- What a provider refused to remove when a relay session ended stayed there: the worker now asks
  again for an hour. A staging file a local bucket could not remove counts too.
- A copy between GCS objects waited forever for a GCS that stopped answering: each call now has
  two minutes.
- A move that goes through the worker keeps the source's `Cache-Control`. A copy or move through
  the worker takes the headers from the read that brought the bytes (S3, R2, GCS, local), so an
  overwrite in between cannot mix the two.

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
