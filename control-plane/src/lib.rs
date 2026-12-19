//! The local control plane worker (see README.md).

pub mod admission;
pub mod attention;
pub mod authority;
pub mod boot;
pub mod commands;
pub mod config;
pub mod ctx;
pub mod engine_provider;
pub mod federation;
pub mod functions;
pub mod graph;
pub mod ingest;
pub mod leases;
pub mod legacy;
pub mod manifest;
pub mod policies;
pub mod providers;
pub mod queries;
pub mod recovery;
pub mod resources;
pub mod retention;
pub mod store;
pub mod types;
pub mod ui;
