//! iii fx: what `storage` touches outside its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Write<LocalObjects>>()`. A host or a file of a cloud bucket comes
//! from the entry of that bucket; the key says it as `buckets.*.<field>`, `*`
//! for the name of the bucket. A default is given only where the code has a
//! fixed one. fx has no key for each entry: the check cannot read a key with
//! `*` and no default, so each function that reaches such a type is `unknown`.
//!
//! The HTTP methods: `Get` for GET and HEAD, `Post` for each request that
//! changes the provider (PUT, POST, DELETE).
//!
//! Not typed: the reads of the libraries' own credential sources (the AWS
//! credential chain, the file of Google's application default credentials).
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

/// The endpoint of an `s3` bucket: its `endpoint_url`, else the AWS
/// endpoint of its `region`. No fixed default.
pub struct S3;

impl Host for S3 {
    const ADDRESS: Address = Address::Config {
        key: "buckets.*.endpoint_url",
        default: None,
    };
}

/// The endpoint of an `r2` bucket: its `endpoint_url`, else
/// `<account_id>.r2.cloudflarestorage.com`. R2 buckets run on the S3 client,
/// so each S3 line has this type too.
pub struct R2;

impl Host for R2 {
    const ADDRESS: Address = Address::Config {
        key: "buckets.*.account_id",
        default: None,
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

/// The JSON key file of a `gcs` bucket (`credentials_file`), on the engine
/// host. No default.
pub struct GcsKeyFile;

impl Resource for GcsKeyFile {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "buckets.*.credentials_file",
            default: None,
        },
    };
}

/// The token endpoint of a `credentials_file` key: the code accepts only
/// Google's.
pub struct GoogleOauth;

impl Host for GoogleOauth {
    const ADDRESS: Address = Address::Fixed {
        host: "oauth2.googleapis.com",
        port: 443,
    };
}

/// The token endpoint of a `credentials_json` key: the `token_uri` in that
/// JSON. No default.
pub struct GcsJsonToken;

impl Host for GcsJsonToken {
    const ADDRESS: Address = Address::Config {
        key: "buckets.*.credentials_json",
        default: None,
    };
}

/// The token endpoint of Google's application default credentials: the
/// `token_uri` of the file this env names, else the metadata server of the
/// machine. No default.
pub struct GoogleAdc;

impl Host for GoogleAdc {
    const ADDRESS: Address = Address::Env {
        key: "GOOGLE_APPLICATION_CREDENTIALS",
        default: None,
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

/// The SQS queue of the object events of an `s3` bucket. No default.
pub struct Sqs;

impl Host for Sqs {
    const ADDRESS: Address = Address::Config {
        key: "buckets.*.notifications.sqs_queue_url",
        default: None,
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

/// The function of the `secrets` worker that resolves a `secret://` or
/// `env://` reference. The cache calls it through a closure.
pub struct SecretsResolve;

impl Function for SecretsResolve {
    const ID: &'static str = "secrets::resolve";
}
