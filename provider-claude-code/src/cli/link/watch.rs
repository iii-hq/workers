//! What a person would else only wait for: a request nobody answers, and a
//! message behind a long command.

use super::open::{Call, Open};
use crate::cli::sess::Turn;
use crate::cli::util::now_ms;
use crate::cli::worker::Worker;
use serde_json::{Map, json};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// How long Claude may say nothing while no tool runs. Its text comes in
/// pieces, so an answer on its way is heard long before.
pub(super) const SILENT: Duration = Duration::from_secs(10 * 60);

/// How long a command may go on once a message waits for it, as in T3 Code.
const GRACE: Duration = Duration::from_secs(3);
/// Claude Code does not move one it does not list yet: 2.1.358 took four
/// seconds from the call. After this many times it is asked less often.
const TRIES: usize = 10;
const PAUSE: Duration = Duration::from_secs(1);
const LIMIT: Duration = Duration::from_secs(10);

/// The tools whose calls Claude Code can go on without.
const MOVABLE: [&str; 4] = ["Bash", "PowerShell", "Agent", "Task"];

impl Worker {
    /// Ends `turn` when nothing comes of it any more.
    pub(crate) async fn end_silent(self: &Arc<Self>, id: &str, open: &Open, turn: &Turn) {
        let long = SILENT.as_millis() as u64;
        let heard = self.with(id, |s| s.last_activity).unwrap_or(0);
        let silent = now_ms().saturating_sub(heard.max(turn.started_at)) >= long
            && open.silent_for() >= SILENT
            && open.calls().is_empty()
            && open.at_work()
            && !turn.stopping
            && self.running_subagents(id) == 0;
        if !silent {
            return;
        }
        tracing::warn!(session = %id, turn = %turn.id, "Claude said nothing for a long time: the turn ends");
        self.stop_link(id);
        let minutes = SILENT.as_secs() / 60;
        let why = format!(
            "Claude sent nothing for {minutes} minutes. The API, or a gateway in front of it, does not answer."
        );
        let report = json!({ "reason": why, "result_error": why });
        self.end_turn_of(id, Some(&turn.id), "failed", report, false)
            .await;
    }

    /// Says once in a turn that the provider refuses and Claude Code goes on
    /// trying.
    pub(super) async fn tell_again(self: &Arc<Self>, id: &str, attempt: u64, of: u64) {
        let of = match of {
            0 => String::new(),
            of => format!(" of {of}"),
        };
        let line = format!(
            "Claude's API does not take the request right now. Claude Code goes on trying (attempt {attempt}{of})."
        );
        self.notice(id, &line).await;
    }

    /// Moves the command Claude waits for to the background once a message sent
    /// into the turn has waited for it for a moment: Claude reads it then, and
    /// the command goes on.
    pub(crate) fn make_room(self: &Arc<Self>, id: &str, open: &Arc<Open>) {
        if open.making_room.swap(true, Ordering::SeqCst) {
            return;
        }
        let (me, id, open) = (self.clone(), id.to_string(), open.clone());
        tokio::spawn(async move {
            let mut waits: Option<(String, Instant)> = None;
            let mut asked = 0;
            while open.unread() && !open.ending() {
                let call = blocks(&open);
                if call.as_ref() != waits.as_ref().map(|(call, _)| call) {
                    waits = call.map(|call| (call, Instant::now()));
                    asked = 0;
                }
                if let Some((call, since)) = &waits
                    && since.elapsed() >= GRACE
                {
                    let fields = Map::from_iter([("tool_use_id".to_string(), json!(call))]);
                    let answer = open.link.ask("background_tasks", fields, LIMIT).await;
                    if answer.is_ok_and(|answer| answer["backgrounded"] == true) {
                        tracing::info!(session = %id, "a command goes on in the background, for the message behind it");
                    }
                    asked += 1;
                }
                // One that waits for a yes can't be moved until it has it.
                let pause = if asked < TRIES { PAUSE } else { LIMIT };
                tokio::time::sleep(pause).await;
            }
            open.making_room.store(false, Ordering::SeqCst);
            // One sent just now found the flag still up.
            if open.unread() && !open.ending() {
                me.make_room(&id, &open);
            }
        });
    }
}

/// The call a message sent into the turn waits for, if there is one and it can
/// go on without Claude. One of several stays: the others would hold the
/// message all the same.
fn blocks(open: &Open) -> Option<String> {
    let calls = open.calls();
    let [
        Call {
            id, tool, aside, ..
        },
    ] = calls.as_slice()
    else {
        return None;
    };
    (open.unread() && !aside && MOVABLE.contains(&tool.as_str())).then(|| id.clone())
}
