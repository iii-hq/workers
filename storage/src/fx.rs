//! iii fx: what `storage` touches outside its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Write<LocalObjects>>()`. A host or a file of a cloud bucket comes
//! from the entry of that bucket; the key says it as `buckets.*.<field>`, `*`
//! for the name of the bucket. The check cannot read a key with `*` and no
//! default. A default is only the place that the code uses without the value:
//! the fixed host of the provider. A value that is the whole place (a custom
//! `endpoint_url`) has no default of its own.
//!
//! The HTTP methods: `Get` for GET and HEAD, `Post` for each request that
//! changes the provider (PUT, POST, DELETE).
//!
//! Not typed (known gaps):
//! - the AWS credential chain of an `s3` bucket with no keys, which the AWS
//!   library reads on a request and to sign a URL, and the endpoints that it
//!   takes from its own env or profile (`AWS_ENDPOINT_URL*`);
//! - the regions of the other AWS partitions (`amazonaws.com.cn`, ...);
//! - a token endpoint taken from a credentials JSON (the `token_uri` of a
//!   `credentials_json` or of an ADC file, which the code does not check); the
//!   types have the hosts that it accepts in a `credentials_file`;
//! - `GCE_METADATA_HOST`, which replaces the metadata server, and
//!   `PUBSUB_EMULATOR_HOST`, which replaces the Pub/Sub host;
//! - the file of `--config`, which the start reads;
//! - `storage::testBucket` of a `local` bucket when `data_dir` does not exist
//!   yet: it writes and deletes its probe file in the nearest parent that
//!   exists, out of [`LocalObjects`].
//!
//! A bucket served by another worker calls `<worker>::storage::<op>`: the
//! worker is a value of the bucket entry, so the call has no type.

use iii_sdk::fx::{Address, Function, Host, Location, Place, Resource};

/// The objects of the `local` buckets: `buckets/<bucket>/objects/` in this
/// folder.
pub struct LocalObjects;

impl Resource for LocalObjects {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "providers.local.data_dir",
            default: Some("data/storage"), // `default_local_data_dir`
        },
    };
}

/// The live buckets that the worker keeps in memory: the configuration that
/// it applied, the client of each bucket, and the errors. A configuration
/// change writes them; each function that takes a bucket reads them.
pub struct LiveBuckets;

impl Resource for LiveBuckets {
    const PLACE: Place = Place::Memory {
        name: "live-buckets",
    };
}

/// The open relay uploads (`storage::uploadStart`) and how the last ones
/// ended, in memory. What an upload staged has the types of its provider. A
/// timer, in no function, ends the idle ones and removes what they staged.
pub struct UploadSessions;

impl Resource for UploadSessions {
    const PLACE: Place = Place::Memory {
        name: "upload-sessions",
    };
}

/// The endpoint of an `s3` bucket: its `endpoint_url` (an S3-compatible
/// store; no default of its own), else the AWS endpoint of its `region`,
/// `<bucket>.s3.<region>.amazonaws.com` or `s3.<region>.amazonaws.com`.
/// The default is that AWS host; the regions of the other AWS partitions
/// (`amazonaws.com.cn`, ...) are not in it.
pub struct S3;

impl Host for S3 {
    const ADDRESS: Address = Address::Config {
        key: "buckets.*.endpoint_url",
        default: Some("https://*.amazonaws.com"),
    };
}

/// The endpoint of an `r2` bucket: its `endpoint_url` (no default of its
/// own), else `<account_id>.r2.cloudflarestorage.com`; the code refuses an
/// `account_id` that is not 32 hex digits. R2 buckets run on the S3 client,
/// so each S3 line has this type too.
pub struct R2;

impl Host for R2 {
    const ADDRESS: Address = Address::Config {
        key: "buckets.*.endpoint_url",
        default: Some("https://*.r2.cloudflarestorage.com"),
    };
}

/// The endpoint of a `gcs` bucket.
pub struct Gcs;

