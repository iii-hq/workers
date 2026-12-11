//! Shared state: JSON files in the data dir (atomic writes), errors, clock.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::types::*;

// ---------- errors ----------

#[derive(Debug, Clone)]
pub struct ApiError {
    pub code: &'static str,
    pub message: String,
}
pub type R<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_request", message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new("not_found", message)
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new("conflict", message)
    }
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for ApiError {}
impl From<std::io::Error> for ApiError {
    fn from(e: std::io::Error) -> Self {
        Self::new("io", e.to_string())
    }
}
impl From<serde_json::Error> for ApiError {
    fn from(e: serde_json::Error) -> Self {
        Self::new("serialization", e.to_string())
    }
}
impl From<ApiError> for iii_sdk::errors::Error {
    fn from(e: ApiError) -> Self {
        iii_sdk::errors::Error::Remote {
            code: e.code.into(),
            message: e.message,
            stacktrace: None,
        }
    }
}

// ---------- clock ----------

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// RFC 3339 UTC from epoch seconds (Hinnant's civil-from-days).
pub fn iso(secs: i64) -> String {
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

pub fn now_iso() -> String {
    iso(now_secs())
}

/// Epoch seconds from `iso`'s own format (`YYYY-MM-DDTHH:MM:SSZ`); the inverse
/// of the civil date above (Hinnant's days-from-civil).
pub fn parse_iso(s: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (hh, mm, ss) = (n(11..13)?, n(14..16)?, n(17..19)?);
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400 + hh * 3600 + mm * 60 + ss)
}

#[test]
fn parse_iso_inverts_iso() {
    for t in [0, 951_782_400, 1_796_870_000, 4_102_444_799] {
        assert_eq!(parse_iso(&iso(t)), Some(t));
    }
    assert_eq!(parse_iso("nope"), None);
}

/// 8 hex chars that differ per call (time, pid, counter); not a secret.
pub fn short_id() -> String {
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seed = format!(
        "{nanos}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    );
    Sha256::digest(seed.as_bytes())
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ---------- files ----------

/// Write through a temp file and rename, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> R<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp-{}", short_id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

pub fn write_json(path: &Path, value: &impl Serialize) -> R<()> {
    write_atomic(path, &serde_json::to_vec_pretty(value)?)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes)
        .map_err(|e| tracing::warn!(path = %path.display(), %e, "unreadable data file ignored"))
        .ok()
}

fn read_dir_json<T: DeserializeOwned>(dir: &Path) -> Vec<T> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    rd.flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| read_json(&e.path()))
        .collect()
}

// ---------- state ----------

