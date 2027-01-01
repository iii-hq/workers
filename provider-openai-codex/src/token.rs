//! `auth::token`: hands the current Codex access token to the workers named in
//! `TOKEN_CONSUMERS`. Kept apart from `login.rs`, whose responses are all
//! token-free. Never returns the refresh or id token.
use crate::accounts::CodexAuth;
use crate::auth::Person;
use crate::config::extract_access_token;
use crate::session::{CredentialSource, SessionError};
use crate::surface;
use iii_sdk::{CallRequest, IIIClient, InvocationCtx, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Worker names allowed to read the access token.
const TOKEN_CONSUMERS: &[&str] = &["judge-openai"];
const WORKERS_LIST: &str = "engine::workers::list";
const LOOKUP_TIMEOUT_MS: u64 = 5_000;
/// The engine's namespace for workers that declare none.
const DEFAULT_NAMESPACE: &str = "default";

#[derive(Deserialize, JsonSchema)]
pub struct TokenRequest {
    /// The access token an upstream call just rejected with HTTP 401. When it
    /// is still the current ChatGPT sign-in token, the session is refreshed
    /// once; vault and Codex CLI credentials are not. When the current sign-in
    /// is another person's, the answer is `provider/account_changed`.
    #[serde(default)]
    pub rejected_token: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct TokenResponse {
    /// The OAuth access token for `Authorization: Bearer`; null when signed out.
    pub access_token: Option<String>,
}

pub async fn token(
    auth: &CodexAuth,
    caller: Option<&str>,
    rejected: Option<&str>,
) -> Result<TokenResponse, SessionError> {
    if !caller.is_some_and(|caller| TOKEN_CONSUMERS.contains(&caller)) {
        return Err(SessionError::new(
            "forbidden",
            "Only judge-openai in this namespace may read the Codex access token.",
        ));
    }
    let auth = auth.on(None).await?;
    let mut resolved = match auth.resolve(None).await {
        // Signed out, or as good as that to who asks for a token.
        Err(error) if matches!(error.code.as_str(), "not_signed_in" | SessionError::KEYRING) => {
            None
        }
        resolved => resolved?,
    };
    if let (Some(rejected), Some(current)) = (rejected, resolved.as_ref()) {
        let token = extract_access_token(&current.value).unwrap_or_default();
        // What the rejected one was for would go on as somebody else.
        let same = || Person::of_token(rejected).goes_on_as(&Person::of_token(&token));
        if token != rejected && !same() {
            return Err(SessionError::another_person());
        }
        // Vault and CLI credentials cannot be refreshed here; resolve(Some)
        // would mark them rejected for the provider's own streams too.
        if current.source == CredentialSource::Managed && token == rejected {
            resolved = auth.resolve(Some(rejected)).await?;
        }
    }
    Ok(TokenResponse {
        access_token: resolved.and_then(|r| extract_access_token(&r.value)),
    })
}

/// The rule of `secrets/src/access.rs` (`parse_workers` + `authorized_name`),
/// uncached: the worker name behind `id` when it lives in `own_namespace`; an
/// engine that reports no namespace is trusted as-is.
fn caller_in(list: &Value, id: &str, own_namespace: &str) -> Option<String> {
    let worker = list
        .get("workers")?
        .as_array()?
        .iter()
        .find(|w| w.get("id").and_then(Value::as_str) == Some(id))?;
    match worker.get("namespace").and_then(Value::as_str) {
        Some(namespace) if namespace != own_namespace => None,
        _ => Some(worker.get("name")?.as_str()?.trim().to_owned()),
    }
}

/// The connection that made the call. The engine names it outside the payload;
/// a `_caller_worker_id` in the payload may be the sender's own.
///
/// An activation names nobody: an observer chose this function as its target,
/// and a call through one carries the host's connection, not the observer's.
fn caller_id(invocation: Option<&InvocationCtx>) -> Option<String> {
    invocation
        .filter(|invocation| invocation.activation.is_none())
        .and_then(|invocation| invocation.caller.as_ref()?.worker_id.clone())
}

async fn caller_name(iii: &IIIClient, id: Option<&str>) -> Result<Option<String>, SessionError> {
    let Some(id) = id.map(str::trim).filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let list = iii
        .call(CallRequest {
            function_id: WORKERS_LIST.to_owned(),
            payload: json!({}),
            action: None,
            timeout_ms: Some(LOOKUP_TIMEOUT_MS),
        })
        .await
        .map_err(|_| {
            SessionError::new(
                "caller_lookup_failed",
                "Could not identify the calling worker. Retry the operation.",
            )
        })?;
    let own_namespace = iii
        .namespace()
        .filter(|namespace| !namespace.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_NAMESPACE.to_owned());
    Ok(caller_in(&list, id, &own_namespace))
}

pub fn register(iii: &IIIClient, auth: CodexAuth) {
    let client = iii.clone();
    iii.register_function(
        surface::AUTH_TOKEN_ID,
        RegisterFunction::new_async(move |req: TokenRequest| {
            let (iii, auth) = (client.clone(), auth.clone());
            async move {
                let caller = caller_id(iii_sdk::current_invocation().as_ref());
                let caller = caller_name(&iii, caller.as_deref())
                    .await
                    .map_err(SessionError::into_bus)?;
                token(&auth, caller.as_deref(), req.rejected_token.as_deref())
                    .await
                    .map_err(SessionError::into_bus)
            }
        })
        .description(surface::AUTH_TOKEN_DESC)
        // An observer gets a copy of the output: the token.
        .observable(false)
        .metadata(json!({"internal": true})),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::tests::jwt_with;
    use crate::credential_store::SessionRecord;
    use crate::session::tests::{credential, setup};
    use iii_sdk::errors::Error;
    use iii_sdk::{Activation, Caller};
    use std::sync::atomic::Ordering;

    const JUDGE: Option<&str> = Some("judge-openai");

    fn bus_code(e: SessionError) -> String {
        match e.into_bus() {
            Error::Remote { code, .. } => code,
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn judge_gets_only_the_access_token() {
        let (manager, store, _, _) = setup();
        *store.value.lock().await = Some(SessionRecord::connected(credential("account", 3600)));
        let response = token(&manager.clone().into(), JUDGE, None).await.unwrap();
        assert_eq!(
            serde_json::to_value(&response).unwrap(),
            json!({"access_token": "secret-account"})
        );
    }

    #[tokio::test]
    async fn other_callers_are_forbidden_before_any_resolve() {
        let (manager, _, oauth, legacy) = setup();
        for caller in [None, Some(""), Some("llm-router"), Some("judge-openai-x")] {
            let err = token(&manager.clone().into(), caller, None)
                .await
                .err()
                .unwrap();
            assert_eq!(bus_code(err), "provider/forbidden");
        }
        assert_eq!(legacy.reads.load(Ordering::SeqCst), 0);
        assert_eq!(oauth.refreshes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn caller_must_be_a_listed_worker_in_this_namespace() {
        let list = json!({"workers": [
            {"id": "a", "name": "judge-openai", "namespace": "default"},
            {"id": "b", "name": "judge-openai", "namespace": "other-project"},
            {"id": "c", "name": " judge-openai "},
        ]});
        assert_eq!(caller_in(&list, "a", "default").as_deref(), JUDGE);
        assert_eq!(caller_in(&list, "b", "default"), None);
        assert_eq!(caller_in(&list, "c", "default").as_deref(), JUDGE);
        assert_eq!(caller_in(&list, "missing", "default"), None);
        assert_eq!(caller_in(&json!({}), "a", "default"), None);
    }

    #[tokio::test]
    async fn rejected_managed_token_forces_exactly_one_refresh() {
        let (manager, store, oauth, _) = setup();
        let of_account = |exp: i64| jwt_with(json!({ "account_id": "account", "exp": exp }));
        let mut current = credential("account", 3600);
        current.access_token = of_account(2);
        *store.value.lock().await = Some(SessionRecord::connected(current));
        let stale = token(&manager.clone().into(), JUDGE, Some(&of_account(1)))
            .await
            .unwrap();
        assert_eq!(stale.access_token, Some(of_account(2)));
        // One that says nothing may be anybody's.
        let nobody = token(&manager.clone().into(), JUDGE, Some("an-older-token")).await;
        assert_eq!(bus_code(nobody.err().unwrap()), "provider/account_changed");
        assert_eq!(oauth.refreshes.load(Ordering::SeqCst), 0);
        *store.value.lock().await = Some(SessionRecord::connected(credential("account", 3600)));
        let renewed = token(&manager.clone().into(), JUDGE, Some("secret-account"))
            .await
            .unwrap();
        assert_eq!(renewed.access_token.as_deref(), Some("rotated-access"));
        assert_eq!(oauth.refreshes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn rejected_legacy_token_is_ignored() {
        let (manager, _, oauth, _) = setup();
        let response = token(&manager.clone().into(), JUDGE, Some("secret-legacy"))
            .await
            .unwrap();
        assert_eq!(response.access_token.as_deref(), Some("secret-legacy"));
        assert_eq!(oauth.refreshes.load(Ordering::SeqCst), 0);
        // The provider's own streams still see the credential as valid.
        assert!(manager.resolve(None).await.unwrap().is_some());
    }

    #[tokio::test]
    async fn signed_out_is_null() {
        let (manager, store, _, _) = setup();
        *store.value.lock().await = Some(SessionRecord::logged_out());
        let response = token(&manager.clone().into(), JUDGE, None).await.unwrap();
        assert_eq!(
            serde_json::to_value(&response).unwrap(),
            json!({"access_token": null})
        );
    }

    #[tokio::test]
    async fn expired_session_is_auth_expired() {
        let (manager, store, _, _) = setup();
        let mut record = SessionRecord::connected(credential("account", 3600));
        record.needs_login = true;
        *store.value.lock().await = Some(record);
        let err = token(&manager.clone().into(), JUDGE, None)
            .await
            .err()
            .unwrap();
        assert_eq!(bus_code(err), "provider/auth_expired");
    }

    #[test]
    fn the_caller_is_the_connection_the_engine_names() {
        let invocation = |worker_id: Option<&str>, activation| InvocationCtx {
            function_id: surface::AUTH_TOKEN_ID.into(),
            invocation_id: "i-1".into(),
            caller: Some(Caller {
                worker_id: worker_id.map(str::to_owned),
                ..Caller::default()
            }),
            activation,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        };
        let named = invocation(Some("w-1"), None);
        assert_eq!(caller_id(Some(&named)).as_deref(), Some("w-1"));
        assert_eq!(caller_id(Some(&invocation(None, None))), None);
        assert_eq!(caller_id(None), None);
        let activation = Activation {
            observer_id: "o-1".into(),
            activation_id: None,
        };
        let through_an_observer = invocation(Some("host"), Some(activation));
        assert_eq!(caller_id(Some(&through_an_observer)), None);
    }

    /// The registered function against an engine: what it says of itself, and
    /// who gets the token.
    #[tokio::test]
    async fn the_function_answers_the_connection_that_called_only() {
        use futures::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let (manager, store, _, _) = setup();
        *store.value.lock().await = Some(SessionRecord::connected(credential("account", 3600)));
        let iii = iii_sdk::register_worker(&url, iii_sdk::InitOptions::default());
        register(&iii, manager.into());

        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        let hello = json!({ "type": "workerregistered", "worker_id": "codex",
            "features": ["observe.v1", "observe.v2"] });
        // Each call, and whether the token is its answer.
        let calls = [
            (json!({}), "judge", true),
            (json!({}), "other", false),
            (json!({ "_caller_worker_id": "judge" }), "other", false),
            (json!([null, "judge"]), "other", false),
        ];
        let mut sent = vec![hello];
        for (n, (data, caller, _)) in calls.iter().enumerate() {
            sent.push(json!({ "type": "invokefunction",
                "invocation_id": format!("00000000-0000-4000-8000-00000000000{n}"),
                "function_id": surface::AUTH_TOKEN_ID, "data": data,
                "caller": { "worker_id": caller } }));
        }
        let mut observable = None;
        let mut answers = vec![None; calls.len()];
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            socket
                .send(Message::text(sent.remove(0).to_string()))
                .await
                .unwrap();
            while answers.iter().any(Option::is_none) {
                let Message::Text(text) = socket.next().await.unwrap().unwrap() else {
                    continue;
                };
                let frame: Value = serde_json::from_str(&text).unwrap();
                match (
                    frame["type"].as_str().unwrap(),
                    frame["function_id"].as_str(),
                ) {
                    ("registerfunction", _) if frame["id"] == surface::AUTH_TOKEN_ID => {
                        observable = Some(frame["observable"].clone());
                        for call in sent.drain(..) {
                            socket.send(Message::text(call.to_string())).await.unwrap();
                        }
                    }
                    ("invokefunction", Some(WORKERS_LIST)) => {
                        let answer = json!({ "type": "invocationresult",
                            "invocation_id": frame["invocation_id"],
                            "function_id": WORKERS_LIST,
                            "result": { "workers": [
                                { "id": "judge", "name": "judge-openai" },
                                { "id": "other", "name": "other" },
                            ] } });
                        socket
                            .send(Message::text(answer.to_string()))
                            .await
                            .unwrap();
                    }
                    ("invocationresult", Some(surface::AUTH_TOKEN_ID)) => {
                        let id = frame["invocation_id"].as_str().unwrap();
                        let n: usize = id[id.len() - 1..].parse().unwrap();
                        answers[n] = Some(frame["result"]["access_token"] == "secret-account");
                    }
                    _ => {}
                }
            }
        })
        .await
        .expect("a call got no answer");
        // An observer would get a copy of the token.
        assert_eq!(observable, Some(Value::Bool(false)));
        for ((data, caller, gets), answer) in calls.iter().zip(answers) {
            assert_eq!(answer, Some(*gets), "{caller} with {data}");
        }
        iii.shutdown_async().await;
    }
}
