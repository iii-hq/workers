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
//!
//! The password goes to the server on the form it was typed in, and to no
//! other ([`goes_to`], asked of every connection's values). A name that is a
//! connection's password already has that connection's server, and
//! `database::findPrivateConnection` says so before anybody types.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::connections::{self, SaveConnectionReq};
use super::test_connection::{self, TestConnectionReq};
use super::{AppState, query::err_to_str};
use crate::config::{DatabaseConfig, DriverKind, WorkerConfig};
use crate::connector::Stage;
use crate::error::DbError;
use crate::secrets::{RESOLVE_ID, RESOLVE_TIMEOUT_MS, SecretError, SecretRef, Store, parse_ref};

pub const FIND_ID: &str = "database::findPrivateConnection";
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
          "hint": "db.example.com:5432, or mysql://db.example.com. On this computer: without TLS" },
        { "id": "database", "label": "Database", "kind": "text" },
        { "id": "user", "label": "User", "kind": "text" },
        { "id": "password", "label": "Password", "kind": "secret" },
    ])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct FindReq {
    /// The `NAME` of the form's `secret://NAME`.
    pub name: String,
}

/// Empty when no connection uses the name.
#[derive(Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct FindResp {
    /// The connections whose password it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// What the form cannot change, by field id: their server.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub fields: Map<String, Value>,
    /// Why no form can have this name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CheckReq {
    /// The `NAME` of the form's `secret://NAME`.
    #[serde(default)]
    pub name: Option<String>,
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

fn text<'a>(fields: &'a Map<String, Value>, id: &str) -> &'a str {
    let value = fields.get(id).and_then(Value::as_str);
    value.unwrap_or_default().trim()
}

/// The connection a form describes, without its password.
fn entry(fields: &Map<String, Value>) -> Result<Value, CheckResp> {
    let [server, database, user] = ["server", "database", "user"].map(|id| text(fields, id));
    if !fields.contains_key("password") || [&server, &database, &user].iter().any(|v| v.is_empty())
    {
        return Err(CheckResp::refused(
            "A database needs its server, name, user and password.",
            None,
        ));
    }
    let mut entry = server_entry(server)?;
    entry["user"] = json!(user);
    entry["database"] = json!(database);
    Ok(entry)
}

/// The server a person wrote, as a connection has it.
fn server_entry(server: &str) -> Result<Value, CheckResp> {
    let (driver, server) = match server.split_once("://") {
        None => ("postgres", server),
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
    let mut entry = json!({ "driver": driver, "host": host });
    if let Some(port) = url.port() {
        entry["port"] = json!(port);
    }
    // Any other server must speak TLS, as every connection's default is. One on
    // this computer most often has a certificate it made itself, which every
    // other mode refuses, and what goes there never leaves the computer.
    if is_here(host) {
        entry["tls"] = json!({ "mode": "disable" });
    }
    Ok(entry)
}

fn is_here(host: &str) -> bool {
    let ip = host.parse::<std::net::IpAddr>();
    host.eq_ignore_ascii_case("localhost") || ip.is_ok_and(|ip| ip.is_loopback())
}

/// Whether what a person typed for `server` may be the `field` of `db`: its
/// password, at that server, with no tunnel on the way and TLS as the form's
/// own connection would have.
pub(crate) fn goes_to(server: &str, db: &DatabaseConfig, field: &str) -> bool {
    if field != "password" {
        return false;
    }
    let Ok(mut form) = server_entry(server.trim()) else {
        return false;
    };
    form["user"] = json!("-");
    connections::parse_entry("form", &form).is_ok_and(|form| {
        let to = |db| test_connection::destination(db, field);
        test_connection::may_send(&to(db), &to(&form))
    })
}

/// The server of a connection as a person writes it in a form.
fn server_of(db: &DatabaseConfig) -> Option<String> {
    let host = db.host.as_deref()?;
    let host = match host.contains(':') {
        true => format!("[{host}]"),
        false => host.to_owned(),
    };
    let (_, port) = db.server_endpoint()?;
    Some(match (db.driver, port) {
        (DriverKind::Mysql, 3306) => format!("mysql://{host}"),
        (DriverKind::Mysql, _) => format!("mysql://{host}:{port}"),
        (_, 5432) => host,
        _ => format!("{host}:{port}"),
    })
}

/// The connections whose password is `secret://NAME`, all at one server,
/// which is what a form of that name says. `Err`: why no form can have it.
fn users<'a>(
    config: &'a WorkerConfig,
    name: &str,
) -> Result<Vec<(&'a str, &'a DatabaseConfig, String)>, String> {
    let key = SecretRef {
        store: Store::Vault,
        name: name.to_owned(),
    }
    .key();
    let mut users = Vec::new();
    for (connection, db) in &config.databases {
        for (field, value) in db.sensitive_fields() {
            if !matches!(parse_ref(value), Some(Ok(used)) if used.key() == key) {
                continue;
            }
            let Some(server) = server_of(db).filter(|server| goes_to(server, db, field)) else {
                return Err(format!(
                    "{connection} uses this name in a way no form can fill. Use another name."
                ));
            };
            users.push((connection.as_str(), db, server));
        }
    }
    users.sort_unstable_by_key(|(connection, ..)| *connection);
    if users.windows(2).any(|pair| pair[0].2 != pair[1].2) {
        return Err("Connections to two servers use this name. Use another name.".into());
    }
    Ok(users)
}

