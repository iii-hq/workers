//! An account's usage, from what Codex records (D126): each turn leaves a
//! `token_count` event in `$CODEX_HOME/sessions/YYYY/MM/DD/rollout-*.jsonl`
//! with the account's `rate_limits`. The same reader as the tmux worker's
//! (`tmux/src/accounts/codex.rs`). Read-only.

use std::cmp::Reverse;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::DateTime;
use iii_harness_accounts::wire::{AccountUsage, Credits, UsageWindow, WindowKind};
use serde_json::Value;

/// How many of the newest rollouts may be looked through for an event.
const ROLLOUTS_TRIED: usize = 6;
/// How far back one is read, and all of them together.
const TAIL_LIMIT: u64 = 4 * 1024 * 1024;
const READ_BUDGET: u64 = 8 * 1024 * 1024;
const CHUNK: u64 = 256 * 1024;

/// The latest usage under `home` as it is at `now_ms`. The newest rollouts,
/// last written first, are each read from their end until an event is found;
/// one written before that event can't hold a newer one. Blocking.
pub fn read(home: &Path, now_ms: u64) -> Option<AccountUsage> {
    let mut files = newest_rollouts(&home.join("sessions"));
    files.sort_by_key(|(modified, _)| Reverse(*modified));
    let mut budget = READ_BUDGET;
    let mut best: Option<AccountUsage> = None;
    for (modified, path) in files {
        if best.as_ref().is_some_and(|best| modified < best.as_of_ms) || budget == 0 {
            break;
        }
        let (found, read) = last_event(&path, budget.min(TAIL_LIMIT));
        budget = budget.saturating_sub(read);
        if let Some(found) = found
            && best
                .as_ref()
                .is_none_or(|best| found.as_of_ms > best.as_of_ms)
        {
            best = Some(found);
        }
    }
    let mut usage = best?;
    settle(&mut usage, now_ms);
    Some(usage)
}

/// A window whose reset passed after Codex recorded it is empty now.
fn settle(usage: &mut AccountUsage, now_ms: u64) {
    for window in &mut usage.windows {
        if window.resets_at_ms.is_some_and(|at| at <= now_ms) {
            window.used_percent = 0.0;
            window.reset_since_read = Some(true);
            window.resets_at_ms = None;
        }
    }
}

/// One `token_count` line, if it carries rate limits.
fn parse_event(line: &str) -> Option<AccountUsage> {
    if !line.contains("\"rate_limits\"") {
        return None;
    }
    let event: Value = serde_json::from_str(line).ok()?;
    let limits = &event["payload"]["rate_limits"];
    if event["payload"]["type"] != "token_count" || !limits.is_object() {
        return None;
    }
    let as_of_ms = time_ms(&event["timestamp"])?;
    // By their length, never by their place: on a Pro plan the primary one
    // is the week.
    let mut windows: Vec<UsageWindow> = ["primary", "secondary"]
        .into_iter()
        .filter_map(|place| window(&limits[place], as_of_ms))
        .collect();
    windows.sort_by_key(|window| window.kind != WindowKind::FiveHour);
    Some(AccountUsage {
        as_of_ms,
        windows,
        plan: limits["plan_type"].as_str().map(str::to_string),
        extra: None,
        credits: credits(&limits["credits"]),
        error: None,
    })
}

fn window(limit: &Value, as_of_ms: u64) -> Option<UsageWindow> {
    let kind = match limit["window_minutes"].as_u64()? {
        300 => WindowKind::FiveHour,
        10_080 => WindowKind::Week,
        _ => return None,
    };
    // Older Codex counted from the event.
    let from_event = || {
        let seconds = limit["resets_in_seconds"].as_f64()?;
        Some(as_of_ms + (seconds.max(0.0) * 1000.0) as u64)
    };
    Some(UsageWindow {
        kind,
        model: None,
        group: None,
        used_percent: limit["used_percent"].as_f64()?.max(0.0),
        resets_at_ms: time_ms(&limit["resets_at"]).or_else(from_event),
        reset_since_read: None,
    })
}

