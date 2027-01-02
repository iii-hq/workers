//! The `router::provider::resolve` and `router::provider::update_credential`
//! iii functions. Credential precedence: stored slice (`credential` object →
//! literal `api_key` → `secret://NAME` or `env://NAME` reference, resolved
//! through the `secrets` worker) → declared env var → none. A reference that does not
//! resolve leaves the provider unconfigured with a `credential_error`: an
//! explicit reference wins, so the env var is NOT used as a fallback past it.
//!
//! Engine-backed coverage: tests/integration.rs (resolve precedence,
//! update_credential round-trip, secret reference lifecycle).
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::types::credential::Credential;
use crate::types::errors::{RouterCode, RouterError};
use crate::types::router::{
    CredentialOrigin, CredentialSource, CredentialStatus, ProviderDeclaration, ProviderLocality,
    ProviderResolveOutput, ProviderResolveRequest, ProviderResolveResponse,
    UpdateCredentialRequest, UpdateCredentialResponse,
};
use futures::future::BoxFuture;
use iii_sdk::{IIIClient, errors::Error};
use serde_json::{Value, json};

use crate::config::entry::{EntryWriteLock, read_entry_value, write_entry_value};
use crate::config::state::{ConfigCell, ConfigSnapshot, apply_config, snapshot};
use crate::provider_scaffold::http::{is_loopback, reaches_relay, relay_problem};
use crate::registry::store::RegistryStore;
use crate::secrets::{SecretCache, SecretError, parse_ref};

/// What a provider slice stores as its credential, first match wins.
#[derive(Debug, PartialEq)]
pub enum SliceCredential {
    /// The `credential` object (written by update_credential) or a literal
    /// `api_key`.
    Stored(Credential),
    /// A `secret://NAME` or `env://NAME` reference in `api_key` (or in an
    /// `api_key`-typed `credential`), canonical ([`SecretRef::key`]); `Err`
    /// when malformed. Never forwarded as a key.
    ///
    /// [`SecretRef::key`]: crate::secrets::SecretRef::key
    Reference(Result<String, SecretError>),
    Absent,
}

pub fn slice_credential(slice: &Value) -> SliceCredential {
    let reference =
        |key: &str| parse_ref(key).map(|r| SliceCredential::Reference(r.map(|r| r.key())));
    if let Ok(credential) = serde_json::from_value::<Credential>(
        slice.get("credential").cloned().unwrap_or(Value::Null),
    ) {
        if let Credential::ApiKey { key } = &credential
            && let Some(reference) = reference(key)
        {
            return reference;
        }
        return SliceCredential::Stored(credential);
    }
    match slice
        .get("api_key")
        .and_then(Value::as_str)
        .filter(|k| !k.is_empty())
    {
        Some(key) => reference(key).unwrap_or_else(|| {
            SliceCredential::Stored(Credential::ApiKey {
                key: key.to_string(),
            })
        }),
        None => SliceCredential::Absent,
    }
}

/// Canonical reference → ids of the providers whose slice references it.
pub fn referenced_secrets(config: &ConfigSnapshot) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let providers = config.value().get("providers").and_then(Value::as_object);
    for (id, slice) in providers.into_iter().flatten() {
        if let SliceCredential::Reference(Ok(reference)) = slice_credential(slice) {
            out.entry(reference).or_default().insert(id.clone());
        }
    }
    out
}

fn provider_reference(config: &ConfigSnapshot, provider: &str) -> Option<String> {
    match slice_credential(config.provider_slice(provider)?) {
        SliceCredential::Reference(Ok(reference)) => Some(reference),
        _ => None,
    }
}

/// Resolve `provider`'s reference on a cache miss, so the sync precedence
/// below can read it. Async paths call this first.
pub async fn ensure_provider_secret(
    config: &ConfigSnapshot,
    provider: &str,
    secrets: &SecretCache,
) {
    if let Some(reference) = provider_reference(config, provider) {
        secrets.ensure([reference]).await;
    }
}

/// `Some(reason)` when `provider`'s slice holds a reference that does not
/// resolve — what `router::chat` reports instead of dispatching to
/// a provider that would only say "not configured".
pub async fn unresolved_reference(
    config: &ConfigSnapshot,
    provider: &str,
    secrets: &SecretCache,
) -> Option<String> {
    ensure_provider_secret(config, provider, secrets).await;
    let slice = config.provider_slice(provider)?;
    match slice_credential(slice) {
        SliceCredential::Reference(Ok(reference)) => match secrets.lookup(&reference)? {
            Ok(_) => None,
            Err(error) => Some(error.describe(&reference)),
        },
        SliceCredential::Reference(Err(error)) => Some(error.describe("")),
        _ => None,
    }
}

