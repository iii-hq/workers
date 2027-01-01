//! Where devices come from. Each kind of source answers the same questions, so
//! that a device's life is told once, in [`crate::leases`], whoever has it.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use reqwest::Response;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::commands::Do;
use crate::config::ExpoConfig;
use crate::expo::Expo;
use crate::input::Screen;
use crate::machine::Machine;
use crate::models::{Model, Platform, is_a_phone};
use crate::pool::Pool;

/// A lease's input line.
pub type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// A secret that shows itself to nobody by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    pub fn new(secret: String) -> Self {
        Self(secret.trim().to_string())
    }

    /// For the one request it goes out with.
    pub(crate) fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(…)")
    }
}

/// Why something didn't work, in words for a person or an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The lease is over.
    LeaseEnded,
    /// The source knows no such lease of ours: it is over, or a gateway that
    /// just started hasn't heard of it from its computer yet.
    Unknown,
    /// The source doesn't know the token any more: nothing of ours is there.
    NoToken(String),
    /// It didn't answer. It may have done as it was asked all the same.
    Unreachable(String),
    Other(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LeaseEnded => f.write_str("this device is gone; open one again"),
            Self::Unknown => f.write_str(
                "its source doesn't know this device now; try again in a minute, or open another",
            ),
            Self::NoToken(why) | Self::Unreachable(why) | Self::Other(why) => f.write_str(why),
        }
    }
}

/// A lease as its source tells it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Lease {
    pub id: String,
    pub platform: String,
    pub device: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub udid: Option<String>,
    /// What we called it: which chat it is for.
    #[serde(default)]
    pub label: Option<String>,
}

/// What becomes of a device when it is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Closing {
    /// It was made for this lease: gone with all that is on it.
    Deleted,
    /// It stays as it is, and is off.
    ShutDown,
    /// It ran before it was opened here, and goes on running.
    LeftRunning,
    /// A real phone: it goes back to its pool.
    GivenBack,
}

impl Closing {
    /// What it does to the device, for whoever is about to.
    pub fn in_words(self) -> &'static str {
        match self {
            Self::Deleted => "deletes everything on it",
            Self::ShutDown => "shuts it down and leaves on it what is there",
            Self::LeftRunning => "leaves it running on its machine",
            Self::GivenBack => "gives the phone back to its pool",
        }
    }
}

/// Whether a source has devices of one platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PlatformThere {
    /// `ios` or `android`.
    pub platform: String,
    /// What it lacks for them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
}

/// What a look at a source found.
#[derive(Debug, Default)]
pub struct Checked {
    /// How many models it can lend, where that can be told without a trace.
    pub models: usize,
    pub platforms: Vec<PlatformThere>,
}

/// The live picture of a device, piece by piece. Each source brings it into
/// Simlock's frames: see [`crate::frames`].
pub enum Picture {
    Http(Response),
    Pieces(mpsc::Receiver<Result<Vec<u8>, String>>),
}

impl Picture {
    /// `None` when it is over.
    pub async fn piece(&mut self) -> Result<Option<Vec<u8>>, String> {
        match self {
            Self::Http(answer) => match answer.chunk().await {
                Ok(piece) => Ok(piece.map(|p| p.to_vec())),
                Err(_) => Err("the picture broke off".into()),
            },
            Self::Pieces(pieces) => pieces.recv().await.transpose(),
        }
    }
}

/// A device's input line, and how what goes over it is written.
pub struct Input {
    pub socket: Socket,
    pub speaks: Speaks,
    /// The screen's size, where the line itself doesn't tell it.
    pub screen: Option<watch::Receiver<Screen>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaks {
    /// Simlock's and serve-sim's: a tag and JSON.
    ServeSim,
    /// serve-emu's: JSON, with Android's own keys, and text as text.
    ServeEmu,
}

/// How far a wish for a device is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// Waiting for a free device; the place in line, if the source says so.
    Queued(Option<u32>),
    /// It is being made or started.
    Preparing,
    Granted(Lease),
    Failed(Failure),
    Cancelled,
}

pub(crate) fn other(why: impl Into<String>) -> Failure {
    Failure::Other(why.into())
}

