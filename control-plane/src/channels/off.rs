//! "Off from 15:16 to 15:21. Check Slack and Email for messages from then."
//! (D-83). A channel hands over what came while the machine was off; when one
//! cannot say that it did, the person is told where to look.

use std::sync::Arc;

use iii_activity::channel::StatusResponse;
use iii_activity::{AttentionSeverity, AttentionSubject, now_ms};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use super::{Found, discover, status_answer};
use crate::ctx::Ctx;

/// The last minute this machine was on (Unix ms).
const ALIVE: &str = "alive_at";
/// The times it was off that are still looked at.
const PERIODS: &str = "off_periods";
/// The housekeeping runs each minute: a longer silence is a time off.
const SILENCE_MS: i64 = 90_000;
/// What the channels take to connect again and read what they missed.
const SETTLE_MS: i64 = 3 * 60_000;
const ITEM: &str = "control-plane:off:";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Period {
    from: i64,
    to: i64,
    /// The person was told.
    #[serde(default)]
    said: bool,
}

/// Each minute: notes that the machine is on, and looks at the times it was not.
pub async fn look(ctx: &Arc<Ctx>) {
    let now = now_ms();
    let read = |key| ctx.store.setting(key).ok().flatten();
    let alive: Option<i64> = read(ALIVE).and_then(|at| at.parse().ok());
    let mut periods: Vec<Period> = read(PERIODS)
        .and_then(|list| serde_json::from_str(&list).ok())
        .unwrap_or_default();
    let before = periods.clone();
    if let Some(from) = alive
        && now - from > SILENCE_MS
    {
        periods.push(Period {
            from,
            to: now,
            said: false,
        });
    }
    let _ = ctx.store.set_setting(ALIVE, &now.to_string());
    if periods.iter().any(|period| now - period.to >= SETTLE_MS) {
        let found = discover(&ctx.iii).await;
        let mut kept = Vec::new();
        for mut period in periods {
            if now - period.to < SETTLE_MS || judge(ctx, &found, &mut period).await {
                kept.push(period);
            }
        }
        periods = kept;
    }
    if periods != before {
        let list = serde_json::to_string(&periods).unwrap_or_default();
        let _ = ctx.store.set_setting(PERIODS, &list);
    }
}

/// Whether the period is still to be looked at: a channel may yet hand over
/// what it missed, and the notice then closes without a word.
async fn judge(ctx: &Arc<Ctx>, found: &[Found], period: &mut Period) -> bool {
    let id = format!("{ITEM}{}", period.from);
    if period.said && !crate::attention::is_open(ctx, &id) {
        return false;
    }
    let linked: Vec<String> = ctx
        .store
        .with_conn(|c| {
            c.prepare(
                "SELECT channel FROM channel_bindings WHERE paired_at <= ?1 ORDER BY channel",
            )?
            .query_map([period.from], |r| r.get(0))?
            .collect()
        })
        .unwrap_or_default();
    let mut missed = Vec::new();
    for channel in linked {
        let worker = found.iter().find(|f| f.manifest.channel == channel);
        let status = match worker {
            Some(worker) => status_answer(ctx, worker, 5_000).await.ok(),
            None => None,
        };
        if !handed_over(status.as_ref(), period) {
            missed.push(worker.map_or_else(|| title_case(&channel), |f| f.manifest.label.clone()));
        }
    }
    if missed.is_empty() {
        crate::attention::close_and_tell(ctx, &id, &crate::attention::itself(), "resolved").await;
        return false;
    }
    if !period.said {
        let machine = crate::federation::machine_name(&ctx.store);
        let mut item = crate::attention::item(
            id,
            None,
            "action_required",
            AttentionSeverity::Warning,
            format!(
                "{machine} was off {}. Check {} for messages from then.",
                span(ctx, period),
                listed(&missed)
            ),
            String::new(),
            vec![crate::attention::action("dismiss", "Got it", None)],
        );
        item.subject = Some(AttentionSubject {
            kind: "machine".into(),
            value: machine,
            words: None,
            words_cut: false,
        });
        period.said = crate::attention::raise(ctx, item).await.is_ok();
    }
    true
}

/// Whether the channel says that it is on and nothing from the period is
/// missing. The machine was still on for up to a tick after `from`.
fn handed_over(status: Option<&StatusResponse>, period: &Period) -> bool {
    status.is_some_and(|status| {
        status.ready
            && status
                .read_since
                .is_some_and(|since| since <= period.from + SILENCE_MS)
    })
}

/// "from 15:16 to 15:21", in the machine's own time; with the day when it was
/// not today.
fn span(ctx: &Ctx, period: &Period) -> String {
    let at = |ms: i64| -> String {
        ctx.store
            .with_conn(|c| {
                c.query_row(
                    "SELECT CASE WHEN date(?1, 'unixepoch', 'localtime') = date('now', 'localtime')
                            THEN strftime('%H:%M', ?1, 'unixepoch', 'localtime')
                            ELSE strftime('%Y-%m-%d %H:%M', ?1, 'unixepoch', 'localtime') END",
                    params![ms / 1000],
                    |r| r.get(0),
                )
            })
            .unwrap_or_default()
    };
    format!("from {} to {}", at(period.from), at(period.to))
}

/// "Slack", "Slack and Email", "Email, Slack and Telegram".
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn title_case(channel: &str) -> String {
    let mut letters = channel.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().collect::<String>() + letters.as_str())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_handed_everything_over_only_when_it_says_so() {
        let period = Period {
            from: 1_000_000,
            to: 9_000_000,
            said: false,
        };
        let status = |ready, read_since| StatusResponse {
            ready,
            read_since,
            ..StatusResponse::default()
        };
        assert!(handed_over(Some(&status(true, Some(0))), &period));
        // It handled one more message before the machine went off.
        assert!(handed_over(Some(&status(true, Some(1_050_000))), &period));
        assert!(!handed_over(Some(&status(true, Some(2_000_000))), &period));
        assert!(!handed_over(Some(&status(true, None)), &period));
        assert!(!handed_over(Some(&status(false, Some(0))), &period));
        assert!(!handed_over(None, &period));
    }

    #[test]
    fn the_channels_are_named_in_a_sentence() {
        let names: Vec<String> = ["Email", "Slack", "Telegram"].map(String::from).to_vec();
        assert_eq!(listed(&names[..1]), "Email");
        assert_eq!(listed(&names[..2]), "Email and Slack");
        assert_eq!(listed(&names), "Email, Slack and Telegram");
        assert_eq!(title_case("telegram"), "Telegram");
    }
}
