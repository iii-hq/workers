//! Who this worker is in a workspace: the user and the bot behind its tokens.
//! An agent writes through the same tokens, so their messages are its own.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use super::ask::{Refusal, ask};
use crate::clients::slack::{Route, credentials, identity};
use crate::config::WorkerConfig;
use crate::deps::Deps;

/// A `secret://` token may be rotated to another account.
const FRESH_FOR: Duration = Duration::from_secs(3600);
/// A token did not say whose it is.
const PARTIAL_FOR: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Own {
    pub users: BTreeSet<String>,
    pub bots: BTreeSet<String>,
    /// The bot's user, which the bridge answers for.
    pub bot_user: Option<String>,
    /// The person behind the user token, whom a message can be for.
    pub person: Option<String>,
    pub team_id: Option<String>,
    /// `https://acme.slack.com/`, which links to messages start with.
    pub url: Option<String>,
}

impl Own {
    pub fn wrote(&self, user: Option<&str>, bot_id: Option<&str>) -> bool {
        user.is_some_and(|user| self.users.contains(user))
            || bot_id.is_some_and(|bot| self.bots.contains(bot))
    }

    /// Fills in what a token that did not answer said before.
    fn keep(&mut self, before: &Self) {
        self.users.extend(before.users.iter().cloned());
        self.bots.extend(before.bots.iter().cloned());
        for (now, then) in [
            (&mut self.bot_user, &before.bot_user),
            (&mut self.person, &before.person),
            (&mut self.team_id, &before.team_id),
            (&mut self.url, &before.url),
        ] {
            if now.is_none() {
                now.clone_from(then);
            }
        }
    }

    /// Slack's link to a message. A reply's names its thread too.
    pub fn link(&self, channel: &str, ts: &str, thread_ts: Option<&str>) -> Option<String> {
        let root = self.url.as_deref()?.trim_end_matches('/');
        let mut link = format!("{root}/archives/{channel}/p{}", ts.replace('.', ""));
        if let Some(thread) = thread_ts.filter(|thread| *thread != ts) {
            link.push_str(&format!("?thread_ts={thread}&cid={channel}"));
        }
        Some(link)
    }
}

struct Known {
    tokens: [u8; 32],
    until: Instant,
    own: Arc<Own>,
}

#[derive(Default)]
pub struct OwnCache(Mutex<HashMap<String, Known>>);

impl OwnCache {
    /// Asks Slack once per token, and again after an hour or when the
    /// configured tokens change. Fails while a token that may work has never
    /// said whose it is: what is written through it would look like somebody
    /// else's.
    pub async fn of(
        &self,
        deps: &Deps,
        cfg: &WorkerConfig,
        workspace: &str,
    ) -> Result<Arc<Own>, Refusal> {
        let ws = cfg.workspace(Some(workspace)).map_err(Refusal::Down)?;
        let mut hash = Sha256::new();
        for part in [
            ws.api_base_url,
            ws.bot_token.unwrap_or(""),
            ws.user_token.unwrap_or(""),
        ] {
            hash.update(part.as_bytes());
            hash.update([0]);
        }
        let tokens: [u8; 32] = hash.finalize().into();

        let mut cache = self.0.lock().await;
        let known = cache.get(workspace).filter(|known| known.tokens == tokens);
        if let Some(known) = known.filter(|known| Instant::now() < known.until) {
            return Ok(known.own.clone());
        }
        let mut own = Own::default();
        let (mut answered, mut silent) = (false, false);
        let mut failure: Option<Refusal> = None;
        for (use_user_token, configured, token) in [
            (false, ws.has_bot(), ws.bot_token),
            (true, ws.has_user(), ws.user_token),
        ] {
            if !configured {
                continue;
            }
            let route = Route {
                workspace: Some(workspace.to_string()),
                use_user_token,
            };
            let creds = match credentials(deps, "auth.test", &route).await {
                Ok(creds) => creds,
                // Nobody can write with a token that cannot be read either,
                // unless the secrets worker only has to start first.
                Err(e) => {
                    silent |= token.is_some_and(|token| deps.secrets.is_unanswered(token));
                    failure = Some(Refusal::Down(e.to_string()));
                    continue;
                }
            };
            match ask(deps, &creds, "auth.test", &json!({})).await {
                Ok(answer) => {
                    answered = true;
                    let id = identity(&answer);
                    if use_user_token {
                        own.person.clone_from(&id.user_id);
                    } else {
                        own.bot_user.clone_from(&id.user_id);
                    }
                    own.users.extend(id.user_id);
                    own.bots.extend(id.bot_id);
                    own.team_id = own.team_id.or(id.team_id);
                    own.url = own.url.or(id.url);
                }
                Err(refusal) => {
                    silent |= !matches!(refusal, Refusal::Refused(_));
                    failure = Some(refusal);
                }
            }
        }
        match known {
            Some(known) if failure.is_some() => own.keep(&known.own),
            None if silent || !answered => {
                let none = || Refusal::Down("no Slack token configured".into());
                return Err(failure.unwrap_or_else(none));
            }
            _ => {}
        }
        if let Some(why) = &failure {
            tracing::warn!(error = %why, workspace, "a Slack token did not say whose it is");
        }
        let fresh = if failure.is_some() {
            PARTIAL_FOR
        } else {
            FRESH_FOR
        };
        let own = Arc::new(own);
        cache.insert(
            workspace.to_string(),
            Known {
                tokens,
                until: Instant::now() + fresh,
                own: own.clone(),
            },
        );
        Ok(own)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_the_ones_slack_makes() {
        let own = Own {
            url: Some("https://acme.slack.com/".into()),
            ..Own::default()
        };
        assert_eq!(
            own.link("C1", "1700000001.000200", None).unwrap(),
            "https://acme.slack.com/archives/C1/p1700000001000200"
        );
        assert_eq!(
            own.link("C1", "1700000001.000200", Some("1700000000.000100"))
                .unwrap(),
            "https://acme.slack.com/archives/C1/p1700000001000200?thread_ts=1700000000.000100&cid=C1"
        );
        assert_eq!(Own::default().link("C1", "1.2", None), None);
    }

    #[test]
    fn a_token_that_does_not_answer_keeps_what_it_said_before() {
        let before = Own {
            users: ["UBOT".to_string(), "UME".to_string()].into(),
            bots: ["BBOT".to_string()].into(),
            bot_user: Some("UBOT".into()),
            person: Some("UME".into()),
            ..Own::default()
        };
        // Only the person's token answered.
        let mut now = Own {
            users: ["UME".to_string()].into(),
            person: Some("UME".into()),
            url: Some("https://acme.slack.com/".into()),
            ..Own::default()
        };
        now.keep(&before);
        assert!(now.wrote(Some("UBOT"), None) && now.wrote(None, Some("BBOT")));
        assert_eq!(now.bot_user.as_deref(), Some("UBOT"));
        assert_eq!(now.url.as_deref(), Some("https://acme.slack.com/"));
    }
}
