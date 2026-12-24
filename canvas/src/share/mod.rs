//! A canvas that goes to another engine, and one that comes from there.
//! Nothing here knows how it travels: what goes out is a sealed package
//! (`crates/sealed-package`), and what comes in is one.
//!
//! What goes is a list ([`wire`]), and what isn't in it stays: the
//! conversation, its id and its title, the project, the tags, notes that wait
//! to be sent, who else wrote a note, every path. Pages, pictures and words go
//! as they are, whatever they say.
//!
//! What comes is checked whole beside the library before any of it is moved in
//! ([`receive`]). From then on it is in, or it isn't: a disk that refuses, or a
//! worker that is stopped, in the middle of it ends either way, and the same
//! package can be delivered again until it is answered.
//!
//! # For the functions to come
//!
//! Nothing here can be called yet. Whoever writes what calls it keeps to this:
//!
//! - **Notes that go back to who sent the canvas make no round here.** Sending
//!   them to an agent of this engine does ([`Canvas::send_notes`]), and a round
//!   of this engine's own is how [`receive`] tells that a copy went its own way:
//!   the next rounds would then arrive as another canvas, beside this one. They
//!   leave the canvas some other way, and it stays the sender's.
//! - **Only a person sends a canvas again that was deleted there.** The answer
//!   to its new rounds is [`Ask`] with [`Why::Gone`], and [`pack`] would bring it
//!   back. The other reasons can be answered without asking anybody; a canvas
//!   that is deleted while such an answer is on its way does come back, for
//!   nothing in a package says yet that no person sent it.
//! - **An error isn't an answer.** Until one of [`Arrived`] comes back, the same
//!   bytes are delivered again: a new package would have the same number. One of
//!   them waits for the person here: with `no_room`, who sent it has taken all
//!   of [`Limits::sender`], and it goes in once one of their canvases is deleted.
//! - **Who sends is told, before it goes**, what [`Packed`] says: the pictures
//!   that carry the place they were taken in, and how many of the oldest rounds
//!   go without how they looked. What becomes of those places isn't decided.
//!
//! [`Canvas::send_notes`]: crate::folder::Canvas::send_notes

mod bundle;
mod check;
mod located;
mod pack;
mod receive;
mod wire;

use std::collections::{BTreeMap, BTreeSet};

use iii_sealed_package::{Header, Refused};
use serde::{Deserialize, Serialize};

use crate::error::{Refusal, codes, refuse};

pub use located::says_where;
pub use pack::{pack, pack_rounds};
pub use receive::receive;

/// Bytes in one package, before it is sealed, unless whoever calls says another
/// number. More is neither sent nor taken: of a longer history, how the oldest
/// rounds looked stays.
pub const MOST: u64 = 200_000_000;

/// How much of what others send is taken in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Bytes in one package, before it is sealed.
    pub package: u64,
    /// Bytes that all the canvases from one key take on the disk here, with what
    /// was done on them since. What is deleted takes nothing.
    pub sender: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            package: MOST,
            sender: 5_000_000_000,
        }
    }
}

/// What an engine remembers of a canvas it sent to another one. It is made by
/// [`pack`], and what the next package is made of: who keeps it replaces it
/// once that one is on its way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    /// What the two engines call the canvas. The id of neither's.
    pub canvas: String,
    /// The number of the last package, from 1, and its id.
    pub nth: u32,
    pub package: String,
    /// The rounds the other engine has, each with the sha256 of what went. A
    /// round that is over may still be given a summary, or an answer.
    pub rounds: BTreeMap<u32, String>,
    /// The sha256 of every file that went.
    pub objects: BTreeSet<String>,
}

/// A package that was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packed {
    pub header: Header,
    pub sent: Sent,
    /// Pictures whose own hidden data says where they were taken, which goes
    /// with them: the file each is (`assets/mug.jpg`), or the id of the screen.
    /// Not one written inside a page.
    pub located: Vec<String>,
    /// How many of the oldest rounds went without all of how they looked,
    /// because it didn't fit. What they say went. There, they are as rounds
    /// whose days are over. Those whose days are over here aren't counted.
    pub without_look: usize,
}

/// What became of a package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrived {
    /// It is a canvas here now.
    New { canvas_id: String },
    /// The canvas that was here is up to date. The rounds it hadn't, or that
    /// said something else.
    Newer { canvas_id: String, rounds: Vec<u32> },
    /// This very package had arrived. Nothing changed. Without an id, the
    /// canvas it made was deleted here since, and stays deleted.
    Already { canvas_id: Option<String> },
    /// A later one had. Nothing changed. `have` is the number of the last.
    Older {
        canvas_id: Option<String>,
        have: u32,
    },
    /// It can't go on what is here. Nothing changed, and the way out is the
    /// whole canvas once more: `Ask` is what to answer with.
    Ask(Ask),
}

/// What the other engine is answered when it has to send the whole canvas:
/// [`pack`], with the [`Sent`] of this canvas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ask {
    /// As in [`Sent::canvas`].
    pub canvas: String,
    /// The number of the last package that is here.
    pub have: Option<u32>,
    pub why: Why,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// There is no such canvas here: it never arrived, or was deleted. Only a
    /// person may answer this one, by sending the canvas again.
    Gone,
    /// A package between the last one here and this one didn't arrive.
    Missing,
    /// Files this one goes without, because they were sent before, aren't here
    /// any more.
    Dropped,
    /// It was drawn on here. The whole canvas arrives as another one, beside
    /// it.
    Changed,
}

/// Why a package wasn't opened, as this worker says things.
pub fn refused(refused: Refused) -> Refusal {
    let code = match refused {
        Refused::TooBig { .. } => codes::TOO_BIG,
        // It may name a folder of this machine.
        Refused::Io(error) => {
            tracing::warn!("a package couldn't be opened: {error}");
            let what = "the package couldn't be kept while it was opened";
            return refuse(codes::DISK, format!("{what}: {}", error.kind()));
        }
        _ => codes::PACKAGE,
    };
    refuse(code, refused.to_string())
}

/// What is damaged on this side is told in this side's log, with its place. The
/// refusal may go back to who sent the package.
fn ours(refusal: Refusal) -> Refusal {
    if refusal.code != codes::BROKEN {
        return refusal;
    }
    tracing::warn!("a package can't be taken in: {refusal}");
    refuse(
        codes::BROKEN,
        "what there is of this canvas on the engine it goes to is damaged. The log of the canvas worker there says which \
         file to correct, and then the same package can be taken in",
    )
}

const WRONG: &str = "this package can't be taken in: ";

fn wrong(what: impl std::fmt::Display) -> Refusal {
    refuse(codes::PACKAGE, format!("{WRONG}{what}"))
}

/// What a refusal says, for one that says it of something larger.
fn said(refusal: &Refusal) -> &str {
    let said = &refusal.message;
    said.strip_prefix(WRONG).unwrap_or(said)
}
