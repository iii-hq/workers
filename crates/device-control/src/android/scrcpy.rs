//! The client for [scrcpy](https://github.com/Genymobile/scrcpy)'s server
//! (Apache-2.0), which shows an Android screen as video and takes touches. It is
//! used as its authors publish it. This says what is to be started, reads the
//! video ([`Video`]) and acts ([`Hand`]) on two streams that the worker brings:
//! how it reaches the device is its own affair.
//!
//! The worker
//!
//! 1. gets the server from [`ADDRESS`], compares it with [`SHA256`], puts it on
//!    the device as [`Start::file`] and compares it there again,
//! 2. runs [`Start::line`] in adb's shell and leaves it running. The line compares
//!    the file once more, and starts nothing else than what it compared,
//! 3. opens [`Start::socket`] twice, one right after the other, first for the video,
//!    then for the hand, through adb's own connection and never through a port of
//!    the computer. The server listens a moment after its start, and for these two
//!    only; if one doesn't come within two seconds, it ends the server,
//! 4. leaves [`silence`] waiting on the hand's other half, and ends the server when
//!    it comes back.
//!
//! The server ends when either stream does, and takes its file away. After one that
//! was killed the worker deletes [`Start::file`].
//!
//! **It asks nobody.** Who may touch right now, and whether the device is
//! locked, is asked by the worker before each [`Hand::act`]. It is for a person's
//! touches: an agent's go another way, where the device itself looks whether it is
//! locked in the line that taps.

mod hand;
mod start;
mod video;

pub use hand::{Act, Hand, Key, Phase, Place, silence};
pub use start::{ADDRESS, SHA256, Start, VERSION, WRONG_FILE};
pub use video::Video;
