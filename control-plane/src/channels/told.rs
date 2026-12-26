//! Which channels call the person, as their browsers are told of it: sealed, with the names of
//! the work ([`crate::federation::names`]).

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use rusqlite::Connection;
use serde::Serialize;
use tokio::sync::Notify;

use super::{Found, KINDS, Status, channels_in, status_of};
use crate::config::{self, ChannelSettings};
use crate::ctx::Ctx;

/// A channel that has where to send and whose worker is here. One that is not told is not
/// connected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Told {
    channel: String,
    /// `on`, `failing` (the last one did not arrive) or `off` (the person turned it off).
    state: &'static str,
    /// What it receives now, in the order of [`KINDS`]; empty when it is off. An older machine
    /// does not say.
    kinds: Vec<&'static str>,
    /// Where it sends, as the channel calls it.
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<String>,
    /// Others may read it there, and answer. Absent: the address does not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    shared: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failed_at: Option<i64>,
}

#[derive(Default)]
pub struct State {
    /// `None` until the channels were read.
    told: Mutex<Option<Vec<Told>>>,
    look: Notify,
}

#[cfg(test)]
impl Told {
    pub(crate) fn sample(channel: &str, kinds: &[&'static str]) -> Self {
        Self {
            channel: channel.into(),
            state: "on",
            kinds: kinds.to_vec(),
            to: Some("x".repeat(120)),
            shared: Some(true),
            failed_at: None,
        }
    }
}

impl State {
    pub fn look(&self) {
        self.look.notify_one();
    }

    pub(crate) fn told(&self) -> Option<Vec<Told>> {
        let told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        told.clone()
    }

