# storage, in iii

The storage worker of the folder above, written in iii. It has the same functions and the same configuration, and it reads and
writes the same files in the local data folder.

- `src/s3.iii`, `s3_parts.iii`, `s3_copy.iii`, `sigv4.iii`, `aws_keys.iii`, `xml.iii`: S3 and R2.
- `src/gcs.iii`, `gcs_login.iii`: Google Cloud Storage.
- `src/local.iii`, `local_http.iii`: buckets on the disk, and the server of their signed URLs.
- `src/at_worker.iii`: buckets that another worker serves.
- `src/objects.iii`, `copies.iii`, `multipart.iii`, `uploads.iii`, `buckets.iii`, `check.iii`: what others call.
- `src/applied.iii`, `settings.iii`, `secrets.iii`, `redaction.iii`, `binding.iii`: the configuration.
- `src/events.iii`, `normalize.iii`, `pollers.iii`: object events from SQS, Cloudflare Queues, Pub/Sub and the disk.

`./build.sh` builds the native app and the worker.

Its tests cover keys, signing, the configuration, events and local buckets. It was not yet run against S3, R2, GCS, SQS, Pub/Sub
or Cloudflare. Moving a local object by a hard link and the server of signed URLs were not run either.

## What is not there yet

- A GCS bucket with a service account's key is unavailable, and says so: iii can not sign with RSA. A user's credentials and the
  identity of the machine work. Signed GCS URLs only work with the identity of the machine.
- Of the places where AWS looks for keys, these are missing: SSO, assumed roles, web identity and `credential_process`.
- The options `--config`, `--manifest`, `--relay-max-sessions` and `--relay-memory-mib`. The last two are the environment
  variables `STORAGE_RELAY_MAX_SESSIONS` and `STORAGE_RELAY_MEMORY_MIB`.
- An observer of a bucket that loses its source is not rejected later. It stays and hears nothing, and the log says so.
- `saveBucket` and `testBucket` can be observed, with the credentials in their input. The worker above forbids it.
- A local object is not forced to the disk before its upload is answered. After a power failure it can be lost.

## What is different

- Object events are events of iii. `storage::on-secret-change` has another name.
- Pub/Sub is read over its REST interface, not over gRPC.
- A changed `providers.local.http.bind_address` counts after a restart. With a changed `data_dir`, local buckets are
  unavailable until a restart, with a clear message.
- The SHA-256 of an upload in pieces is worked out in iii, which is slow for large objects.
- The five multipart functions without a description have one here, since iii asks for it.
- The environment variables `STORAGE_HOSTS` and `STORAGE_KEY_FILES` narrow which hosts and key files the worker may reach.