/// One campaign as stored: the run plus its cases and the occurrences the
/// opportunities are built from.
#[derive(Serialize, Deserialize, Clone)]
pub struct RunFile {
    pub run: Run,
    pub cases: Vec<CaseRec>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct CaseRec {
    pub case: Case,
    pub hits: Vec<crate::measure::Hit>,
}

pub struct State {
    pub cfg: Config,
    pub runs: BTreeMap<u64, RunFile>,
    pub fixes: BTreeMap<String, FixRec>,
    pub dismissed: BTreeMap<String, String>,
    pub ingest: IngestState,
}

pub struct App {
    pub dir: PathBuf,
    pub gh_bin: String,
    pub poll: Duration,
    st: Mutex<State>,
    pub cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl App {
    pub fn open(dir: PathBuf, gh_bin: String, poll: Duration) -> R<Arc<App>> {
        std::fs::create_dir_all(&dir)?;
        let cfg: Config = read_json(&dir.join("config.json")).unwrap_or_default();
        let runs = read_dir_json::<RunFile>(&dir.join("runs"))
            .into_iter()
            .map(|r| (r.run.gh_run_id, r))
            .collect();
        let fixes = read_dir_json::<FixRec>(&dir.join("fixes"))
            .into_iter()
            .map(|f| (f.fix.id.clone(), f))
            .collect();
        let dismissed = read_json(&dir.join("dismissed.json")).unwrap_or_default();
        Ok(Arc::new(App {
            dir,
            gh_bin,
            poll,
            st: Mutex::new(State {
                cfg,
                runs,
                fixes,
                dismissed,
                ingest: IngestState::default(),
            }),
            cancels: Mutex::new(HashMap::new()),
        }))
    }

    pub fn st(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn cfg(&self) -> Config {
        self.st().cfg.clone()
    }

    pub fn set_config(&self, cfg: Config) -> R<()> {
        write_json(&self.dir.join("config.json"), &cfg)?;
        self.st().cfg = cfg;
        Ok(())
    }

    pub fn save_run(&self, rf: RunFile) -> R<()> {
        write_json(
            &self
                .dir
                .join("runs")
                .join(format!("{}.json", rf.run.gh_run_id)),
            &rf,
        )?;
        self.st().runs.insert(rf.run.gh_run_id, rf);
        Ok(())
    }

    pub fn set_dismissed(&self, id: &str, reason: Option<String>) -> R<()> {
        let mut st = self.st();
        match reason {
            Some(r) => st.dismissed.insert(id.to_string(), r),
            None => st.dismissed.remove(id),
        };
        write_json(&self.dir.join("dismissed.json"), &st.dismissed)
    }

    pub fn fix(&self, id: &str) -> R<Fix> {
        self.fix_rec(id).map(|r| r.fix)
    }

    pub fn fix_rec(&self, id: &str) -> R<FixRec> {
        self.st()
            .fixes
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError::not_found(format!("fix {id}")))
    }

    pub fn insert_fix(&self, rec: FixRec) -> R<()> {
        write_json(
            &self.dir.join("fixes").join(format!("{}.json", rec.fix.id)),
            &rec,
        )?;
        self.st().fixes.insert(rec.fix.id.clone(), rec);
        Ok(())
    }

    /// Mutate a fix under the lock, stamp `updated_at` and persist it.
    pub fn update_fix(&self, id: &str, f: impl FnOnce(&mut FixRec)) -> R<Fix> {
        let mut st = self.st();
        let rec = st
            .fixes
            .get_mut(id)
            .ok_or_else(|| ApiError::not_found(format!("fix {id}")))?;
        f(rec);
        rec.fix.updated_at = now_iso();
        write_json(&self.dir.join("fixes").join(format!("{id}.json")), &*rec)?;
        Ok(rec.fix.clone())
    }

    /// Take a coding slot for `id` (queued -> preparing) unless `max` fixes already hold one.
    pub fn claim_slot(&self, id: &str, max: u64) -> R<bool> {
        let mut st = self.st();
        let busy = st
            .fixes
            .values()
            .filter(|r| matches!(r.fix.status, FixStatus::Preparing | FixStatus::Coding))
            .count() as u64;
        if busy >= max {
            return Ok(false);
        }
        let rec = st
            .fixes
            .get_mut(id)
            .ok_or_else(|| ApiError::not_found(format!("fix {id}")))?;
        rec.fix.status = FixStatus::Preparing;
        rec.fix.stage_detail = "Preparing the worktree.".into();
        rec.fix.updated_at = now_iso();
        write_json(&self.dir.join("fixes").join(format!("{id}.json")), &*rec)?;
        Ok(true)
    }

    pub fn cancel_flag(&self, id: &str) -> Arc<AtomicBool> {
        self.cancels
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(id.to_string())
            .or_default()
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_matches_known_instants() {
        assert_eq!(iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso(1_000_000_000), "2001-09-09T01:46:40Z");
        assert_eq!(iso(1_796_862_237), "2026-12-10T00:23:57Z");
    }

    #[test]
    fn files_round_trip_atomically() {
        let dir = std::env::temp_dir().join(format!("eval-store-{}", short_id()));
        let app = App::open(dir.clone(), "gh".into(), Duration::ZERO).unwrap();
        let mut cfg = Config::default();
        cfg.ingest.days = 3;
        app.set_config(cfg.clone()).unwrap();
        app.set_dismissed("op_x", Some("noise".into())).unwrap();
        let again = App::open(dir.clone(), "gh".into(), Duration::ZERO).unwrap();
        assert_eq!(again.cfg(), cfg);
        assert_eq!(
            again.st().dismissed.get("op_x").map(String::as_str),
            Some("noise")
        );
        let leftovers = std::fs::read_dir(&dir).unwrap().flatten().count();
        assert_eq!(leftovers, 2, "config.json and dismissed.json only");
        std::fs::remove_dir_all(dir).ok();
    }
}
