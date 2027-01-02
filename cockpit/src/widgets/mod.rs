//! Widgets that agents write in a conversation, for the iii app: checked and
//! compiled here ([`iii_widget_compiler`]), kept ([`shelf`]), served by their hash
//! ([`bundles`]), and held to what the conversation may do ([`broker`],
//! [`feed`]).

pub mod boot;
pub mod broker;
pub mod bundles;
pub mod caller;
pub mod error;
pub mod events;
pub mod feed;
pub mod functions;
pub mod guide;
pub mod lines;
pub mod lists;
pub mod manifest;
pub mod others;
pub mod pushed;
pub mod pushes;
pub mod quota;
pub mod shelf;
pub mod worker;
