//! iii fx: what `session-manager` touches outside its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Write<Sessions>>()`. The place is where the `fs` adapter keeps the
//! transcripts (`<data_dir>/<id>.jsonl`) and the attachments
//! (`<data_dir>/attachments/<id>/`). The `bridge` adapter keeps them on
//! another engine, reached by calls whose id is a value.

use iii_sdk::fx::{Function, Location, Place, Resource};

/// The data folder of the `fs` adapter: sessions and attachments.
pub struct Sessions;

impl Resource for Sessions {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "adapter.config.data_dir",
            default: Some("data/session-manager"), // `default_data_dir`
        },
    };
}

/// The stream of `session::on-*` events: observers change their data on it.
pub struct SessionEvents;

impl Resource for SessionEvents {
    const PLACE: Place = Place::Memory {
        name: "session-events",
    };
}

/// The functions of the `configuration` worker that `session-manager` calls
/// at start, through `config-client`: the id is a value there.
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
