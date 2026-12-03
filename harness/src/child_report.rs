//! A spawned child's report: a harness-owned once wake on the parent, armed by
//! an in-turn `harness::spawn` before the child is seeded and settled here when
//! the child's turn ends for good. Its source `harness::child-report` is no
//! registered function: nothing observes it, and agents cannot
//! (`subscriptions::is_forbidden_source`).

use crate::bindings::Binding;
use crate::functions::observer_deliver::{WAKE_TEXT_MAX, truncate_chars};
use crate::types::turn::TurnRecord;
use serde_json::Value;

pub const SOURCE_ID: &str = "harness::child-report";
pub const EXPIRY_MS: i64 = 6 * 60 * 60 * 1000;
const MODE_KEY: &str = "report";
/// A child's error is a single header field, so it stays short.
const ERROR_MAX: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    All,
    Failures,
}

/// The report's mode; `None` for any other binding.
pub fn mode(b: &Binding) -> Option<Mode> {
    let s = b.source.as_ref().filter(|s| s.function_id == SOURCE_ID)?;
    Some(match s.args.as_ref().and_then(|a| a[MODE_KEY].as_str()) {
        Some("failures") => Mode::Failures,
        _ => Mode::All,
    })
}

/// A wake the parent armed on the work itself; a deadline timer is not one.
pub(crate) fn is_own_wake(b: &Binding) -> bool {
    mode(b).is_none()
        && b.source
            .as_ref()
            .is_some_and(|s| s.function_id != crate::timer::ON_TIMER_FN)
}

/// Failures when the parent already waits, in this turn, on a wake of its own.
pub fn spawn_mode(bindings: &[Binding], parent: &TurnRecord) -> Mode {
    let own = bindings.iter().any(|b| {
        is_own_wake(b)
            && b.created_at >= parent.created_at
            && crate::bindings::parks_turn(b, parent.created_at, &parent.took_wakes)
    });
    if own { Mode::Failures } else { Mode::All }
}

/// How a child's turn ended, read from its final record.
pub struct Ending {
    turn_id: String,
    status: &'static str,
    stop_reason: Option<String>,
    error: Option<String>,
    reply: Option<String>,
    shortened: bool,
}

impl Ending {
    pub fn of(record: &TurnRecord, status: &'static str) -> Self {
        let full = record.result.as_ref().map(|v| match v {
            Value::String(s) => s.clone(),
            other => serde_json::to_string(other).unwrap_or_default(),
        });
        Self {
            turn_id: record.turn_id.clone(),
            status,
            stop_reason: record.stop_reason.clone(),
            error: record
                .result_error
                .as_ref()
                .map(|e| truncate_chars(&e.replace('\n', " "), ERROR_MAX)),
            shortened: full
                .as_ref()
                .is_some_and(|r| r.chars().nth(WAKE_TEXT_MAX).is_some()),
            reply: full.map(|r| truncate_chars(&r, WAKE_TEXT_MAX)),
        }
    }

    pub fn failure(&self) -> bool {
        self.status == "failed" || self.stop_reason.as_deref() == Some("max_turns")
    }
}

