//! An account's usage, from what Codex records (D126): each turn leaves a
//! `token_count` event in `$CODEX_HOME/sessions/YYYY/MM/DD/rollout-*.jsonl`
//! with the account's `rate_limits`. As the tmux worker reads them
//! (`tmux/src/accounts/codex.rs`). Read-only.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::DateTime;
use iii_harness_accounts::wire::{AccountUsage, Credits, UsageWindow, WindowKind};
use serde_json::Value;

/// How many of the newest rollouts may be looked through for an event.
const ROLLOUTS_TRIED: usize = 6;
/// How far back one is read, and all of them together.
const TAIL_LIMIT: u64 = 4 * 1024 * 1024;
const READ_BUDGET: u64 = 8 * 1024 * 1024;
const CHUNK: u64 = 256 * 1024;

/// How long ago a folder must have changed for its time to tell a later change.
const SETTLED: Duration = Duration::from_secs(2);
/// The beginning of a rollout, where the first line's time is.
const BEGINNING: u64 = 256;

/// What was read of an account's rollouts, not to read it again.
#[derive(Default)]
pub struct Rollouts {
    /// A day's rollouts, as its folder was when it was last changed.
    days: HashMap<PathBuf, (SystemTime, Vec<PathBuf>)>,
    files: HashMap<PathBuf, Rollout>,
}

/// One rollout, as it was when it was this long and written then.
struct Rollout {
    written_ms: u64,
    len: u64,
    began_ms: u64,
    /// Its latest event.
    event: Option<AccountUsage>,
}

impl Rollouts {
    /// The latest usage under `home` as it is at `now_ms`, of the person who
    /// is there since `since_ms`. The newest rollouts, last written first, are
    /// each read from their end until an event is found; one written before
    /// that event can't hold a newer one. A session goes on as the person who
    /// began it, whoever signs in meanwhile: one begun before them doesn't
    /// count. Blocking.
    pub fn read(&mut self, home: &Path, since_ms: u64, now_ms: u64) -> Option<AccountUsage> {
        let files = self.newest(&home.join("sessions"));
        let mut before = std::mem::take(&mut self.files);
        let mut budget = READ_BUDGET;
        let mut best: Option<AccountUsage> = None;
        let mut tried = 0;
        for (written_ms, len, path) in files {
            let newer = |best: &AccountUsage| best.as_of_ms > written_ms;
            if written_ms < since_ms
                || best.as_ref().is_some_and(newer)
                || budget == 0
                || tried == ROLLOUTS_TRIED
            {
                break;
            }
            let known = before
                .remove(&path)
                .filter(|known| (known.written_ms, known.len) == (written_ms, len));
            let began_ms = known.as_ref().map(|known| known.began_ms);
            let Some(began_ms) = began_ms.or_else(|| began(&path)) else {
                continue;
            };
            if began_ms < since_ms {
                continue;
            }
            tried += 1;
            let (event, whole) = match known {
                Some(known) => (known.event, true),
                None => {
                    let (event, read) = last_event(&path, budget.min(TAIL_LIMIT));
                    budget = budget.saturating_sub(read);
                    let whole = event.is_some() || read >= len.min(TAIL_LIMIT);
                    (event, whole)
                }
            };
            let newest = event.as_ref().filter(|event| {
                let newest = |best: &AccountUsage| event.as_of_ms > best.as_of_ms;
                event.as_of_ms >= since_ms && best.as_ref().is_none_or(newest)
            });
            best = newest.cloned().or(best);
            if whole {
                let rollout = Rollout {
                    written_ms,
                    len,
                    began_ms,
                    event,
                };
                self.files.insert(path, rollout);
            }
        }
        let mut usage = best?;
        settle(&mut usage, now_ms);
        Some(usage)
    }

    /// The rollouts, the one written last first, with when that was and how long
    /// they are. Of every day's folder: a session goes on in the one it began in.
    fn newest(&mut self, sessions: &Path) -> Vec<(u64, u64, PathBuf)> {
        let within = |folders: Vec<PathBuf>| {
            let inner = folders.iter().filter_map(|folder| entries(folder).ok());
            inner.flatten().collect::<Vec<_>>()
        };
        let mut days = HashMap::new();
        let mut found = Vec::new();
        for day in within(within(within(vec![sessions.into()]))) {
            let Ok(changed) = std::fs::metadata(&day).and_then(|day| day.modified()) else {
                continue;
            };
            let known = self.days.remove(&day);
            let known = known.filter(|(then, _)| *then == changed);
            // One that can't be listed now isn't empty: it is looked at again.
            let Some(files) = known
                .map(|(_, files)| files)
                .or_else(|| rollouts(&day).ok())
            else {
                continue;
            };
            found.extend(files.iter().filter_map(|path| {
                let (written, len) = written(path)?;
                Some((written, len, path.clone()))
            }));
            // One just changed may change again at the same time.
            if changed.elapsed().is_ok_and(|since| since > SETTLED) {
                days.insert(day, (changed, files));
            }
        }
        self.days = days;
        found.sort_by(|one, other| (other.0, &other.2).cmp(&(one.0, &one.2)));
        found
    }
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

/// When the session in `path` began: the time its first line has, which comes
/// before anything of any length.
fn began(path: &Path) -> Option<u64> {
    let mut beginning = Vec::new();
    let file = File::open(path).ok()?;
    file.take(BEGINNING).read_to_end(&mut beginning).ok()?;
    let beginning = String::from_utf8_lossy(&beginning);
    let (_, time) = beginning.split_once("\"timestamp\":\"")?;
    time_ms(&Value::from(time.split_once('"')?.0))
}

fn rollouts(day: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files = entries(day)?;
    files.retain(|path| {
        let name = path.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| name.starts_with("rollout-") && name.ends_with(".jsonl"))
    });
    Ok(files)
}

