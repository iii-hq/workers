//! What Slack says of a thing that is to be followed: whether it can be read,
//! and whether anything new can still come.

use serde_json::json;

use super::rules::says_archived;
use super::types::Thing;
use crate::clients::slack::{Credentials, Route, credentials};
use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::messages::ask::{Refusal, ask};
use crate::messages::reading::{HISTORY, REPLIES, is_deleted};

const INFO: &str = "conversations.info";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// It can be followed, as far as Slack says.
    Open {
        /// When the token may read it.
        channel_name: Option<String>,
    },
    /// The channel is archived or the thread deleted: which, in words.
    Done(String),
    /// It can be read. Slack does not say whether it is archived, whose history
    /// can be read too, and why not.
    Readable(String),
    /// Slack gave no answer to go by, and why not. The first read shows more.
    Unclear(String),
}

/// What reading one message shows.
#[derive(PartialEq, Eq)]
enum Glimpse {
    Readable,
    /// The newest line of the channel says that it was archived.
    Archived,
    /// The thread's first message is deleted.
    Deleted,
}

fn archived(channel: &str) -> Standing {
    Standing::Done(format!("{channel} is archived, nobody can write there"))
}

/// Asks Slack about the channel, or says why nobody may follow it. With
/// `closely` it also reads one message: whether the thread is still there, and
/// whether the token can read, only that shows for sure. Where the bot gets no
/// clear answer, the person's token may get one.
pub async fn of(
    deps: &Deps,
    cfg: &WorkerConfig,
    thing: &Thing,
    as_person: bool,
    closely: bool,
) -> Result<Standing, String> {
    let Some(channel) = &thing.channel else {
        return Ok(Standing::Open { channel_name: None });
    };
    let ws = cfg.workspace(Some(&thing.workspace))?;
    let (mut unreadable, mut unsure) = (None, None);
    for (use_user_token, configured) in [(false, ws.has_bot()), (true, ws.has_user() && as_person)]
    {
        if !configured {
            continue;
        }
        let route = Route {
            workspace: Some(thing.workspace.clone()),
            use_user_token,
        };
        let creds = credentials(deps, INFO, &route)
            .await
            .map_err(|e| e.to_string())?;
        let standing = match ask(deps, &creds, INFO, &json!({ "channel": channel })).await {
            Ok(info) if info["channel"]["is_archived"] == true => {
                return Ok(archived(channel));
            }
            // Slack tells a bot of any public channel, and lets it read only
            // those it is in. A person reads them all.
            Ok(info) if !use_user_token && info["channel"]["is_member"] == false => {
                unreadable = Some("not_in_channel".to_string());
                continue;
            }
            Ok(info) => Standing::Open {
                channel_name: info["channel"]["name"].as_str().map(str::to_string),
            },
            Err(Refusal::Refused(code)) if code == "channel_not_found" => {
                unreadable = Some(code);
                continue;
            }
            // Not a no: a token without the scope to ask may still read.
            Err(why) => Standing::Unclear(why.to_string()),
        };
        let standing = if closely {
            match read_one(deps, &creds, channel, thing.thread_ts.as_deref()).await {
                Ok(Glimpse::Deleted) => {
                    Standing::Done("the first message of the thread is deleted".into())
                }
                Ok(glimpse) => match standing {
                    Standing::Unclear(_) if glimpse == Glimpse::Archived => archived(channel),
                    Standing::Unclear(why) => Standing::Readable(why),
                    clear => clear,
                },
                Err(why) if why.is_about_access() => {
                    unreadable = Some(why.to_string());
                    continue;
                }
                Err(why) => Standing::Unclear(why.to_string()),
            }
        } else {
            standing
        };
        match standing {
            Standing::Unclear(_) | Standing::Readable(_) => {
                unsure.get_or_insert(standing);
            }
            clear => return Ok(clear),
        }
    }
    if let Some(standing) = unsure {
        return Ok(standing);
    }
    let Some(code) = unreadable else {
        return Ok(Standing::Open { channel_name: None });
    };
    if as_person {
        return Err(format!(
            "{channel}: {code}; no configured token of workspace {} can read it",
            thing.workspace
        ));
    }
    let or = match ws.has_user() {
        true => {
            "say use_user_token: true to follow it as the person whose user token is configured"
        }
        false => "configure a user_token and say use_user_token: true to follow it as that person",
    };
    Err(format!(
        "the bot cannot read {channel} ({code}): invite it there, or {or}"
    ))
}

/// Reads the newest message of the channel, or the first of the thread.
async fn read_one(
    deps: &Deps,
    creds: &Credentials,
    channel: &str,
    thread_ts: Option<&str>,
) -> Result<Glimpse, Refusal> {
    let Some(thread_ts) = thread_ts else {
        let params = json!({ "channel": channel, "limit": 1 });
        let answer = ask(deps, creds, HISTORY, &params).await?;
        return Ok(
            match says_archived(answer["messages"][0]["subtype"].as_str()) {
                true => Glimpse::Archived,
                false => Glimpse::Readable,
            },
        );
    };
    let params = json!({ "channel": channel, "ts": thread_ts, "limit": 1 });
    let deleted = match ask(deps, creds, REPLIES, &params).await {
        Ok(answer) => {
            let page = answer["messages"].as_array();
            page.is_some_and(|page| is_deleted(thread_ts, page))
        }
        Err(Refusal::Refused(code)) if code == "thread_not_found" => true,
        Err(why) => return Err(why),
    };
    Ok(match deleted {
        true => Glimpse::Deleted,
        false => Glimpse::Readable,
    })
}
