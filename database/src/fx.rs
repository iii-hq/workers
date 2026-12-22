//! iii fx: what `database` touches outside its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Connect<Postgres>>()`. The connections of the worker are the
//! entries under `databases` of its configuration, each with a name that the
//! user chooses: a key says it as `databases.*.<field>`, `*` for that name.
//!
//! SQLite writes a second file beside the database, and a sealed start gives
//! files by name: [`SqliteJournal`] is that file. The `-wal` and `-shm` files
//! of a database in WAL mode have no key.

use iii_sdk::fx::{Address, Function, Host, Location, Place, Resource};

/// The file of a SQLite entry: `database`, else the default. The worker creates
/// it (and its folder), reads it and writes it. Each line with this type has
/// [`SqliteUrlFile`] too.
pub struct SqliteFile;

impl Resource for SqliteFile {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "databases.*.database",
            default: Some("./data/iii.db"), // `DEFAULT_SQLITE_URL`
        },
    };
}

/// The same file in the other form, `url: sqlite:<path>`, which wins over
/// `database`.
pub struct SqliteUrlFile;

impl Resource for SqliteUrlFile {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "databases.*.url",
            default: None,
        },
    };
}

/// The rollback journal of a SQLite entry: `journal`, which must be the path of
/// the database plus `-journal`. SQLite writes it before each write of the
/// database and looks into it before each read, so each line that writes the
/// database writes it, and each line that reads the database reads it.
pub struct SqliteJournal;

impl Resource for SqliteJournal {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "databases.*.journal",
            default: None,
        },
    };
}

/// The PostgreSQL server of an entry (or the far end of its SSH tunnel). The
/// `host`/`port` form is [`PostgresHost`], on each line with this type.
///
/// Known limit: `database::testConnection` takes its server (and its SQLite
/// file) from the request, so these types do not name the place it reaches.
pub struct Postgres;

impl Host for Postgres {
    const ADDRESS: Address = Address::Config {
        key: "databases.*.url",
        default: Some("postgres://localhost:5432"), // the default port of the driver
    };
}

/// The PostgreSQL server of an entry in the `host`/`port` form.
pub struct PostgresHost;

impl Host for PostgresHost {
    const ADDRESS: Address = Address::Config {
        key: "databases.*.host",
        default: Some("postgres://localhost:5432"),
    };
}

/// The MySQL server of an entry (or the far end of its SSH tunnel). The
/// `host`/`port` form is [`MysqlHost`], on each line with this type.
pub struct Mysql;

impl Host for Mysql {
    const ADDRESS: Address = Address::Config {
        key: "databases.*.url",
        default: Some("mysql://localhost:3306"), // the default port of the driver
    };
}

/// The MySQL server of an entry in the `host`/`port` form.
pub struct MysqlHost;

impl Host for MysqlHost {
    const ADDRESS: Address = Address::Config {
        key: "databases.*.host",
        default: Some("mysql://localhost:3306"),
    };
}

/// The SSH server of an entry with an `ssh` block: the tunnel to its database.
/// A connection to the server of such an entry goes through the tunnel and
/// opens its session when it is closed, so each `Connect<Postgres>` and
/// `Connect<Mysql>` line has this type too.
pub struct SshServer;

impl Host for SshServer {
    const ADDRESS: Address = Address::Config {
        key: "databases.*.ssh.host",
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

/// A PEM file of an entry's `tls` block, when the value is a path: the CA
/// bundle, the client certificate and its key. The worker only reads them.
pub struct TlsCaCert;
pub struct TlsClientCert;
pub struct TlsClientKey;

impl Resource for TlsCaCert {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "databases.*.tls.ca_cert",
            default: None,
        },
    };
}

impl Resource for TlsClientCert {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "databases.*.tls.client_cert",
            default: None,
        },
    };
}

impl Resource for TlsClientKey {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "databases.*.tls.client_key",
            default: None,
        },
    };
}

/// The private key file of an entry's `ssh` block, when the value is a path.
pub struct SshPrivateKey;

impl Resource for SshPrivateKey {
    const PLACE: Place = Place::File {
        path: Location::Config {
            key: "databases.*.ssh.private_key",
            default: None,
        },
    };
}