/// Whether `provider` saying "not configured" can only change by someone
/// reconfiguring it: nothing configured, a stored credential it rejected, a
/// malformed reference, or a reference the secrets worker reports missing
/// or forbidden. A reference that has not resolved yet, or whose secrets
/// worker is unavailable or failing, is transient.
pub async fn unconfigured_for_good(
    config: &ConfigSnapshot,
    provider: &str,
    secrets: &SecretCache,
) -> bool {
    let Some(slice) = config.provider_slice(provider) else {
        return true;
    };
    match slice_credential(slice) {
        SliceCredential::Absent
        | SliceCredential::Stored(_)
        | SliceCredential::Reference(Err(_)) => true,
        SliceCredential::Reference(Ok(reference)) => {
            ensure_provider_secret(config, provider, secrets).await;
            matches!(
                secrets.lookup(&reference),
                Some(Err(SecretError::NotFound
                    | SecretError::Forbidden
                    | SecretError::InvalidReference))
            )
        }
    }
}

/// The endpoint `declaration`'s provider is given: its configured `api_url`,
/// else its declared default.
pub fn effective_api_url(
    config: &ConfigSnapshot,
    declaration: &ProviderDeclaration,
) -> Option<String> {
    or_default(config.api_url(&declaration.id), declaration).map(String::from)
}

fn or_default<'a>(
    stored: Option<&'a str>,
    declaration: &'a ProviderDeclaration,
) -> Option<&'a str> {
    stored.or_else(|| declaration.defaults.as_ref()?.api_url.as_deref())
}

/// Where `declaration`'s provider runs requests under `config`. After an edit
/// it is local only once the provider has stopped using an earlier endpoint
/// that was not: it caches what it resolves. A loopback address at the port of
/// one listed under `relay_urls` passes requests on to the vendor, so it is
/// remote; while an entry there is no address, any loopback address may be the
/// one meant, so it is unknown.
pub fn provider_locality(
    config: &ConfigSnapshot,
    declaration: &ProviderDeclaration,
) -> ProviderLocality {
    let of = |(stored, relay_urls): (Option<&str>, &[String])| {
        let api_url = or_default(stored, declaration);
        if api_url.is_some_and(|url| reaches_relay(url, relay_urls)) {
            return ProviderLocality::Remote;
        }
        match locality_of(api_url, declaration.locality) {
            ProviderLocality::Local if relay_problem(relay_urls).is_some() => {
                ProviderLocality::Unknown
            }
            locality => locality,
        }
    };
    let stored = config.api_url(&declaration.id);
    let relay_urls = config.relay_urls(&declaration.id);
    let now = of((stored, relay_urls.as_slice()));
    if now != ProviderLocality::Local {
        return now;
    }
    config
        .replaced_api_urls(&declaration.id)
        .map(of)
        .find(|earlier| *earlier != ProviderLocality::Local)
        .unwrap_or(now)
}

/// Only a loopback host is local: a request to any other one, a machine on
/// the same network included, leaves this machine. An unreadable or blank
/// url is `unknown`, since the provider may fall back to its own default.
// shortcut: a loopback proxy that forwards to a cloud API reads as local unless
// `relay_urls` lists it; the router cannot see past the socket.
fn locality_of(api_url: Option<&str>, declared: Option<ProviderLocality>) -> ProviderLocality {
    if declared == Some(ProviderLocality::Remote) {
        return ProviderLocality::Remote;
    }
    let Some(api_url) = api_url.map(str::trim).filter(|url| !url.is_empty()) else {
        return declared.unwrap_or(ProviderLocality::Unknown);
    };
    let Ok(url) = reqwest::Url::parse(api_url) else {
        return ProviderLocality::Unknown;
    };
    if is_loopback(&url) {
        ProviderLocality::Local
    } else {
        ProviderLocality::Remote
    }
}

