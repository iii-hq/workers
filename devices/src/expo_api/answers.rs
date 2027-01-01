//! What Expo answers, as far as it is read.

use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
pub(super) struct Answer {
    /// `Some(Null)` when Expo says that there is none.
    #[serde(default, deserialize_with = "there")]
    pub(super) data: Option<Value>,
    #[serde(default)]
    pub(super) errors: Vec<Complaint>,
}

fn there<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
pub(super) struct Complaint {
    #[serde(default)]
    pub(super) message: String,
    #[serde(default)]
    pub(super) extensions: Option<Extensions>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Extensions {
    pub(super) is_transient: Option<bool>,
    pub(super) error_type: Option<String>,
    pub(super) error_code: Option<String>,
}

impl Complaint {
    fn is_the_users(&self) -> bool {
        let extensions = self.extensions.as_ref();
        extensions.is_some_and(|e| e.error_type.as_deref() == Some("USER"))
    }

    /// Something broke at Expo, maybe after it did as it was asked.
    fn is_expos(&self) -> bool {
        self.extensions.as_ref().is_some_and(|e| {
            e.is_transient == Some(true)
                || e.error_type.as_deref().is_some_and(|t| t != "USER")
                || e.error_code.as_deref() == Some("INTERNAL_SERVER_ERROR")
        })
    }
}

impl Answer {
    /// Whether these errors say for sure that nothing was done. Apollo's own
    /// `code` doesn't: Expo has INTERNAL_SERVER_ERROR there for a user's
    /// mistake, too.
    pub(super) fn is_refusal(&self) -> bool {
        let users = self.errors.iter().all(Complaint::is_the_users);
        let nothing = match &self.data {
            None => true,
            Some(data) => data.is_null() && users,
        };
        nothing && !self.errors.iter().any(Complaint::is_expos)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ViewerData {
    pub(super) me_actor: Option<Actor>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Actor {
    #[serde(rename = "__typename")]
    pub(super) typename: String,
    pub(super) username: Option<String>,
    pub(super) first_name: Option<String>,
    pub(super) accounts: Vec<AccountData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AccountData {
    pub(super) name: String,
    pub(super) apps_paginated: Edges<AppNode>,
}

#[derive(Deserialize)]
pub(super) struct Edges<T> {
    pub(super) edges: Vec<Edge<T>>,
}

#[derive(Deserialize)]
pub(super) struct Edge<T> {
    pub(super) node: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AppNode {
    pub(super) id: String,
    pub(super) full_name: String,
}

/// The answer to a change.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Changed<T> {
    pub(super) device_run_session: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Created {
    pub(super) create_device_run_session: Id,
}

#[derive(Deserialize)]
pub(super) struct Id {
    pub(super) id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stopped {
    pub(super) ensure_device_run_session_stopped: Status,
}

#[derive(Deserialize)]
pub(super) struct Status {
    pub(super) status: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionData {
    pub(super) device_run_sessions: ById<SessionNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ById<T> {
    pub(super) by_id: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionNode {
    pub(super) status: String,
    pub(super) remote_config: Option<RemoteConfig>,
}

/// Of another kind of session, both are missing.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RemoteConfig {
    pub(super) web_preview_token: Option<String>,
    pub(super) preview_api_url: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct ActiveData {
    pub(super) app: ById<AppSessions>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AppSessions {
    pub(super) device_run_sessions_paginated: Edges<ActiveNode>,
}

#[derive(Deserialize)]
pub(super) struct ActiveNode {
    pub(super) id: String,
    pub(super) name: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn refusal(answer: Value) -> bool {
        serde_json::from_value::<Answer>(answer)
            .unwrap()
            .is_refusal()
    }

    #[test]
    fn only_a_clear_no_counts_as_nothing_done() {
        let error = |extensions: Value| json!({ "message": "no", "extensions": extensions });
        let users = json!({
            "code": "INTERNAL_SERVER_ERROR", "errorCode": "EXPERIENCE_NOT_FOUND",
            "errorType": "USER", "isTransient": false
        });
        for sure in [
            json!({ "errors": [{ "message": "Feature not enabled" }] }),
            json!({ "errors": [error(users.clone())] }),
            json!({ "errors": [error(users.clone())], "data": null }),
        ] {
            assert!(refusal(sure.clone()), "{sure}");
        }
        for unsure in [
            json!({ "errors": [error(json!({ "errorCode": "INTERNAL_SERVER_ERROR" }))] }),
            json!({ "errors": [error(json!({ "isTransient": true }))] }),
            json!({ "errors": [error(json!({ "errorType": "INTERNAL" }))] }),
            json!({ "errors": [{ "message": "no" }], "data": null }),
            json!({ "errors": [error(users)], "data": { "deviceRunSession": null } }),
        ] {
            assert!(!refusal(unsure.clone()), "{unsure}");
        }
    }
}
