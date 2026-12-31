//! A connection whose password a person typed in a private form
//! (`secrets::form::ask`): `database::checkPrivateConnection` tries what was
//! typed before it is kept, `database::addPrivateConnection` makes the
//! connection once it is.
//!
//! The server, the user and the database come from the form too, never from
//! the agent: it may suggest them, and the person reads and corrects them.
//! So an agent cannot send a password somewhere the person did not see. The
//! configuration gets them with the password's `secret://NAME`, as if they
//! were typed in the Database's own settings.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::connections::{self, SaveConnectionReq};
use super::test_connection::{self, TestConnectionReq};
use super::{AppState, query::err_to_str};
use crate::connector::Stage;
use crate::error::DbError;
use crate::secrets::{RESOLVE_ID, RESOLVE_TIMEOUT_MS, SecretError, Store, parse_ref};

pub const CHECK_ID: &str = "database::checkPrivateConnection";
pub const ADD_ID: &str = "database::addPrivateConnection";

/// What the form asks for, by field id.
const FIELDS: &str = "a database's form has the fields `server` (`host` or `host:port`, after \
     `mysql://` when it is not PostgreSQL), `database`, `user` and `password`";
const CHECK_MS: u64 = 15_000;

/// The form as an agent, or Settings, asks for it.
fn fields() -> Value {
    json!([
        // The password goes to whatever is typed here, so the form says it.
        { "id": "server", "label": "Server", "kind": "text", "destination": true,
          "hint": "db.example.com:5432, or mysql://db.example.com" },
        { "id": "database", "label": "Database", "kind": "text" },
        { "id": "user", "label": "User", "kind": "text" },
        { "id": "password", "label": "Password", "kind": "secret" },
    ])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CheckReq {
    /// The form's fields, by id.
    pub values: Map<String, Value>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct CheckResp {
    pub ok: bool,
    /// Why not, in words for the person. Never quotes what they typed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The field it is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

impl CheckResp {
    fn refused(message: &str, field: Option<&str>) -> Self {
        Self {
            ok: false,
            message: Some(message.into()),
            field: field.map(Into::into),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AddReq {
    /// The `secret://NAME` of the filled form.
    #[serde(rename = "ref")]
    pub reference: String,
    /// The connection's name, as `db` in `database::query`.
    pub name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AddResp {
    /// Use it as `db`.
    pub name: String,
    /// Whether the saved connection answers.
    pub ready: bool,
    /// The step it fails at when it is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_stage: Option<Stage>,
}

/// The connection a form describes, without its password.
fn entry(fields: &Map<String, Value>) -> Result<Value, CheckResp> {
    let text = |id: &str| {
        let value = fields.get(id).and_then(Value::as_str).unwrap_or_default();
        value.trim().to_owned()
    };
    let (server, database, user) = (text("server"), text("database"), text("user"));
    if !fields.contains_key("password") || [&server, &database, &user].iter().any(|v| v.is_empty())
    {
        return Err(CheckResp::refused(
            "A database needs its server, name, user and password.",
            None,
        ));
    }
    let (driver, server) = match server.split_once("://") {
        None => ("postgres", server.as_str()),
        Some((driver, server)) => match driver.to_ascii_lowercase().as_str() {
            "postgres" | "postgresql" => ("postgres", server),
            "mysql" | "mariadb" => ("mysql", server),
            _ => {
                return Err(CheckResp::refused(
                    "A server starts with postgres:// or mysql://.",
                    Some("server"),
                ));
            }
        },
    };
    let no_server = || CheckResp::refused("Write a server, or a server:port.", Some("server"));
    // The url crate reads `host`, `host:port` and `[::1]:port` alike.
    let url = url::Url::parse(&format!("{driver}://{server}")).map_err(|_| no_server())?;
    let host = url.host_str().filter(|host| !host.is_empty());
    let host = host.ok_or_else(no_server)?.trim_matches(['[', ']']);
    if !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(no_server());
    }
    let mut entry = json!({ "driver": driver, "host": host, "user": user, "database": database });
    if let Some(port) = url.port() {
        entry["port"] = json!(port);
    }
    // Any other server must speak TLS, as every connection's default is.
    let here = host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());
    if here {
        entry["tls"] = json!({ "mode": "prefer" });
    }
    Ok(entry)
}

/// Words for a person, and the field they are about. The driver's own words
/// name the server and the user, so they stay here.
fn refusal(stage: Option<Stage>) -> CheckResp {
    let (message, field) = match stage {
        Some(Stage::Auth) => (
            "The server refused this user or password.",
            Some("password"),
        ),
        Some(Stage::Database) => ("The server has no database of this name.", Some("database")),
        Some(Stage::Tcp) => ("No database answers at this server.", Some("server")),
        Some(Stage::Tls) => (
            "The connection to this server is not secure.",
            Some("server"),
        ),
        _ => ("These do not make a connection.", None),
    };
    CheckResp::refused(message, field)
}

pub async fn check(state: &AppState, req: CheckReq) -> CheckResp {
    let connection = match entry(&req.values) {
        Ok(connection) => connection,
        Err(refused) => return refused,
    };
    let probe = TestConnectionReq {
        connection: Some(connection),
        credentials: Some(json!({ "password": req.values.get("password") })),
        timeout_ms: Some(CHECK_MS),
        ..TestConnectionReq::default()
    };
    match test_connection::handle(state, probe).await {
        Ok(probe) if probe.ok => CheckResp {
            ok: true,
            message: None,
            field: None,
        },
        Ok(probe) => refusal(probe.stage),
        Err(_) => refusal(None),
    }
}

fn config_error(message: impl Into<String>) -> String {
    err_to_str(DbError::ConfigError {
        message: message.into(),
    })
}

/// What `secrets` has under `reference`, all the fields of its form.
async fn typed(iii: &IIIClient, reference: &str) -> Result<Map<String, Value>, String> {
    let mut resolved = iii
        .call(CallRequest {
            function_id: RESOLVE_ID.into(),
            payload: json!({ "ref": reference }),
            action: None,
            timeout_ms: Some(RESOLVE_TIMEOUT_MS),
        })
        .await
        .map_err(|e| config_error(SecretError::from_bus(&e).describe(reference)))?;
    match resolved["fields"].take() {
        Value::Object(fields) => Ok(fields),
        _ => Err(config_error(format!(
            "{reference} is not a private form's: ask for the connection with \
             `secrets::form::ask` ({FIELDS})"
        ))),
    }
}

pub async fn add(state: &AppState, req: AddReq) -> Result<AddResp, String> {
    let reference = match parse_ref(&req.reference) {
        Some(Ok(reference)) if reference.store == Store::Vault => reference.key(),
        _ => {
            return Err(config_error(
                "`ref` is the `secret://NAME` of a filled form",
            ));
        }
    };
    let iii = state
        .client()
        .ok_or_else(|| config_error("no engine connection"))?;
    let mut connection = entry(&typed(iii, &reference).await?)
        .map_err(|_| config_error(format!("{reference} does not hold a connection: {FIELDS}")))?;
    connection["password"] = json!(reference);
    // Asked again for the same form, it is the same connection.
    let stored = connections::stored_entry(state, &req.name).await?;
    let same = stored.is_some_and(|stored| stored["password"] == reference.as_str());
    let saved = connections::save(
        state,
        SaveConnectionReq {
            previous_name: same.then(|| req.name.clone()),
            name: req.name,
            connection,
            credentials: None,
        },
    )
    .await?;
    Ok(AddResp {
        name: saved.name,
        ready: saved.error.is_none(),
        error_stage: saved.error_stage,
    })
}

pub fn register(iii: &Arc<IIIClient>, state: &AppState) {
    let st = state.clone();
    iii.register_function(
        CHECK_ID,
        RegisterFunction::new_async(move |req: CheckReq| {
            let st = st.clone();
            async move { Ok::<_, Error>(check(&st, req).await) }
        })
        .description(
            "Try the connection a person typed in a private form, before it is kept. Called by \
             the secrets worker.",
        )
        // A connection stays in the settings, so its password has to.
        .metadata(iii_private_values::wants(
            iii_private_values::checks(&["until-removed"]),
            fields(),
        ))
        .observable(false),
    );
    let st = state.clone();
    iii.register_function(
        ADD_ID,
        RegisterFunction::new_async(move |req: AddReq| {
            let st = st.clone();
            async move { add(&st, req).await.map_err(Error::from) }
        })
        .description(
            "Add a database a person described in a private form, whose password stays in the \
             vault. First ask with secrets::form::ask, for `database`: it has its own fields, \
             `server` (host or host:port, after mysql:// for MySQL), `database`, `user` and \
             `password`, and you can suggest the first three in `fields`, as { id, suggested }. \
             The form tries the connection. Then pass its `ref` and a `name`, which is the `db` of \
             database::query.",
        )
        .metadata(iii_private_values::reads())
        .observable(false),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(change: Value) -> Map<String, Value> {
        let mut fields = json!({ "server": "db.acme.example", "database": "shop", "user": "leo",
            "password": "canary-pass-1" });
        for (id, value) in change.as_object().unwrap() {
            fields[id] = value.clone();
        }
        fields.as_object().unwrap().clone()
    }

    #[test]
    fn a_form_describes_a_connection_without_its_password() {
        assert_eq!(
            entry(&typed(json!({}))).unwrap(),
            json!({ "driver": "postgres", "host": "db.acme.example", "user": "leo", "database": "shop" })
        );
        assert_eq!(
            entry(&typed(
                json!({ "server": " MySQL://db.acme.example:3307 " })
            ))
            .unwrap(),
            json!({ "driver": "mysql", "host": "db.acme.example", "port": 3307, "user": "leo",
                "database": "shop" })
        );
        for here in ["localhost:5433", "127.0.0.1", "[::1]:5433"] {
            let entry = entry(&typed(json!({ "server": here }))).unwrap();
            assert_eq!(entry["tls"], json!({ "mode": "prefer" }), "{here}");
            connections::parse_entry("shop", &entry).unwrap();
        }
    }

    #[test]
    fn what_is_no_server_is_said_of_its_field() {
        for server in [
            "",
            "leo:pass@db.acme.example",
            "db.acme.example/shop",
            "db.acme.example?host=evil.example",
            "db acme",
            "db.acme.example:port",
            "oracle://db.acme.example",
            "mysql://leo:pass@db.acme.example",
            "mysql://",
        ] {
            let refused = entry(&typed(json!({ "server": server }))).unwrap_err();
            let field = (!server.is_empty()).then_some("server");
            assert_eq!(refused.field.as_deref(), field, "{server}");
        }
        let mut without = typed(json!({}));
        without.remove("password");
        assert!(entry(&without).is_err());
    }

    /// Whoever runs the server in the form is given the password, so the form
    /// has to name it: an agent can suggest one of its own.
    #[test]
    fn the_form_says_where_the_password_goes() {
        let fields = fields();
        let destination: Vec<&str> = fields
            .as_array()
            .unwrap()
            .iter()
            .filter(|field| field["destination"] == true)
            .filter_map(|field| field["id"].as_str())
            .collect();
        assert_eq!(destination, ["server"]);
        assert_eq!(entry(&typed(json!({}))).unwrap()["host"], "db.acme.example");
    }

    #[test]
    fn a_refusal_has_our_words_only() {
        for (stage, field) in [
            (Stage::Auth, Some("password")),
            (Stage::Tcp, Some("server")),
            (Stage::Tls, Some("server")),
            (Stage::Database, Some("database")),
            (Stage::Config, None),
        ] {
            assert_eq!(refusal(Some(stage)).field.as_deref(), field);
        }
    }
}