/// A source that was reached with what the settings say of it.
pub enum Source {
    /// A Simlock pool.
    Pool(Pool),
    /// A machine over SSH.
    Machine(Arc<Machine>),
    /// Cloud simulators of an Expo account.
    Expo(Expo),
}

/// How a device's picture gets to the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Shows {
    /// Through this worker: `devices::watch`.
    Frames,
    /// Straight to the browser: `devices::webrtc::offer`.
    WebRtc,
}

/// The same question to whichever it is.
macro_rules! ask {
    ($source:expr, $it:ident => $answer:expr) => {
        match $source {
            Source::Pool($it) => $answer,
            Source::Machine($it) => $answer,
            Source::Expo($it) => $answer,
        }
    };
}

impl Source {
    /// Whether opening one costs money. Then only a person's click does.
    pub fn costs(&self) -> bool {
        match self {
            Self::Pool(_) | Self::Machine(_) => false,
            Self::Expo(_) => true,
        }
    }

    /// The settings of one that costs money, as it was reached with them.
    pub fn paid(&self) -> Option<&ExpoConfig> {
        match self {
            Self::Pool(_) | Self::Machine(_) => None,
            Self::Expo(expo) => Some(expo.config()),
        }
    }

    /// Whether this is the token it works with.
    pub fn has(&self, token: &Token) -> bool {
        match self {
            Self::Pool(pool) => pool.has(token),
            Self::Expo(expo) => expo.has(token),
            // The person's own SSH keys let us in.
            Self::Machine(_) => false,
        }
    }

    /// The person calls it something else now.
    pub fn rename(&self, name: &str) {
        match self {
            // They are reached anew.
            Self::Pool(_) | Self::Expo(_) => {}
            Self::Machine(machine) => machine.rename(name),
        }
    }

    /// It isn't in the settings any more, or not like this. What it still has
    /// of ours goes back first.
    pub fn retire(&self) {
        match self {
            Self::Pool(_) | Self::Expo(_) => {}
            Self::Machine(machine) => machine.clone().retire(),
        }
    }

    /// It is in the settings again, as it was.
    pub fn stay(&self) {
        match self {
            Self::Pool(_) | Self::Expo(_) => {}
            Self::Machine(machine) => machine.stay(),
        }
    }

    /// What the source calls this device among its own, if it has its own: the
    /// `id` of its model. `lease` is what we called it.
    pub fn there(&self, lease: &str) -> Option<String> {
        match self {
            Self::Pool(_) | Self::Expo(_) => None,
            Self::Machine(machine) => machine.home_of(lease),
        }
    }

    /// Whether it lost the way to its devices, and looks for it.
    pub fn is_reconnecting(&self) -> bool {
        match self {
            Self::Pool(_) | Self::Expo(_) => false,
            Self::Machine(machine) => machine.is_reconnecting(),
        }
    }

    /// What closing this device does to it. `lease` is what we called it.
    /// `device`: its id here, `lease`: the source's.
    pub fn closing(&self, device: &str, lease: &str) -> Closing {
        match self {
            Self::Pool(_) if is_a_phone(device) => Closing::GivenBack,
            Self::Pool(_) | Self::Expo(_) => Closing::Deleted,
            Self::Machine(machine) => machine.closing(lease),
        }
    }

    pub fn shows(&self) -> Shows {
        match self {
            Self::Pool(_) | Self::Machine(_) => Shows::Frames,
            Self::Expo(_) => Shows::WebRtc,
        }
    }

    /// How long after it was opened a device ends by itself, if its source has
    /// such a limit.
    pub fn longest(&self, lease: &str) -> Option<Duration> {
        match self {
            Self::Pool(_) | Self::Machine(_) => None,
            Self::Expo(expo) => Some(expo.longest(lease)),
        }
    }

    /// For a person in the settings: whether it can be used. Changes nothing
    /// there.
    pub async fn check(&self) -> Result<Checked, Failure> {
        Ok(match self {
            Self::Pool(_) | Self::Expo(_) => Checked {
                models: self.models().await?.len(),
                ..Checked::default()
            },
            Self::Machine(machine) => Checked {
                platforms: machine.check().await?,
                ..Checked::default()
            },
        })
    }