impl Host for Gcs {
    const ADDRESS: Address = Address::Config {
        key: "buckets.*.endpoint_url",
        default: Some("https://storage.googleapis.com"),
    };
}

/// The JSON key file of a `gcs` bucket: the path in its `credentials_file`,
/// with no default.
pub struct GcsKeyFile;

impl Resource for GcsKeyFile {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "buckets.*.credentials_file",
            default: None,
        },
    };
}

/// Google's token endpoint: of a `credentials_file` key (the code accepts
/// only Google's), of a `credentials_json` key and of an ADC file. A client
/// gets its first token when it is built, and a new one on the first request
/// after the token ended: each Google request line has this type, and
/// [`GceMetadata`] for the token of the machine.
pub struct GoogleOauth;

impl Host for GoogleOauth {
    const ADDRESS: Address = Address::Fixed {
        host: "oauth2.googleapis.com",
        port: 443,
    };
}

/// The other token endpoints of a `credentials_file` key that the code accepts
/// (`google_token_uri`): each Google request line has these two too.
pub struct GoogleAccounts;

impl Host for GoogleAccounts {
    const ADDRESS: Address = Address::Fixed {
        host: "accounts.google.com",
        port: 443,
    };
}

pub struct GoogleApisToken;

impl Host for GoogleApisToken {
    const ADDRESS: Address = Address::Fixed {
        host: "*.googleapis.com",
        port: 443,
    };
}

/// The file of Google's application default credentials (ADC): the path in
/// this env, else the well-known file in the home folder. Its token goes to
/// [`GoogleOauth`]. With no file, the token comes from the metadata server.
pub struct AdcFile;

impl Resource for AdcFile {
    const PLACE: Place = Place::File {
        path: Location::Env {
            key: "GOOGLE_APPLICATION_CREDENTIALS",
            default: Some("~/.config/gcloud/application_default_credentials.json"),
        },
    };
}

/// The metadata server of Google Cloud, by its address: the GET that tells
/// whether the machine is on Google Cloud, and the GET of the ADC token.
pub struct GceMetadata;

impl Host for GceMetadata {
    const ADDRESS: Address = Address::Fixed {
        host: "169.254.169.254",
        port: 80,
    };
}

/// The metadata server of Google Cloud, by its name: the GETs of the project
/// id and of the email of the default service account.
pub struct GceMetadataName;

impl Host for GceMetadataName {
    const ADDRESS: Address = Address::Fixed {
        host: "metadata.google.internal",
        port: 80,
    };
}

/// The IAM API that signs a GCS URL when the credentials hold no key.
pub struct GoogleIam;

impl Host for GoogleIam {
    const ADDRESS: Address = Address::Fixed {
        host: "iamcredentials.googleapis.com",
        port: 443,
    };
}

/// SQS, for the queue of the object events of an `s3` bucket: the client
/// goes to the endpoint of the bucket's `region`, `sqs.<region>.amazonaws.com`
/// (the queue URL is a parameter, not the host).
pub struct Sqs;

impl Host for Sqs {
    const ADDRESS: Address = Address::Fixed {
        host: "*.amazonaws.com",
        port: 443,
    };
}

/// The Pub/Sub subscription of the object events of a `gcs` bucket.
pub struct PubSub;

impl Host for PubSub {
    const ADDRESS: Address = Address::Fixed {
        host: "pubsub.googleapis.com",
        port: 443,
    };
}

/// The Cloudflare queue of the object events of an `r2` bucket.
pub struct CloudflareApi;

impl Host for CloudflareApi {
    const ADDRESS: Address = Address::Fixed {
        host: "api.cloudflare.com",
        port: 443,
    };
}

/// The object events: the dispatcher calls one of the two, by the kind of
/// the event.
pub struct OnObjectCreated;
pub struct OnObjectDeleted;

impl Function for OnObjectCreated {
    const ID: &'static str = "storage::on-object-created";
}

impl Function for OnObjectDeleted {
    const ID: &'static str = "storage::on-object-deleted";
}
