// Ported from T3 Code. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! What `git clone --progress` says it is doing.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Nothing was heard from the server yet.
    Connecting,
    /// The server puts together what it sends.
    Counting,
    Receiving,
    /// Git puts together what it received.
    Resolving,
    /// Git writes the files.
    Checkout,
    /// Looking at what came, and giving the folder its name.
    Finishing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub stage: Stage,
    pub percent: Option<u8>,
    /// What the counter counts: in a large repository it moves for long
    /// before the percent does.
    pub count: Option<u64>,
    pub received_bytes: Option<u64>,
    pub bytes_per_second: Option<u64>,
}

/// The start of a stage, before git counts.
pub fn step(stage: Stage) -> Progress {
    Progress {
        stage,
        percent: None,
        count: None,
        received_bytes: None,
        bytes_per_second: None,
    }
}

const STAGES: [(&str, Stage); 7] = [
    ("remote: Enumerating objects", Stage::Counting),
    ("remote: Counting objects", Stage::Counting),
    ("remote: Compressing objects", Stage::Counting),
    ("Receiving objects", Stage::Receiving),
    ("Resolving deltas", Stage::Resolving),
    ("Updating files", Stage::Checkout),
    ("Checking out files", Stage::Checkout),
];

/// One counter, such as `Receiving objects:  42% (42/100), 1.20 MiB | 3.00
/// MiB/s`. `None` for every other line.
pub fn progress_of(line: &str) -> Option<Progress> {
    let line = line.trim();
    let (_, stage) = STAGES.iter().find(|(start, _)| line.starts_with(start))?;
    let percent = line.split_once('%').and_then(|(before, _)| {
        let number = before.rsplit([' ', ':']).next()?;
        number.parse::<u8>().ok().map(|percent| percent.min(100))
    });
    // `(42/100)`, or `: 42` where the end is not known.
    let count = match line.split_once('(') {
        Some((_, count)) => count.split('/').next(),
        None => line
            .rsplit_once(": ")
            .and_then(|(_, count)| count.split(',').next()),
    };
    // `, <size> | <size>/s` after the count.
    let sizes = line
        .split_once("), ")
        .and_then(|(_, rest)| rest.split_once(" | "));
    let (received, speed) = match sizes {
        Some((received, speed)) => {
            let speed = speed.split_once("/s").map(|(speed, _)| speed);
            (bytes_of(received), speed.and_then(bytes_of))
        }
        None => (None, None),
    };
    Some(Progress {
        stage: *stage,
        percent,
        count: count.and_then(|count| count.trim().parse().ok()),
        received_bytes: received,
        bytes_per_second: speed,
    })
}

/// `1.20 MiB` as git writes it.
fn bytes_of(text: &str) -> Option<u64> {
    let (number, unit) = text.trim().split_once(' ')?;
    let unit: u64 = match unit {
        "bytes" | "byte" => 1,
        "KiB" => 1 << 10,
        "MiB" => 1 << 20,
        "GiB" => 1 << 30,
        _ => return None,
    };
    let number: f64 = number.parse().ok()?;
    Some((number * unit as f64) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_counters_are_read_and_nothing_else() {
        let line = "Receiving objects:  42% (42/100), 1.50 MiB | 3.00 MiB/s";
        let progress = progress_of(line).unwrap();
        assert_eq!(progress.stage, Stage::Receiving);
        assert_eq!((progress.percent, progress.count), (Some(42), Some(42)));
        let counting = progress_of("remote: Enumerating objects: 5, done.").unwrap();
        assert_eq!(counting.count, Some(5));
        assert_eq!(progress.received_bytes, Some(3 << 19));
        assert_eq!(progress.bytes_per_second, Some(3 << 20));

        for (line, stage, percent) in [
            (
                "remote: Counting objects: 100% (5/5), done.",
                Stage::Counting,
                Some(100),
            ),
            (
                "remote: Enumerating objects: 5, done.",
                Stage::Counting,
                None,
            ),
            ("Resolving deltas:   0% (0/9)", Stage::Resolving, Some(0)),
            (
                "Updating files: 100% (5/5), done.",
                Stage::Checkout,
                Some(100),
            ),
        ] {
            let progress = progress_of(line).unwrap();
            assert_eq!(
                (progress.stage, progress.percent),
                (stage, percent),
                "{line}"
            );
            assert_eq!(progress.received_bytes, None, "{line}");
        }
        for line in [
            "Cloning into 'x'...",
            "fatal: 100% wrong",
            "remote: hello",
            "",
        ] {
            assert_eq!(progress_of(line), None, "{line}");
        }
    }
}
