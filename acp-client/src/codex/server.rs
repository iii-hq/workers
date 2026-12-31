//! The start of a connection: who is on the other end, and whether this
//! worker can work with it.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use super::peer::{Peer, PeerError};

/// How `codex` is started. An unsubscribed thread closes at once, which is
/// the only way to give a loaded one another configuration, and frees it for
/// another Codex.
pub const ARGS: [&str; 3] = ["app-server", "-c", "thread_unload_delay_secs=0"];

/// The oldest Codex whose app server this worker was written for; an older
/// one runs through the ACP adapter.
pub const OLDEST: Version = Version(0, 156, 0);

const HANDSHAKE_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// `0.179.0`; `None` for a prerelease or a build of one's own (`0.0.0`),
    /// which say nothing certain.
    pub fn parse(text: &str) -> Option<Version> {
        let mut parts = text.split('.').map(|part| part.parse().ok());
        let version = Version(parts.next()??, parts.next()??, parts.next()??);
        let is_release = parts.next().is_none() && version != Version(0, 0, 0);
        is_release.then_some(version)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The Codex on a connection.
#[derive(Debug, Clone, PartialEq)]
pub struct Server {
    /// `None` for a build whose version says nothing certain.
    pub version: Option<Version>,
    /// The `CODEX_HOME` it works in.
    pub home: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OpenError {
    TooOld(Version),
    /// It answered without the version every Codex gives.
    Nameless,
    Peer(PeerError),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooOld(version) => write!(
                f,
                "Codex {version} is too old for its app server here: it takes {OLDEST} or newer."
            ),
            Self::Nameless => f.write_str(
                "The `codex` that was started doesn't say which version it is (none in the `userAgent` of its answer). Check that it is the Codex CLI, or install it again.",
            ),
            Self::Peer(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// Shakes hands. Codex takes no second `initialize` on a connection, so this
/// is called once for each.
pub async fn open(peer: &Peer) -> Result<Server, OpenError> {
    let hello = json!({
        "clientInfo": {"name": "iii", "title": "iii", "version": env!("CARGO_PKG_VERSION")},
        // Without it Codex refuses background terminals, a thread's settings
        // and context beside a message.
        "capabilities": {"experimentalApi": true},
    });
    let server = peer
        .request("initialize", hello, HANDSHAKE_LIMIT)
        .await
        .map_err(OpenError::Peer)?;
    let version = version_of(&server).ok_or(OpenError::Nameless)?;
    let server = Server {
        version: Version::parse(version),
        home: server["codexHome"].as_str().map(PathBuf::from),
    };
    if let Some(version) = server.version.filter(|version| *version < OLDEST) {
        return Err(OpenError::TooOld(version));
    }
    peer.notify("initialized").map_err(OpenError::Peer)?;
    Ok(server)
}

/// `iii/0.179.0 (Linux; x86_64) …`: the client's name, then Codex's version.
/// In a build of one's own it can be any text, but it is there.
fn version_of(server: &Value) -> Option<&str> {
    let agent = server["userAgent"].as_str()?;
    let (_, rest) = agent.split_once('/')?;
    // Right after the slash, so that a missing one isn't the next word.
    rest.split(char::is_whitespace)
        .next()
        .filter(|version| !version.is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::models::tests::recorded;
    use super::super::peer::MAX_LINE_BYTES;
    use super::super::peer::tests::connect;
    use super::*;

    async fn opened(answer: Value) -> (Result<Server, OpenError>, Option<Value>) {
        let (peer, _events, mut codex) = connect(MAX_LINE_BYTES);
        let (server, hello) = tokio::join!(open(&peer), async {
            let hello = codex.next().await;
            codex
                .send(json!({"id": hello["id"], "result": answer}))
                .await;
            hello
        });
        assert_eq!(hello["method"], "initialize");
        assert_eq!(hello["params"]["capabilities"]["experimentalApi"], true);
        let then = match server.is_ok() {
            true => Some(codex.next().await),
            false => None,
        };
        (server, then)
    }

    #[tokio::test]
    async fn a_recorded_codex_is_known_by_its_version_and_home() {
        let (server, then) = opened(recorded()["initialize"].clone()).await;
        let expected = Server {
            version: Some(Version(0, 179, 0)),
            home: Some("/made/up/.codex".into()),
        };
        assert_eq!(server, Ok(expected));
        assert_eq!(then, Some(json!({"method": "initialized"})));
    }

    #[tokio::test]
    async fn one_that_is_too_old_is_refused_and_a_build_of_ones_own_is_not() {
        let agent = |version: &str| json!({"userAgent": format!("iii/{version} (Linux)")});
        let (old, _) = opened(agent("0.155.9")).await;
        assert_eq!(old, Err(OpenError::TooOld(Version(0, 155, 9))));
        for (version, known) in [
            ("0.156.0", Some(Version(0, 156, 0))),
            ("1.0.0", Some(Version(1, 0, 0))),
            ("0.180.0-alpha.3", None),
            ("0.0.0", None),
            ("dev", None),
        ] {
            let (server, _) = opened(agent(version)).await;
            assert_eq!(server.unwrap().version, known, "{version}");
        }
    }

    #[tokio::test]
    async fn an_answer_without_a_version_is_refused() {
        for answer in [
            json!({}),
            Value::Null,
            json!("codex"),
            json!({"userAgent": null}),
            json!({"userAgent": ""}),
            json!({"userAgent": "something else"}),
            json!({"userAgent": "iii/ (Linux)"}),
        ] {
            let (server, _) = opened(answer.clone()).await;
            assert_eq!(server, Err(OpenError::Nameless), "{answer}");
        }
        assert!(OpenError::Nameless.to_string().contains("userAgent"));
    }
}
