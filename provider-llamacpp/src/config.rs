//! Effective per-request config: credential + url + max_tokens.
//! Precedence for max_tokens: router-resolved effective budget
//! (`ProviderStreamInput.max_output_tokens`) → the operator's configured
//! `max_tokens` (from resolve) → the worker default.
use llm_router::types::credential::Credential;
use llm_router::types::router::ProviderResolveResponse;

// llama-server's own default bind address/port. Unlike every cloud
// provider, a self-hosted llama.cpp server commonly runs with no
// `--api-key` at all — see `credential_value` below, which is optional.
pub const DEFAULT_API_URL: &str = "http://127.0.0.1:8080/v1/chat/completions";
/// The Llama desktop app serves on 9931 by default, not 8080.
pub const DESKTOP_APP_API_URL: &str = "http://127.0.0.1:9931/v1/chat/completions";
/// Where discovery looks when no `api_url` is configured, in order.
pub const DEFAULT_API_URL_CANDIDATES: [&str; 2] = [DEFAULT_API_URL, DESKTOP_APP_API_URL];
pub const DEFAULT_MAX_TOKENS: u64 = 8192;

/// The candidate that last answered discovery while `api_url` was unset, so
/// streaming, embeddings and token counts follow the same server. Process
/// local; a configured `api_url` never consults it.
static PROBED_API_URL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn remember_probed_api_url(url: &str) {
    if let Ok(mut slot) = PROBED_API_URL.lock() {
        *slot = Some(url.to_string());
    }
}

fn probed_api_url() -> Option<String> {
    PROBED_API_URL.lock().ok().and_then(|slot| slot.clone())
}

/// Unset `api_url` → the server discovery found, else llama-server's default.
pub fn fallback_api_url(probed: Option<&str>) -> &str {
    probed.unwrap_or(DEFAULT_API_URL)
}

/// The chat endpoint for a configured `api_url`. Operators paste the base url
/// (`http://host:8080/v1`, or the bare server) as often as the endpoint
/// itself; any other path is a gateway's own route and stays as written.
pub fn chat_endpoint(api_url: &str) -> String {
    let base = api_url.trim_end_matches('/');
    match reqwest::Url::parse(base)
        .as_ref()
        .map(|u| (u.path(), u.query()))
    {
        Ok(("/", None)) => format!("{base}/v1/chat/completions"),
        Ok((path, None)) if path.ends_with("/v1") => format!("{base}/chat/completions"),
        _ => api_url.to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct LlamacppConfig {
    /// `None` when the server was resolved with no credential — the normal
    /// case for a local llama.cpp server started without `--api-key`.
    /// Streaming and discovery both send no `Authorization` header in that
    /// case rather than treating it as a configuration error.
    pub credential_value: Option<String>,
    pub model: String,
    pub max_tokens: u64,
    pub api_url: String,
}

/// Why an effective config could not be built — the caller turns each into a
/// permanent error frame with a message that names the actual problem.
#[derive(Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// `api_url` is set but is not an absolute http(s) URL. Carries the
    /// offending value so the error frame can show it (a reqwest "builder
    /// error" otherwise hides which value was bad).
    InvalidApiUrl(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::InvalidApiUrl(u) => write!(
                f,
                "provider llamacpp has an invalid endpoint url: {u:?} \
                 (must be an absolute http(s) URL)"
            ),
        }
    }
}

/// The single Credential → bearer secret mapping; streaming and discovery
/// must agree on it. llama.cpp's `--api-key` takes `Authorization: Bearer`.
pub fn credential_parts(credential: &Credential) -> &str {
    match credential {
        Credential::ApiKey { key } => key,
        Credential::Oauth { access_token, .. } => access_token,
    }
}