/// Core resolution — shared by the resolve handler, provider::list, and chat.
/// Sync over the snapshot and the secret cache; references the cache has not
/// resolved yet report so (async callers `ensure` them first).
pub fn resolve_provider_config(
    config: &ConfigSnapshot,
    declaration: &ProviderDeclaration,
    secrets: &SecretCache,
) -> ProviderResolveOutput {
    let slice = config
        .provider_slice(&declaration.id)
        .cloned()
        .unwrap_or(Value::Null);

    let api_url = effective_api_url(config, declaration);
    let max_tokens = slice
        .get("max_tokens")
        .and_then(Value::as_u64)
        .or_else(|| declaration.defaults.as_ref().and_then(|d| d.max_tokens));

    let status = |origin: CredentialOrigin| CredentialStatus {
        credential_source: Some(origin),
        ..CredentialStatus::default()
    };
    let (credential, source, status) = match slice_credential(&slice) {
        SliceCredential::Stored(credential) => (
            Some(credential),
            CredentialSource::Config,
            status(CredentialOrigin::Config),
        ),
        SliceCredential::Reference(reference) => {
            let credential_ref = reference.as_ref().ok().cloned();
            let resolved = match &reference {
                Ok(reference) => match secrets.lookup(reference) {
                    Some(Ok(key)) => Ok(key),
                    Some(Err(error)) => Err(error.describe(reference)),
                    None => Err(format!("{reference} has not been resolved yet")),
                },
                Err(error) => Err(error.describe("")),
            };
            match resolved {
                // `source` stays `config` for providers: the reference lives
                // in the configuration entry. `credential_source` is
                // `secret` for both schemes — the secrets worker resolved it.
                Ok(key) => (
                    Some(Credential::ApiKey { key }),
                    CredentialSource::Config,
                    CredentialStatus {
                        credential_ref,
                        ..status(CredentialOrigin::Secret)
                    },
                ),
                Err(error) => (
                    None,
                    CredentialSource::None,
                    CredentialStatus {
                        credential_ref,
                        credential_error: Some(error),
                        ..status(CredentialOrigin::Secret)
                    },
                ),
            }
        }
        SliceCredential::Absent => match declaration
            .credential_env_var
            .as_ref()
            .and_then(|var| std::env::var(var).ok())
            .filter(|k| !k.is_empty())
        {
            Some(env_key) => (
                Some(Credential::ApiKey { key: env_key }),
                CredentialSource::Env,
                status(CredentialOrigin::Env),
            ),
            None => (None, CredentialSource::None, status(CredentialOrigin::None)),
        },
    };

    ProviderResolveOutput {
        discovery_attempt: None,
        relay_urls: config.relay_urls(&declaration.id),
        resolved: ProviderResolveResponse {
            configured: credential.is_some() || declaration.credential_optional == Some(true),
            source,
            credential,
            api_url,
            max_tokens,
        },
        status,
    }
}

/// Internal comparison only: never exposed or persisted, and never logged.
pub fn discovery_fingerprint(config: &ConfigSnapshot, resolved: &ProviderResolveOutput) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(config.revision(), &resolved.resolved)).unwrap_or_default()
        )
    )
}

pub fn make_provider_resolve(
    config: ConfigCell,
    entry_lock: EntryWriteLock,
    registry: Arc<RegistryStore>,
    secrets: Arc<SecretCache>,
) -> impl Fn(ProviderResolveRequest) -> BoxFuture<'static, Result<ProviderResolveOutput, Error>>
+ Send
+ Sync
+ 'static {
    move |req: ProviderResolveRequest| {
        let (config, registry, secrets, entry_lock) = (
            config.clone(),
            registry.clone(),
            secrets.clone(),
            entry_lock.clone(),
        );
        Box::pin(async move {
            let _guard = entry_lock.lock().await;
            let record = registry
                .verify_token(&req.id, req.token.as_deref())
                .await
                .map_err(Error::from)?;
            let config = snapshot(&config);
            ensure_provider_secret(&config, &record.declaration.id, &secrets).await;
            let mut output = resolve_provider_config(&config, &record.declaration, &secrets);
            if req.begin_discovery {
                output.discovery_attempt = Some(
                    registry
                        .begin_discovery(&req.id, discovery_fingerprint(&config, &output))
                        .await,
                );
            }
            Ok(output)
        })
    }
}

