//! For a worker that reads what a person typed in a private form
//! (`secrets::form::*`): a key, a password, an address.
//!
//! It declares the functions that take such a value, or a `secret://NAME`
//! that stands for one ([`reads`], [`checks`]), and by that promises that
//! the value stays out of its traces and its logs. [`quiet_traces`] keeps
//! the promise for the traces:
//!
//! ```ignore
//! let iii = register_worker(&url, options);
//! iii.register_function(
//!     "payments::check",
//!     RegisterFunction::new_async(check)
//!         .metadata(iii_private_values::checks(&["until-removed", "conversation"]))
//!         .observable(false),
//! );
//! // After the first engine call has answered:
//! iii_private_values::quiet_traces(&["payments::check", "payments::charge"]);
//! ```
//!
//! The logs are the worker's own: an error text or a log line must never
//! quote the value.

mod traces;

use serde_json::{Value, json};

pub use traces::quiet_traces;

/// The metadata `secrets` looks for on a function.
pub const PRIVATE_VALUES: &str = "private_values";

/// Metadata of a function that takes a private value or a reference to one.
/// Register it with `observable(false)`: an observer gets a copy of what
/// goes in and out, and `secrets` refuses a worker that allows it.
pub fn reads() -> Value {
    json!({ PRIVATE_VALUES: true })
}

/// Metadata of the function that tries a value before it is stored. It is
/// called with `{ name, values: { <field>: "…" } }` and answers `{ ok }`,
/// with a short `message` for the person, and the `field` it is about, when
/// `ok` is false. `keep` is how long the worker can live with a value:
/// `until-removed`, `conversation`, `once`.
pub fn checks(keep: &[&str]) -> Value {
    json!({ PRIVATE_VALUES: { "check": true, "keep": keep } })
}

/// [`checks`] with the fields of a form of this worker: `{ id, label, kind }`,
/// and `hint`, `where`. Every form has these and no others, so the words on
/// it are the worker's; an agent can only suggest what to write in one that
/// is not `secret`. The field that says where the secret goes, a server, has
/// `destination: true`: the form names it before anything is sent.
pub fn wants(mut checks: Value, fields: Value) -> Value {
    checks[PRIVATE_VALUES]["fields"] = fields;
    checks
}

/// Metadata of the function that says what already uses a name, for a worker
/// that has [`wants`]. It is called with `{ name }` before anybody types and
/// answers what of the form is not to be changed, and whose it is:
/// `{ by: "shop", fields: { server: "db.acme.example" } }`. The form shows it
/// as it is, so a password never says that it goes to one server and goes to
/// another. `{}` is a name nobody uses, and `{ refused }` says, in one line,
/// why no form can have it.
///
/// The worker holds to it as well: it is the one that sends the value.
pub fn binds() -> Value {
    json!({ PRIVATE_VALUES: { "bound": true } })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_declared_is_what_secrets_reads() {
        assert_eq!(reads(), json!({ "private_values": true }));
        assert_eq!(
            checks(&["conversation"]),
            json!({ "private_values": { "check": true, "keep": ["conversation"] } })
        );
        assert_eq!(binds(), json!({ "private_values": { "bound": true } }));
        let key = json!([{ "id": "key", "label": "Secret key", "kind": "secret" }]);
        assert_eq!(
            wants(checks(&["once"]), key.clone()),
            json!({ "private_values": { "check": true, "keep": ["once"], "fields": key } })
        );
    }
}
