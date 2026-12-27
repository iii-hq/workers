//! Keep a managed public client inside its operator's explicit OAuth grant.
//! Manual and discovery-only entries retain the SDK's normal selection.
use crate::config::{Auth, Entry, Transport};
use rmcp::transport::auth::{AuthError, AuthorizationMetadata};
use serde_json::Value;

#[derive(Clone)]
pub(crate) struct Ceiling {
    pub scopes: Vec<String>,
    document: Option<String>,
}

impl Ceiling {
    pub fn for_entry(entry: &Entry) -> Option<Self> {
        let Transport::Http(http) = &entry.transport else {
            return None;
        };
        let Auth::OAuth {
            scopes,
            client_metadata_url,
            ..
        } = &http.auth
        else {
            return None;
        };
        (!scopes.is_empty()).then(|| Self {
            scopes: scopes.clone(),
            document: client_metadata_url.clone(),
        })
    }

    pub fn constrain(&self, metadata: &mut AuthorizationMetadata) -> Result<(), AuthError> {
        let refused = || AuthError::MetadataError("OAuth metadata conflicts with the entry".into());
        // A pinned client document must never fall back to dynamic registration.
        if self.document.is_some()
            && metadata
                .additional_fields
                .get("client_id_metadata_document_supported")
                != Some(&Value::Bool(true))
        {
            return Err(refused());
        }
        for endpoint in [
            Some(&metadata.authorization_endpoint),
            Some(&metadata.token_endpoint),
            metadata.registration_endpoint.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            let url = url::Url::parse(endpoint).map_err(|_| refused())?;
            if url.fragment().is_some()
                || url.query_pairs().any(|(key, _)| {
                    matches!(
                        key.as_ref(),
                        "scope" | "client_id" | "redirect_uri" | "request" | "request_uri"
                    )
                })
            {
                return Err(refused());
            }
        }
        // rmcp adds offline_access to explicit requests when advertised. Limit
        // its view before it constructs either registration or consent.
        if let Some(supported) = &mut metadata.scopes_supported {
            supported.retain(|s| self.scopes.contains(s));
        }
        Ok(())
    }

    pub fn permits_link(&self, url: &url::Url) -> bool {
        let exact = |key: &str, expected: &str| {
            url.query_pairs()
                .filter(|(k, _)| k == key)
                .map(|(_, v)| v)
                .eq([expected])
        };
        exact("scope", &self.scopes.join(" "))
            && self
                .document
                .as_ref()
                .is_none_or(|id| exact("client_id", id))
    }

    pub fn permits(&self, credentials: &Value) -> bool {
        if credentials["token_response"].is_null() {
            return true;
        }
        let allowed = |s: &str| self.scopes.iter().any(|v| v == s);
        // On refresh rmcp retains the original grant separately from the
        // latest access token. Check both before the SDK can use the result.
        self.document
            .as_ref()
            .is_none_or(|id| credentials["client_id"] == *id)
            && credentials["granted_scopes"]
                .as_array()
                .is_some_and(|grant| {
                    !grant.is_empty() && grant.iter().all(|s| s.as_str().is_some_and(allowed))
                })
            && credentials["token_response"]
                .get("scope")
                .is_none_or(|value| value.as_str().is_some_and(|s| s.split(' ').all(allowed)))
    }
}
