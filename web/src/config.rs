//! Config for `web::fetch`. Numeric caps are HARD ceilings — a caller may
//! ask for less per call, never more. All fields are read per request, so
//! every field hot-reloads (no topology/restart partition).

use std::sync::Arc;

use arc_swap::ArcSwap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub type SharedConfig = Arc<ArcSwap<WebConfig>>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WebConfig {
    /// Per-request timeout used when the caller omits `timeout_ms`.
    pub default_timeout_ms: u64,
    /// Hard ceiling on per-request timeout.
    pub max_timeout_ms: u64,
    /// Body cap used in page-reading mode when the caller omits `max_bytes`.
    pub default_response_bytes: u64,
    /// Hard ceiling on response body bytes accepted before truncation.
    pub max_response_bytes: u64,
    /// Max HTML body size the page-reading transforms will process.
    pub max_transform_bytes: u64,
    /// Max redirect hops before giving up.
    pub max_redirects: u32,
    /// User-Agent we identify ourselves as outside page-reading mode.
    pub user_agent: String,
    /// Allow requests to loopback (`127.0.0.0/8`, `::1`). Other private
    /// ranges stay blocked regardless.
    pub allow_loopback: bool,
    /// Append the `web::fetch` usage guidance to every agent system prompt
    /// via the harness `pre-generate` hook. On by default; turn it off to
    /// shrink prompts (the harness's `# Granted functions` catalog still
    /// advertises `web::fetch`). Hot-applies — the worker binds or unbinds
    /// the hook on change.
    pub inject_guidance: bool,
    /// Optional trusted worker that receives page URLs and caller baggage.
    /// Web checks the initial URL. Verify that the reader guards any connections
    /// it opens itself, including redirects. For a plain page-reading request (`format`
    /// is `markdown` or `text`, a GET with no body that follows redirects,
    /// without the content options, with no headers beyond content
    /// negotiation, no URL userinfo, no query unless enabled, and `timeout_ms` of
    /// about 4.3 s or more) `web::fetch` asks `<page_reader>::web::fetch` first. Its
    /// answer is returned, `timeout` (still reading) included; a pass, any
    /// other failure, a late reply or a reader that is not running ends in
    /// the usual fetch, except that past `offset` 0 a failing or late reader
    /// is an error instead. A plain worker name (no `::`), not `web`; unset or empty means
    /// no page reader.
    pub page_reader: Option<String>,
    /// Forward URLs with query strings to the configured reader. Off by
    /// default because queries can contain signed links or access tokens.
    pub page_reader_allow_query: bool,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            default_timeout_ms: 30_000,
            max_timeout_ms: 120_000,
            default_response_bytes: 256 * 1024,
            max_response_bytes: 5 * 1024 * 1024,
            max_transform_bytes: 1024 * 1024,
            max_redirects: 5,
            user_agent: "iii-harness/0.1 (+web::fetch)".to_string(),
            allow_loopback: true,
            inject_guidance: true,
            page_reader: None,
            page_reader_allow_query: false,
        }
    }
}

impl WebConfig {
    pub fn json_schema() -> serde_json::Value {
        serde_json::to_value(schemars::schema_for!(WebConfig)).expect("WebConfig schema serializes")
    }

    /// Parse from the flat JSON object the configuration worker stores (and
    /// the `--config` seed file uses); missing keys fall back to defaults
    /// (`#[serde(default)]`).
    pub fn from_json(v: &serde_json::Value) -> Result<WebConfig, String> {
        let mut cfg: WebConfig =
            serde_json::from_value(v.clone()).map_err(|e| format!("invalid web config: {e}"))?;
        cfg.page_reader = cfg
            .page_reader
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
        // Keep a bad name through seed registration and reload. Dropping it
        // here would silently turn a typo into an intentionally empty setting.
        if let Err(reason) = cfg.reader_name() {
            tracing::warn!(reason, "invalid page reader setting");
        }
        Ok(cfg)
    }

    /// Only a valid worker name can become a function id.
    pub fn reader_name(&self) -> Result<Option<&str>, &'static str> {
        match self.page_reader.as_deref().map(str::trim) {
            None | Some("") => Ok(None),
            Some(name) if valid_worker_name(name) && name != "web" => Ok(Some(name)),
            Some(_) => Err("Set page_reader to a plain worker name other than web, or clear it."),
        }
    }

    pub fn reader_label(&self) -> &str {
        match self.reader_name() {
            Ok(Some(name)) => name,
            Ok(None) => "none",
            Err(_) => "<invalid>",
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("WebConfig serializes")
    }

    pub fn into_shared(self) -> SharedConfig {
        Arc::new(ArcSwap::from_pointee(self))
    }
}

fn valid_worker_name(name: &str) -> bool {
    name.len() <= 128
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_spec() {
        let c = WebConfig::default();
        assert_eq!(c.default_timeout_ms, 30_000);
        assert_eq!(c.max_timeout_ms, 120_000);
        assert_eq!(c.default_response_bytes, 256 * 1024);
        assert_eq!(c.max_response_bytes, 5 * 1024 * 1024);
        assert_eq!(c.max_transform_bytes, 1024 * 1024);
        assert_eq!(c.max_redirects, 5);
        assert_eq!(c.user_agent, "iii-harness/0.1 (+web::fetch)");
        assert!(c.allow_loopback);
        assert!(c.inject_guidance, "guidance injection defaults on");
        assert_eq!(c.page_reader, None, "no page reader unless one is named");
        assert!(!c.page_reader_allow_query);
    }

    #[test]
    fn page_reader_is_a_plain_worker_name() {
        let named = WebConfig::from_json(&serde_json::json!({ "page_reader": " example-reader " }))
            .unwrap();
        assert_eq!(named.page_reader.as_deref(), Some("example-reader"));
        let cleared = WebConfig::from_json(&serde_json::json!({ "page_reader": "" })).unwrap();
        assert_eq!(cleared.page_reader, None);
        for bad in ["example-reader::web::fetch", "a b", "x/y", "-x", "web"] {
            let cfg = WebConfig::from_json(
                &serde_json::json!({ "page_reader": bad, "allow_loopback": false }),
            )
            .unwrap();
            assert!(cfg.reader_name().is_err());
            assert_eq!(cfg.reader_label(), "<invalid>");
            assert!(!cfg.allow_loopback, "the rest of the entry stays");
        }
    }

    #[test]
    fn json_roundtrip() {
        let c = WebConfig {
            max_redirects: 2,
            allow_loopback: false,
            ..WebConfig::default()
        };
        let back = WebConfig::from_json(&c.to_json()).unwrap();
        assert_eq!(back.max_redirects, 2);
        assert!(!back.allow_loopback);
    }

    #[test]
    fn from_json_fills_missing_with_defaults() {
        let v = serde_json::json!({ "max_redirects": 9 });
        let c = WebConfig::from_json(&v).unwrap();
        assert_eq!(c.max_redirects, 9);
        assert_eq!(c.max_timeout_ms, 120_000); // default preserved
    }

    #[test]
    fn schema_lists_fields() {
        let s = WebConfig::json_schema();
        let props = &s["properties"];
        assert!(props.get("user_agent").is_some());
        assert!(props.get("allow_loopback").is_some());
        // No pattern: the engine would refuse the whole entry for a bad name
        // and web would start on defaults; the name is checked here instead.
        assert!(props.get("page_reader").is_some());
        assert_eq!(props["page_reader_allow_query"]["default"], false);
        assert!(props["page_reader"].get("pattern").is_none());
    }
}
