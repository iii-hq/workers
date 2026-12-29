use std::fmt;
use std::future::Future;

use crate::{Address, Receiver, Refusal};

/// Why the receiver didn't say yes. Carries no text from the other side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PutError {
    Unreachable,
    /// Nobody answers over `https`, or not with a certificate this computer
    /// trusts for that address, or not with iii.
    NoSafeConnection,
    /// The engine is there, and refused to take the program in, or didn't say
    /// where its connection is.
    NotRegistered,
    /// The other side takes no sign-ins, or not from this person.
    NotAllowed,
    Refused(Refusal),
    /// The connection was made anew before the package went out, and there was no
    /// second yes to the code.
    NotSent,
    /// The connection broke before there was an answer.
    BrokenOff,
}

/// What happened. What it means depends on whether anything was sent yet.
impl fmt::Display for PutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unreachable => "That address can't be reached.",
            Self::NoSafeConnection => {
                "This program got no safe connection to iii at that address. Open the address in \
                 the browser on this computer. If the browser warns you, don't go on: somebody \
                 else may be answering there. If you have to sign in before you see iii, this \
                 program can't get through that."
            }
            Self::NotRegistered => {
                "That iii is there, but this program couldn't register with it. Start it again: it \
                 takes a new name each time."
            }
            Self::NotAllowed => "That computer doesn't take sign-ins from here.",
            Self::Refused(Refusal::OtherCode) => "That computer doesn't know this code.",
            Self::Refused(Refusal::CodeOver) => "That code is over, or was used already.",
            Self::Refused(Refusal::OtherVersion) => "That computer speaks another version.",
            Self::Refused(_) => "That computer couldn't open what was sent.",
            Self::NotSent => {
                "The connection broke off, and that computer didn't say again that it knows this \
                 code. Make a new code there."
            }
            Self::BrokenOff => "The connection broke off before there was an answer.",
        })
    }
}

impl std::error::Error for PutError {}

impl PutError {
    /// Whether it is certain that nothing left this computer. Any answer to a
    /// package means that the package was there.
    pub(crate) fn is_before_sending(self) -> bool {
        matches!(
            self,
            Self::Unreachable | Self::NoSafeConnection | Self::NotRegistered | Self::NotSent
        )
    }
}

/// What speaks to the receiver that made the code. It sees the address, the kind
/// of receiver, the `id` of the code and an encrypted package, never a cookie or
/// the code.
///
/// It goes to exactly this address: it follows no redirect, takes no invalid
/// certificate, and never falls back to a connection without encryption.
pub trait Destination {
    /// Asks whether the receiver knows the code with this `id` and can still
    /// use it. Comes first; nothing is read or sent before a yes.
    fn knows(
        &self,
        address: &Address,
        receiver: Receiver,
        id: [u8; 16],
    ) -> impl Future<Output = Result<(), PutError>>;

    /// Hands the package over. `Ok` says that the receiver opened it.
    fn put(
        &self,
        address: &Address,
        receiver: Receiver,
        package: Vec<u8>,
    ) -> impl Future<Output = Result<(), PutError>>;
}
