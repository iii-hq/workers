//! iii fx: what `http` touches outside its own process.
//!
//! The listeners are inbound binds: the type system has no effect for a bind,
//! so they have no type here. Typed here: the calls `config-client` makes at
//! start, whose id is a value. Not typed: the calls of `on-request` to the
//! middleware and to the route targets (`on_request.rs`), whose ids are the
//! ids of user routes, known only at run time.

use iii_sdk::fx::Function;

/// `configuration::ensure`, `get` and `register`, called by `config-client`
/// where the id is a value.
pub struct ConfigurationEnsure;
pub struct ConfigurationGet;
pub struct ConfigurationRegister;

impl Function for ConfigurationEnsure {
    const ID: &'static str = "configuration::ensure";
}

impl Function for ConfigurationGet {
    const ID: &'static str = "configuration::get";
}

impl Function for ConfigurationRegister {
    const ID: &'static str = "configuration::register";
}
