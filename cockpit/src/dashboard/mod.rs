//! Keeps an engine's Dashboard: its views and the widgets in each, the same on
//! every device and open to agents. It draws nothing; the iii app does.
//! `tech-specs/2026-12-home-views` is the contract.

pub mod boot;
pub mod bus;
pub mod caller;
pub mod catalog;
pub mod change;
pub mod chat;
pub mod context;
pub mod deeds;
pub mod functions;
pub mod gate;
pub mod ideas;
pub mod keeper;
pub mod kinds;
pub mod look;
pub mod model;
pub mod now;
pub mod ops;
pub mod presence;
pub mod records;
pub mod reduce;
pub mod refusal;
pub mod said;
pub mod served;
pub mod since;
pub mod table;
pub mod takeover;
pub mod titles;
pub mod words;
