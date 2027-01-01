//! Widgets that agents write in a conversation, for the iii app: checked and
//! compiled here ([`compiler`]), kept ([`shelf`]), served by their hash
//! ([`bundles`]), and held to what the conversation may do ([`broker`],
//! [`feed`]).

pub mod boot;
pub mod broker;
pub mod bundles;
pub mod caller;
pub mod compiler;
pub mod error;
pub mod events;
pub mod feed;
pub mod functions;
pub mod guide;
pub mod lists;
pub mod manifest;
pub mod others;
pub mod quota;
pub mod sdk;
pub mod shelf;
pub mod worker;
