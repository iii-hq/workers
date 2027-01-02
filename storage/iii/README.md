# storage, in iii

The storage worker of the folder above, written in iii. It has the same functions and the same configuration, and it reads and
writes the same files in the local data folder.

- `src/ask.iii`: what is asked of a store, through `http-client`.
- `src/s3.iii`, `s3_parts.iii`, `s3_copy.iii`, `sigv4.iii`, `aws_keys.iii`, `xml.iii`: S3 and R2.
- `src/gcs.iii`, `gcs_login.iii`: Google Cloud Storage.
- `src/local.iii`, `local_http.iii`: buckets on the disk, and the server of their signed URLs.
- `src/at_worker.iii`: buckets that another worker serves.
- `src/objects.iii`, `copies.iii`, `multipart.iii`, `uploads.iii`, `buckets.iii`, `check.iii`: what others call.
- `src/applied.iii`, `settings.iii`, `secrets.iii`, `redaction.iii`, `binding.iii`: the configuration.
- `src/events.iii`, `normalize.iii`, `pollers.iii`: object events from SQS, Cloudflare Queues, Pub/Sub and the disk.

`./build.sh` builds the native app and the worker.

Its tests cover keys, signing, the configuration, events and local buckets. `scripts/beside/calls.py storage` makes the same calls
to this worker and to the Rust one: objects, signed URLs, uploads in parts and in chunks, versions and faults, on S3 and R2 as `moto`
plays them (with each signature checked), on Google's store as `fake-gcs-server` does, and on the disk. Not run yet: object events from
SQS, Pub/Sub and Cloudflare, and anything with a real account.

## What is not there yet

- Of the places where AWS looks for keys, these are missing: SSO, assumed roles, web identity and `credential_process`.
- The options `--manifest`, `--relay-max-sessions` and `--relay-memory-mib`. The last two are the environment
  variables `STORAGE_RELAY_MAX_SESSIONS` and `STORAGE_RELAY_MEMORY_MIB`.

## What is different

- Object events are events of iii. `storage::on-secret-change` has another name.
- Pub/Sub is read over its REST interface, not over gRPC.
- A changed `providers.local.http.bind_address` counts after a restart. With a changed `data_dir`, local buckets are
  unavailable until a restart, with a clear message.
- The five multipart functions without a description have one here, since iii asks for it.
- The stores are asked through `http-client`, so what it may reach is the setting of that worker. The environment variable
  `STORAGE_KEY_FILES` narrows which key files this one may read.