fn find(config: &WorkerConfig, name: &str) -> FindResp {
    let users = match users(config, name) {
        Ok(users) => users,
        Err(why) => {
            return FindResp {
                refused: Some(why),
                ..FindResp::default()
            };
        }
    };
    let Some((_, _, server)) = users.first() else {
        return FindResp::default();
    };
    let names: Vec<&str> = users.iter().map(|(connection, ..)| *connection).collect();
    FindResp {
        by: Some(match names.as_slice() {
            [first, rest @ ..] if rest.len() > 1 => format!("{first} and {} more", rest.len()),
            names => names.join(" and "),
        }),
        fields: Map::from_iter([("server".to_owned(), json!(server))]),
        refused: None,
    }
}

/// Words for a person, and the field they are about. The driver's own words
/// name the server and the user, so they stay here. `plain`: it was tried
/// without TLS, as a server on this computer is.
fn refusal(stage: Option<Stage>, plain: bool) -> CheckResp {
    let (message, field) = match stage {
        // Its certificate is most often one nobody vouches for, so TLS alone
        // would not do.
        Some(Stage::Tls) if plain => (
            "This server takes only TLS connections. Let it take others from this computer, or \
             add it in the Database's settings.",
            Some("server"),
        ),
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
    let mut connection = match entry(&req.values) {
        Ok(connection) => connection,
        Err(refused) => return refused,
    };
    let mut credentials = json!({ "password": req.values.get("password") });
    if let Some(name) = &req.name {
        let config = state.config.read().await;
        let users = match users(&config, name) {
            Ok(users) => users,
            Err(why) => return CheckResp::refused(&why, None),
        };
        if let Some((connection_name, db, server)) = users.first() {
            if !goes_to(text(&req.values, "server"), db, "password") {
                let message = format!("{connection_name} already uses this name, at {server}.");
                return CheckResp::refused(&message, Some("server"));
            }
            // Tried as that connection is made: its certificates, not less.
            let mut tls = serde_json::to_value(&db.tls).unwrap_or_default();
            if let Some(key) = tls.as_object_mut().and_then(|tls| tls.remove("client_key")) {
                credentials["tls"] = json!({ "client_key": key });
            }
            connection["tls"] = tls;
        }
    }
    let plain = connection["tls"]["mode"] == "disable";
    let probe = TestConnectionReq {
        connection: Some(connection),
        credentials: Some(credentials),
        timeout_ms: Some(CHECK_MS),
        ..TestConnectionReq::default()
    };
    match test_connection::handle(state, probe).await {
        Ok(probe) if probe.ok => CheckResp {
            ok: true,
            message: None,
            field: None,
        },
        Ok(probe) => refusal(probe.stage, plain),
        Err(_) => refusal(None, plain),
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
    let typed = entry(&typed(iii, &reference).await?)
        .map_err(|_| config_error(format!("{reference} does not hold a connection: {FIELDS}")))?;
    let stored = connections::stored_entry(state, &req.name).await?;
    let (same, connection) = with_typed(stored, typed, &reference);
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

/// The entry to save, and whether it is one that is there. Asked again for
/// the same form, it is the same connection, with whatever else a person set
/// in it, as how it checks the server's certificate.
fn with_typed(stored: Option<Value>, typed: Value, reference: &str) -> (bool, Value) {
    let mut connection = typed;
    let stored = stored.filter(|stored| stored["password"] == reference);
    let same = stored.is_some();
    if let Some(mut stored) = stored {
        crate::redaction::redact_entry(&mut stored);
        for (field, value) in stored.as_object().into_iter().flatten() {
            if !["driver", "host", "port", "user", "database"].contains(&field.as_str()) {
                connection[field] = value.clone();
            }
        }
    }
    connection["password"] = json!(reference);
    (same, connection)
}

pub fn register(iii: &Arc<IIIClient>, state: &AppState) {
    let st = state.clone();
    let mut finds = iii_private_values::binds();
    finds["internal"] = json!(true);
    iii.register_function(
        FIND_ID,
        RegisterFunction::new_async(move |req: FindReq| {
            let st = st.clone();
            async move { Ok::<_, Error>(find(&*st.config.read().await, &req.name)) }
        })
        .description(
            "Which connection already uses the name of a private form, and the server it goes to. \
             Called by the secrets worker before anybody types.",
        )
        .metadata(finds)
        .observable(false),
    );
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
             `password`, and you can suggest the first three in `fields`, as { id, suggested }. A \
             form with the name of a connection's password has that connection's server: leave \
             `server` out to have the password typed again, and take another name for another \
             server. The form tries the connection. Then pass its `ref` and a `name`, which is \
             the `db` of database::query.",
        )
        .metadata(iii_private_values::reads())
        .observable(false),
    );
}

#[cfg(test)]
#[path = "private_tests.rs"]
mod whole_way;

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
            assert_eq!(entry["tls"], json!({ "mode": "disable" }), "{here}");
            connections::parse_entry("shop", &entry).unwrap();
        }
    }

    /// Without TLS goes only what never leaves this computer, by the letters of
    /// the server: a name that leads here today may lead elsewhere tomorrow.
    #[test]
    fn only_this_computer_itself_is_without_tls() {
        let tls = |server: &str| entry(&typed(json!({ "server": server }))).unwrap()["tls"].clone();
        for here in [
            "localhost",
            "LOCALHOST:1",
            "127.0.0.1",
            "127.8.9.1:5433",
            "[::1]",
            "mysql://localhost",
        ] {
            assert_eq!(tls(here), json!({ "mode": "disable" }), "{here}");
        }
        for elsewhere in [
            "localhost.acme.example",
            "localhost.",
            "db.localhost",
            "my-localhost",
            "127.0.0.1.acme.example",
            "127.1",
            "2130706433",
            "0.0.0.0",
            "128.0.0.1",
            "192.168.0.10",
            "[::ffff:127.0.0.1]",
            "[::2]",
            "db",
        ] {
            assert_eq!(tls(elsewhere), Value::Null, "{elsewhere}");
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
        // `secrets` opens no form with a longer one.
        assert!(fields[0]["hint"].as_str().unwrap().len() <= 80);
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
            for plain in [false, true] {
                let refused = refusal(Some(stage), plain);
                assert_eq!(refused.field.as_deref(), field);
                // What the `secrets` worker shows of it.
                assert!(refused.message.unwrap().len() <= 120);
            }
        }
    }
}
