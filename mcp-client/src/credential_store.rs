//! One OAuth session per server in the vault secret `MCP_CLIENT_<SERVER>_OAUTH`:
//! `{version: 1, resource: <server url>, credentials: <StoredCredentials | null>}`,
//! written only by compare-and-set and read again on every load.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use rmcp::transport::auth::{
    AuthError, CredentialRefreshGuard, CredentialStore, StoredCredentials,
};
use serde_json::{Value, json};

use crate::host::{Host, SecretError};
use crate::managed::scopes::Ceiling;
use crate::translate::ServerSecrets;

/// `MCP_CLIENT_<SERVER>_OAUTH`, the server name upper-cased with `-` as `_`.
pub fn oauth_secret_name(server: &str) -> String {
    format!(
        "MCP_CLIENT_{}_OAUTH",
        server.to_ascii_uppercase().replace('-', "_")
    )
}

pub fn encode(resource: &str, credentials: Option<&Value>) -> String {
    json!({"version": 1, "resource": resource, "credentials": credentials}).to_string()
}

/// The credentials of a version 1 envelope bound to `resource`; `None` for
/// anything else and for `credentials: null`.
pub fn decode(text: &str, resource: &str) -> Option<Value> {
    let mut envelope: Value = serde_json::from_str(text).ok()?;
    if envelope["version"] != 1 || envelope["resource"] != resource {
        return None;
    }
    envelope
        .as_object_mut()?
        .remove("credentials")
        .filter(|c| !c.is_null())
}

