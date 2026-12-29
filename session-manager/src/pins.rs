//! Pinned conversations: the mark behind `session::pin` / `session::unpin`
//! and the `pinned` filter of `session::list`.
//!
//! A conversation is pinned while its root session has
//! `metadata.pinned = { at, position }`. The position orders the pins, the
//! lowest on top, so every client shows them in the same order. Archiving
//! leaves the mark: a conversation that comes back is pinned where it was.

use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::types::{JsonMap, SessionMeta};

/// The metadata key that marks a root conversation pinned. Written only by
/// `session::pin` and `session::unpin` ([`crate::reserved`]);
/// `session::fork` drops it.
pub const PINNED_KEY: &str = "pinned";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    /// When it was pinned (epoch ms). Moving it keeps this.
    pub at: i64,
    /// Its place among the pins, the lowest on top.
    pub position: f64,
}

/// The pin a metadata map records.
pub fn pin_in(metadata: &JsonMap) -> Option<Pin> {
    serde_json::from_value(metadata.get(PINNED_KEY)?.clone()).ok()
}

/// [`pin_in`] of a session's own metadata.
pub fn pin_of(meta: &SessionMeta) -> Option<Pin> {
    pin_in(meta.metadata.as_ref()?)
}

/// The pinned sessions of `metas` from top to bottom. Two on one place, as
/// two servers on one store can leave them, are ordered the same everywhere:
/// the one pinned last first, then by id.
pub fn in_order(metas: &[SessionMeta]) -> Vec<(&str, Pin)> {
    let mut pins: Vec<(&str, Pin)> = metas
        .iter()
        .filter_map(|meta| Some((meta.session_id.as_str(), pin_of(meta)?)))
        .collect();
    pins.sort_by(|(a_id, a), (b_id, b)| {
        a.position
            .partial_cmp(&b.position)
            .unwrap_or(Ordering::Equal)
            .then_with(|| b.at.cmp(&a.at))
            .then_with(|| a_id.cmp(b_id))
    });
    pins
}

/// A position strictly between two neighbours (`None`: the end of the list),
/// or `None` when no number is left between them.
pub fn between(above: Option<f64>, below: Option<f64>) -> Option<f64> {
    let position = match (above, below) {
        (None, None) => 0.0,
        (None, Some(below)) => below - 1.0,
        (Some(above), None) => above + 1.0,
        (Some(above), Some(below)) => above + (below - above) / 2.0,
    };
    let fits =
        above.is_none_or(|above| above < position) && below.is_none_or(|below| position < below);
    (fits && position.is_finite()).then_some(position)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(value: serde_json::Value) -> Option<Pin> {
        pin_in(json!({ "pinned": value }).as_object().unwrap())
    }

    #[test]
    fn anything_else_under_the_key_is_no_pin() {
        assert_eq!(
            read(json!({ "at": 5, "position": -1 })),
            Some(Pin {
                at: 5,
                position: -1.0
            })
        );
        for value in [json!(null), json!(true), json!(5), json!({ "at": 5 })] {
            assert_eq!(read(value), None);
        }
    }

    #[test]
    fn a_position_fits_between_its_neighbours_or_there_is_none() {
        assert_eq!(between(None, None), Some(0.0));
        assert_eq!(between(None, Some(0.0)), Some(-1.0));
        assert_eq!(between(Some(4.0), None), Some(5.0));
        assert_eq!(between(Some(4.0), Some(5.0)), Some(4.5));
        assert_eq!(between(Some(4.0), Some(4.0)), None);
        assert_eq!(between(Some(1.0), Some(1.0_f64.next_up())), None);
    }
}
