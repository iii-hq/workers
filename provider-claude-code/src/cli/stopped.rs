//! When a Stop is over though Claude Code says nothing.
//!
//! It writes `[Request interrupted by user]` or the turn's `turn_duration`, and
//! `mirror.rs` ends the turn with it, or it puts the message back in its prompt
//! (`put_back.rs`). Stopped right after its last word it does neither: a
//! background session asks the model once more then whether the work is done or
//! waits for something, and has not ended its turn until that is answered
//! (2.1.358, some 3 s). Its screen shows that it stopped at once.

use crate::cli::pane::{self, Pane};
use crate::cli::put_back::Typed;
use crate::cli::util::now_ms;
use crate::cli::worker::Worker;

/// How long the prompt stands free before the Stop counts as over. What
/// Claude Code writes comes within some 0.3 s of it.
const IDLE_MS: u64 = if cfg!(test) { 300 } else { 1_000 };

impl Worker {
    /// Whether Claude Code has sat idle in `pane` for [`IDLE_MS`], with nothing
    /// of its transcript left to handle. `idle`: since when, from look to look.
    pub(crate) fn stop_shows(&self, id: &str, pane: &Pane, idle: &mut Option<u64>) -> bool {
        if !at_rest(&pane.screen()) || !self.nothing_left(id) {
            *idle = None;
            return false;
        }
        let over = now_ms().saturating_sub(*idle.get_or_insert_with(now_ms)) >= IDLE_MS;
        if over {
            tracing::info!(session = %id, "stopped: Claude Code sits idle, and wrote no end");
        }
        over
    }

    /// Whether the conversation's transcript is read to its end, and every
    /// line of it handled: an interruption handled after this turn's end
    /// would end the next one. Nor is the turn's message on its way back.
    fn nothing_left(&self, id: &str) -> bool {
        let size = self
            .jsonl_path(id)
            .and_then(|file| std::fs::metadata(file).ok())
            .map(|file| file.len());
        self.with(id, |s| {
            // One Claude Code may still put back in its prompt.
            let returns = s.typed.as_ref().is_some_and(Typed::just_stopped);
            let read = !s.busy && s.partial.is_empty();
            read && !returns && size.is_none_or(|size| s.offset == size)
        }) == Some(true)
    }
}

/// Claude Code waits at its free prompt. The words that say it works count
/// from the prompt down: the conversation above may quote them.
fn at_rest(screen: &str) -> bool {
    let prompt = screen.rfind('❯').map_or("", |at| &screen[at..]);
    pane::free_prompt(screen)
        && pane::quiet_for_restart(screen) == Some(true)
        && pane::idle_screen(prompt)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::cli::owner::tests::fake_worker_with;
    use crate::cli::pane::tests::{LOGIN, PERMISSION, drawn};
    use crate::cli::sess::Turn;
    use crate::cli::util::sleep_ms;
    use crate::cli::worker::tests_support::{calls, record_calls};

    /// A session at work whose terminal shows `after` once Escape is pressed.
    async fn at_work(root: &std::path::Path, after: &str) -> Arc<Worker> {
        let footer = "────────────────────\r\n❯ \r\n────────────────────\r\n  ⏵⏵ auto mode on (shift+tab to cycle)";
        let clear = "\\033[2J\\033[H";
        let script = format!(
            "#!/bin/bash\ncase \"$1\" in\nagents) echo '[]' ;;\nattach) stty raw -echo 2>/dev/null\n  printf '\\033[?2004h{clear}● word\\r\\n\\r\\n✻ Harmonizing… (3s)\\r\\n{footer} · esc to interrupt\\r\\n'\n  read -rsn1 k; printf '{after}'; sleep 20 ;;\nesac\n",
            after = after.replace("CLEAR", clear).replace("FOOTER", footer),
        );
        let w = fake_worker_with(root, &script);
        record_calls(&w);
        w.with("c1", |s| s.turn = Some(Turn::new("t1", now_ms())));
        let pane = w.attach("c1", "ab12cd34").await.unwrap();
        for _ in 0..100 {
            if pane.screen().contains("esc to interrupt") {
                return w;
            }
            sleep_ms(50).await;
        }
        panic!("not at work: {}", pane.screen());
    }

    /// How long the turn went on after its Stop, and what its end said.
    async fn stopped(w: &Arc<Worker>) -> (u64, String) {
        let since = now_ms();
        let stop = json!({ "session_id": "c1", "turn_id": "t1" });
        assert_eq!(w.on_cancel(stop).await["cancelling"], true);
        while w.turn_is("c1", "t1") {
            sleep_ms(20).await;
        }
        let took = now_ms() - since;
        for _ in 0..100 {
            let end = calls(w)
                .into_iter()
                .find(|(f, _)| f == "harness::turn::report");
            if let Some((_, end)) = end {
                return (took, end["status"].as_str().unwrap_or_default().to_string());
            }
            sleep_ms(20).await;
        }
        panic!("the turn's end was not reported");
    }

    // Prevents: a Stop right after the last word that takes 8 s with Claude
    // Code long idle (seen on a server, 2026-12-28).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_stop_is_over_once_claude_code_sits_idle() {
        let grace = crate::cli::turns::CANCEL_GRACE_MS;
        let idle = "CLEAR● word\\r\\n\\r\\nFOOTER\\r\\n";
        for (after, handled, waits) in [
            (idle, true, false),
            // Still at work: it may write its end yet.
            ("", true, true),
            // It wrote something that is not handled yet, its end maybe: that
            // would end the next turn.
            (idle, false, true),
        ] {
            let root = tempfile::tempdir().unwrap();
            let w = at_work(root.path(), after).await;
            w.with("c1", |s| s.busy = !handled);
            let (took, status) = stopped(&w).await;
            assert_eq!(status, "cancelled", "{after:?}");
            assert!(took >= IDLE_MS, "{after:?}: {took} ms");
            assert_eq!(took >= grace, waits, "{after:?} {handled}: {took} ms");
            w.stop();
        }
    }

    #[test]
    fn at_rest_is_a_free_prompt_whatever_the_conversation_says() {
        let quotes = "● Do you want me to press Esc to stop it?\n\n{frame}\n❯ \n{frame}\n  ⏵⏵ auto mode on (shift+tab to cycle)";
        let works = quotes.replace("to cycle)", "to cycle) · esc to interrupt");
        for (screen, expected) in [
            (quotes, true),
            // The prompt it put back.
            (&quotes.replace("❯ ", "❯ ship it"), true),
            (works.as_str(), false),
            (PERMISSION, false),
            (LOGIN, false),
            ("", false),
        ] {
            assert_eq!(at_rest(&drawn(screen)), expected, "{screen}");
        }
    }
}