/// Adds every string under an `access_token`, `refresh_token` or `id_token`
/// key of `value`: rmcp keeps a token response's extra fields.
fn add_tokens(secrets: &ServerSecrets, value: &Value) {
    match value {
        Value::Object(map) => {
            for (key, v) in map {
                match (key.as_str(), v) {
                    ("access_token" | "refresh_token" | "id_token", Value::String(token)) => {
                        secrets.add(token)
                    }
                    _ => add_tokens(secrets, v),
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|v| add_tokens(secrets, v)),
        _ => {}
    }
}

pub(crate) const SCOPE_REFUSED: &str = "the session exceeds the configured OAuth scopes";
pub(crate) const SESSION_CHANGED: &str = "the sign-in changed";

/// Never carries the stored text, a token or a `SecretError`'s own text.
fn store_error(text: &str) -> AuthError {
    AuthError::CredentialStoreError(text.into())
}

/// Kept apart from "sign in again" by rmcp: an outage of the secrets worker
/// never signs anyone out.
fn secrets_down(_: SecretError) -> AuthError {
    store_error("the secrets worker did not answer")
}

// Each rmcp manager gets its own generation. A refresh may update tokens
// only in that generation. The first save of a new login replaces it.
struct Generation {
    id: Option<String>,
    first_save: AtomicBool,
}

fn generation(text: &str) -> Option<String> {
    let row: Value = serde_json::from_str(text).ok()?;
    let id = row["generation"].as_str()?;
    (id.len() == 32
        && id
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()))
    .then(|| id.to_owned())
}

/// 128 random bits as 32 lower-case hex characters.
pub(crate) fn random_id() -> Result<String, &'static str> {
    let mut bytes = [0u8; 16];
    rustls::crypto::ring::default_provider()
        .secure_random
        .fill(&mut bytes)
        .map_err(|_| "no random bytes to be had")?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

/// The OAuth session of one server. Clones share one refresh mutex, so one
/// store per server, cloned into every rmcp manager, makes the guard per
/// server. No `Debug`: it reads and writes tokens.
#[derive(Clone)]
pub struct VaultCredentialStore {
    host: Arc<dyn Host>,
    name: String,
    reference: String,
    resource: String,
    on_rejected: Arc<dyn Fn() + Send + Sync>,
    refresh: Arc<tokio::sync::Mutex<()>>,
    secrets: Option<Arc<ServerSecrets>>,
    pub(crate) ceiling: Option<Ceiling>,
    generation: Option<Arc<Generation>>,
}

impl VaultCredentialStore {
    pub fn new(
        host: Arc<dyn Host>,
        server: &str,
        resource: &str,
        on_rejected: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let name = oauth_secret_name(server);
        VaultCredentialStore {
            host,
            reference: format!("secret://{name}"),
            name,
            resource: resource.into(),
            on_rejected,
            refresh: Arc::default(),
            secrets: None,
            ceiling: None,
            generation: None,
        }
    }

    fn new_generation() -> Result<String, AuthError> {
        random_id().map_err(|_| store_error("could not start a login"))
    }

    /// For a sign-in: its first save replaces whatever sign-in is stored.
    pub(crate) fn for_login(mut self) -> Result<Self, AuthError> {
        let id = Self::new_generation()?;
        self.generation = Some(Arc::new(Generation {
            id: Some(id),
            first_save: AtomicBool::new(true),
        }));
        Ok(self)
    }

    /// For the sign-in that is stored now: it reads and refreshes that one
    /// only, and gets `SESSION_CHANGED` once another one, or none, is there.
    pub(crate) async fn for_restore(mut self) -> Result<Self, AuthError> {
        let id = self.restore_generation().await?;
        self.generation = Some(Arc::new(Generation {
            id,
            first_save: AtomicBool::new(false),
        }));
        Ok(self)
    }

    /// The generation of the stored row, signed in or not. A sign-in from
    /// before generations gets one here. No grant carries forward. Several
    /// sessions that do so at once agree on the first one written.
    async fn restore_generation(&self) -> Result<Option<String>, AuthError> {
        for _ in 0..3 {
            let Some(text) = self.read().await? else {
                return Ok(None);
            };
            let held = generation(&text);
            let signed_in = decode(&text, &self.resource)
                .is_some_and(|credentials| credentials["token_response"].is_object());
            if held.is_some() || !signed_in {
                return Ok(held);
            }
            let mut row: Value =
                serde_json::from_str(&text).map_err(|_| store_error("invalid session"))?;
            if row.get("generation").is_some() {
                return Err(store_error("invalid session generation"));
            }
            let id = Self::new_generation()?;
            row["generation"] = json!(id);
            if self.swap(Some(&text), &row.to_string()).await? {
                return Ok(Some(id));
            }
        }
        Err(store_error("the sign-in kept changing during the restore"))
    }

    pub(crate) fn generation(&self) -> Option<String> {
        self.generation.as_ref()?.id.clone()
    }

    pub(crate) async fn current_generation(&self) -> Result<Option<String>, AuthError> {
        let Some(text) = self.read().await? else {
            return Ok(None);
        };
        Ok(decode(&text, &self.resource)
            .filter(|c| c["token_response"].is_object())
            .and_then(|_| generation(&text)))
    }

    fn check_generation(&self, text: Option<&str>) -> Result<(), AuthError> {
        if let Some(pin) = &self.generation
            && pin.id != text.and_then(generation)
        {
            return Err(store_error(SESSION_CHANGED));
        }
        Ok(())
    }

    /// Every token this store loads or saves joins `secrets`, so a server
    /// that echoes one has it scrubbed from error texts and log lines.
    pub fn with_secrets(mut self, secrets: Arc<ServerSecrets>) -> Self {
        self.secrets = Some(secrets);
        self
    }

    /// Clears the session without calling `on_rejected`. It waits for a
    /// refresh in flight, which would otherwise save its tokens over the
    /// sign-out; never call it while holding a refresh guard.
    pub async fn sign_out(&self) -> Result<(), String> {
        let _refresh = self.refresh.lock().await;
        self.wipe().await.map_err(|e| e.to_string())
    }

    /// The stored text; `None` when the secret is absent.
    async fn read(&self) -> Result<Option<String>, AuthError> {
        match self.host.resolve(&self.reference).await {
            Ok(text) => Ok(Some(text)),
            Err(SecretError::NotFound) => Ok(None),
            Err(e) => Err(secrets_down(e)),
        }
    }

    /// The credentials of `text` for this resource, their tokens remembered.
    fn session(&self, text: &str) -> Option<Value> {
        let credentials = decode(text, &self.resource)?;
        self.remember(&credentials);
        Some(credentials)
    }

    fn check_scope(&self, credentials: &Value) -> Result<(), AuthError> {
        if self
            .ceiling
            .as_ref()
            .is_some_and(|c| !c.permits(credentials))
        {
            return Err(store_error(SCOPE_REFUSED));
        }
        Ok(())
    }

    fn remember(&self, credentials: &Value) {
        if let Some(secrets) = &self.secrets {
            add_tokens(secrets, credentials);
        }
    }

    async fn swap(&self, expected: Option<&str>, value: &str) -> Result<bool, AuthError> {
        self.host
            .compare_and_set(&self.name, expected, value)
            .await
            .map_err(secrets_down)
    }

    /// Writes `credentials: null`. Nothing stored writes nothing; a lost swap
    /// is tried again, so a sign-out wins over a save that landed in between.
    async fn wipe(&self) -> Result<(), AuthError> {
        let empty = encode(&self.resource, None);
        for _ in 0..3 {
            let Some(text) = self.read().await? else {
                return Ok(());
            };
            self.check_generation(Some(&text))?;
            if self.swap(Some(&text), &empty).await? {
                return Ok(());
            }
        }
        Err(store_error(
            "the stored session kept changing during the sign-out",
        ))
    }
}

#[async_trait::async_trait]
impl CredentialStore for VaultCredentialStore {
    async fn load(&self) -> Result<Option<StoredCredentials>, AuthError> {
        let text = self.read().await?;
        self.check_generation(text.as_deref())?;
        let Some(text) = text else {
            return Ok(None);
        };
        // A session this version cannot read is no session: sign in again.
        let Some(c) = self.session(&text) else {
            return Ok(None);
        };
        self.check_scope(&c)?;
        Ok(serde_json::from_value(c).ok())
    }

    async fn save(&self, credentials: StoredCredentials) -> Result<(), AuthError> {
        let credentials = serde_json::to_value(&credentials)
            .map_err(|_| store_error("the session could not be encoded"))?;
        self.remember(&credentials);
        self.check_scope(&credentials)?;
        let expected = self.read().await?;
        if !self
            .generation
            .as_ref()
            .is_some_and(|pin| pin.first_save.swap(false, Ordering::SeqCst))
        {
            self.check_generation(expected.as_deref())?;
        }
        let text = if let Some(id) = self.generation() {
            json!({"version":1,"resource":self.resource,"credentials":credentials,"generation":id})
                .to_string()
        } else {
            encode(&self.resource, Some(&credentials))
        };
        if !self.swap(expected.as_deref(), &text).await? {
            return Err(store_error("the stored session changed during the save"));
        }
        Ok(())
    }

    async fn clear(&self) -> Result<(), AuthError> {
        self.wipe().await
    }

    /// Clears the stored session only when it still holds the rejected
    /// refresh token: one replaced since must stay.
    async fn on_refresh_token_rejected(
        &self,
        rejected: &StoredCredentials,
    ) -> Result<(), AuthError> {
        const TOKEN: &str = "/token_response/refresh_token";
        let Some(text) = self.read().await? else {
            return Ok(());
        };
        self.check_generation(Some(&text))?;
        let stored = self.session(&text);
        let stored = stored.as_ref().and_then(|c| c.pointer(TOKEN));
        let rejected = serde_json::to_value(rejected).ok();
        if stored.is_none() || stored != rejected.as_ref().and_then(|c| c.pointer(TOKEN)) {
            return Ok(());
        }
        if self
            .swap(Some(&text), &encode(&self.resource, None))
            .await?
        {
            (self.on_rejected)();
        }
        Ok(())
    }

    async fn acquire_refresh_guard(&self) -> Result<Option<CredentialRefreshGuard>, AuthError> {
        Ok(Some(CredentialRefreshGuard::new(
            self.refresh.clone().lock_owned().await,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RES: &str = "https://mcp.example/mcp";

    #[test]
    fn the_secret_name_is_upper_case_with_underscores() {
        assert_eq!(
            oauth_secret_name("linear-auto"),
            "MCP_CLIENT_LINEAR_AUTO_OAUTH"
        );
        assert_eq!(oauth_secret_name("a1"), "MCP_CLIENT_A1_OAUTH");
    }

    #[test]
    fn the_envelope_round_trips_and_is_bound_to_the_url() {
        let creds = json!({"client_id": "c1", "token_response": null});
        let text = encode(RES, Some(&creds));
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap(),
            json!({"version": 1, "resource": RES, "credentials": creds})
        );
        assert_eq!(decode(&text, RES), Some(creds));
        assert_eq!(decode(&text, "https://other.example/mcp"), None);
        assert_eq!(decode(&encode(RES, None), RES), None);
        assert_eq!(
            decode(&text.replace("\"version\":1", "\"version\":2"), RES),
            None
        );
        assert_eq!(decode("not json", RES), None);
    }

    fn session(token: &str) -> StoredCredentials {
        let token = json!({"access_token": token, "token_type": "bearer"});
        let stored = json!({"client_id": "c", "token_response": token, "granted_scopes": []});
        serde_json::from_value(stored).unwrap()
    }

    async fn token(store: &VaultCredentialStore) -> Option<Value> {
        let credentials = store.load().await.unwrap()?;
        Some(json!(credentials)["token_response"]["access_token"].clone())
    }

    fn memory() -> (Arc<crate::host::MemoryHost>, VaultCredentialStore) {
        let host = Arc::new(crate::host::MemoryHost::default());
        let store = VaultCredentialStore::new(host.clone(), "srv", RES, Arc::new(|| {}));
        (host, store)
    }

    fn changed<T>(result: Result<T, AuthError>) -> bool {
        matches!(result, Err(AuthError::CredentialStoreError(why)) if why == SESSION_CHANGED)
    }

    #[tokio::test]
    async fn sessions_of_one_sign_in_share_a_refresh_and_read_nothing_of_the_next() {
        let (host, store) = memory();
        let login = store.clone().for_login().unwrap();
        login.save(session("one")).await.unwrap();
        let a = store.clone().for_restore().await.unwrap();
        let b = store.clone().for_restore().await.unwrap();
        a.save(session("two")).await.unwrap();
        for s in [&login, &a, &b] {
            assert_eq!(s.generation(), login.generation());
            assert_eq!(token(s).await, Some(json!("two")));
        }

        let next = store.clone().for_login().unwrap();
        next.save(session("three")).await.unwrap();
        assert_ne!(next.generation(), login.generation());
        for s in [&login, &a, &b] {
            assert!(changed(s.load().await));
            assert!(changed(s.save(session("four")).await));
        }
        assert_eq!(token(&next).await, Some(json!("three")));

        store.sign_out().await.unwrap();
        assert_eq!(
            generation(&host.vault.lock().unwrap().clone().unwrap()),
            None
        );
        let none = store.for_restore().await.unwrap();
        assert_eq!((none.generation(), token(&none).await), (None, None));

        // The secret itself deleted: a session of it is over as well.
        *host.vault.lock().unwrap() = None;
        assert!(changed(next.load().await));
        assert_eq!(token(&none).await, None);
    }

    #[tokio::test]
    async fn a_sign_in_without_a_generation_gets_one_that_all_agree_on() {
        let (host, store) = memory();
        let credentials = json!(session("one"));
        let old = encode(RES, Some(&credentials));
        *host.vault.lock().unwrap() = Some(old.clone());
        host.refuse_next.store(true, Ordering::SeqCst);
        let a = store.clone().for_restore().await.unwrap();
        let b = store.for_restore().await.unwrap();
        assert!(a.generation().is_some());
        assert_eq!(a.generation(), b.generation());
        assert_eq!(token(&b).await, Some(json!("one")));
        // What a version without generations reads is as it was.
        let text = host.vault.lock().unwrap().clone().unwrap();
        assert_eq!(decode(&text, RES), Some(credentials));
        let mut row: Value = serde_json::from_str(&text).unwrap();
        row.as_object_mut().unwrap().remove("generation");
        assert_eq!(row, serde_json::from_str::<Value>(&old).unwrap());
    }

    #[tokio::test]
    async fn a_row_that_holds_no_sign_in_for_this_address_is_no_session() {
        let (host, store) = memory();
        let login = store.clone().for_login().unwrap();
        login.save(session("one")).await.unwrap();
        let other = "https://other.example/mcp";
        let elsewhere = VaultCredentialStore::new(host, "srv", other, Arc::new(|| {}));
        assert_eq!(token(&elsewhere.for_restore().await.unwrap()).await, None);
        // rmcp keeps the client and drops the tokens of another issuer.
        let bare = StoredCredentials::new("c".into(), None, vec![], None);
        login.save(bare).await.unwrap();
        let restored = store.for_restore().await.unwrap();
        let kept = restored.load().await.unwrap().unwrap();
        assert!(kept.token_response.is_none());
    }
}
