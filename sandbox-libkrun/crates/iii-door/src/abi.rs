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

    const TWO: &str = "iii-door 1 rev 2 epoch-min 3 keys 0123456789abcdef,fedcba9876543210\n";

    #[test]
    fn fields_parse() {
        let line = AbiLine::parse(TWO).unwrap();
        assert_eq!((line.abi, line.rev, line.epoch_min), (1, 2, 3));
        assert_eq!(
            line.keys.iter().map(KeyId::as_str).collect::<Vec<_>>(),
            ["0123456789abcdef", "fedcba9876543210"]
        );
        let none = AbiLine::parse("iii-door 1 rev 4294967295 epoch-min 0 keys -\n").unwrap();
        assert_eq!((none.rev, none.epoch_min), (u32::MAX, 0));
        assert!(none.keys.is_empty());
        assert_eq!(
            none.to_line(),
            "iii-door 1 rev 4294967295 epoch-min 0 keys -\n"
        );
    }

    #[test]
    fn current_line_shows_the_compiled_values() {
        let line = AbiLine::current().to_line();
        assert_eq!(
            line,
            format!(
                "iii-door {} rev {} epoch-min {} keys {}\n",
                crate::DOOR_ABI,
                crate::DOOR_REV,
                crate::EPOCH_MIN,
                if crate::RELEASE_KEYS.is_empty() {
                    "-".to_string()
                } else {
                    crate::RELEASE_KEYS
                        .iter()
                        .map(|k| k.id.to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                }
            )
        );
    }

    #[test]
    fn every_malformed_line_is_refused() {
        let a = "0123456789abcdef";
        let b = "fedcba9876543210";
        for text in [
            String::new(),
            "\n".into(),
            TWO.trim_end().into(),     // no LF
            format!("{TWO}\n"),        // two LFs
            TWO.replace('\n', "\r\n"), // CRLF
            format!(" {TWO}"),
            TWO.replace(" rev", "  rev"),
            TWO.replace(" rev", "\trev"),
            TWO.replace("\n", " \n"),
            TWO.replace("iii-door 1", "iii-doors 1"),
            TWO.replace("iii-door 1", "III-DOOR 1"),
            TWO.replace("iii-door 1", "iii-door 01"),
            TWO.replace("iii-door 1", "iii-door +1"),
            TWO.replace("iii-door 1", "iii-door -1"),
            TWO.replace("iii-door 1", "iii-door"),
            TWO.replace("rev 2", "rev 02"),
            TWO.replace("rev 2", "rev 4294967296"),
            TWO.replace("rev 2", "rev"),
            TWO.replace("rev 2", "revision 2"),
            TWO.replace("rev 2 ", ""),
            TWO.replace("epoch-min 3", "epoch-min 03"),
            TWO.replace("epoch-min 3", "epoch-min x"),
            TWO.replace("epoch-min 3", "epoch_min 3"),
            TWO.replace("epoch-min 3 ", ""),
            TWO.replace(" keys", " ids"),
            TWO.replace(&format!("{a},{b}"), ""),
            TWO.replace(&format!("{a},{b}"), &format!("{b},{a}")), // not sorted
            TWO.replace(&format!("{a},{b}"), &format!("{a},{a}")), // repeated
            TWO.replace(&format!("{a},{b}"), &format!("{a}, {b}")),
            TWO.replace(&format!("{a},{b}"), &format!("{a},{b},")),
            TWO.replace(&format!("{a},{b}"), &format!(",{a}")),
            TWO.replace(&format!("{a},{b}"), &format!("{a};{b}")),
            TWO.replace(&format!("{a},{b}"), &format!("-,{a}")),
            TWO.replace(&format!("{a},{b}"), "--"),
            TWO.replace(&format!("{a},{b}"), &a.to_uppercase()),
            TWO.replace(&format!("{a},{b}"), &a[..15]),
            format!("{} extra\n", TWO.trim_end()),
        ] {
            assert_eq!(AbiLine::parse(&text), None, "{text:?}");
        }
    }
}