fn credits(credits: &Value) -> Option<Credits> {
    let unlimited = credits["unlimited"] == true;
    if credits["has_credits"] == false && !unlimited {
        return None;
    }
    let balance = match &credits["balance"] {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    Some(Credits { balance, unlimited })
}

/// RFC 3339, or seconds since the epoch.
fn time_ms(value: &Value) -> Option<u64> {
    let ms = match value {
        Value::String(text) => DateTime::parse_from_rfc3339(text).ok()?.timestamp_millis(),
        _ => (value.as_f64()? * 1000.0) as i64,
    };
    u64::try_from(ms).ok().filter(|ms| *ms > 0)
}

/// The last event with rate limits in `path`, read from its end, at most
/// `limit` bytes; and how many were read.
fn last_event(path: &Path, limit: u64) -> (Option<AccountUsage>, u64) {
    let file = File::open(path).and_then(|file| Ok((file.metadata()?.len(), file)));
    let Ok((len, mut file)) = file else {
        return (None, 0);
    };
    let mut end = len;
    // The start of the line the chunk before this one ended in.
    let mut carry: Vec<u8> = Vec::new();
    while end > 0 && len - end < limit {
        let start = end.saturating_sub(CHUNK);
        let mut buffer = vec![0; (end - start) as usize];
        if file.seek(SeekFrom::Start(start)).is_err() || file.read_exact(&mut buffer).is_err() {
            break;
        }
        buffer.append(&mut carry);
        end = start;
        let first = match buffer.iter().position(|byte| *byte == b'\n') {
            _ if start == 0 => 0,
            Some(at) => at + 1,
            None => {
                carry = buffer;
                continue;
            }
        };
        for line in buffer[first..].rsplit(|byte| *byte == b'\n') {
            let event = std::str::from_utf8(line).ok().and_then(parse_event);
            if event.is_some() {
                return (event, len - start);
            }
        }
        buffer.truncate(first.saturating_sub(1));
        carry = buffer;
    }
    (None, len - end)
}

/// The newest rollouts with when they were written: by their day's folder,
/// then by that time.
fn newest_rollouts(sessions: &Path) -> Vec<(u64, PathBuf)> {
    let mut found = Vec::new();
    for year in newest_first(sessions) {
        for month in newest_first(&year) {
            for day in newest_first(&month) {
                let files = newest_first(&day).into_iter().filter(|path| {
                    let name = path.file_name().and_then(|name| name.to_str());
                    name.is_some_and(|name| {
                        name.starts_with("rollout-") && name.ends_with(".jsonl")
                    })
                });
                let mut files: Vec<_> = files
                    .filter_map(|path| Some((written_ms(&path)?, path)))
                    .collect();
                files.sort_by_key(|(written, _)| Reverse(*written));
                found.extend(files);
                if found.len() >= ROLLOUTS_TRIED {
                    found.truncate(ROLLOUTS_TRIED);
                    return found;
                }
            }
        }
    }
    found
}

fn newest_first(folder: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut paths: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    paths.sort_by(|one, other| other.cmp(one));
    paths
}

fn written_ms(path: &Path) -> Option<u64> {
    let written: SystemTime = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(written.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Lines as Codex writes them, with made-up numbers.
    pub(crate) const PRO: &str = include_str!("../../tests/fixtures/rollout-pro.jsonl");
    const OLDER: &str = include_str!("../../tests/fixtures/rollout-older.jsonl");

    /// Before every reset in the fixtures.
    const THEN: u64 = 1_767_225_600_000;

    fn write(home: &Path, day: &str, name: &str, text: &str) -> PathBuf {
        let folder = home.join("sessions").join(day);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("rollout-{name}.jsonl"));
        std::fs::write(&file, text).unwrap();
        file
    }

    #[test]
    fn a_pro_plans_week_is_its_primary_window() {
        let home = tempfile::tempdir().unwrap();
        write(home.path(), "2026/10/23", "2026-10-23T11-25-28-a", PRO);
        let usage = read(home.path(), THEN).unwrap();
        assert_eq!(usage.plan.as_deref(), Some("pro"));
        assert_eq!(usage.as_of_ms, 1_792_765_590_073);
        let [week] = usage.windows.as_slice() else {
            panic!("one window: {:?}", usage.windows);
        };
        assert_eq!((week.kind, week.used_percent), (WindowKind::Week, 16.0));
        assert_eq!(week.resets_at_ms, Some(1_793_303_337_000));
        let credits = usage.credits.unwrap();
        assert_eq!(
            (credits.balance.as_str(), credits.unlimited),
            ("62500.0000000000", false)
        );
        // Codex didn't run since the week started over.
        let later = read(home.path(), 1_793_303_337_000).unwrap();
        let week = &later.windows[0];
        assert_eq!((week.used_percent, week.resets_at_ms), (0.0, None));
        assert_eq!(week.reset_since_read, Some(true));
    }

    #[test]
    fn windows_go_by_their_length_and_older_fields_are_read() {
        let home = tempfile::tempdir().unwrap();
        write(home.path(), "2026/01/01", "2026-01-01T00-00-00-a", OLDER);
        let usage = read(home.path(), THEN).unwrap();
        let kinds: Vec<_> = usage.windows.iter().map(|window| window.kind).collect();
        assert_eq!(kinds, [WindowKind::FiveHour, WindowKind::Week]);
        assert_eq!(usage.windows[0].used_percent, 40.0);
        assert_eq!(usage.windows[0].resets_at_ms, Some(THEN + 600_000));
        assert_eq!(usage.windows[1].used_percent, 9.5);
        assert!(usage.credits.is_none());
    }

    #[test]
    fn the_newest_event_wins_wherever_it_is() {
        let home = tempfile::tempdir().unwrap();
        assert!(read(home.path(), THEN).is_none());
        let used = |percent: &str, at: &str| {
            let line = PRO.replace(
                "\"used_percent\":16.0",
                &format!("\"used_percent\":{percent}"),
            );
            line.replace("2026-10-23T14:26:30.073Z", at)
        };
        let week = || read(home.path(), THEN).unwrap().windows[0].used_percent;
        let old = used("3.0", "2026-09-30T10:00:00Z");
        let old = write(home.path(), "2026/09/30", "2026-09-30T10-00-00-a", &old);
        write(home.path(), "2026/10/23", "2026-10-23T11-25-28-b", PRO);
        // The newest one has no event yet, and a long line at its end.
        let long = format!("{{\"type\":\"{}\"}}\n", "x".repeat(CHUNK as usize * 2));
        write(home.path(), "2026/10/23", "2026-10-23T12-00-00-c", &long);
        assert_eq!(week(), 16.0);
        // A session of the older day goes on.
        std::fs::write(&old, used("21.0", "2026-10-23T15:00:00Z") + &long).unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        let file = File::options().write(true).open(&old).unwrap();
        file.set_modified(later).unwrap();
        assert_eq!(week(), 21.0);
    }
}
