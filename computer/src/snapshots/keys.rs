//! When two keys held together are meant as the shortcut.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The key to press on both sides at once.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Shortcut {
    #[default]
    Shift,
    Control,
    Option,
    Command,
}

impl Shortcut {
    /// The bits macOS sets for the left and the right one
    /// (`NX_DEVICELSHIFTKEYMASK` and its like in IOLLEvent.h).
    pub fn bits(self) -> (u64, u64) {
        match self {
            Shortcut::Shift => (0x2, 0x4),
            Shortcut::Control => (0x1, 0x2000),
            Shortcut::Option => (0x20, 0x40),
            Shortcut::Command => (0x8, 0x10),
        }
    }
}

/// The pair as it was at the last look.
#[derive(Debug, Default)]
pub struct Pair {
    together: bool,
    /// How many keys had been typed when neither of the two was down.
    typed_before: Option<u32>,
}

impl Pair {
    /// True once for each time both go down together. Not when something was
    /// typed since both were up: two capitals in a row, typed with one Shift
    /// and then the other, overlap for a moment too.
    pub fn pressed(&mut self, left: bool, right: bool, typed: u32) -> bool {
        let before = *self.typed_before.get_or_insert(typed);
        let together = left && right;
        let pressed = together && !self.together && typed == before;
        self.together = together;
        if !left && !right {
            self.typed_before = Some(typed);
        }
        pressed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_keys_are_one_press_until_one_is_let_go() {
        let mut pair = Pair::default();
        assert!(!pair.pressed(false, false, 7));
        assert!(!pair.pressed(true, false, 7));
        assert!(pair.pressed(true, true, 7));
        assert!(!pair.pressed(true, true, 7), "held");
        assert!(!pair.pressed(true, false, 7));
        assert!(pair.pressed(true, true, 7), "the right one again");
    }

    #[test]
    fn capitals_typed_with_one_shift_after_the_other_are_no_press() {
        let mut pair = Pair::default();
        assert!(!pair.pressed(false, false, 7));
        assert!(!pair.pressed(true, false, 8), "a capital");
        assert!(!pair.pressed(true, true, 8), "the other Shift for the next");
        assert!(!pair.pressed(false, true, 9));
        assert!(!pair.pressed(false, false, 9));
        assert!(pair.pressed(true, true, 9), "meant, after the typing");
    }

    #[test]
    fn left_and_right_are_told_apart_for_every_key() {
        let mut seen = 0;
        for key in [
            Shortcut::Shift,
            Shortcut::Control,
            Shortcut::Option,
            Shortcut::Command,
        ] {
            let (left, right) = key.bits();
            assert_eq!(seen & (left | right), 0);
            seen |= left | right;
        }
        assert_eq!(seen.count_ones(), 8);
    }
}
