use anyhow::{Context, Result};
use clap::Parser;
use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{InitOptions, RegisterFunction, register_worker};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use storage::config::{WorkerConfig, redact_url};
use storage::configuration;
use storage::events::dispatcher::EngineDispatcher;
use storage::events::latest_changed;
use storage::handlers::{
    AppState, buckets, copy_object, delete_object, delete_objects, find_objects, get_object,
    head_object, latest_objects, list_buckets, list_objects, move_object, multipart, parse_request,
    presign_post, presign_url, put_object, read_for_message, schema_of, test_bucket, thumbnail,
    upload,
};
use tokio::sync::RwLock;

#[derive(Parser, Debug)]
#[command(name = "storage", about = "storage worker")]
struct Cli {
    /// Optional seed config.yaml used to populate `initial_value` on first register.
    #[arg(long)]
    config: Option<String>,
    #[arg(long, env = "III_URL", default_value = "ws://127.0.0.1:49134")]
    url: String,
    /// Print the registry publish manifest as JSON and exit. No engine connection.
    #[arg(long)]
    manifest: bool,
    /// The most relay upload sessions (`storage::uploadStart`) open at once
    /// (1 to 10000).
    #[arg(
        long,
        env = "STORAGE_RELAY_MAX_SESSIONS",
        default_value_t = 32,
        value_parser = clap::value_parser!(u64).range(1..=10_000)
    )]
    relay_max_sessions: u64,
    /// The most memory, in MiB, the relay upload sessions' buffers may hold
    /// together (S3/R2 parts, GCS pieces, and for every session the chunk
    /// being decoded). At least 80, so one S3/R2 session with the largest
    /// part (64 MiB) fits.
    #[arg(
        long,
        env = "STORAGE_RELAY_MEMORY_MIB",
        default_value_t = 512,
        value_parser = clap::value_parser!(u64).range(80..=1_048_576)
    )]
    relay_memory_mib: u64,
}

/// How long the worker, once told to stop, waits for the relay uploads to be
/// aborted at their providers.
const RELAY_SHUTDOWN: std::time::Duration = std::time::Duration::from_secs(10);

/// How long the worker, once done, waits for the threads that decode a picture
/// or walk a directory. They write nothing that matters.
const THREADS_SHUTDOWN: std::time::Duration = std::time::Duration::from_secs(1);

fn main() -> Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let done = runtime.block_on(run());
    runtime.shutdown_timeout(THREADS_SHUTDOWN);
    done
}

