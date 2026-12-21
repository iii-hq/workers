//! iii fx: what `storage` touches outside its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Write<LocalObjects>>()`. A host of a cloud bucket comes from the
//! entry of that bucket; the key says it as `buckets.*.<field>`, `*` for the
//! name of the bucket, and the default is the host the provider uses when the
//! entry has no `endpoint_url`.
//!
//! The HTTP methods: `Get` for GET and HEAD, `Post` for each request that
//! changes the provider (PUT, POST, DELETE).
//!
//! Not typed: the reads of the libraries' own credential sources (the AWS
//! credential chain, Google's application default credentials) and the
//! `credentials_file` of a GCS bucket, a file whose path has no default. A
//! bucket served by another worker calls `<worker>::storage::<op>`: the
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

/// The endpoint of an `s3` bucket. AWS picks `s3.<region>.amazonaws.com`.
pub struct S3;

impl Host for S3 {
    const ADDRESS: Address = Address::Config {
        key: "buckets.*.endpoint_url",
        default: Some("https://s3.amazonaws.com"),
    };
}

/// The endpoint of an `r2` bucket: `<account_id>.r2.cloudflarestorage.com`.
/// R2 buckets run on the S3 client, so each S3 line has this type too.
pub struct R2;

impl Host for R2 {
    const ADDRESS: Address = Address::Config {
        key: "buckets.*.endpoint_url",
        default: Some("https://r2.cloudflarestorage.com"),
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

/// Where a GCS client gets its access token.
pub struct GoogleOauth;

impl Host for GoogleOauth {
    const ADDRESS: Address = Address::Fixed {
        host: "oauth2.googleapis.com",
        port: 443,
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

/// The SQS queue of the object events of an `s3` bucket.
pub struct Sqs;

impl Host for Sqs {
    const ADDRESS: Address = Address::Config {
        key: "buckets.*.notifications.sqs_queue_url",
        default: Some("https://sqs.us-east-1.amazonaws.com"),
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