/// What the parent reads when `child`'s turn ends; capped like any wake text.
pub fn text(b: &Binding, child: &str, e: &Ending) -> String {
    let args = b.source.as_ref().and_then(|s| s.args.as_ref());
    let name = args.and_then(|a| a["name"].as_str()).unwrap_or("child");
    let (t, s) = (&e.turn_id, e.status);
    let mut out = if e.failure() {
        // This opening is parsed by deepwork: keep it byte for byte.
        let mut head = format!("[notification] child ended: session {child} (turn {t}) status={s}");
        if let Some(r) = &e.stop_reason {
            head.push_str(&format!(" stop_reason={r}"));
        }
        if let Some(err) = &e.error {
            head.push_str(&format!(" error={err}"));
        }
        let why = if e.stop_reason.as_deref() == Some("max_turns") {
            "ran out of steps before finishing"
        } else {
            "did not finish its task"
        };
        format!("{head}. {name} {why}.")
    } else {
        format!("[notification] child {name} finished: session {child} (turn {t}) status={s}.")
    };
    match &e.reply {
        Some(reply) if e.failure() => out.push_str(&format!(" Its last reply:\n{reply}")),
        Some(reply) => out.push_str(&format!(" Its final reply:\n{reply}")),
        None => out.push_str(&format!(" {name} left no reply.")),
    }
    if e.failure() && mode(b) == Some(Mode::Failures) {
        out.push_str("\nIf a wake of yours watches its work, read that destination now: its result is there, or it ended without writing it.");
    }
    if e.shortened {
        out.push_str(&format!(
            "\n[shortened: this shows only the first {WAKE_TEXT_MAX} characters of the reply. Before answering anything about it, read it in full with harness::status {{\"session_id\":\"{child}\",\"verbose\":true}}.]"
        ));
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::bindings::{BindingTarget, Lifecycle, OwnerScope, SourceSpec};
    use serde_json::json;

    /// The binding an in-turn spawn arms for its parent `owner` on `child`.
    pub(crate) fn report_binding(id: &str, owner: &str, child: &str, mode: Mode) -> Binding {
        let report = match mode {
            Mode::All => "all",
            Mode::Failures => "failures",
        };
        Binding {
            id: id.into(),
            observer_id: None,
            source: Some(SourceSpec {
                function_id: SOURCE_ID.into(),
                namespace: None,
                args: Some(json!({ "session_id": child, "name": "Reader", "report": report })),
                filters: None,
            }),
            owner: OwnerScope {
                session_id: owner.into(),
                root_session_id: None,
            },
            target: BindingTarget {
                function_id: crate::functions::SEND_ID.into(),
                payload: Some(json!({ "session_id": owner })),
                event_into: None,
            },
            conditions: vec![],
            lifecycle: Lifecycle {
                once: true,
                max_fires: None,
                expires_at: Some(1000 + EXPIRY_MS),
            },
            capability: None,
            dedup_key: Some(json!({ "label": "child Reader", "action": "child Reader ends" })),
            fires: 0,
            claimed_at: None,
            created_at: 1000,
        }
    }

    /// A once wake to `harness::send` on `function_id`, created at `created_at`.
    fn wake(function_id: &str, created_at: i64) -> Binding {
        let mut b = report_binding("w_1", "p", "c", Mode::All);
        b.source = Some(SourceSpec {
            function_id: function_id.into(),
            namespace: None,
            args: None,
            filters: None,
        });
        b.dedup_key = None;
        b.created_at = created_at;
        b
    }

    fn parent() -> TurnRecord {
        let mut turn = crate::types::turn::tests::record();
        turn.created_at = 1000;
        turn
    }

    /// The child's ended turn, with its `result`, `result_error` and `stop_reason`.
    fn ended(
        result: Option<serde_json::Value>,
        error: Option<&str>,
        stop: Option<&str>,
    ) -> TurnRecord {
        let mut r = crate::types::turn::tests::record();
        r.turn_id = "t_c".into();
        r.session_id = "s_c".into();
        r.result = result;
        r.result_error = error.map(Into::into);
        r.stop_reason = stop.map(Into::into);
        r
    }

    fn all() -> Binding {
        report_binding("cr_1", "s_p", "s_c", Mode::All)
    }

    #[test]
    fn a_success_names_the_child_and_carries_its_reply() {
        let r = ended(Some(json!("42")), None, None);
        assert_eq!(
            text(&all(), "s_c", &Ending::of(&r, "completed")),
            "[notification] child Reader finished: session s_c (turn t_c) status=completed. Its final reply:\n42"
        );
    }

    #[test]
    fn a_json_result_is_compact_json() {
        let r = ended(Some(json!({ "a": 1 })), None, None);
        assert!(
            text(&all(), "s_c", &Ending::of(&r, "completed"))
                .ends_with("Its final reply:\n{\"a\":1}")
        );
    }

    #[test]
    fn no_reply_says_so() {
        let r = ended(None, None, None);
        assert!(
            text(&all(), "s_c", &Ending::of(&r, "completed"))
                .ends_with("status=completed. Reader left no reply.")
        );
    }

    #[test]
    fn a_failure_opens_with_the_line_deepwork_parses() {
        let r = ended(None, Some("boom\nline2"), None);
        let t = text(&all(), "s_c", &Ending::of(&r, "failed"));
        assert!(
            t.starts_with("[notification] child ended: session s_c (turn t_c) status=failed error=boom line2. Reader did not finish its task."),
            "{t}"
        );
        assert!(t.ends_with("Reader left no reply."), "{t}");
    }

    #[test]
    fn max_turns_is_a_failure_with_its_last_reply() {
        let r = ended(Some(json!("partial")), None, Some("max_turns"));
        let e = Ending::of(&r, "completed");
        assert!(e.failure());
        assert_eq!(
            text(&all(), "s_c", &e),
            "[notification] child ended: session s_c (turn t_c) status=completed stop_reason=max_turns. Reader ran out of steps before finishing. Its last reply:\npartial"
        );
    }

    #[test]
    fn a_failures_only_report_points_at_the_watched_destination() {
        let b = report_binding("cr_1", "s_p", "s_c", Mode::Failures);
        let r = ended(None, Some("boom"), None);
        let t = text(&b, "s_c", &Ending::of(&r, "failed"));
        assert!(
            t.ends_with("\nIf a wake of yours watches its work, read that destination now: its result is there, or it ended without writing it."),
            "{t}"
        );
    }

    #[test]
    fn an_error_is_one_line_and_capped() {
        let r = ended(None, Some(&"x\n".repeat(500)), None);
        let t = text(&all(), "s_c", &Ending::of(&r, "failed"));
        let header = t.split(". Reader").next().unwrap();
        assert!(!header.contains('\n'), "{header}");
        let error = header.split(" error=").nth(1).unwrap();
        assert!(error.ends_with(" …(truncated)"), "{error}");
        assert!(error.chars().count() <= ERROR_MAX + " …(truncated)".chars().count());
    }

    #[test]
    fn a_long_reply_is_cut_with_the_verbose_status_hint() {
        let exact = ended(Some(json!("y".repeat(8000))), None, None);
        assert!(!text(&all(), "s_c", &Ending::of(&exact, "completed")).contains("[shortened"));
        let long = ended(Some(json!("y".repeat(8001))), None, None);
        let t = text(&all(), "s_c", &Ending::of(&long, "completed"));
        assert!(t.contains(" …(truncated)"));
        assert!(
            t.ends_with("\n[shortened: this shows only the first 8000 characters of the reply. Before answering anything about it, read it in full with harness::status {\"session_id\":\"s_c\",\"verbose\":true}.]"),
            "{}",
            &t[t.len() - 300..]
        );
        assert!(t.chars().count() < 8_700);
    }

    #[test]
    fn only_the_pseudo_source_has_a_mode() {
        assert_eq!(
            mode(&report_binding("cr_a", "p", "c", Mode::All)),
            Some(Mode::All)
        );
        assert_eq!(
            mode(&report_binding("cr_f", "p", "c", Mode::Failures)),
            Some(Mode::Failures)
        );
        assert_eq!(
            mode(&wake(crate::bindings::STATE_ON_CHANGED_FN, 1000)),
            None
        );
        let mut sourceless = wake(crate::bindings::STATE_ON_CHANGED_FN, 1000);
        sourceless.source = None;
        assert_eq!(mode(&sourceless), None);
    }

    #[test]
    fn spawn_mode_counts_only_own_non_timer_wakes_of_this_turn() {
        let parent = parent();
        let state = crate::bindings::STATE_ON_CHANGED_FN;
        assert_eq!(spawn_mode(&[wake(state, 1000)], &parent), Mode::Failures);
        assert_eq!(
            spawn_mode(&[wake(state, 999)], &parent),
            Mode::All,
            "a wake from an earlier turn"
        );
        assert_eq!(
            spawn_mode(&[wake(crate::timer::ON_TIMER_FN, 1000)], &parent),
            Mode::All,
            "a deadline timer"
        );
        for m in [Mode::All, Mode::Failures] {
            assert_eq!(
                spawn_mode(&[report_binding("cr_a", "p", "c", m)], &parent),
                Mode::All,
                "another child's report"
            );
        }
        let mut claimed = wake(state, 1000);
        claimed.fires = 1;
        claimed.claimed_at = Some(2000);
        let mut took = parent.clone();
        took.took_wakes = vec![claimed.id.clone()];
        assert_eq!(spawn_mode(&[claimed], &took), Mode::All, "a taken wake");
        let mut standing = wake(state, 1000);
        standing.lifecycle.once = false;
        assert_eq!(
            spawn_mode(&[standing], &parent),
            Mode::All,
            "a standing observer"
        );
    }
}
