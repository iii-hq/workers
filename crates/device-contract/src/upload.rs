//! A caller gets a signed PUT from storage. The device decides where it may go.

use crate::{PhotoMime, is_web_link};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Upload {
    /// The signed URL from `storage::presignUrl`. Check the origin, then PUT
    /// one JPEG without credentials or redirects. If the answer is lost,
    /// retry only those bytes in this call.
    pub url: String,
    pub headers: UploadHeaders,
}

/// Send only these headers. A caller must not set Host or send credentials.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UploadHeaders {
    #[serde(rename = "Content-Type")]
    pub content_type: PhotoMime,
    #[serde(
        rename = "If-None-Match",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub if_none_match: Option<CreateOnly>,
    #[serde(
        rename = "x-goog-if-generation-match",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub generation: Option<FirstGeneration>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum CreateOnly {
    #[serde(rename = "*")]
    Any,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum FirstGeneration {
    #[serde(rename = "0")]
    Zero,
}

/// Compare the first hop with origins set on the device. The HTTP client must
/// disable redirects. The device starts with the engine's origin (wss becomes
/// https, ws becomes http, with the same host and port).
pub fn is_upload_allowed(target: &str, origins: &[&str]) -> bool {
    let Some(url) = web_url(target) else {
        return false;
    };
    let loopback = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain("localhost")) => true,
        _ => false,
    };
    (url.scheme() == "https" || loopback)
        && origins.iter().any(|origin| {
            web_url(origin).is_some_and(|allowed| {
                allowed.path() == "/"
                    && allowed.query().is_none()
                    && url.origin() == allowed.origin()
            })
        })
}

fn web_url(text: &str) -> Option<Url> {
    // Check the spelling too. A URL parser can discard an empty user name,
    // a backslash or a newline before we get to see it.
    if !is_web_link(text) || text.contains('#') {
        return None;
    }
    Url::parse(text).ok()
}
