//! Reads a folder for its watches: which of the messages that arrived since
//! each one's position it looks for.

use anyhow::{Result, anyhow};
use async_trait::async_trait;
use dashmap::DashMap;
use iii_sdk::errors::Error;
use lettre::message::Mailbox;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::Instant;

use super::event::{Kind, WatchedMail};
use super::lost::Lost;
use super::mail::{self, Origin};
use super::record::{Found, Position, Target};
use crate::config::{AccountConfig, Limits};
use crate::configuration::ConfigCell;
use crate::provider::imap::{ImapPool, fetch, idle};

/// Newest UIDs a reply's watch starts with: a delivery report comes within
/// seconds of the mail, often before anybody watches for the reply.
const LOOK_BACK: u32 = 20;
/// Most messages a reply's watch starts with. Fewer than [`MAX_PER_LOOK`]: it
/// starts with all of them in one look.
const MAX_START: usize = 100;
/// Most messages one look reads; the next one reads on.
const MAX_PER_LOOK: usize = 200;
/// Longest one try may wait for the session, and then for each answer.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(120);
/// How long one look goes on reading; the next one reads on. Longer only for
/// the messages a reply's watch starts with.
const READING_TIME: Duration = Duration::from_secs(60);
/// A pooled session may have died since it was used last.
const TRIES: usize = 2;

/// An account's folder.
pub type Place = (String, String);

/// What one look has to find out for one watch.
#[derive(Debug, Clone)]
pub struct Ask {
    pub watch_id: String,
    pub target: Target,
    pub read: Option<Position>,
}

/// Why a folder could not be read, in this worker's error codes.
#[derive(Debug, Clone)]
pub struct Failure {
    pub code: String,
    pub message: String,
    /// Whether the server, or the configuration, said no. Otherwise it is away,
    /// slow or asks for time, which says nothing about the folder.
    pub refused: bool,
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        let message = error.to_string();
        Self {
            code: "E619".into(),
            refused: said_no(&message),
            message,
        }
    }
}

/// Whether `message` is of a `NO` or `BAD` that does not ask for time. Those
/// are the words of [`async_imap::error::Error`]; what follows is the server's,
/// and only some of it has a code (RFC 5530). What is before them may name the
/// folder.
fn said_no(message: &str) -> bool {
    let message = message.to_lowercase();
    let mut answers = ["no response: ", "bad response: "].into_iter();
    let Some(said) = answers.find_map(|words| Some(message.split_once(words)?.1)) else {
        return false;
    };
    let asks_for_time = [
        "unavailable",
        "inuse",
        "in use",
        "[limit]",
        "overquota",
        "serverbug",
        "throttl",
        "too many",
        "temporar",
        "try again",
        "later",
        "backoff",
    ];
    !asks_for_time.iter().any(|words| said.contains(words))
}

/// The IMAP server, or a stand-in in tests.
#[async_trait]
pub trait Folders: Send + Sync {
    /// What was found, by watch, and what ended the look early, if anything.
    async fn look(&self, place: &Place, asks: &[Ask]) -> (Vec<(String, Found)>, Option<Failure>);
    async fn limits(&self) -> Limits;
}

/// The configured accounts, over the sessions that `email::list` uses too.
pub struct ImapFolders {
    pool: Arc<ImapPool>,
    cell: ConfigCell,
    lost: DashMap<Place, Arc<Lost>>,
}

impl ImapFolders {
    pub fn new(pool: Arc<ImapPool>, cell: ConfigCell) -> Self {
        Self {
            pool,
            cell,
            lost: DashMap::new(),
        }
    }
}

