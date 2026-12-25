//! iii fx: what `web` touches outside its own process.
//!
//! The functions of the `configuration` worker that `web` calls through
//! `config-client`: the id is a value there, so the call site names the type.
//! `web::fetch` reaches a host that the caller gives, which no type can name.
//! Not typed: the call to `<page_reader>::web::fetch`; the name of the worker
//! is a value of the configuration.

use iii_sdk::fx::Function;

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
