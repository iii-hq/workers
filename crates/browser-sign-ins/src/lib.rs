//! Copies the sign-ins a person picks from a browser on their own computer.
//!
//! A sign-in is a site's cookies. The person starts the program, picks a
//! browser, a profile and the sites, reads what is about to happen and says
//! yes, each time ([`front`]). The parts below it:
//!
//! - [`sources`]: which browsers and profiles are here, those that can't be
//!   read included, with the reason;
//! - [`sites`]: a profile's sites with how many cookies each has, and nothing
//!   else about them;
//! - [`read`]: the cookies of the picked sites, and what was left out and why;
//! - [`Address`]: the computer they go to, as the person typed it;
//! - [`Code`], [`seal`]: the code its receiver made, and the package only that
//!   receiver can open (`wire/FORMAT.md`);
//! - [`Destination`]: what asks the receiver, and carries the package there:
//!   [`Console`], or a stand-in in the tests.
//!
//! What holds everywhere:
//!
//! - No error, `Debug` or message names a cookie, a value or a key.
//! - A profile's path has to be one [`sources`] lists at that moment.
//! - A browser's own files are only read. Its database is copied into memory,
//!   never to the disk.
//! - What leaves this computer is encrypted to the receiver. Whoever only reads
//!   along can't open it. Whoever can change the page that shows the code can.
//! - A cookie that can't be taken over as it is stays behind. None is changed
//!   so that it fits.
//! - Where to look is a parameter ([`Host`]), so tests never look at a real
//!   profile, and the keychain is one too ([`KeyStore`]).
//!
//! The finding and reading of browsers is ported from T3 Code, see `NOTICE`. A
//! receiver takes this crate without it: `default-features = false` leaves the
//! wire format alone.

mod address;
mod clock;
mod cookie;
mod name;
mod secret;
mod wire;

pub use address::{Address, AddressError};
pub(crate) use clock::unix_now;
pub use cookie::{Cookie, LeftOut, MAX_OTHER_HOSTS, SameSite, SiteCookies, site_of};
pub use name::is_program_name;
pub use secret::Secret;
pub use wire::{
    Code, CodeError, MAX_PACKAGE, Offer, Opened, Purpose, Receiver, Refusal, SealError, Sealed,
    Service, Sites, VALID_FOR, Words, id_at_start, package_id, seal,
};

// The program's half: everything that finds and reads a browser.
#[cfg(feature = "program")]
mod chromium;
#[cfg(feature = "program")]
mod console;
#[cfg(feature = "program")]
mod database;
#[cfg(feature = "program")]
mod destination;
#[cfg(feature = "program")]
mod dumps;
#[cfg(feature = "program")]
mod firefox;
#[cfg(feature = "program")]
pub mod front;
#[cfg(feature = "program")]
mod host;
#[cfg(feature = "program")]
mod keys;
#[cfg(feature = "program")]
mod profiles;
#[cfg(feature = "program")]
mod read;
#[cfg(feature = "program")]
mod running;
#[cfg(feature = "program")]
mod safari;
#[cfg(feature = "program")]
mod sources;
#[cfg(feature = "program")]
mod used;

#[cfg(feature = "program")]
pub use {
    console::Console,
    cookie::Site,
    destination::{Destination, PutError},
    dumps::no_crash_dumps,
    host::{Host, Os},
    keys::{KeyError, KeyRequest, KeyStore, SystemKeys},
    read::{ReadError, read, sites},
    sources::{BROWSERS, Blocked, Browser, Engine, Profile, Source, sources},
    used::{remember, was_used},
};

/// The third-party notices. The program is one file, so it carries them.
pub const NOTICES: &str = include_str!("../NOTICE");