#[async_trait]
impl Folders for ImapFolders {
    async fn look(&self, place: &Place, asks: &[Ask]) -> (Vec<(String, Found)>, Option<Failure>) {
        let (account, folder) = place;
        let own = match self.cell.read().await.accounts.get(account) {
            Some(account) => own_addresses(account),
            None => Vec::new(),
        };
        let lost = self.lost.entry(place.clone()).or_default().clone();
        let mut failure = None;
        for _ in 0..TRIES {
            // Another call may hold the session on a dead connection.
            let acquired =
                tokio::time::timeout(ANSWER_TIMEOUT, self.pool.acquire(account, folder)).await;
            let mut session = match acquired {
                Ok(Ok(session)) => session,
                Ok(Err(error)) => return (Vec::new(), Some(failure_of(&error))),
                Err(_) => {
                    let failure = Failure {
                        code: "E614".into(),
                        message: "no imap session became free in time".into(),
                        refused: false,
                    };
                    return (Vec::new(), Some(failure));
                }
            };
            let (found, ended) = read(session.session(), place, &own, asks, &lost).await;
            failure = ended.err().map(Failure::from);
            if failure.is_none() {
                return (found, None);
            }
            session.poison();
            if !found.is_empty() {
                return (found, failure);
            }
        }
        (Vec::new(), failure)
    }

    async fn limits(&self) -> Limits {
        self.cell.read().await.limits.clone()
    }
}

/// `{ code, message }` of an error this worker made.
fn failure_of(error: &Error) -> Failure {
    let body = match error {
        Error::Handler(body) => serde_json::from_str::<Value>(body).unwrap_or_default(),
        _ => Value::Null,
    };
    let field = |name: &str| body[name].as_str().map(str::to_string);
    let code = field("code").unwrap_or_else(|| "E614".into());
    let message = field("message").unwrap_or_else(|| error.to_string());
    let refused = match code.as_str() {
        // Not in the configuration, or no login that could be tried.
        "E600" | "E603" | "E607" | "E608" | "E613" | "E615" => true,
        _ => said_no(&message),
    };
    Failure {
        code,
        message,
        refused,
    }
}

/// The address in `Name <address>` or `address`, in lower case.
pub fn address(text: &str) -> Option<String> {
    let mailbox: Mailbox = text.trim().parse().ok()?;
    Some(mailbox.email.to_string().to_lowercase())
}

/// The addresses the account sends from.
fn own_addresses(account: &AccountConfig) -> Vec<String> {
    let imap = account
        .imap
        .as_ref()
        .and_then(|imap| imap.username.as_ref());
    let smtp = account
        .smtp
        .as_ref()
        .and_then(|smtp| smtp.username.as_ref());
    [Some(&account.from), imap, smtp]
        .into_iter()
        .flatten()
        .filter_map(|text| address(text))
        .collect()
}

/// Reads the folder for `asks`: a watch that has not read it yet starts at its
/// newest message, the others read on. Mail from one of `own` addresses is
/// nobody's news. What was found before an error counts. A message that cannot
/// be fetched is passed over as [`super::lost`] says.
pub async fn read<T>(
    session: &mut async_imap::Session<T>,
    place: &Place,
    own: &[String],
    asks: &[Ask],
    lost: &Lost,
) -> (Vec<(String, Found)>, Result<()>)
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let mut found = Vec::new();
    let ended = read_into(session, place, own, asks, lost, &mut found).await;
    (found, ended)
}

async fn in_time<R>(answer: impl Future<Output = Result<R>>) -> Result<R> {
    tokio::time::timeout(ANSWER_TIMEOUT, answer)
        .await
        .unwrap_or_else(|_| Err(anyhow!("the server did not answer in time")))
}

