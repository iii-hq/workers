//! iii fx: what `queue` touches outside its own process.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Write<Jobs>>()`. The effect is `queue:Jobs` whatever the adapter: the
//! place below is where the `builtin` adapter keeps the jobs. The `redis` and
//! `rabbitmq` adapters keep them on [`Redis`] and [`RabbitMq`].

use iii_sdk::fx::{Address, Function, Host, Location, Place, Resource};

/// The jobs, topics and dead-letter queues. With `store_method: file_based`
/// the `builtin` adapter keeps them in this folder (a snapshot and a journal).
pub struct Jobs;

impl Resource for Jobs {
    const PLACE: Place = Place::Folder {
        path: Location::Config {
            key: "adapter.config.file_path",
            default: Some("data/queue"), // the default of `boot::file_store_path`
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

/// The RabbitMQ broker of the `rabbitmq` adapter.
pub struct RabbitMq;

impl Host for RabbitMq {
    const ADDRESS: Address = Address::Config {
        key: "adapter.config.amqp_url",
        default: Some("amqp://localhost:5672"), // `RabbitMQConfig::default`
    };
}

/// The functions of the `configuration` worker that `queue` calls at start,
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

/// The private function of this worker that a delivery to a subscriber calls.
pub struct OnMessage;

impl Function for OnMessage {
    const ID: &'static str = "queue::on-message";
}
