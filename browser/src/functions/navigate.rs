//! `browser::navigate` — go to a URL and wait for the load to settle.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::field::ask::Asked;
use crate::session::BeganDownload;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct NavigateInput {
    pub session_id: String,
    /// Absolute URL; scheme must be on the configured allowlist.
    pub url: String,
    /// Upper bound on the navigation wait; clamped to `max_timeout_ms`.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct NavigateOutput {
    /// False when the tab shows Chromium's error page instead of the site;
    /// see `error`.
    pub ok: bool,
    /// URL after redirects.
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// True when the load event did not fire inside the timeout; the page
    /// may still be usable; snapshot to check.
    pub timed_out: bool,
    /// Chromium's error text when the navigation ended on the browser's own
    /// error page: a network failure (`net::ERR_NAME_NOT_RESOLVED`), or an
    /// empty HTTP error response (`net::ERR_HTTP_RESPONSE_CODE_FAILURE`, a
    /// 4xx/5xx with no body). Like a browser, the tab still shows that page
    /// and stays usable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Set when the url was a file: Chromium downloaded it instead of loading
    /// a page, and the tab stays on the page it was on. The file is listed by
    /// `browser::downloads::list`; read it with `browser::download` and this
    /// guid once it completes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download: Option<BeganDownload>,
    /// What a page asked meanwhile: `leave` is the page the tab was on, which
    /// has something unsaved, and stays in the tab unless the answer was ok.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asked: Vec<Asked>,
}
