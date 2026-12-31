//! `computer::snapshots::*` — how a console page gets the SnapShots a person
//! took (see [`crate::snapshots`]). For the person's own pages: an agent gets
//! a SnapShot with the message they send, and is refused here.

use base64::Engine as _;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::invalid;
use crate::journal::Conversation;
use crate::snapshots::shelf::Shelf;

/// Most bytes one `read` hands out: a frame of the engine's socket.
const MAX_READ: u64 = 1024 * 1024;

/// Workers that call whatever function somebody else names, in their own name:
/// their call says nothing of who asked. `*` ends a name that goes on. The same
/// as in `iii-cloud/src/power.rs`, which says of each why.
const RELAYS: [&str; 12] = [
    "queue",
    "iii-queue",
    "sandbox-code-runner*",
    "code-runner",
    "fp",
    "harness",
    "mcp-server",
    "bridge",
    "mesh*",
    "http",
    "workflow",
    "cron",
];

/// A worker's name can say what it came through (`rbac-proxy:<session>:<name>`)
/// or what runs in it (`sandbox-code-runner:run`): any part of it counts.
fn is_relay(worker: &str) -> bool {
    worker.split(':').any(|part| {
        RELAYS.iter().any(|relay| match relay.strip_suffix('*') {
            Some(start) => part.starts_with(start),
            None => part == *relay,
        })
    })
}

fn for_people() -> Result<(), Error> {
    let own = || {
        Err(invalid(
            "a SnapShot is the person's own until they send it: take a computer::screenshot",
        ))
    };
    if Conversation::calling().is_some() {
        return own();
    }
    let Some(call) = iii_sdk::current_invocation() else {
        return Ok(());
    };
    let worker = call.caller.and_then(|caller| caller.worker_name);
    let worker = worker.unwrap_or_default();
    // Through an observer it is asked for whoever made that one.
    if call.activation.is_some() || is_relay(&worker) {
        return own();
    }
    if worker.trim().is_empty() {
        // A connection has no name in its first moments. A page asks again.
        return Err(invalid(
            "iii doesn't say who asks for a SnapShot; ask again in a moment",
        ));
    }
    Ok(())
}

