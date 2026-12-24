//! Whether production was given from the device the hand-off was started on, for what the person is told and for
//! nothing else: it lets nobody in and refuses nobody. A phone's connection is a new one each time the app comes back,
//! so the connection alone says "somebody new" of the person's own phone every time.
//!
//! A screen makes a random text once and keeps it on its device. The worker keeps a hash of the one a hand-off was
//! started with, and never answers it. Only the start counts. A device that gave production before is not known by
//! that: a program that gives it twice would take the question it raised off the screen before the person read it.

use serde::{Deserialize, Deserializer};
use sha2::{Digest, Sha256};

use crate::types::Handoff;

/// A shorter one can be guessed, a longer one is no text of a screen's.
const LENGTH: std::ops::RangeInclusive<usize> = 32..=256;

/// What a screen says of its device, hashed as it is read: the text itself is kept nowhere. Whatever is not such a
/// text is as if nothing was said, and is no fault of the call.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Device(Option<String>);

impl<'de> Deserialize<'de> for Device {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let said = serde_json::Value::deserialize(from)?;
        let text = said.as_str().filter(|t| LENGTH.contains(&t.len()));
        Ok(Self(text.map(|t| hex::encode(Sha256::digest(t)))))
    }
}

impl std::fmt::Debug for Device {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Device(..)"
        } else {
            "Device"
        })
    }
}

impl Device {
    /// What a hand-off that starts here keeps.
    pub fn kept(&self) -> Option<String> {
        self.0.clone()
    }

    /// It is the one this hand-off was started on. None: that one said nothing of itself, so nobody can tell.
    pub fn started(&self, h: &Handoff) -> Option<bool> {
        let on = h.live.started_on.as_deref()?;
        Some(self.0.as_deref().is_some_and(|this| same(this, on)))
    }
}

/// In the same time, however much of them is the same.
fn same(a: &str, b: &str) -> bool {
    let differ = a
        .bytes()
        .zip(b.bytes())
        .fold(0, |all, (a, b)| all | (a ^ b));
    a.len() == b.len() && std::hint::black_box(differ) == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_text_of_its_length_is_a_device_and_nothing_else_is_a_fault() {
        let read = |v| serde_json::from_value::<Device>(v).expect("never refused");
        for no in [
            json!(null),
            json!(""),
            json!("a".repeat(31)),
            json!("a".repeat(257)),
            json!(7),
            json!({"a": 1}),
        ] {
            assert!(read(no.clone()).kept().is_none(), "{no}");
        }
        let text = "a".repeat(43);
        let device = read(json!(text));
        let kept = device.kept().unwrap();
        assert!(!format!("{device:?} {kept}").contains(&text));
        assert!(!format!("{device:?}").contains(&kept));
        assert!(same(&kept, &kept));
        assert!(
            !same(&kept, &kept[1..]) && !same(&kept, &read(json!("b".repeat(43))).kept().unwrap())
        );
    }
}
