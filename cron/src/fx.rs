//! iii fx: what `cron` keeps between calls.
//!
//! A function names these types on the line of each operation, as
//! `.fx::<Write<SavedSchedules>>()`. The worker touches no file and no host:
//! what it does outside its process are calls, which the check reads from
//! their ids.

use iii_sdk::fx::{Place, Resource};

/// The saved schedules that [`crate::keeper::Keeper`] keeps in memory, with
/// their runs and the records that cannot run. State has them too: the
/// worker writes them there with calls to `cron::state::*`.
pub struct SavedSchedules;

impl Resource for SavedSchedules {
    const PLACE: Place = Place::Memory {
        name: "saved schedules",
    };
}
