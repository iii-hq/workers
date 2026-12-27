//! What goes over the bus.
use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::people::Person;

pub mod ids {
    pub const ADMIT: &str = "identity::admit";
    pub const WHO: &str = "identity::who";
    pub const PEOPLE_CREATE: &str = "identity::people::create";
    pub const PEOPLE_LIST: &str = "identity::people::list";
    pub const PEOPLE_SET: &str = "identity::people::set";
    pub const STATUS: &str = "identity::status";
}

/// What a person calls a function, in the iii app and the registry.
pub fn metadata(id: &str) -> Value {
    json!({ "title": match id {
        ids::ADMIT => "Check who opens a connection",
        ids::WHO => "Tell whom a call is for",
        ids::PEOPLE_CREATE => "Begin the list of people",
        ids::PEOPLE_LIST => "List the people who signed in",
        ids::PEOPLE_SET => "Turn a person off or on",
        _ => "Check that people can sign in",
    } })
}

/// What a listener hands its sign-in function. Only the headers are read: an
/// address proves nobody, and a token in a URL ends up in logs.
#[derive(Deserialize, JsonSchema)]
pub struct AdmitRequest {
    /// The headers of the connection. `Authorization: Bearer <ID token>`
    /// signs the person in; SDKs and `iii call` send it from `III_TOKEN`.
    pub headers: BTreeMap<String, String>,
    /// The id the connection will get. The engine sends it, and
    /// `identity::who` can then tell whose the connection is.
    #[serde(default)]
    pub connection_id: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct WhoRequest {
    /// The `caller` of the invocation you handle, as the engine gave it to
    /// you. Only its `worker_id` is read: the engine sets that one, and the
    /// rest is what the caller says.
    #[serde(default)]
    pub caller: Option<WhoCaller>,
}

#[derive(Deserialize, JsonSchema)]
pub struct WhoCaller {
    #[serde(default)]
    pub worker_id: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Proof {
    /// Nothing says who it is.
    None,
    /// The person signed in when the calling connection opened.
    Connection,
}

/// The answer is for the worker that asks. Passed on to another one it proves
/// nothing.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WhoResponse {
    /// `null`: nobody is known. That is not `local`.
    pub person: Option<WhoPerson>,
    pub proof: Proof,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WhoPerson {
    /// iii's own id for the person, or `local` where no sign-in was ever set
    /// up: then there is one person, whoever uses this computer.
    pub id: String,
    /// The person's groups when they signed in. Absent when the provider named
    /// none, which does not mean that there are none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<String>>,
}

/// The result a listener expects of its sign-in function.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdmitResponse {
    /// Always false: a person calls what the listener exposes and registers
    /// no functions.
    pub allow_function_registration: bool,
    /// Handed to the listener's middleware and registration hooks.
    pub context: PersonContext,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PersonContext {
    /// iii's own id for the person.
    pub user_id: String,
    /// The person's groups as the token names them. Absent when it names
    /// none, which does not mean that there are none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<String>>,
}

#[derive(Deserialize, JsonSchema)]
pub struct EmptyRequest {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PeopleResponse {
    pub people: Vec<Person>,
}

#[derive(Deserialize, JsonSchema)]
pub struct SetPersonRequest {
    /// The person's `id` from `identity::people::list`.
    pub id: String,
    /// `false` refuses the person from the next connection on. One that is
    /// open stays open until it ends.
    pub on: bool,
    /// Proves that you run this computer: the content of the file that
    /// `identity::status` names.
    pub manager_token: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct CreatePeopleRequest {
    /// Proves that you run this computer: the content of the file that
    /// `identity::status` names.
    pub manager_token: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CreatePeopleResponse {
    /// Where the list is.
    pub path: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ConnectionsStatus {
    /// Open connections whose person `identity::who` can name.
    pub known: usize,
    /// The other ones the engine lists. This computer's own workers are among
    /// them: they never sign in. After a restart of this worker everybody is,
    /// until they connect again. Absent when the engine gave no list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown: Option<usize>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct StatusResponse {
    /// Whether anybody can sign in with these settings. It does not say that
    /// a listener uses them.
    pub ready: bool,
    /// What is missing, when not ready.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// How many people have come in so far.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub people: Option<usize>,
    pub connections: ConnectionsStatus,
    /// Where the manager token is: a file, or an environment variable.
    pub manager_token: String,
}
