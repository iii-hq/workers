//! A spawned child's report: a harness-owned once wake on the parent, armed by
//! an in-turn `harness::spawn` before the child is seeded and settled here when
//! the child's turn ends for good. Its source `harness::child-report` is no
//! registered function: nothing observes it, and agents cannot
//! (`subscriptions::is_forbidden_source`).

use crate::bindings::Binding;
use crate::types::turn::TurnRecord;

pub const SOURCE_ID: &str = "harness::child-report";
pub const EXPIRY_MS: i64 = 6 * 60 * 60 * 1000;
const MODE_KEY: &str = "report";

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
