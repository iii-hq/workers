//! iii fx: what `secrets` touches outside its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Write<VaultFolder>>()`. The places are the keys of the `secrets`
//! configuration entry: `data_dir`, `key_file` and `env_file`.

use iii_sdk::fx::{Function, Location, Place, Resource};

/// The folder of the encrypted vault (`vault.json`).
pub struct VaultFolder;

impl Resource for VaultFolder {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "data_dir",
            default: Some("data/secrets"), // `DEFAULT_DATA_DIR`
        },
    };
}

/// The master key file. Without `key_file` the key is
/// `${XDG_CONFIG_HOME:-~/.config}/iii/secrets/<vault_id>.key`, a name that
/// no type can state: set `key_file` to put the file in a declared place.
pub struct MasterKeyFile;

impl Resource for MasterKeyFile {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "key_file",
            default: None,
        },
    };
}

/// The env file that `env://` references read and `secrets::set` writes.
pub struct EnvFile;

impl Resource for EnvFile {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "env_file",
            default: Some(".env"), // `DEFAULT_ENV_FILE`
        },
    };
}

/// The functions of the `configuration` worker that `secrets` calls at start,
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