    /// Whether it says something else now.
    fn keep(&self, fresh: Vec<Told>) -> bool {
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let news = told.as_ref() != Some(&fresh);
        *told = Some(fresh);
        news
    }
}

/// Reads the channels when something of them changes, and once an hour: some ask the platform.
pub async fn run(ctx: std::sync::Arc<Ctx>) {
    loop {
        // What cannot be read now stays as it was.
        if let Ok(functions) = crate::providers::list_functions(&ctx.iii).await {
            let ready = ready(&ctx, &channels_in(&functions)).await;
            let settings = config::current(&ctx.policy).channels;
            let read = ctx.store.with_conn(|c| {
                read(c, &ready, |channel| {
                    settings.get(channel).cloned().unwrap_or_default()
                })
            });
            if read.is_ok_and(|told| ctx.channels.told.keep(told)) {
                // The person looks at the switch they have just moved.
                ctx.federation.names.renew();
                ctx.federation.kick();
            }
        }
        ctx.channels.told.look.notified().await;
    }
}

/// The channels whose worker is here, and does not say that it cannot send.
async fn ready(ctx: &Ctx, found: &[Found]) -> BTreeSet<String> {
    let mut ready = BTreeSet::new();
    for found in found {
        if !matches!(status_of(ctx, found).await, Status::NotReady) {
            ready.insert(found.manifest.channel.clone());
        }
    }
    ready
}

fn read(
    c: &Connection,
    ready: &BTreeSet<String>,
    setting: impl Fn(&str) -> ChannelSettings,
) -> rusqlite::Result<Vec<Told>> {
    let mut statement = c.prepare(
        "SELECT channel, sender_id, label,
                (SELECT CASE state WHEN 'failed' THEN at END FROM channel_deliveries d
                 WHERE d.channel = b.channel AND state IN ('sent', 'failed', 'withdrawn')
                 ORDER BY at DESC, rowid DESC LIMIT 1)
         FROM channel_bindings b ORDER BY channel",
    )?;
    let mut rows = statement.query([])?;
    let mut told = Vec::new();
    while let Some(row) = rows.next()? {
        let channel: String = row.get(0)?;
        if !ready.contains(&channel) {
            continue;
        }
        let setting = setting(&channel);
        let on = |kind: &&str| setting.enabled && setting.kinds.iter().any(|k| k == kind);
        let kinds: Vec<_> = KINDS.into_iter().filter(on).collect();
        let sends = !kinds.is_empty();
        let failed_at: Option<i64> = row.get::<_, Option<i64>>(3)?.filter(|_| sends);
        told.push(Told {
            state: match failed_at {
                _ if !sends => "off",
                Some(_) => "failing",
                None => "on",
            },
            kinds,
            to: row
                .get::<_, Option<String>>(2)?
                .as_deref()
                .and_then(crate::federation::names::clip),
            shared: shared(&channel, &row.get::<_, String>(1)?),
            failed_at,
            channel,
        });
    }
    Ok(told)
}

/// Whether others are where a channel sends, when its address says: a channel or a group of
/// Slack, a group of Telegram or of WhatsApp. An e-mail address may be a list, and does not say.
fn shared(channel: &str, id: &str) -> Option<bool> {
    match channel {
        "slack" => match id.chars().next()? {
            'C' | 'G' => Some(true),
            'D' | 'U' | 'W' => Some(false),
            _ => None,
        },
        "telegram" => id.parse().ok().map(|chat: i64| chat < 0),
        "whatsapp" => Some(id.ends_with("@g.us")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;
    use serde_json::json;

    #[test]
    fn a_channel_says_where_it_sends_and_whether_the_last_one_arrived() {
        let store = crate::store::Store::open_in_memory().unwrap();
        store
            .with_conn(|c| {
                for (channel, id, label) in [
                    ("email", "a@example.org", Some("a@example.org")),
                    ("gone", "x", Some("x")),
                    ("slack", "C1", Some("#channel-a")),
                    ("telegram", "42", None),
                    ("whatsapp", "1@g.us", Some("Group")),
                ] {
                    c.execute(
                        "INSERT INTO channel_bindings (channel, sender_id, label, paired_at) VALUES (?1, ?2, ?3, 1)",
                        params![channel, id, label],
                    )?;
                }
                for (item, channel, state, at) in [
                    ("i1", "slack", "failed", 5),
                    ("i2", "slack", "sent", 6),
                    ("i3", "slack", "pending", 7),
                    ("i1", "telegram", "sent", 5),
                    ("i2", "telegram", "failed", 6),
                    ("i3", "telegram", "pending", 7),
                    ("i1", "whatsapp", "failed", 5),
                ] {
                    c.execute(
                        "INSERT INTO channel_deliveries (item_id, channel, item_ref, state, at) VALUES (?1, ?2, ?1 || ?2, ?3, ?4)",
                        params![item, channel, state, at],
                    )?;
                }
                let ready = ["email", "nowhere", "slack", "telegram", "whatsapp"];
                let ready = ready.map(str::to_owned).into();
                let told = read(c, &ready, |channel| {
                    let mut setting = ChannelSettings {
                        enabled: channel != "whatsapp",
                        ..ChannelSettings::default()
                    };
                    match channel {
                        "email" => setting.kinds.clear(),
                        // As the person marked them, one twice and one nobody knows.
                        "slack" => {
                            setting.kinds = ["orphan", "failure", "approval", "failure", "new"]
                                .map(str::to_owned)
                                .into();
                        }
                        _ => {}
                    }
                    setting
                })?;
                assert_eq!(
                    json!(told),
                    json!([
                        { "channel": "email", "state": "off", "kinds": [], "to": "a@example.org" },
                        { "channel": "slack", "state": "on", "kinds": ["approval", "failure", "orphan"], "to": "#channel-a", "shared": true },
                        { "channel": "telegram", "state": "failing", "kinds": ["approval", "question"], "shared": false, "failed_at": 6 },
                        { "channel": "whatsapp", "state": "off", "kinds": [], "to": "Group", "shared": true },
                    ])
                );
                Ok(())
            })
            .unwrap();
    }

    /// iii cloud's web opens the same channels.
    #[test]
    fn a_channel_has_the_form_of_the_fixture() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/names-v1-details.json"))
                .unwrap();
        let wanted = &fixture["joined"]["channels"];
        let rows = wanted.as_array().unwrap();
        let store = crate::store::Store::open_in_memory().unwrap();
        let told = store.with_conn(|c| {
            for (row, id) in rows.iter().zip(["ada@example.com", "C1", "42"]) {
                c.execute(
                    "INSERT INTO channel_bindings (channel, sender_id, label, paired_at) VALUES (?1, ?2, ?3, 1)",
                    params![row["channel"].as_str(), id, row["to"].as_str()],
                )?;
                let failed = row["failed_at"].as_i64();
                c.execute(
                    "INSERT INTO channel_deliveries (item_id, channel, item_ref, state, at) VALUES ('i', ?1, ?1, ?2, ?3)",
                    params![row["channel"].as_str(), failed.map_or("sent", |_| "failed"), failed.unwrap_or(1)],
                )?;
            }
            let ready = rows.iter().map(|row| row["channel"].as_str().unwrap().to_owned());
            read(c, &ready.collect(), |channel| {
                let row = rows.iter().find(|row| row["channel"] == channel).unwrap();
                ChannelSettings {
                    enabled: row["state"] != "off",
                    kinds: serde_json::from_value(row["kinds"].clone()).unwrap(),
                }
            })
        });
        assert_eq!(json!(told.unwrap()), *wanted);
    }

    #[test]
    fn others_are_there_only_when_the_address_says_so() {
        for (channel, id, told) in [
            ("slack", "C0123", Some(true)),
            ("slack", "G0123", Some(true)),
            ("slack", "D0123", Some(false)),
            ("slack", "", None),
            ("slack", "#general", None),
            ("telegram", "-100123", Some(true)),
            ("telegram", "123", Some(false)),
            ("telegram", "@channel", None),
            ("whatsapp", "123-456@g.us", Some(true)),
            ("whatsapp", "5511@s.whatsapp.net", Some(false)),
            ("whatsapp", "5511", Some(false)),
            ("email", "team@example.org", None),
            ("other", "C0123", None),
        ] {
            assert_eq!(shared(channel, id), told, "{channel} {id}");
        }
    }

    #[test]
    fn the_same_channels_are_no_news() {
        let state = State::default();
        assert_eq!(state.told(), None);
        assert!(state.keep(Vec::new()));
        assert_eq!(state.told(), Some(Vec::new()));
        assert!(!state.keep(Vec::new()));
    }
}