async fn read_into<T>(
    session: &mut async_imap::Session<T>,
    place: &Place,
    own: &[String],
    asks: &[Ask],
    lost: &Lost,
    found: &mut Vec<(String, Found)>,
) -> Result<()>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let newest = in_time(newest(session, &place.1)).await?;
    let mut uids = BTreeSet::new();
    // Where each watch reads on from; one that starts reads only the messages
    // in its `start`.
    let mut from = Vec::new();
    for ask in asks {
        // UIDs only grow: a position above the newest is another mailbox's.
        let same =
            |read: &Position| read.uid_validity == newest.uid_validity && read.uid <= newest.uid;
        let read_on = ask.read.filter(same).map(|read| read.uid);
        let mut start = Vec::new();
        if read_on.is_none()
            && let Target::Reply(id) = &ask.target
        {
            start = in_time(already_there(session, id, newest.uid)).await?;
            uids.extend(&start);
        }
        from.push((read_on, start));
    }
    let lowest = from.iter().filter_map(|(read_on, _)| *read_on).min();
    if let Some(lowest) = lowest.filter(|lowest| *lowest < newest.uid) {
        let above = in_time(uids_above(session, lowest)).await?;
        uids.extend(above.into_iter().filter(|uid| *uid <= newest.uid));
    }

    let mut news: Vec<Vec<WatchedMail>> = vec![Vec::new(); asks.len()];
    let mut read_to = None;
    let mut ended = Ok(());
    let mut all = uids.len() <= MAX_PER_LOOK;
    let last = uids.last().copied().unwrap_or(0);
    let mut other_read = false;
    let starts = from.iter().any(|(_, start)| !start.is_empty());
    let began = Instant::now();
    for uid in uids.into_iter().take(MAX_PER_LOOK) {
        if !starts && began.elapsed() > READING_TIME {
            all = false;
            break;
        }
        let message = (newest.uid_validity, uid);
        if lost.given_up(message) {
            tracing::warn!(account = %place.0, folder = %place.1, uid, "a message could not be read; the watches pass over it");
            read_to = Some(uid);
            continue;
        }
        if lost.has_failed(message) && !other_read && last > uid {
            // Is it this message, or does the server send none now?
            match in_time(mail::headers(session, last)).await {
                Ok(headers) => other_read = headers.is_some(),
                Err(error) => {
                    ended = Err(error);
                    break;
                }
            }
        }
        let wanted: Vec<usize> = (0..from.len())
            .filter(|at| match &from[*at] {
                (Some(read_on), _) => uid > *read_on,
                (None, start) => start.contains(&uid),
            })
            .collect();
        let targets: Vec<&Target> = wanted.iter().map(|at| &asks[*at].target).collect();
        match in_time(kinds(session, uid, own, &targets)).await {
            Ok(kinds) => {
                lost.read(message);
                other_read |= !targets.is_empty();
                for (at, kind) in wanted.into_iter().zip(kinds) {
                    let id = &asks[at].watch_id;
                    news[at].extend(kind.map(|kind| WatchedMail::new(id, place, message, kind)));
                }
                read_to = Some(uid);
            }
            Err(error) => {
                lost.failed(message, other_read);
                ended = Err(error);
                break;
            }
        }
    }
    for ((ask, (read_on, start)), news) in asks.iter().zip(from).zip(news) {
        // One that starts with nothing to read is at the newest already.
        let started = read_on.is_none() && start.is_empty();
        let caught_up = started || (ended.is_ok() && all);
        let uid = if caught_up {
            newest.uid
        } else if let (Some(read_on), Some(read_to)) = (read_on, read_to) {
            read_on.max(read_to)
        } else {
            // Nothing read for it, or it starts over at the next look.
            continue;
        };
        let read = Position {
            uid_validity: newest.uid_validity,
            uid,
        };
        let watched = Found {
            read,
            news,
            caught_up,
        };
        found.push((ask.watch_id.clone(), watched));
    }
    ended
}

/// Where the folder ends now.
async fn newest<T>(session: &mut async_imap::Session<T>, folder: &str) -> Result<Position>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let mailbox = session
        .select(folder)
        .await
        .map_err(|e| anyhow!("imap SELECT failed: {e}"))?;
    if mailbox.uid_validity.is_none() || mailbox.uid_next.is_none() {
        // `select` takes a connection that just ended for an answer with
        // nothing in it, which would look like another folder.
        idle::still_there(session).await?;
    }
    let uid = match mailbox.uid_next {
        Some(uid_next) => uid_next.saturating_sub(1),
        // Some servers refuse a search of an empty folder.
        None if mailbox.exists == 0 => 0,
        None => uids_above(session, 0).await?.last().copied().unwrap_or(0),
    };
    Ok(Position {
        uid_validity: mailbox.uid_validity,
        uid,
    })
}

/// The UIDs above `uid`, oldest first. A search the server refuses says
/// nothing about the mail, so it is an error.
async fn uids_above<T>(session: &mut async_imap::Session<T>, uid: u32) -> Result<Vec<u32>>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    fetch::search_above(session, uid)
        .await?
        .map_err(|said| anyhow!("the search for mail got no response: {said}"))
}

