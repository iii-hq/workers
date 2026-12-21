//! iii fx: what `database` touches outside its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Connect<Postgres>>()`. The connections of the worker are the
//! entries under `databases` of its configuration, each with a name. A type
//! names one key, so the places below are the ones of the default entry,
//! `primary` (`DEFAULT_DB_NAME`): an entry with another name, or the
//! candidate entry of `database::testConnection`, has the same effects at its
//! own file or server.

use iii_sdk::fx::{Address, Function, Host, Location, Place, Resource};

/// The file of a SQLite entry: `database`, or the path of `url: sqlite:<path>`.
/// The worker creates it (and its folder), reads it and writes it.
pub struct SqliteFile;

impl Resource for SqliteFile {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "databases.primary.database",
            default: Some("./data/iii.db"), // `DEFAULT_SQLITE_URL`
        },
    };
}

/// The PostgreSQL server of an entry (or the far end of its SSH tunnel).
pub struct Postgres;

impl Host for Postgres {
    const ADDRESS: Address = Address::Config {
        key: "databases.primary.url",
        default: Some("postgres://localhost:5432"), // the default port of the driver
    };
}

/// The MySQL server of an entry (or the far end of its SSH tunnel).
pub struct Mysql;

impl Host for Mysql {
    const ADDRESS: Address = Address::Config {
        key: "databases.primary.url",
        default: Some("mysql://localhost:3306"), // the default port of the driver
    };
}

/// The SSH server of an entry with an `ssh` block: the tunnel to its database.
/// A connection to the server of such an entry goes through the tunnel and
/// opens its session when it is closed, so each `Connect<Postgres>` and
/// `Connect<Mysql>` line has this type too.
pub struct SshServer;

impl Host for SshServer {
    const ADDRESS: Address = Address::Config {
        key: "databases.primary.ssh.host",
        default: Some("localhost:22"), // `default_ssh_port`
    };
}

/// The functions of the `configuration` worker that `database` calls at
/// start, through `config-client`: the id is a value there.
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

/// The function of the `secrets` worker that resolves a `secret://`
/// reference. The worker calls it through a `Fetch` closure, so the line of
/// the call is not the line that asks for it.
pub struct SecretsResolve;

impl Function for SecretsResolve {
    const ID: &'static str = "secrets::resolve";
}

/// A PEM file of an entry's `tls` block, when the value is a path: the CA
/// bundle, the client certificate and its key. The worker only reads them.
pub struct TlsCaCert;
pub struct TlsClientCert;
pub struct TlsClientKey;

impl Resource for TlsCaCert {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "databases.primary.tls.ca_cert",
            default: None,
        },
    };
}

impl Resource for TlsClientCert {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "databases.primary.tls.client_cert",
            default: None,
        },
    };
}

impl Resource for TlsClientKey {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "databases.primary.tls.client_key",
            default: None,
        },
    };
}