async fn run() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cli = Cli::parse();

    if cli.manifest {
        let m = storage::manifest::build_manifest();
        println!(
            "{}",
            serde_json::to_string_pretty(&m).expect("manifest serializes")
        );
        return Ok(());
    }

    tracing::info!(
        name = storage::worker_name(),
        seed_config = cli.config.as_deref().unwrap_or("(none)"),
        url = %redact_url(&cli.url),
        "starting"
    );

    let iii = Arc::new(register_worker(
        &cli.url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                runtime: "rust".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                name: storage::worker_name().to_string(),
                os: std::env::consts::OS.to_string(),
                pid: Some(std::process::id()),
                telemetry: None,
                ..WorkerMetadata::default()
            }),
            ..Default::default()
        },
    ));

    let seed = match &cli.config {
        Some(path) => match WorkerConfig::from_file(path) {
            Ok(cfg) => {
                tracing::info!(path = %path, "loaded seed config for initial registration");
                Some(cfg)
            }
            Err(e) => {
                tracing::warn!(
                    path = %path,
                    error = %e,
                    "failed to load seed config; relying on existing configuration entry"
                );
                None
            }
        },
        None => None,
    };

    configuration::register_config(&iii, seed.as_ref())
        .await
        .map_err(anyhow::Error::msg)
        .context("registering storage configuration schema")?;

    let cfg = configuration::fetch_config(&iii)
        .await
        .map_err(anyhow::Error::msg)
        .context("loading storage configuration")?;

    // `secret://` / `env://` values resolve through the secrets worker; the
    // cache is filled when the configuration is applied below.
    let secrets = Arc::new(storage::secrets::SecretCache::new(
        storage::secrets::bus_fetch(iii.clone()),
    ));
    let state = AppState::with_secrets(HashMap::new(), secrets)
        .with_relay_limits(storage::handlers::upload::RelayLimits {
            max_sessions: cli.relay_max_sessions as usize,
            memory_bytes: cli.relay_memory_mib * 1024 * 1024,
            ..Default::default()
        })
        .with_caller(iii.clone())
        .with_announcer(Arc::new(latest_changed::EngineAnnouncer::new(
            iii.as_ref().clone(),
        )));
    let dispatcher = Arc::new(EngineDispatcher::new(
        iii.as_ref().clone(),
        state.latest.clone(),
    ));
    let wired_buckets = Arc::new(RwLock::new(HashSet::new()));
    let store: Arc<dyn configuration::ConfigStore> =
        Arc::new(configuration::EngineStore::new(iii.as_ref().clone()));
    let runtime = configuration::StorageRuntime::with_store(
        dispatcher.clone(),
        &state,
        wired_buckets.clone(),
        Some(store),
    );
    // A bucket that cannot be built (unresolvable secret, bad field) is
    // reported, not fatal; only the local listener can fail this.
    runtime
        .apply_config(&state, cfg)
        .await
        .map_err(anyhow::Error::msg)
        .context("applying initial storage configuration")?;

    // Register the storage::* RPC functions inline.
    {
        let st = state.clone();
        iii.register_function(
            "storage::putObject",
            RegisterFunction::new_async(move |req: put_object::PutReq| {
                let st = st.clone();
                async move { put_object::handle(&st, req).await.map_err(Error::from) }
            })
            .description(
                "Upload a small object inline as base64 (10 MiB hard limit). This buffers and inflates the payload; use presignPost or a presignUrl PUT for files and large objects. The answer's `uri` (iii://storage/<bucket>/<key>) is the object's reference: show the person the `uri`; presign only for a browser outside iii. `if_none_match: \"*\"` writes only if the key is free (else OBJECT_EXISTS).",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::getObject",
            // Parsed here so a wrong-typed field (offset: -1) is a CONFIG_ERROR.
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: get_object::GetReq = parse_request(req)?;
                    get_object::handle(&st, req).await.map_err(Error::from)
                }
            })
            .request_format(schema_of::<get_object::GetReq>())
            .description("Download a small object, or a byte range of any object (offset, length), inline as base64. At most 10 MiB per call; use a presignUrl GET for files when the client can reach the provider, ranged reads when it cannot. The answer's `uri` (iii://storage/<bucket>/<key>) is the object's reference to show the person."),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::presignPost",
            RegisterFunction::new_async(move |req: presign_post::PresignPostReq| {
                let st = st.clone();
                async move { presign_post::handle(&st, req).await.map_err(Error::from) }
            })
            .description(
                "Issue a short-lived multipart/form-data POST for direct browser upload. The file never buffers in the engine or worker RPC path.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::deleteObject",
            RegisterFunction::new_async(move |req: delete_object::DeleteReq| {
                let st = st.clone();
                async move { delete_object::handle(&st, req).await.map_err(Error::from) }
            })
            .description("Delete an object. No-op when the object does not exist.")
            .metadata(serde_json::json!({ "needs_human": true })),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::listBuckets",
            RegisterFunction::new_async(move |req: list_buckets::ListBucketsReq| {
                let st = st.clone();
                async move { list_buckets::handle(&st, req).await.map_err(Error::from) }
            })
            .description("List the configured buckets with their provider, provider-side bucket, region or endpoint, display, whether they use secrets and allow direct downloads, and the error of any bucket that could not be built.")
            .metadata(serde_json::json!({ "needs_human": false })),
        );
    }
    {
        let (st, rt) = (state.clone(), runtime.clone());
        iii.register_function(
            "storage::getBucket",
            // Unknown keys and wrong-typed fields are CONFIG_ERROR.
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let (st, rt) = (st.clone(), rt.clone());
                async move {
                    let req: buckets::GetBucketReq = parse_request(req)?;
                    buckets::get(&st, &rt, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<buckets::GetBucketReq>())
            .description(
                "Read one stored bucket entry for editing: references and templates intact, literal secret keys, session tokens, credentials JSON and API tokens as \"__redacted__\".",
            ),
        );
    }
    {
        let (st, rt) = (state.clone(), runtime.clone());
        iii.register_function(
            "storage::saveBucket",
            // Unknown keys and wrong-typed fields are CONFIG_ERROR.
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let (st, rt) = (st.clone(), rt.clone());
                async move {
                    let req: buckets::SaveBucketReq = parse_request(req)?;
                    buckets::save(&st, &rt, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<buckets::SaveBucketReq>())
            // Its input may carry literal credentials.
            .observable(false)
            .description(
                "Create, update (previous_name = name) or rename (previous_name = old) a bucket in the storage configuration; \"__redacted__\" keeps a stored value, credentials go as secret:// references or in `credentials`, create_bucket creates an s3/r2 bucket that does not exist. Returns after the runtime reloaded, with the bucket's error if any.",
            )
            .metadata(serde_json::json!({ "needs_human": true })),
        );
    }
    {
        let (st, rt) = (state.clone(), runtime.clone());
        iii.register_function(
            "storage::deleteBucket",
            // Unknown keys and wrong-typed fields are CONFIG_ERROR.
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let (st, rt) = (st.clone(), rt.clone());
                async move {
                    let req: buckets::DeleteBucketReq = parse_request(req)?;
                    buckets::delete(&st, &rt, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<buckets::DeleteBucketReq>())
            .description(
                "Remove a bucket from the storage configuration. Objects, local data and secrets are never deleted; the worker may run with zero buckets.",
            )
            .metadata(serde_json::json!({ "needs_human": true })),
        );
    }
    {
        let (st, rt) = (state.clone(), runtime.clone());
        iii.register_function(
            "storage::testBucket",
            // Unknown keys and wrong-typed fields are CONFIG_ERROR.
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let (st, rt) = (st.clone(), rt.clone());
                async move {
                    let req: test_bucket::TestBucketReq = parse_request(req)?;
                    test_bucket::handle(&st, &rt, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<test_bucket::TestBucketReq>())
            // A candidate entry may carry literal credentials.
            .observable(false)
            .description(
                "Test a candidate bucket entry (or a stored one by name) with a throwaway client and freshly resolved secrets: lists one object at the root. Live buckets are untouched; reports ok/provider/latency, the failing stage (config, secrets, endpoint, auth, bucket, list) and bucket_missing; failures are data, not errors.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::listObjects",
            RegisterFunction::new_async(move |req: list_objects::ListObjectsReq| {
                let st = st.clone();
                async move { list_objects::handle(&st, req).await.map_err(Error::from) }
            })
            .description(
                "List objects and common prefixes in a bucket with provider-native pagination, by key; for the newest files use storage::latestObjects. Each object has `uri` (iii://storage/<bucket>/<key>), its reference in the iii apps: show the person the `uri`; presign only for a browser outside iii.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::latestObjects",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: latest_objects::LatestObjectsReq = parse_request(req)?;
                    latest_objects::handle(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<latest_objects::LatestObjectsReq>())
            .description(
                "The newest files of every bucket (or of `buckets`), newest first: what arrived last, or what you made last. listObjects goes by key and cannot answer that. It answers within two seconds with what is known: the first question about a bucket reads it (up to 50,000 files unless configured), and until that ends its `state` is `reading` and newer files may still turn up, so ask again; `refresh: true` reads again now. Files put or deleted through this worker show at once; ones somebody else sent straight to a cloud bucket, at the next reading. An object with `rest` stands for `rest.files` more, older ones of the folder `rest.prefix`; list them with listObjects. `buckets` counts each bucket's files and first-level folders, or says in `error` why it could not be read. Page with `before` = `next_cursor`. Show the person each object's `uri`.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::findObjects",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: find_objects::FindObjectsReq = parse_request(req)?;
                    find_objects::handle(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<find_objects::FindObjectsReq>())
            .description(
                "Find files and folders of one bucket by name. Every word of `text` is somewhere in the path, one of them in the name itself; capitals and accents do not count, and what is inside a file is not looked at. No provider searches, so the bucket's list is gone through: a call works for about a second and answers what it found, and `next_cursor` is null only at the end of the bucket. An empty answer with a `next_cursor` found nothing yet, not nothing: go on with `cursor` = `next_cursor`. `deeper` says that folders more than 64 deep have the words too; those are not named. Ask once for each bucket. Show the person each object's `uri`.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::readForMessage",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: read_for_message::ReadReq = parse_request(req)?;
                    read_for_message::handle(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<read_for_message::ReadReq>())
            .description("A part of a file, or of a picture's light copy, for what the iii app draws in the Chat.")
            .metadata(serde_json::json!({ "internal": true })),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::thumbnail",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: thumbnail::ThumbnailReq = parse_request(req)?;
                    thumbnail::handle(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<thumbnail::ThumbnailReq>())
            .description(
                "A light copy of a picture, inline as base64: a PNG, JPEG, GIF (its first frame) or WebP of at most 40 MB and 64 megapixels, made at most `edge` (320, 640 or 1280) on its longest side, upright and without the original's metadata. Answers a JPEG, or a PNG when the picture has transparency, never larger than the original. Use it to look at a picture; getObject has the file itself. THUMBNAIL_UNSUPPORTED says why there is none, and asking again for the same `etag` changes nothing; after THUMBNAIL_BUSY, ask again.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::presignUrl",
            RegisterFunction::new_async(move |req: presign_url::PresignReq| {
                let st = st.clone();
                async move { presign_url::handle(&st, req).await.map_err(Error::from) }
            })
            .description(
                "Issue a short-lived URL a browser or program outside iii can hit directly to PUT or GET an object. To show an object to the person, give its `uri` (iii://storage/<bucket>/<key>, from listObjects, headObject, putObject or getObject) instead: it opens in the iii apps and never expires; presign only for a browser outside iii. A PUT answer lists the `headers` the upload must send; `if_none_match: \"*\"` makes the upload create-only (HTTP 412 on a taken key).",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::headObject",
            RegisterFunction::new_async(move |req: head_object::HeadReq| {
                let st = st.clone();
                async move { head_object::handle(&st, req).await.map_err(Error::from) }
            })
            .description(
                "Fetch object metadata (size, ETag, content-type, last-modified) and its `uri` (iii://storage/<bucket>/<key>, the reference to show the person) without downloading the body.",
            ),
        );
    }

    {
        let st = state.clone();
        iii.register_function(
            "storage::copyObject",
            RegisterFunction::new_async(move |req: copy_object::CopyReq| {
                let st = st.clone();
                async move { copy_object::handle(&st, req).await.map_err(Error::from) }
            })
            .description(
                "Copy an object to another key or configured bucket. The provider copies it itself when both buckets share an endpoint and credentials (S3, R2, GCS, local); buckets of one serving worker (the same bucket or two) copy inside it when it supports that copy; otherwise it goes through the worker, up to 64 MiB (10 MiB when a worker bucket is involved). `if_none_match: \"*\"` refuses a taken key with OBJECT_EXISTS.",
            ),
        );
    }

    {
        let st = state.clone();
        iii.register_function(
            "storage::createMultipartUpload",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: multipart::CreateReq = parse_request(req)?;
                    multipart::create(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<multipart::CreateReq>()),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::presignUploadPart",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: multipart::PresignReq = parse_request(req)?;
                    multipart::presign(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<multipart::PresignReq>()),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::listMultipartParts",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: multipart::Identity = parse_request(req)?;
                    multipart::list(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<multipart::Identity>()),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::completeMultipartUpload",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: multipart::CompleteReq = parse_request(req)?;
                    multipart::complete(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<multipart::CompleteReq>()),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::abortMultipartUpload",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: multipart::Identity = parse_request(req)?;
                    multipart::abort(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<multipart::Identity>()),
        );
    }

    {
        let st = state.clone();
        iii.register_function(
            "storage::multipartCapabilities",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: multipart::CapabilitiesReq = parse_request(req)?;
                    multipart::capabilities(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<multipart::CapabilitiesReq>())
            .description("Read the configured bucket's multipart wire contract after a successful bucket HEAD; no object bodies or writes.")
            .metadata(serde_json::json!({ "needs_human": false })),
        );
    }

    {
        let st = state.clone();
        iii.register_function(
            "storage::moveObject",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: move_object::MoveReq = parse_request(req)?;
                    move_object::handle(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<move_object::MoveReq>())
            .description(
                "Rename an object inside one bucket (`source_key` → `key`). The provider moves it itself, at any size (local, GCS, S3, R2; a worker bucket copies through the worker, up to 10 MiB): a copy pinned to the source as it was read, then the source removed if it is still that object. `source_check` says how that was checked: `conditional` (by the delete itself) or `head` (right before it); a source replaced meanwhile stays, with `source_deleted: false` and `source_error`. `if_none_match: \"*\"` refuses a taken `key` with OBJECT_EXISTS.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::deleteObjects",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: delete_objects::DeleteObjectsReq = parse_request(req)?;
                    delete_objects::handle(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<delete_objects::DeleteObjectsReq>())
            .description(
                "Delete up to 1,000 different keys of one bucket in one call. Answers `deleted` (keys now absent) and `errors` (per key: key, code, message).",
            )
            .metadata(serde_json::json!({ "needs_human": true })),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::uploadStart",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: upload::StartReq = parse_request(req)?;
                    upload::start(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<upload::StartReq>())
            .description(
                "Open a relay upload: an object of any size sent through the worker in ordered chunks (uploadChunk, at most `chunk_bytes` each), committed by uploadFinish. For clients that cannot reach the provider. The `upload_id` is a bearer capability (whoever holds it can send, finish or abort). A session that received no byte for 5 minutes (none yet) or an hour is aborted, and so is one whose bucket is removed, reconfigured or made read-only. Refused with TOO_MANY_UPLOADS or UPLOAD_BUSY (with `retry_after_seconds`) when the worker's session cap or relay memory budget is reached.",
            ),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::uploadChunk",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: upload::ChunkReq = parse_request(req)?;
                    upload::chunk(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<upload::ChunkReq>())
            .description("Append the next chunk (base64, at most 8 MiB decoded) of a relay upload at `offset` = the bytes received so far. The last chunk sent again byte for byte is answered without being written twice; any other offset is UPLOAD_OFFSET_MISMATCH."),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::uploadFinish",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: upload::FinishReq = parse_request(req)?;
                    upload::finish(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<upload::FinishReq>())
            .description("Commit a relay upload once every byte arrived, checking the optional SHA-256 (base64) first. Answers etag, size and the object's `uri`."),
        );
    }
    {
        let st = state.clone();
        iii.register_function(
            "storage::uploadAbort",
            RegisterFunction::new_async(move |req: serde_json::Value| {
                let st = st.clone();
                async move {
                    let req: upload::AbortReq = parse_request(req)?;
                    upload::abort(&st, req).await.map_err(Error::Handler)
                }
            })
            .request_format(schema_of::<upload::AbortReq>())
            .description("Abort a relay upload and remove what it staged."),
        );
    }

    // storage::on-object-created / storage::on-object-deleted: private,
    // observed per bucket, called by the notifications sources.
    storage::events::source::register(&iii, wired_buckets.clone(), state.reconfigure_gate.clone());
    // storage::on-latest-changed: private, called when what latestObjects
    // answers for a bucket changed.
    latest_changed::register(&iii);

    configuration::observe_config_changes(&iii, state.clone(), runtime.clone());
    configuration::observe_secret_changes(&iii, state.clone(), runtime.clone());
    let _maintenance = runtime.spawn_maintenance(state.clone());
    let _upload_sweeper = state.uploads.clone().spawn_sweeper();

    storage::ui::register(&iii);
    let _native_ui = storage::native_ui::register(&iii);

    tracing::info!(
        "storage registered its functions, storage::on-object-created, storage::on-object-deleted and storage::on-latest-changed, waiting for invocations"
    );
    wait_for_shutdown_signal().await?;
    tracing::info!("storage shutting down");
    state.latest.close();
    state.uploads.shutdown(RELAY_SHUTDOWN).await;
    runtime.shutdown().await;
    iii.shutdown_async().await;
    Ok(())
}

async fn wait_for_shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate())?;
        tokio::select! {
            r = tokio::signal::ctrl_c() => r,
            _ = sigterm.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await
    }
}