/// All of them, or an error.
fn entries(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let entries = std::fs::read_dir(folder)?;
    entries.map(|entry| Ok(entry?.path())).collect()
}

/// When `path` was written, and how long it is.
fn written(path: &Path) -> Option<(u64, u64)> {
    let file = std::fs::metadata(path).ok()?;
    let written = file.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((written.as_millis() as u64, file.len()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Lines as Codex writes them, with made-up numbers.
    pub(crate) const PRO: &str = include_str!("../../tests/fixtures/rollout-pro.jsonl");
    const OLDER: &str = include_str!("../../tests/fixtures/rollout-older.jsonl");

    /// Before every reset in the fixtures.
    const THEN: u64 = 1_767_225_600_000;

    /// For somebody who was always there.
    fn read(home: &Path, now_ms: u64) -> Option<AccountUsage> {
        Rollouts::default().read(home, 0, now_ms)
    }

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
        // A session of the older day goes on, behind the folders of more than
        // are looked through.
        for file in 0..ROLLOUTS_TRIED {
            let name = format!("2026-10-23T13-00-0{file}-d");
            write(home.path(), "2026/10/23", &name, PRO);
        }
        assert_eq!(week(), 16.0);
        std::fs::write(&old, used("21.0", "2026-10-23T15:00:00Z") + &long).unwrap();
        let later = SystemTime::now() + Duration::from_secs(60);
        let file = File::options().write(true).open(&old).unwrap();
        file.set_modified(later).unwrap();
        assert_eq!(week(), 21.0);
    }

    #[test]
    fn a_day_that_could_not_be_listed_is_listed_again() {
        let home = tempfile::tempdir().unwrap();
        let mut rollouts = Rollouts::default();
        let mut read = || rollouts.read(home.path(), 0, THEN).is_some();
        let day = home.path().join("sessions/2026/10/23");
        std::fs::create_dir_all(day.parent().unwrap()).unwrap();
        // What nobody can list, also not root.
        std::fs::write(&day, "").unwrap();
        let then = SystemTime::now() - Duration::from_secs(60);
        let touch = || File::open(&day).unwrap().set_modified(then).unwrap();
        touch();
        assert!(!read());
        std::fs::remove_file(&day).unwrap();
        write(home.path(), "2026/10/23", "2026-10-23T14-26-30-a", PRO);
        // It says of itself that nothing changed.
        touch();
        assert!(read());
    }

    #[test]
    fn only_what_the_person_there_now_did_counts() {
        let home = tempfile::tempdir().unwrap();
        let at = |time: &str| time_ms(&Value::from(time)).unwrap();
        let since = |ms| Rollouts::default().read(home.path(), ms, THEN);
        let day = "2026/10/23";
        write(home.path(), day, "2026-10-23T14-26-00-a", PRO);
        assert!(since(at("2026-10-23T14:26:00Z")).is_some());
        // A session the one before them began goes on as theirs.
        assert!(since(at("2026-10-23T14:26:10Z")).is_none());
        let later = PRO.replace("2026-10-23T14:26", "2026-10-23T16:26");
        write(home.path(), day, "2026-10-23T16-26-00-b", &later);
        assert!(since(at("2026-10-23T14:26:10Z")).is_some());
        // However many of those there are, all written after this person's.
        for file in 0..ROLLOUTS_TRIED {
            let name = format!("2026-10-22T14-26-0{file}-c");
            let file = write(home.path(), "2026/10/22", &name, PRO);
            let later = SystemTime::now() + Duration::from_secs(60);
            File::open(file).unwrap().set_modified(later).unwrap();
        }
        assert!(since(at("2026-10-23T14:26:10Z")).is_some());
        // Nobody can tell when this one began.
        let (_, event) = later.split_once('\n').unwrap();
        let event = format!("{{}}\n{}", " ".repeat(BEGINNING as usize) + event);
        write(home.path(), day, "2026-10-23T16-26-00-b", &event);
        assert!(since(at("2026-10-23T14:26:10Z")).is_none());
    }

    #[test]
    fn what_was_read_is_not_read_again() {
        let home = tempfile::tempdir().unwrap();
        let mut rollouts = Rollouts::default();
        let mut week = || {
            let usage = rollouts.read(home.path(), 0, THEN);
            usage.map(|usage| usage.windows[0].used_percent)
        };
        let day = "2026/10/23";
        let first = write(home.path(), day, "2026-10-23T14-26-30-a", PRO);
        let sessions = home.path().join("sessions");
        let then = SystemTime::now() - Duration::from_secs(60);
        let touch = |path: &Path, at| File::open(path).unwrap().set_modified(at).unwrap();
        touch(&first, then);
        touch(&sessions.join(day), then);
        assert_eq!(week(), Some(16.0));
        // Neither the file nor its folder says it changed.
        let other = PRO.replace("\"used_percent\":16.0", "\"used_percent\":61.0");
        std::fs::write(&first, &other).unwrap();
        touch(&first, then);
        assert_eq!(week(), Some(16.0));
        touch(&first, then + Duration::from_secs(1));
        assert_eq!(week(), Some(61.0));
        // A session that begins is seen at once.
        let newer = PRO.replace("2026-10-23T14:26:30.073Z", "2026-10-23T16:00:00Z");
        write(home.path(), day, "2026-10-23T16-00-00-b", &newer);
        assert_eq!(week(), Some(16.0));
    }
}
