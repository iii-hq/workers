//! JWT metadata and read-only compatibility with existing vault/CLI sessions.
//! New login and token rotation are owned by `session::AuthManager`.
use crate::session::{CredentialSource, ResolvedCredential, SessionError};
use crate::{PROVIDER_ID, router_client};
use base64::Engine as _;
use iii_sdk::IIIClient;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The ChatGPT account-id claim namespace in Codex OAuth JWTs.
const AUTH_CLAIM: &str = "https://api.openai.com/auth";

/// Refresh proactively when the token expires within this margin.
const EXPIRY_MARGIN_SECS: i64 = 60;

/// Function id the vault stores in the credential record and calls on
/// refresh-when-expiring.
pub const REFRESH_FN_ID: &str = "oauth::openai-codex::refresh";

pub(crate) fn claims(token: &str) -> Option<Value> {
    let seg = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(seg.as_bytes())
        .or_else(|_| {
            let pad = (4 - seg.len() % 4) % 4;
            let padded = format!("{seg}{}", "=".repeat(pad));
            base64::engine::general_purpose::URL_SAFE.decode(padded.as_bytes())
        })
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// ChatGPT account id from a Codex OAuth access/id token (unsigned decode).
pub fn account_id_from_access_token(token: &str) -> Option<String> {
    let v = claims(token)?;
    if let Some(a) = v
        .get(AUTH_CLAIM)
        .and_then(|c| c.get("chatgpt_account_id"))
        .and_then(Value::as_str)
    {
        return Some(a.to_string());
    }
    v.get("chatgpt_account_id")
        .or_else(|| v.get("account_id"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The profile claim namespace in Codex OAuth access tokens (`email`).
const PROFILE_CLAIM: &str = "https://api.openai.com/profile";

/// Who a ChatGPT sign-in belongs to, for the status a person reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccountProfile {
    pub email: Option<String>,
    /// `plus`, `pro`, `team`, … (`chatgpt_plan_type`).
    pub plan: Option<String>,
}

/// A non-empty string claim.
fn text_claim(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// The email and plan from a ChatGPT sign-in's id/access tokens (unsigned
/// decode, which proves nothing): the first token that carries each one wins.
pub fn account_profile(tokens: &[&str]) -> AccountProfile {
    let mut profile = AccountProfile::default();
    for claims in tokens.iter().filter_map(|t| claims(t)) {
        if profile.email.is_none() {
            // An empty or null top-level email still leaves the profile
            // namespace's to read.
            profile.email = text_claim(claims.get("email"))
                .or_else(|| text_claim(claims.get(PROFILE_CLAIM).and_then(|p| p.get("email"))));
        }
        if profile.plan.is_none() {
            profile.plan = claims
                .get(AUTH_CLAIM)
                .and_then(|c| c.get("chatgpt_plan_type"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }
    profile
}

/// The profile of a resolved credential value (`credential` wrapper or bare).
pub fn account_profile_of(value: &Value) -> AccountProfile {
    let inner = value.get("credential").unwrap_or(value);
    let tokens: Vec<&str> = ["id_token", "access_token"]
        .iter()
        .filter_map(|key| inner.get(*key).and_then(Value::as_str))
        .collect();
    account_profile(&tokens)
}

/// Access-token expiry (`exp`, seconds since epoch) from the JWT payload.
pub fn expires_at_from_access_token(token: &str) -> Option<i64> {
    claims(token)?.get("exp").and_then(Value::as_i64)
}

/// Whose a ChatGPT sign-in is, as far as its tokens tell.
#[derive(Clone, Default)]
pub(crate) struct Person {
    /// The ChatGPT account, which a whole workspace shares.
    pub account: Option<String>,
    pub email: Option<String>,
    pub plan: Option<String>,
    /// When OpenAI asked them who they are; it stays when a token is renewed.
    login: Option<i64>,
}

impl Person {
    pub fn of(credential: &Value) -> Self {
        let AccountProfile { email, plan } = account_profile_of(credential);
        let inner = credential.get("credential").unwrap_or(credential);
        Self {
            account: crate::session::account_id(credential),
            email,
            plan,
            login: inner["id_token"].as_str().and_then(claims_of_login),
        }
    }

    /// For sure: what isn't known is not the same.
    pub fn is(&self, other: &Self) -> bool {
        let same = |one: &Option<String>, other: &Option<String>| {
            let (Some(one), Some(other)) = (one, other) else {
                return false;
            };
            one.eq_ignore_ascii_case(other)
        };
        same(&self.account, &other.account) && same(&self.email, &other.email)
    }

    /// Whose an access token is.
    pub fn of_token(access_token: &str) -> Self {
        Self::of(&json!({ "access_token": access_token }))
    }

    /// Whether what began as `self` may go on as `now`: the same person, not
    /// just somebody of the same workspace. Where neither has a name, the
    /// ChatGPT account is all there is to go by, and nothing without one.
    pub fn goes_on_as(&self, now: &Self) -> bool {
        match (&self.email, &now.email) {
            (None, None) => self.account.is_some() && self.account == now.account,
            _ => self.is(now),
        }
    }

    /// Tells this sign-in from another's and from a later one of the same
    /// person, and says nothing about them.
    pub fn mark(&self) -> String {
        let said = json!([self.account, self.email, self.login]).to_string();
        let hash = Sha256::digest(said.as_bytes());
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hash)
    }
}

fn claims_of_login(id_token: &str) -> Option<i64> {
    claims(id_token)?["auth_time"].as_i64()
}

/// Token expiry (seconds) from the credential's `expires_at`, else its JWT.
pub(crate) fn credential_expires_at(cred: &Value) -> Option<i64> {
    let cred = cred.get("credential").unwrap_or(cred);
    cred.get("expires_at").and_then(Value::as_i64).or_else(|| {
        cred.get("access_token")
            .and_then(Value::as_str)
            .and_then(expires_at_from_access_token)
    })
}

fn near_expiry(cred: &Value) -> bool {
    match credential_expires_at(cred) {
        Some(exp) => exp <= crate::now_ms() / 1000 + EXPIRY_MARGIN_SECS,
        None => false, // unknown expiry: let the vault decide, don't force
    }
}

/// The Codex CLI's own folder: `${CODEX_HOME:-$HOME/.codex}`.
pub fn codex_home() -> Option<PathBuf> {
    let folder = |name| std::env::var_os(name).filter(|path| !path.is_empty());
    own_home(
        folder("CODEX_HOME").map(PathBuf::from),
        folder("HOME").map(PathBuf::from),
        crate::accounts::root().as_deref(),
    )
}

/// An engine started from a Codex that runs on an added account has that
/// account's folder for its `CODEX_HOME`: that isn't the CLI's own, by
/// whatever path it is reached.
fn own_home(
    set: Option<PathBuf>,
    user: Option<PathBuf>,
    accounts: Option<&Path>,
) -> Option<PathBuf> {
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let added = |set: &Path| {
        accounts.is_some_and(|accounts| {
            set.starts_with(accounts) || real(set).starts_with(real(accounts))
        })
    };
    set.map(absolute)
        .filter(|set| !added(set))
        .or_else(|| Some(user?.join(".codex")))
}

/// `path` from this worker's folder, when relative: the other workers and
/// the links an added account gets need it whole.
pub fn absolute(path: PathBuf) -> PathBuf {
    std::path::absolute(&path).unwrap_or(path)
}

/// Read the credential from a CLI login without copying its refresh token.
fn credential_from_auth_json(root: &Value) -> Option<Value> {
    if root.get("auth_mode").and_then(Value::as_str) != Some("chatgpt") {
        return None;
    }
    credential_from_tokens(root.get("tokens")?)
}

pub(crate) fn credential_from_tokens(tokens: &Value) -> Option<Value> {
    let access_token = tokens.get("access_token").and_then(Value::as_str)?;
    let account_id = tokens
        .get("account_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| account_id_from_access_token(access_token))?;
    let mut cred = json!({
        "type": "oauth",
        "provider": PROVIDER_ID,
        "access_token": access_token,
        "provider_extra": { "account_id": account_id },
    });
    if let Some(id_token) = tokens.get("id_token").and_then(Value::as_str) {
        cred["id_token"] = json!(id_token);
    }
    if let Some(exp) = expires_at_from_access_token(access_token) {
        cred["expires_at"] = json!(exp);
    }
    Some(cred)
}

/// Read a credential straight from `~/.codex/auth.json` (DEV FALLBACK for when
/// no auth-credentials vault is running). Read-only — the `codex` CLI owns the
/// file's refresh; this provider never writes it. Returns None if the file is
/// absent/unreadable (e.g. a sandboxed home), not JSON, or not a ChatGPT login.
pub fn read_codex_home_credential() -> Option<Value> {
    let path = codex_home()?.join("auth.json");
    let contents = std::fs::read_to_string(&path).ok()?;
    let root: Value = serde_json::from_str(&contents).ok()?;
    credential_from_auth_json(&root)
}

/// Legacy credentials are never copied into provider-managed storage. Only the
/// external vault may rotate its own tokens; the CLI always owns its auth file.
pub async fn fetch_legacy_credential(
    iii: &IIIClient,
) -> Result<Option<ResolvedCredential>, SessionError> {
    if let Some(mut cred) = router_client::get_token_if_available(iii, PROVIDER_ID)
        .await
        .map_err(|_| SessionError::storage())?
    {
        if near_expiry(&cred) {
            match router_client::refresh_if_available(iii, PROVIDER_ID).await {
                Ok(true) => {
                    cred = router_client::get_token(iii, PROVIDER_ID)
                        .await
                        .map_err(|_| SessionError::storage())?
                        .ok_or_else(SessionError::storage)?;
                }
                Ok(false) => {}
                Err(_) => return Err(SessionError::storage()),
            }
        }
        return Ok(Some(ResolvedCredential {
            value: cred,
            source: CredentialSource::Vault,
        }));
    }
    Ok(
        read_codex_home_credential().map(|value| ResolvedCredential {
            value,
            source: CredentialSource::Local,
        }),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*; // brings `base64::Engine as _` into scope for `.encode()`

    pub(crate) fn jwt_with(payload: Value) -> String {
        let b = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload.to_string());
        format!("h.{b}.s")
    }

    #[test]
    fn account_profile_falls_back_past_an_empty_email() {
        let token = jwt_with(json!({
            "email": "",
            "https://api.openai.com/profile": { "email": "ns@b.dev" }
        }));
        assert_eq!(
            account_profile(&[&token]).email.as_deref(),
            Some("ns@b.dev")
        );
        let token = jwt_with(json!({
            "email": null,
            "https://api.openai.com/profile": { "email": "ns@b.dev" }
        }));
        assert_eq!(
            account_profile(&[&token]).email.as_deref(),
            Some("ns@b.dev")
        );
    }

    #[test]
    fn account_profile_reads_email_and_plan() {
        let id = jwt_with(json!({ "email": "a@b.dev" }));
        let access = jwt_with(json!({
            "https://api.openai.com/profile": { "email": "other@b.dev" },
            "https://api.openai.com/auth": { "chatgpt_plan_type": "pro" }
        }));
        let profile = account_profile(&[&id, &access]);
        assert_eq!(profile.email.as_deref(), Some("a@b.dev"));
        assert_eq!(profile.plan.as_deref(), Some("pro"));
        let only_access = account_profile_of(&json!({ "access_token": access }));
        assert_eq!(only_access.email.as_deref(), Some("other@b.dev"));
        assert_eq!(account_profile(&["not-a-jwt"]), AccountProfile::default());
    }

    #[test]
    fn account_id_from_nested_and_flat_claims() {
        let nested =
            jwt_with(json!({ "https://api.openai.com/auth": { "chatgpt_account_id": "acc-1" } }));
        assert_eq!(
            account_id_from_access_token(&nested).as_deref(),
            Some("acc-1")
        );
        let flat = jwt_with(json!({ "chatgpt_account_id": "acc-2" }));
        assert_eq!(
            account_id_from_access_token(&flat).as_deref(),
            Some("acc-2")
        );
        assert_eq!(account_id_from_access_token("not-a-jwt"), None);
    }

    #[test]
    fn exp_is_read_in_seconds() {
        let t = jwt_with(json!({ "exp": 1_900_000_000i64 }));
        assert_eq!(expires_at_from_access_token(&t), Some(1_900_000_000));
    }

    #[test]
    fn near_expiry_uses_margin() {
        let past = serde_json::json!({ "access_token": "a", "expires_at": 1 });
        assert!(near_expiry(&past));
        let far =
            serde_json::json!({ "access_token": "a", "expires_at": crate::now_ms() / 1000 + 3600 });
        assert!(!near_expiry(&far));
        let unknown = serde_json::json!({ "access_token": "no-exp" });
        assert!(!near_expiry(&unknown));
    }

    #[test]
    fn an_added_accounts_folder_is_not_the_clis_own() {
        let path = |path: &str| Some(PathBuf::from(path));
        let own = |set| {
            own_home(
                set,
                path("/home/ana"),
                Some(Path::new("/data/codex-accounts")),
            )
        };
        assert_eq!(own(None), path("/home/ana/.codex"));
        assert_eq!(own(path("/srv/codex")), path("/srv/codex"));
        assert_eq!(
            own(path("/data/codex-accounts/studio")),
            path("/home/ana/.codex")
        );
        assert_eq!(own_home(None, None, None), None);
        // Relative: from this worker's folder (CodeRabbit on #2495).
        let here = std::env::current_dir().unwrap();
        assert_eq!(own(path("codex-home")), Some(here.join("codex-home")));
    }

    #[cfg(unix)]
    #[test]
    fn nor_through_a_link() {
        let root = tempfile::tempdir().unwrap();
        let path = |name: &str| root.path().join(name);
        std::fs::create_dir_all(path("accounts/studio")).unwrap();
        std::fs::create_dir(path("own")).unwrap();
        for (from, to) in [("studio", "accounts/studio"), ("all", "accounts")] {
            std::os::unix::fs::symlink(path(to), path(from)).unwrap();
        }
        let own = |set: &str, accounts: &str| {
            let home = own_home(Some(path(set)), Some(path("ana")), Some(&path(accounts)));
            home.unwrap()
        };
        for (set, accounts) in [
            ("studio", "accounts"),
            ("all/studio", "accounts"),
            ("accounts/studio", "all"),
        ] {
            assert_eq!(own(set, accounts), path("ana/.codex"), "{set} {accounts}");
        }
        assert_eq!(own("own", "all"), path("own"));
    }

    #[test]
    fn a_person_is_told_by_account_and_email() {
        let person = |account: Option<&str>, email: Option<&str>| {
            let auth = json!({ "chatgpt_account_id": account });
            let access = jwt_with(json!({
                AUTH_CLAIM: auth,
                "https://api.openai.com/profile": { "email": email },
            }));
            Person::of_token(&access)
        };
        let ana = person(Some("team"), Some("ana@studio.example"));
        assert_eq!(ana.email.as_deref(), Some("ana@studio.example"));
        assert!(ana.is(&person(Some("team"), Some("Ana@studio.example"))));
        // One workspace, two people.
        let bia = person(Some("team"), Some("bia@studio.example"));
        assert!(!ana.is(&bia) && ana.mark() != bia.mark());
        assert!(!ana.is(&person(Some("own"), Some("ana@studio.example"))));
        // What isn't known is nobody's proof.
        let nobody = person(Some("team"), None);
        assert!(!nobody.is(&nobody.clone()));
        // What began as one goes on as them, and as nobody else.
        assert!(ana.goes_on_as(&ana) && !ana.goes_on_as(&bia));
        assert!(!ana.goes_on_as(&nobody) && !nobody.goes_on_as(&ana));
        assert!(nobody.goes_on_as(&nobody) && !nobody.goes_on_as(&person(Some("own"), None)));
        assert!(!person(None, None).goes_on_as(&person(None, None)));
        assert!(!ana.mark().contains("ana"));
        // The same person, signed in again.
        let login = |at: i64| {
            let id = jwt_with(json!({ "email": "ana@studio.example", "auth_time": at }));
            Person::of(&json!({ "account_id": "team", "id_token": id })).mark()
        };
        assert!(login(1) == login(1) && login(1) != login(2));
    }

    #[test]
    fn credential_requires_chatgpt_mode() {
        let apikey = json!({ "auth_mode": "apikey", "OPENAI_API_KEY": "sk" });
        assert!(credential_from_auth_json(&apikey).is_none());
        let chatgpt = json!({
            "auth_mode": "chatgpt",
            "tokens": { "access_token": "a.b.c", "account_id": "acc", "refresh_token": "rt" }
        });
        let cred = credential_from_auth_json(&chatgpt).unwrap();
        assert_eq!(cred["type"], "oauth");
        assert_eq!(cred["provider_extra"]["account_id"], "acc");
        assert!(cred.get("refresh_token").is_none());
        assert!(cred.get("id_token").is_none());
    }
}