pub fn config_from_resolve(
    model: &str,
    effective_max_tokens: Option<u64>,
    resolved: &ProviderResolveResponse,
) -> Result<LlamacppConfig, ConfigError> {
    // Trim: a credential pasted with a trailing newline makes an invalid
    // `Authorization` header value, and a stray space breaks URL parsing —
    // both surface only as an opaque reqwest "builder error" at send time.
    // Blank-after-trim is treated the same as "no credential configured",
    // not an error: most local llama.cpp servers run with no `--api-key`.
    let credential_value = resolved
        .credential
        .as_ref()
        .map(|c| credential_parts(c).trim().to_string())
        .filter(|s| !s.is_empty());
    let api_url = match resolved.api_url.as_deref().map(str::trim) {
        Some(u) if !u.is_empty() => u.to_string(),
        _ => fallback_api_url(probed_api_url().as_deref()).to_string(),
    };
    // Reject anything reqwest can't build a request from, with a clear message.
    match reqwest::Url::parse(&api_url) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => {}
        _ => return Err(ConfigError::InvalidApiUrl(api_url)),
    }
    Ok(LlamacppConfig {
        credential_value,
        model: model.to_string(),
        max_tokens: effective_max_tokens
            .or(resolved.max_tokens)
            .unwrap_or(DEFAULT_MAX_TOKENS),
        api_url: chat_endpoint(&api_url),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use llm_router::types::router::CredentialSource;

    fn resolved(
        credential: Option<Credential>,
        max_tokens: Option<u64>,
    ) -> ProviderResolveResponse {
        ProviderResolveResponse {
            configured: credential.is_some(),
            source: CredentialSource::Config,
            credential,
            api_url: None,
            max_tokens,
        }
    }

    /// Build a resolve response with an explicit api_url override.
    fn resolved_with_url(
        credential: Option<Credential>,
        api_url: Option<&str>,
    ) -> ProviderResolveResponse {
        ProviderResolveResponse {
            api_url: api_url.map(str::to_string),
            ..resolved(credential, None)
        }
    }

    fn some_key() -> Option<Credential> {
        Some(Credential::ApiKey { key: "sk".into() })
    }

    #[test]
    fn missing_credential_resolves_with_no_auth_header_needed() {
        // The common case: a local llama.cpp server with no --api-key.
        let cfg = config_from_resolve("m", None, &resolved(None, None)).unwrap();
        assert_eq!(cfg.credential_value, None);
        assert_eq!(cfg.api_url, DEFAULT_API_URL);
    }

    #[test]
    fn unset_api_url_uses_the_probed_server_else_llama_servers_default() {
        // Discovery remembers which local port answered; with nothing probed
        // yet the bare llama-server default stands.
        assert_eq!(fallback_api_url(None), DEFAULT_API_URL);
        assert_eq!(
            fallback_api_url(Some(DESKTOP_APP_API_URL)),
            DESKTOP_APP_API_URL
        );
        assert_eq!(
            DEFAULT_API_URL_CANDIDATES,
            [
                "http://127.0.0.1:8080/v1/chat/completions",
                "http://127.0.0.1:9931/v1/chat/completions"
            ]
        );
    }

    #[test]
    fn credential_is_trimmed() {
        // A key pasted with a trailing newline must not poison the auth header.
        let cred = Some(Credential::ApiKey {
            key: "sk-abc\n".into(),
        });
        let cfg = config_from_resolve("m", None, &resolved(cred, None)).unwrap();
        assert_eq!(cfg.credential_value.as_deref(), Some("sk-abc"));
    }

    #[test]
    fn whitespace_only_credential_is_treated_as_absent() {
        let cred = Some(Credential::ApiKey { key: "  \n".into() });
        let cfg = config_from_resolve("m", None, &resolved(cred, None)).unwrap();
        assert_eq!(cfg.credential_value, None);
    }

    #[test]
    fn a_base_api_url_posts_chat_to_the_chat_endpoint() {
        // Discovery accepted `…/v1` and chat then POSTed to it: a 404 on a
        // provider the console showed as configured.
        for (api_url, want) in [
            (" http://h:8080/v1 ", "http://h:8080/v1/chat/completions"),
            ("http://h:8080/v1/", "http://h:8080/v1/chat/completions"),
            ("http://h:8080", "http://h:8080/v1/chat/completions"),
            ("http://h:8080/", "http://h:8080/v1/chat/completions"),
            ("https://h/llama/v1", "https://h/llama/v1/chat/completions"),
            // A full endpoint or a gateway's own route is kept as written.
            (
                "http://h/v1/chat/completions",
                "http://h/v1/chat/completions",
            ),
            ("https://h/custom/", "https://h/custom/"),
            ("https://h/v1?key=a", "https://h/v1?key=a"),
        ] {
            let cfg =
                config_from_resolve("m", None, &resolved_with_url(None, Some(api_url))).unwrap();
            assert_eq!(cfg.api_url, want, "api_url {api_url:?}");
        }
    }

    #[test]
    fn blank_api_url_override_falls_back_to_default() {
        let cfg =
            config_from_resolve("m", None, &resolved_with_url(some_key(), Some("   "))).unwrap();
        assert_eq!(cfg.api_url, DEFAULT_API_URL);
    }

    #[test]
    fn non_http_api_url_is_rejected() {
        // No scheme: reqwest would fail with an opaque "builder error" at send;
        // we reject up front with the offending value.
        let err = config_from_resolve(
            "m",
            None,
            &resolved_with_url(some_key(), Some("localhost:1234")),
        )
        .unwrap_err();
        assert_eq!(err, ConfigError::InvalidApiUrl("localhost:1234".into()));
    }

    #[test]
    fn max_tokens_precedence_effective_then_configured_then_default() {
        let key = Some(Credential::ApiKey { key: "sk".into() });
        let cfg = config_from_resolve("m", Some(1000), &resolved(key.clone(), Some(2000))).unwrap();
        assert_eq!(cfg.max_tokens, 1000);
        let cfg = config_from_resolve("m", None, &resolved(key.clone(), Some(2000))).unwrap();
        assert_eq!(cfg.max_tokens, 2000);
        let cfg = config_from_resolve("m", None, &resolved(key, None)).unwrap();
        assert_eq!(cfg.max_tokens, DEFAULT_MAX_TOKENS);
    }

    #[test]
    fn oauth_credential_yields_its_access_token() {
        let cred = Some(Credential::Oauth {
            access_token: "at".into(),
            refresh_token: None,
            expires_at: None,
            scopes: None,
            provider_extra: None,
        });
        let cfg = config_from_resolve("m", None, &resolved(cred, None)).unwrap();
        assert_eq!(cfg.credential_value.as_deref(), Some("at"));
    }
}