/// The messages up to `newest` that may already answer the mail `id`: the ones
/// that name it, and the newest few.
async fn already_there<T>(
    session: &mut async_imap::Session<T>,
    id: &str,
    newest: u32,
) -> Result<Vec<u32>>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    if newest == 0 {
        // Some servers refuse a search of an empty folder.
        return Ok(Vec::new());
    }
    let query = format!("OR HEADER References \"{id}\" HEADER In-Reply-To \"{id}\"");
    let named = fetch::search(session, &query)
        .await?
        .map_err(|said| anyhow!("the search for replies got no response: {said}"))?;
    let mut uids = BTreeSet::from_iter(named);
    uids.extend(uids_above(session, newest.saturating_sub(LOOK_BACK)).await?);
    uids.retain(|uid| *uid <= newest);
    let older = uids.len().saturating_sub(MAX_START);
    Ok(uids.into_iter().skip(older).collect())
}

/// What the message `uid` is to each of `targets`.
async fn kinds<T>(
    session: &mut async_imap::Session<T>,
    uid: u32,
    own: &[String],
    targets: &[&Target],
) -> Result<Vec<Option<Kind>>>
where
    T: AsyncRead + AsyncWrite + Unpin + Debug + Send,
{
    let nothing = vec![None; targets.len()];
    if targets.is_empty() {
        return Ok(nothing);
    }
    let Some(headers) = mail::headers(session, uid).await? else {
        // Gone since the search, or the server refused, which its answer does
        // not say.
        if uids_above(session, uid.saturating_sub(1))
            .await?
            .contains(&uid)
        {
            return Err(anyhow!("the server sent no headers for uid {uid}"));
        }
        return Ok(nothing);
    };
    if own.contains(&headers.from) {
        return Ok(nothing);
    }
    let mut kinds: Vec<Option<Kind>> = targets.iter().map(|to| to.matches(&headers)).collect();
    let replies = targets.iter().any(|to| matches!(to, Target::Reply(_)));
    if headers.origin == Origin::Bounce && replies {
        // Many reports name the mail they are about only in their text.
        let report = mail::report(session, uid).await?;
        for (kind, target) in kinds.iter_mut().zip(targets) {
            if let Target::Reply(id) = target
                && report.contains(&format!("<{id}>"))
            {
                *kind = Some(Kind::Bounce);
            }
        }
    }
    Ok(kinds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_imap::error::Error as Imap;
    use serde_json::json;

    #[test]
    fn a_server_that_refuses_is_told_from_one_that_is_away() {
        let select = |error: Imap| Failure::from(anyhow!("imap SELECT failed: {error}")).refused;
        let info = |text: &str| format!("code: None, info: Some({text:?})");
        assert!(select(Imap::No(info("[NONEXISTENT] Unknown folder"))));
        assert!(select(Imap::Bad(info("Invalid arguments"))));
        for asks in [
            "[UNAVAILABLE] Try later",
            "[INUSE] Mailbox is locked",
            "[THROTTLED] Slow down",
            "[OVERQUOTA] Account exceeded its bandwidth",
            "Too many simultaneous connections",
            "Please try again",
        ] {
            assert!(!select(Imap::No(info(asks))), "{asks}");
        }
        assert!(!select(Imap::ConnectionLost));
        let later = "imap SELECT `Read later` failed";
        let gone = Imap::No(info("[NONEXISTENT] Unknown folder"));
        assert!(Failure::from(anyhow!("{later}: {gone}")).refused);

        let acquire = |code: &str, message: String| {
            let body = json!({ "code": code, "message": message }).to_string();
            failure_of(&Error::Handler(body)).refused
        };
        let login = Imap::No(info("[AUTHENTICATIONFAILED] Invalid credentials"));
        assert!(acquire("E616", format!("imap login failed for a: {login}")));
        assert!(!acquire("E616", "imap login timed out for a".into()));
        assert!(!acquire("E614", "imap connect failed".into()));
        assert!(!acquire("E606", "auth::get_token failed".into()));
        assert!(acquire("E600", "unknown account `a`".into()));
    }
}