fn gone() -> Error {
    Error::Remote {
        code: "not_found".to_string(),
        message: "this SnapShot is gone, or another page has it".to_string(),
        stacktrace: None,
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct WaitingInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct WaitingOutput {
    /// The ids of those no page has yet, the oldest first.
    pub ids: Vec<String>,
}

pub fn waiting(shelf: &Shelf) -> Result<WaitingOutput, Error> {
    for_people()?;
    Ok(WaitingOutput {
        ids: shelf.waiting(),
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ClaimInput {
    pub id: String,
    /// How long ago the person last used the asking page (ms). The page used
    /// last gets it; one never used leaves this out.
    #[serde(default)]
    pub used_ms_ago: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ClaimOutput {
    /// The SnapShot, if the asking page gets it. It has a minute from one read
    /// to the next, and to say `computer::snapshots::done`.
    pub snapshot: Option<Claimed>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Claimed {
    /// What `computer::snapshots::read` asks for: this page has it, no other.
    pub claim: u64,
    pub app: String,
    /// The window's title. Can be empty.
    pub title: String,
    pub mime: String,
    /// Bytes of the picture (`computer::snapshots::read`).
    pub size: u64,
    /// What the window says, if the person wants that too.
    pub text: Option<String>,
}

pub async fn claim(shelf: &Shelf, req: ClaimInput) -> Result<ClaimOutput, Error> {
    for_people()?;
    let shot = shelf
        .claim(&req.id, req.used_ms_ago.unwrap_or(u64::MAX))
        .await;
    Ok(ClaimOutput {
        snapshot: shot.map(|(claim, shot)| Claimed {
            claim,
            app: shot.app.clone(),
            title: shot.title.clone(),
            mime: shot.picture.mime.to_string(),
            size: shot.picture.bytes.len() as u64,
            text: shot.text.clone(),
        }),
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadInput {
    pub id: String,
    /// From the answer of `computer::snapshots::claim`.
    pub claim: u64,
    /// First byte wanted. Default 0.
    #[serde(default)]
    pub offset: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReadOutput {
    /// The picture's bytes from there on, at most 1 MiB of them, in base64.
    pub data: String,
}

pub fn read(shelf: &Shelf, req: ReadInput) -> Result<ReadOutput, Error> {
    for_people()?;
    let shot = shelf.read(&req.id, req.claim).ok_or_else(gone)?;
    let bytes = &shot.picture.bytes;
    let size = bytes.len() as u64;
    let from = req.offset.unwrap_or(0).min(size);
    let to = from.saturating_add(MAX_READ).min(size);
    Ok(ReadOutput {
        data: base64::engine::general_purpose::STANDARD.encode(&bytes[from as usize..to as usize]),
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DoneInput {
    pub id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DoneOutput {
    /// False when it was gone already.
    pub forgotten: bool,
}

pub fn done(shelf: &Shelf, req: DoneInput) -> Result<DoneOutput, Error> {
    for_people()?;
    Ok(DoneOutput {
        forgotten: shelf.done(&req.id),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshots::shelf::{Picture, SnapShot};
    use crate::test_support::as_conversation;

    fn with_one(bytes: Vec<u8>) -> (Shelf, String) {
        let shelf = Shelf::default();
        let id = shelf.add(SnapShot {
            app: "Notes".to_string(),
            title: "Shopping".to_string(),
            picture: Picture {
                bytes,
                mime: "image/png",
            },
            text: Some("Bread".to_string()),
        });
        (shelf, id)
    }

    fn asking(id: &str) -> ClaimInput {
        ClaimInput {
            id: id.to_string(),
            used_ms_ago: None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_claims_it_reads_it_in_parts_and_is_done() {
        let bytes: Vec<u8> = (0..MAX_READ + 10).map(|i| i as u8).collect();
        let (shelf, id) = with_one(bytes.clone());
        assert_eq!(waiting(&shelf).unwrap().ids, vec![id.clone()]);
        let read_from = |claim, offset| {
            read(
                &shelf,
                ReadInput {
                    id: id.clone(),
                    claim,
                    offset: Some(offset),
                },
            )
        };
        assert!(read_from(0, 0).is_err(), "claim it first");
        let claimed = claim(&shelf, asking(&id)).await.unwrap().snapshot.unwrap();
        assert_eq!(
            (claimed.app.as_str(), claimed.size),
            ("Notes", MAX_READ + 10)
        );
        assert_eq!(claimed.text.as_deref(), Some("Bread"));
        let mut got = Vec::new();
        while (got.len() as u64) < claimed.size {
            let part = read_from(claimed.claim, got.len() as u64).unwrap().data;
            got.extend(
                base64::engine::general_purpose::STANDARD
                    .decode(part)
                    .unwrap(),
            );
        }
        assert_eq!(got, bytes);
        assert!(read_from(claimed.claim, u64::MAX).unwrap().data.is_empty());
        assert!(
            done(&shelf, DoneInput { id: id.clone() })
                .unwrap()
                .forgotten
        );
        assert!(read_from(claimed.claim, 0).is_err());
        let again = claim(&shelf, asking(&id)).await.unwrap();
        assert!(again.snapshot.is_none());
    }

    #[test]
    fn a_worker_that_calls_for_an_agent_is_told_from_a_page() {
        for name in [
            "fp",
            "code-runner",
            "sandbox-code-runner:run",
            "rbac-proxy:laptop::mcp-server",
            "mesh-node-2",
        ] {
            assert!(is_relay(name), "{name}");
        }
        for name in ["browser:4f2c", "ade", "harness-tui", "my-queue", ""] {
            assert!(!is_relay(name), "{name}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_agent_gets_none_of_it() {
        let (shelf, id) = with_one(vec![1]);
        as_conversation("s1", async {
            assert!(waiting(&shelf).is_err());
            assert!(claim(&shelf, asking(&id)).await.is_err());
            let from_start = ReadInput {
                id: id.clone(),
                claim: 0,
                offset: None,
            };
            assert!(read(&shelf, from_start).is_err());
            assert!(done(&shelf, DoneInput { id: id.clone() }).is_err());
        })
        .await;
        assert_eq!(shelf.waiting(), vec![id]);
    }
}
