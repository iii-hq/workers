//! What a chat model takes as input and what a provider build maps
//! (README § Input kinds). Types, and the lenient reader `Model::inputs`
//! uses.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// What a piece of model input is. A reference (a provider file id, a URL)
/// is how an input travels, not what it is: an image sent by file id is
/// still `image`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum InputKind {
    Text,
    Image,
    Audio,
    Video,
    /// A document: bytes such as a PDF, or a reference to one.
    File,
}

/// How an input reaches the vendor.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum InputTransport {
    /// Bytes in the request itself (base64, a data URL).
    Inline,
    /// An id of a file uploaded to the vendor beforehand.
    ProviderFile,
    /// An address the vendor fetches.
    Url,
    /// Read only by a vendor-side tool, never as a message part.
    ToolOnly,
}

/// A documented answer. `unknown` is what every caller treats as "cannot".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    Yes,
    No,
    Unknown,
}

/// Where an answer comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    /// A vendor's published page.
    VendorDoc,
    /// A vendor's own machine-readable model listing.
    VendorApi,
    /// Source code at a named commit.
    Source,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InputEvidence {
    pub kind: EvidenceKind,
    /// The page URL, or `path:line` at a commit.
    pub reference: String,
    /// When it was read, `YYYY-MM-DD`.
    pub read_at: String,
}

/// Limits as a vendor documents them. Each field is present only where a
/// page states it; an absent field is unknown, never unlimited.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InputLimits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_pages: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_count: Option<u64>,
    /// MIME types, as the page lists them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub formats: Vec<String>,
    /// Limits that hold only in some case, worded as the page words them
    /// ("8,000 px a side; stricter above 20 images").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conditions: Vec<String>,
}

/// One input kind over one transport, as the vendor documents it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TransportSupport {
    pub supported: Support,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<InputLimits>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<InputEvidence>,
}

/// What one vendor endpoint (a route: `chat_completions`, `responses`,
/// `messages`, …) documents for a model. A kind or transport not listed is
/// unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RouteInputs {
    /// Limits across a whole request, such as a total payload size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_limits: Option<InputLimits>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kinds: BTreeMap<InputKind, BTreeMap<InputTransport, TransportSupport>>,
}

/// One input a provider build maps onto its vendor's wire, on one route.
/// Providers publish the list in their stream function's registration
/// metadata (see `provider_scaffold::inputs`), so a reader learns it from
/// the build that serves the call.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct InputMapping {
    /// Borrowed in a provider's `const` declaration, owned when read back.
    pub route: Cow<'static, str>,
    pub kind: InputKind,
    pub transport: InputTransport,
}

impl InputMapping {
    pub const fn new(route: &'static str, kind: InputKind, transport: InputTransport) -> Self {
        Self {
            route: Cow::Borrowed(route),
            kind,
            transport,
        }
    }
}

/// `Model::inputs` read leniently: a value this router cannot parse (a kind
/// or transport added after it) reads as nothing documented, so an older
/// router keeps the rest of the catalog entry, and the registration and the
/// stored catalog that carry it.
pub(crate) fn lenient_route_inputs<'de, D>(
    deserializer: D,
) -> Result<Option<BTreeMap<String, RouteInputs>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}