    /// Why a device is gone that nobody here closed.
    pub fn over(&self) -> &'static str {
        match self {
            Self::Pool(_) => "the pool ended the lease",
            Self::Machine(_) => {
                "it was shut down on its machine, or nobody used it for half an hour"
            }
            Self::Expo(_) => "Expo ended the session",
        }
    }

    /// What can be opened there.
    pub async fn models(&self) -> Result<Vec<Model>, Failure> {
        ask!(self, it => it.models().await)
    }

    /// Ask for a device. `name` is what its lease is to be called; asked twice
    /// with the same one, it is one wish.
    pub async fn ask(&self, model: &Model, label: &str, name: &str) -> Result<String, Failure> {
        match self {
            Self::Pool(pool) => pool.ask(model, name).await,
            Self::Machine(machine) => machine.ask(model, label, name).await,
            Self::Expo(expo) => expo.ask(model, name, true).await,
        }
    }

    /// Ask again for one of before a restart. Where one costs money, nothing is
    /// started by that: it is only looked for.
    pub async fn ask_again(
        &self,
        model: &Model,
        label: &str,
        name: &str,
    ) -> Result<String, Failure> {
        match self {
            Self::Expo(expo) => expo.ask(model, name, false).await,
            _ => self.ask(model, label, name).await,
        }
    }

    /// How far a wish is. With `wait` it answers when something changed, or
    /// after a while.
    pub async fn progress(&self, request: &str, wait: bool) -> Result<Progress, Failure> {
        ask!(self, it => it.progress(request, wait).await)
    }

    /// Stop waiting. False when it is too late: then the device has to be given
    /// back once it is there.
    pub async fn cancel(&self, request: &str) -> Result<bool, Failure> {
        match self {
            Self::Pool(pool) => pool.cancel(request).await,
            Self::Machine(machine) => Ok(machine.cancel(request)),
            Self::Expo(expo) => expo.cancel(request).await,
        }
    }

    /// Somebody still uses it.
    pub async fn renew(&self, lease: &str) -> Result<(), Failure> {
        ask!(self, it => it.renew(lease).await)
    }

    /// Give a device back.
    pub async fn release(&self, lease: &str) -> Result<(), Failure> {
        ask!(self, it => it.release(lease).await)
    }

    /// The ids of the leases we hold there: after a restart, those of before.
    pub async fn held(&self) -> Result<Vec<String>, Failure> {
        match self {
            Self::Pool(pool) => pool.held().await,
            Self::Machine(machine) => Ok(machine.held()),
            Self::Expo(expo) => expo.held().await,
        }
    }

    pub async fn lease(&self, lease: &str) -> Result<Lease, Failure> {
        ask!(self, it => it.lease(lease).await)
    }

    /// Do one of the few fixed things on a device, and what came of it.
    pub async fn run(
        &self,
        lease: &str,
        platform: Platform,
        what: Do<'_>,
    ) -> Result<Vec<u8>, Failure> {
        ask!(self, it => it.exec(lease, platform, what).await)
    }

    /// A device's picture as it changes, for as long as it is read.
    pub async fn picture(&self, lease: &str) -> Result<Picture, Failure> {
        match self {
            Self::Pool(pool) => pool.stream(lease).await.map(Picture::Http),
            Self::Machine(machine) => machine.picture(lease).await,
            Self::Expo(_) => Err(other(
                "this device's picture goes from Expo straight to the browser: see \
                 devices::webrtc::offer, or take a devices::screenshot",
            )),
        }
    }

    pub async fn input(&self, lease: &str) -> Result<Input, Failure> {
        match self {
            Self::Pool(pool) => pool.input(lease).await.map(|socket| Input {
                socket,
                speaks: Speaks::ServeSim,
                screen: None,
            }),
            Self::Machine(machine) => machine.input(lease).await,
            Self::Expo(expo) => expo.input(lease).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_not_printed() {
        let token = Token::new(" slk_secret\n".into());
        assert_eq!(token.0, "slk_secret");
        assert!(!format!("{token:?}").contains("slk"));
    }
}
