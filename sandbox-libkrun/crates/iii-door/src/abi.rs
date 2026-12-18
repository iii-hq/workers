//! `iii-door --abi`: one line on stdout, exit 0, no file read and no entry
//! check (design section 12, replaces section 3):
//!
//! ```text
//! iii-door <abi> rev <rev> epoch-min <epoch-min> keys <ids>\n
//! iii-door 1 rev 1 epoch-min 1 keys -
//! iii-door 1 rev 2 epoch-min 3 keys 0123456789abcdef,fedcba9876543210
//! ```
//!
//! - Numbers: decimal u32 without sign or leading zero.
//! - `keys`: the COMPILED release key ids only (never the trust file), sorted,
//!   joined by `,` with no space; `-` when there is none. The release sign
//!   job checks that this is exactly the production key id (review L4).
//! - One space between fields; the line ends in one LF.
//!
//! The adapter (`door_ready`) needs `abi == 1`, `rev >= MIN_DOOR_REV` and
//! `epoch-min >= its own EPOCH_MIN`; otherwise "the installed door is too old".

use crate::keys::KeyId;
use crate::sigfile::parse_epoch;

/// A parsed `--abi` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbiLine {
    pub abi: u32,
    pub rev: u32,
    pub epoch_min: u32,
    pub keys: Vec<KeyId>,
}

impl AbiLine {
    /// This door's line.
    pub fn current() -> AbiLine {
        AbiLine {
            abi: crate::DOOR_ABI,
            rev: crate::DOOR_REV,
            epoch_min: crate::EPOCH_MIN,
            keys: crate::RELEASE_KEYS.iter().map(|k| k.id).collect(),
        }
    }

    /// The exact line, with its LF.
    pub fn to_line(&self) -> String {
        let keys = if self.keys.is_empty() {
            "-".to_string()
        } else {
            self.keys
                .iter()
                .map(KeyId::as_str)
                .collect::<Vec<_>>()
                .join(",")
        };
        format!(
            "iii-door {} rev {} epoch-min {} keys {keys}\n",
            self.abi, self.rev, self.epoch_min
        )
    }

    /// Strict parse of a whole `--abi` output (one line with its LF).
    pub fn parse(text: &str) -> Option<AbiLine> {
        let line = text.strip_suffix('\n')?;
        let f: Vec<&str> = line.split(' ').collect();
        let [
            "iii-door",
            abi,
            "rev",
            rev,
            "epoch-min",
            epoch_min,
            "keys",
            keys,
        ] = f.as_slice()
        else {
            return None;
        };
        let num = |s: &str| parse_epoch(s.as_bytes());
        let keys = if *keys == "-" {
            Vec::new()
        } else {
            keys.split(',')
                .map(|id| KeyId::parse(id.as_bytes()))
                .collect::<Option<Vec<_>>>()?
        };
        if !keys.windows(2).all(|w| w[0] < w[1]) {
            return None;
        }
        Some(AbiLine {
            abi: num(abi)?,
            rev: num(rev)?,
            epoch_min: num(epoch_min)?,
            keys,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_line_round_trips() {
        let line = AbiLine::current().to_line();
        assert_eq!(AbiLine::parse(&line), Some(AbiLine::current()));
        assert!(line.starts_with("iii-door 1 rev "));
        let two = "iii-door 1 rev 2 epoch-min 3 keys 0123456789abcdef,fedcba9876543210\n";
        assert_eq!(AbiLine::parse(two).unwrap().to_line(), two);
        assert_eq!(AbiLine::parse("iii-door 1 rev 1 epoch-min 1 keys \n"), None);
        assert_eq!(AbiLine::parse("iii-door 1 epoch-min 1 keys -\n"), None);
    }
}
