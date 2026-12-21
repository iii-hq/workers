//! iii fx: what `kanban` touches outside its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Write<Board>>()`.

use iii_sdk::fx::{Function, Location, Place, Resource};

/// The folder of the board: `board.json`, its temp files and the copy of an
/// older version (`board.v<N>.json`). `data_path` of the configuration.
pub struct BoardFolder;

impl Resource for BoardFolder {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "data_path",
            default: Some("data/kanban"), // `KanbanConfig::default`
        },
    };
}

/// The folder of the agent profiles (`*.md`) that the worker reads when
/// iii-directory has none. `agents_path` of the configuration.
pub struct Agents;

impl Resource for Agents {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "agents_path",
            default: Some("agents"), // `KanbanConfig::default`
        },
    };
}

/// The functions of the `configuration` worker that `kanban` calls through
/// `config-client`: the id is a value there, so the call site names the type.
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
