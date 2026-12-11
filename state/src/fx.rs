//! iii fx: what `state` touches outside of its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Write<Entry>>()`. The effect is `state:Entry` whatever the adapter:
//! the place below is where the `kv` adapter keeps the entries. The `redis`
//! adapter keeps them on [`Redis`], which the worker connects to at start.

use iii_sdk::fx::{Address, Function, Host, Location, Place, Resource};

/// The entries of every scope. With `store_method: file_based` (the default)
/// the `kv` adapter keeps them in this folder.
pub struct Entry;

impl Resource for Entry {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "adapter.config.file_path",
            default: Some("data/state"), // the default of `KvStore::new`
        },
    };
}

/// The Redis server of the `redis` adapter.
pub struct Redis;

impl Host for Redis {
    const ADDRESS: Address = Address::Config {
        key: "adapter.config.redis_url",
        default: Some("redis://localhost:6379"), // `DEFAULT_REDIS_URL`
    };
}

/// The functions of the `configuration` worker that `state` calls at start,
/// through `config-client`: the id is a value there.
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