/// OAuth write-back (spec § update_credential): providers never write the
/// configuration entry directly. Read-merge-write under the entry lock.
pub fn make_update_credential(
    iii: IIIClient,
    registry: Arc<RegistryStore>,
    config: ConfigCell,
    entry_lock: EntryWriteLock,
) -> impl Fn(UpdateCredentialRequest) -> BoxFuture<'static, Result<UpdateCredentialResponse, Error>>
+ Send
+ Sync
+ 'static {
    move |req: UpdateCredentialRequest| {
        let (iii, registry, config, entry_lock) = (
            iii.clone(),
            registry.clone(),
            config.clone(),
            entry_lock.clone(),
        );
        Box::pin(async move {
            registry
                .verify_token(&req.id, req.token.as_deref())
                .await
                .map_err(Error::from)?;
            let credential = req.credential;
            if !credential.is_object() {
                return Err(RouterError::new(
                    RouterCode::InvalidRequest,
                    "credential object is required",
                )
                .into());
            }
            let _guard = entry_lock.lock().await;
            let mut entry = read_entry_value(&iii).await?;
            if !entry.is_object() {
                entry = json!({});
            }
            let providers = entry
                .as_object_mut()
                .expect("object")
                .entry("providers")
                .or_insert_with(|| json!({}));
            let slice = providers
                .as_object_mut()
                .expect("object")
                .entry(&req.id)
                .or_insert_with(|| json!({}));
            slice["credential"] = credential;
            write_entry_value(&iii, entry.clone()).await?;
            // Make this worker-originated write visible immediately; the
            // asynchronous `configuration::on-updated` delivery re-fetches
            // the same authoritative value and drives model discovery.
            apply_config(&config, entry);
            Ok(UpdateCredentialResponse { ok: true })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::testing::FakeSecrets;

    fn declaration(env_var: Option<&str>) -> ProviderDeclaration {
        ProviderDeclaration {
            id: "anthropic".into(),
            display_name: None,
            credential_env_var: env_var.map(String::from),
            defaults: None,
            config_schema: None,
            supports_model_listing: None,
            supports_voice_listing: None,
            models: None,
            worker_id: None,
            icon_svg: None,
            default_models: None,
            default_thinking_level: None,
            context_overflow_hint: None,
            credential_optional: None,
            locality: None,
        }
    }

    #[test]
    fn only_a_loopback_endpoint_or_a_local_default_is_local() {
        use ProviderLocality::{Local, Remote, Unknown};
        for (api_url, declared, want) in [
            (Some("http://127.0.0.1:8080/v1"), None, Local),
            (Some("http://127.1:8080/v1"), None, Local),
            (Some("http://localhost:11434/v1"), None, Local),
            (Some("http://LOCALHOST:11434"), None, Local),
            (Some("http://[::1]:8080"), None, Local),
            (Some("http://[::ffff:127.0.0.1]:8080"), None, Local),
            (Some("http://0.0.0.0:8080"), None, Local),
            (Some("https://api.openai.com/v1"), None, Remote),
            (Some("http://192.168.1.22:8080/v1"), None, Remote),
            (Some("http://localhost.example.com"), None, Remote),
            (Some("http://localhost@example.com/v1"), None, Remote),
            // A configured endpoint outranks a local default.
            (Some("http://gpu-box:8080/v1"), Some(Local), Remote),
            (None, Some(Local), Local),
            (Some("  "), Some(Local), Local),
            // An account service stays remote whatever the endpoint says.
            (Some("http://127.0.0.1:9"), Some(Remote), Remote),
            (None, Some(Remote), Remote),
            (None, None, Unknown),
            (Some(""), None, Unknown),
            (Some("not a url"), Some(Local), Unknown),
        ] {
            assert_eq!(
                locality_of(api_url, declared),
                want,
                "{api_url:?} declared {declared:?}"
            );
        }
    }

    #[test]
    fn a_provider_moved_to_this_machine_is_local_once_its_old_endpoint_is_forgotten() {
        use crate::config::state::{apply_config, new_config_cell, snapshot};
        let entry = |url: Option<&str>| match url {
            Some(url) => json!({ "providers": { "anthropic": { "api_url": url } } }),
            None => json!({ "providers": {} }),
        };
        let mut provider = declaration(None);
        provider.locality = Some(ProviderLocality::Local);
        let after = |old, new| {
            let cell = new_config_cell(entry(old));
            apply_config(&cell, entry(new));
            provider_locality(&snapshot(&cell), &provider)
        };
        let (here, there) = (Some("http://127.0.0.1:8080"), Some("http://gpu-box:8080"));
        assert_eq!(after(there, here), ProviderLocality::Remote);
        assert_eq!(after(there, None), ProviderLocality::Remote);
        // Between two local endpoints, or away from here, nothing waits.
        assert_eq!(after(None, here), ProviderLocality::Local);
        assert_eq!(after(here, there), ProviderLocality::Remote);

        // An unrelated edit does not shorten the wait.
        let cell = new_config_cell(entry(there));
        apply_config(&cell, entry(here));
        let mut edited = entry(here);
        edited["default_provider"] = json!("anthropic");
        apply_config(&cell, edited);
        assert_eq!(
            provider_locality(&snapshot(&cell), &provider),
            ProviderLocality::Remote
        );
    }

    #[test]
    fn the_configured_endpoint_decides_the_locality() {
        let mut provider = declaration(None);
        provider.defaults = Some(crate::types::router::ProviderDefaults {
            api_url: Some("https://api.anthropic.com/v1/messages".into()),
            ..Default::default()
        });
        assert_eq!(
            provider_locality(&config(json!({})), &provider),
            ProviderLocality::Remote
        );
        assert_eq!(
            provider_locality(
                &config(json!({ "api_url": "http://localhost:4000" })),
                &provider
            ),
            ProviderLocality::Local
        );
    }

    #[test]
    fn a_replaced_relay_is_remote_until_forgotten() {
        use crate::config::state::{apply_config, new_config_cell, snapshot};
        let relay = "http://127.0.0.1:8317/v1/responses";
        let entry = |url: &str, relays: &[&str]| json!({ "providers": { "anthropic": { "api_url": url, "relay_urls": relays } } });
        for (before, after, want) in [
            (&[relay][..], &[][..], ProviderLocality::Remote),
            (&[][..], &[relay][..], ProviderLocality::Remote),
            (
                &["http://localhost:8317"][..],
                &[][..],
                ProviderLocality::Remote,
            ),
            (&["127.0.0.1:8317"][..], &[][..], ProviderLocality::Unknown),
            (&[][..], &[][..], ProviderLocality::Local),
        ] {
            let cell = new_config_cell(entry(relay, before));
            apply_config(&cell, entry("http://127.0.0.1:8080/v1", after));
            assert_eq!(
                provider_locality(&snapshot(&cell), &declaration(None)),
                want,
                "{before:?} {after:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_listed_relay_on_this_machine_is_remote_and_reaches_the_provider() {
        let provider = declaration(None);
        let relay = "http://127.0.0.1:8317/v1/responses";
        let slice = |relays: Value| json!({ "api_url": relay, "relay_urls": relays });
        for (relays, listed, want) in [
            (json!([relay]), vec![relay], ProviderLocality::Remote),
            (json!([]), vec![], ProviderLocality::Local),
            (json!(null), vec![], ProviderLocality::Local),
            (
                json!(["http://127.0.0.1:1"]),
                vec!["http://127.0.0.1:1"],
                ProviderLocality::Local,
            ),
            (
                json!(["http://localhost:8317/v1/chat/completions"]),
                vec!["http://localhost:8317/v1/chat/completions"],
                ProviderLocality::Remote,
            ),
            (
                json!(relay),
                vec![r#""http://127.0.0.1:8317/v1/responses""#],
                ProviderLocality::Unknown,
            ),
            (
                json!([7, "http://127.0.0.1:1"]),
                vec!["7", "http://127.0.0.1:1"],
                ProviderLocality::Unknown,
            ),
            (
                json!(["127.0.0.1:8317/v1/responses"]),
                vec!["127.0.0.1:8317/v1/responses"],
                ProviderLocality::Unknown,
            ),
            (
                json!(["127.0.0.1:1", relay]),
                vec!["127.0.0.1:1", relay],
                ProviderLocality::Remote,
            ),
        ] {
            let slice = slice(relays.clone());
            assert_eq!(
                provider_locality(&config(slice.clone()), &provider),
                want,
                "{relays}"
            );
            let out = resolve(slice, None, &FakeSecrets::default()).await;
            assert_eq!(out.relay_urls, listed, "{relays}");
            let wire = serde_json::to_value(&out).unwrap();
            assert_eq!(
                wire.get("relay_urls").is_some(),
                !listed.is_empty(),
                "{wire}"
            );
        }
    }

    #[test]
    fn a_declared_default_on_this_machine_can_be_a_listed_relay() {
        use crate::config::state::{apply_config, new_config_cell, snapshot};
        let mut provider = declaration(None);
        provider.defaults =
            Some(serde_json::from_value(json!({ "api_url": "http://127.0.0.1:8317/v1" })).unwrap());
        let listed = json!({ "relay_urls": ["http://localhost:8317/v1"] });
        for (slice, want) in [
            (listed.clone(), ProviderLocality::Remote),
            (json!({}), ProviderLocality::Local),
        ] {
            assert_eq!(provider_locality(&config(slice), &provider), want);
        }
        let cell = new_config_cell(json!({ "providers": { "anthropic": listed } }));
        let elsewhere = json!({ "api_url": "http://127.0.0.1:8080/v1" });
        apply_config(&cell, json!({ "providers": { "anthropic": elsewhere } }));
        assert_eq!(
            provider_locality(&snapshot(&cell), &provider),
            ProviderLocality::Remote
        );
    }

    fn config(slice: Value) -> ConfigSnapshot {
        ConfigSnapshot::from_value(json!({ "providers": { "anthropic": slice } }))
    }

    async fn resolve(
        slice: Value,
        env_var: Option<&str>,
        fake: &FakeSecrets,
    ) -> ProviderResolveOutput {
        let config = config(slice);
        let secrets = fake.cache();
        ensure_provider_secret(&config, "anthropic", &secrets).await;
        resolve_provider_config(&config, &declaration(env_var), &secrets)
    }

    fn api_key(output: &ProviderResolveOutput) -> Option<&str> {
        match &output.resolved.credential {
            Some(Credential::ApiKey { key }) => Some(key),
            _ => None,
        }
    }

    #[tokio::test]
    async fn stored_credential_then_literal_key_then_env_then_none() {
        let fake = FakeSecrets::default();
        let env = "LLM_ROUTER_UNIT_PRECEDENCE_KEY";
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::set_var(env, "sk-env") };

        let out = resolve(
            json!({ "credential": { "type": "oauth", "access_token": "at" }, "api_key": "sk-literal" }),
            Some(env),
            &fake,
        )
        .await;
        assert!(matches!(
            out.resolved.credential,
            Some(Credential::Oauth { .. })
        ));
        assert_eq!(out.status.credential_source, Some(CredentialOrigin::Config));

        let out = resolve(json!({ "api_key": "sk-literal" }), Some(env), &fake).await;
        assert_eq!(api_key(&out), Some("sk-literal"));
        assert_eq!(out.resolved.source, CredentialSource::Config);
        assert_eq!(out.status.credential_source, Some(CredentialOrigin::Config));
        assert_eq!(out.status.credential_ref, None);

        let out = resolve(json!({ "api_url": "https://x" }), Some(env), &fake).await;
        assert_eq!(api_key(&out), Some("sk-env"));
        assert_eq!(out.resolved.source, CredentialSource::Env);
        assert_eq!(out.status.credential_source, Some(CredentialOrigin::Env));

        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::remove_var(env) };
        let out = resolve(json!({}), Some(env), &fake).await;
        assert!(!out.resolved.configured);
        assert_eq!(out.resolved.source, CredentialSource::None);
        assert_eq!(out.status.credential_source, Some(CredentialOrigin::None));
        assert!(fake.calls().is_empty(), "no reference, no secrets call");
    }

    #[tokio::test]
    async fn a_provider_whose_key_is_optional_is_configured_without_one() {
        // A local llama.cpp server runs without --api-key: nothing to resolve,
        // and its models are still usable.
        let fake = FakeSecrets::default();
        let config = config(json!({}));
        let secrets = fake.cache();
        let mut optional = declaration(None);
        optional.credential_optional = Some(true);
        let out = resolve_provider_config(&config, &optional, &secrets);
        assert!(out.resolved.configured);
        assert!(out.resolved.credential.is_none());
        assert_eq!(out.resolved.source, CredentialSource::None);

        // Declared but not optional, or absent: still unconfigured.
        for flag in [Some(false), None] {
            let mut required = declaration(None);
            required.credential_optional = flag;
            let out = resolve_provider_config(&config, &required, &secrets);
            assert!(!out.resolved.configured, "{flag:?}");
        }
    }

    #[tokio::test]
    async fn a_resolved_reference_supplies_the_key() {
        let fake = FakeSecrets::default();
        fake.set("secret://ANTHROPIC_API_KEY", Ok("sk-from-secrets"));
        let out = resolve(
            json!({ "api_key": "secret://ANTHROPIC_API_KEY" }),
            None,
            &fake,
        )
        .await;
        assert!(out.resolved.configured);
        assert_eq!(api_key(&out), Some("sk-from-secrets"));
        // providers keep seeing `config`; the diagnostics say `secret`
        assert_eq!(out.resolved.source, CredentialSource::Config);
        assert_eq!(out.status.credential_source, Some(CredentialOrigin::Secret));
        assert_eq!(
            out.status.credential_ref.as_deref(),
            Some("secret://ANTHROPIC_API_KEY")
        );
        assert_eq!(out.status.credential_error, None);
    }

    #[tokio::test]
    async fn an_unresolvable_reference_is_not_configured_and_never_falls_back_to_env() {
        let env = "LLM_ROUTER_UNIT_REF_FALLBACK_KEY";
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::set_var(env, "sk-env-must-not-win") };
        let cases = [
            (
                Err(SecretError::NotFound),
                "secret ANTHROPIC_API_KEY not found in the secrets worker",
            ),
            (
                Err(SecretError::Forbidden),
                "llm-router is not allowed to read secret ANTHROPIC_API_KEY; add llm-router to the secret's consumers",
            ),
            (
                Err(SecretError::Unavailable),
                "secrets worker is not running",
            ),
        ];
        for (outcome, expected) in cases {
            let fake = FakeSecrets::default();
            fake.set("secret://ANTHROPIC_API_KEY", outcome);
            let out = resolve(
                json!({ "api_key": "secret://ANTHROPIC_API_KEY" }),
                Some(env),
                &fake,
            )
            .await;
            assert!(!out.resolved.configured, "{expected}");
            assert_eq!(out.resolved.credential, None);
            assert_eq!(out.resolved.source, CredentialSource::None);
            assert_eq!(out.status.credential_source, Some(CredentialOrigin::Secret));
            assert_eq!(
                out.status.credential_ref.as_deref(),
                Some("secret://ANTHROPIC_API_KEY")
            );
            let error = out.status.credential_error.expect("actionable error");
            assert!(error.starts_with(expected), "{error}");
        }
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::remove_var(env) };
    }

    #[tokio::test]
    async fn an_env_reference_resolves_through_the_secrets_worker() {
        // The router's own variable of the same name never stands in for it.
        let env = "LLM_ROUTER_UNIT_ENV_REF_KEY";
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::set_var(env, "sk-router-process-env") };
        let fake = FakeSecrets::default();
        fake.set("env://LLM_ROUTER_UNIT_ENV_REF_KEY", Ok("sk-from-dotenv"));
        let out = resolve(
            json!({ "api_key": "env://LLM_ROUTER_UNIT_ENV_REF_KEY" }),
            Some(env),
            &fake,
        )
        .await;
        assert!(out.resolved.configured);
        assert_eq!(api_key(&out), Some("sk-from-dotenv"));
        assert_eq!(out.status.credential_source, Some(CredentialOrigin::Secret));
        assert_eq!(
            out.status.credential_ref.as_deref(),
            Some("env://LLM_ROUTER_UNIT_ENV_REF_KEY")
        );
        assert_eq!(fake.calls(), vec!["env://LLM_ROUTER_UNIT_ENV_REF_KEY"]);

        let fake = FakeSecrets::default();
        fake.set(
            "env://LLM_ROUTER_UNIT_ENV_REF_KEY",
            Err(SecretError::NotFound),
        );
        let out = resolve(
            json!({ "api_key": "env://LLM_ROUTER_UNIT_ENV_REF_KEY" }),
            Some(env),
            &fake,
        )
        .await;
        assert!(!out.resolved.configured);
        assert_eq!(out.resolved.credential, None);
        assert!(
            out.status
                .credential_error
                .unwrap()
                .starts_with("environment variable LLM_ROUTER_UNIT_ENV_REF_KEY is not set")
        );
        // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
        unsafe { std::env::remove_var(env) };
    }

    #[tokio::test]
    async fn a_reference_is_never_forwarded_as_a_literal_key() {
        let fake = FakeSecrets::default(); // every lookup: secrets worker absent
        for slice in [
            json!({ "api_key": "secret://ANTHROPIC_API_KEY" }),
            json!({ "api_key": " SECRET://ANTHROPIC_API_KEY\n" }),
            json!({ "api_key": "secret://not a name" }),
            json!({ "api_key": "secret://" }),
            json!({ "credential": { "type": "api_key", "key": "secret://ANTHROPIC_API_KEY" } }),
            json!({ "api_key": "env://ANTHROPIC_API_KEY" }),
            json!({ "api_key": "ENV://not a name" }),
        ] {
            let out = resolve(slice.clone(), None, &fake).await;
            assert_eq!(out.resolved.credential, None, "{slice}");
            assert!(!out.resolved.configured, "{slice}");
            assert!(out.status.credential_error.is_some(), "{slice}");
            let wire = serde_json::to_string(&out.resolved).unwrap().to_lowercase();
            assert!(
                !wire.contains("secret://") && !wire.contains("env://"),
                "{wire}"
            );
        }
    }

    #[tokio::test]
    async fn a_malformed_reference_is_reported_without_echoing_it() {
        let fake = FakeSecrets::default();
        let out = resolve(
            json!({ "api_key": "secret://sk ant pasted key" }),
            None,
            &fake,
        )
        .await;
        assert_eq!(out.status.credential_ref, None);
        let error = out.status.credential_error.unwrap();
        assert!(error.contains("malformed reference"), "{error}");
        assert!(!error.contains("pasted"), "{error}");
        assert!(fake.calls().is_empty(), "malformed references are not sent");
    }

    #[test]
    fn an_unresolved_reference_reports_it_until_ensured() {
        let fake = FakeSecrets::default();
        let out = resolve_provider_config(
            &config(json!({ "api_key": "secret://LATER" })),
            &declaration(None),
            &fake.cache(),
        );
        assert!(!out.resolved.configured);
        assert_eq!(
            out.status.credential_error.as_deref(),
            Some("secret://LATER has not been resolved yet")
        );
    }

    #[test]
    fn referenced_secrets_maps_names_to_providers() {
        let config = ConfigSnapshot::from_value(json!({ "providers": {
            "a": { "api_key": "secret://SHARED" },
            "b": { "api_key": "secret://SHARED" },
            "c": { "credential": { "type": "api_key", "key": "secret://C_KEY" } },
            "d": { "api_key": "sk-literal" },
            "e": { "api_key": "secret://bad name" },
            "f": "not a slice",
            "g": { "api_key": "env://E_KEY" },
        }}));
        let refs = referenced_secrets(&config);
        assert_eq!(
            refs.keys().cloned().collect::<Vec<_>>(),
            vec!["env://E_KEY", "secret://C_KEY", "secret://SHARED"]
        );
        assert_eq!(
            refs["secret://SHARED"].iter().cloned().collect::<Vec<_>>(),
            vec!["a", "b"]
        );
    }

    #[tokio::test]
    async fn chat_preflight_names_the_unresolvable_reference() {
        let fake = FakeSecrets::default();
        fake.set("secret://OK_KEY", Ok("v"));
        fake.set("secret://GONE", Err(SecretError::NotFound));
        let secrets = fake.cache();
        let config = ConfigSnapshot::from_value(json!({ "providers": {
            "ok": { "api_key": "secret://OK_KEY" },
            "gone": { "api_key": "secret://GONE" },
            "literal": { "api_key": "sk" },
        }}));
        assert_eq!(unresolved_reference(&config, "ok", &secrets).await, None);
        assert_eq!(
            unresolved_reference(&config, "literal", &secrets).await,
            None
        );
        assert_eq!(
            unresolved_reference(&config, "absent", &secrets).await,
            None
        );
        assert!(
            unresolved_reference(&config, "gone", &secrets)
                .await
                .unwrap()
                .starts_with("secret GONE not found")
        );
    }

    #[tokio::test]
    async fn only_a_lasting_credential_state_is_unconfigured_for_good() {
        let fake = FakeSecrets::default();
        fake.set("secret://GONE", Err(SecretError::NotFound));
        fake.set("secret://DENIED", Err(SecretError::Forbidden));
        // secret://DOWN is unanswered: the fake reports Unavailable.
        let secrets = fake.cache();
        let for_good = |slice: Value| {
            let secrets = &secrets;
            async move { unconfigured_for_good(&config(slice), "anthropic", secrets).await }
        };
        assert!(for_good(json!({})).await, "nothing configured");
        assert!(
            for_good(json!({ "api_key": "sk-literal" })).await,
            "stored key rejected"
        );
        assert!(for_good(json!({ "api_key": "secret://GONE" })).await);
        assert!(for_good(json!({ "api_key": "secret://DENIED" })).await);
        assert!(
            !for_good(json!({ "api_key": "secret://DOWN" })).await,
            "secrets worker down"
        );
        let none = ConfigSnapshot::from_value(json!({ "providers": {} }));
        assert!(
            unconfigured_for_good(&none, "anthropic", &secrets).await,
            "no slice"
        );
    }
}
