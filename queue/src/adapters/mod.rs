//! Transport adapters implementing [`crate::adapter::QueueAdapter`].

pub mod builtin;
#[cfg(test)]
pub mod memory;
#[cfg(feature = "rabbitmq")]
pub mod rabbitmq;
pub mod redis;
