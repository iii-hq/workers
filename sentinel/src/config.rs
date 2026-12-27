//! The operator-facing configuration, registered with the `configuration`
//! worker under the id `sentinel` and hot-reloaded in place.
//!
//! Every field has a shipped default, so a partial document is valid and an
//! unknown key is a typo rather than a silently ignored setting. What the
//! operator actually has to choose is small: which projects map to which
//! workers, and which model an investigation opens with.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::str::FromStr;

use cron::Schedule;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SentinelError;

/// Sources of error events: the engine's `observability::on-span` and
/// `observability::on-log`. Turning one off disposes its observer rather than
/// filtering downstream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct SourcesConfigV1 {
    pub trace: TraceSourceConfigV1,
    pub log: LogSourceConfigV1,
}

impl Default for SourcesConfigV1 {
    fn default() -> Self {
        Self {
            trace: TraceSourceConfigV1 { enabled: true },
            log: LogSourceConfigV1 {
                enabled: true,
                join_window_ms: 2_000,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct TraceSourceConfigV1 {
    pub enabled: bool,
}

impl Default for TraceSourceConfigV1 {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct LogSourceConfigV1 {
    pub enabled: bool,
    /// How long an ERROR log waits for the error span of its own trace before
    /// it is promoted to a group of its own. Logs are emitted inside the
    /// handler and the span closes after, so the log almost always arrives
    /// first: this window is the wait, not a race.
    pub join_window_ms: u64,
}

impl Default for LogSourceConfigV1 {
    fn default() -> Self {
        Self {
            enabled: true,
            join_window_ms: 2_000,
        }
    }
}

/// The ingest circuit breaker. Retries cover a hiccup; these cover the
/// database being down, and stop the queue from amplifying it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct IngestConfigV1 {
    pub breaker_failures: u32,
    pub breaker_cooldown_ms: u64,
}

impl Default for IngestConfigV1 {
    fn default() -> Self {
        Self {
            breaker_failures: 5,
            breaker_cooldown_ms: 30_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct FingerprintConfigV1 {
    /// Markers after which a number is part of the error's identity and is
    /// never masked: `HTTP 429` and `HTTP 500` are different failures and
    /// must not collapse into one group.
    pub identity_numbers: Vec<String>,
}

impl Default for FingerprintConfigV1 {
    fn default() -> Self {
        Self {
            identity_numbers: ["HTTP", "status", "code", "errno", "exit", "signal", "port"]
                .into_iter()
                .map(str::to_string)
                .collect(),
        }
    }
}

/// Extra value patterns to redact on capture. The built-in set (bearer
/// tokens, JWTs, prefixed API keys, PEM blocks, URL credentials, sensitive
/// `key=value` pairs, e-mail addresses) always runs; these are the shapes a
/// particular deployment also considers secret.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct RedactionConfigV1 {
    pub patterns: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct EvidenceConfigV1 {
    /// Upper bound on one frozen bundle. Spans furthest from the origin are
    /// dropped first when a trace exceeds it.
    pub max_bytes: u64,
    /// How long after an error span the trace is re-read once, to catch the
    /// ancestors that were still open at capture time. One pass, not polling.
    pub settle_delay_ms: u64,
    /// Upper bound on the evidence digest inlined into the investigation
    /// message. The rest stays in `sentinel::evidence::get`.
    pub message_max_bytes: u64,
}

impl Default for EvidenceConfigV1 {
    fn default() -> Self {
        Self {
            max_bytes: 1_048_576,
            settle_delay_ms: 5_000,
            message_max_bytes: 65_536,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct RetentionConfigV1 {
    /// Bundles kept per group, on top of the first occurrence and one per
    /// distinct worker version — the older ones keep their row and lose their
    /// evidence.
    pub evidence_per_group: u32,
    pub occurrences_per_group: u32,
    /// Evidence one UTC day may add to the store, in MB, all groups together.
    /// Past it an error is still counted and recorded, without its trace; the
    /// first one of a new group keeps it. 0 takes the limit off; without the
    /// setting it is 256.
    // A sentinel from before it refuses a configuration that has it, and the
    // first one to start writes its defaults into the store.
    #[serde(skip_serializing_if = "is_default_evidence_mb")]
    pub evidence_mb_per_day: u32,
    pub buckets_days: u32,
    /// Groups with no occurrence for this long that are resolved, ignored or
    /// that nobody ever looked at are archived: the row stays, the evidence
    /// goes. One that fails again comes back.
    pub resolved_ttl_days: u32,
    /// Six- or seven-field UTC cron expression for the daily prune.
    pub cron: String,
}

const DEFAULT_EVIDENCE_MB_PER_DAY: u32 = 256;

fn is_default_evidence_mb(mb: &u32) -> bool {
    *mb == DEFAULT_EVIDENCE_MB_PER_DAY
}

impl Default for RetentionConfigV1 {
    fn default() -> Self {
        Self {
            evidence_per_group: 5,
            occurrences_per_group: 1_000,
            evidence_mb_per_day: DEFAULT_EVIDENCE_MB_PER_DAY,
            buckets_days: 30,
            resolved_ttl_days: 90,
            cron: "0 0 3 * * *".into(),
        }
    }
}

/// The model an investigation opens with. There are no turn, token or cost
/// ceilings: the session runs beside the group's page, the user watches it,
/// and Stop is one click away.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct InvestigationConfigV1 {
    /// Catalog id such as `anthropic::claude-sonnet-5`. Empty means every
    /// investigation must name its own.
    pub model: String,
    /// Explicit provider, when `model` is not a catalog id that carries one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

/// Sorting the noise from the defects. A group waits `delay_ms` after it is
/// first seen — long enough for a restart to finish registering what it was
/// missing — and is then classified once: by a deterministic check when one
/// applies, otherwise by `judge::evaluate`. Without a judge deployed the
/// groups simply stay untriaged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct TriageConfigV1 {
    pub enabled: bool,
    pub delay_ms: u64,
    /// The model the judge answers with, as its provider names it. Empty
    /// keeps the provider's own default.
    pub model: String,
    /// The `judge-<provider>` worker asked, such as `openai`. Unset keeps the
    /// judge's default provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

impl Default for TriageConfigV1 {
    fn default() -> Self {
        Self {
            enabled: true,
            delay_ms: 300_000,
            model: String::new(),
            provider: None,
        }
    }
}

/// Where a worker's source lives on this machine. A worker with no repository
/// is still grouped, still investigated — the agent just works from the
/// evidence alone and says so.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct RepositoryConfigV1 {
    pub id: String,
    /// Absolute path to a local checkout.
    pub path: String,
    /// Workers whose code lives in this checkout. A worker belongs to at most
    /// one repository.
    pub workers: Vec<String>,
}

/// Optional durable JSON copies in `storage`. The database stays the source
/// of truth; an empty bucket disables the copy entirely.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct ArchiveConfigV1 {
    pub bucket: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct WorkerConfig {
    pub enabled: bool,
    pub sources: SourcesConfigV1,
    pub ingest: IngestConfigV1,
    pub fingerprint: FingerprintConfigV1,
    /// Service names never ingested, on top of this worker's own.
    pub ignore_services: Vec<String>,
    /// Attribute keys kept in evidence beyond the built-in allowlist.
    pub attribute_allowlist: Vec<String>,
    pub redaction: RedactionConfigV1,
    pub evidence: EvidenceConfigV1,
    pub retention: RetentionConfigV1,
    pub investigation: InvestigationConfigV1,
    pub triage: TriageConfigV1,
    /// Where each worker's source lives, so an investigation can read it.
    pub projects: Vec<RepositoryConfigV1>,
    /// The name `projects` had until 2026-09. Still read, so a value stored
    /// under it keeps working; folded into `projects` by
    /// [`WorkerConfig::fold_former_keys`] and never written back.
    // An `Option`, because the schema generator lists a `skip_serializing`
    // field as required whatever its default — and a required former name
    // would refuse every value saved under the new one.
    #[serde(rename = "repositories", default, skip_serializing)]
    #[schemars(description = "Deprecated: the former name of `projects`. Read, never written.")]
    pub former_repositories: Option<Vec<RepositoryConfigV1>>,
    /// Span `service.name` to registered worker name, for SDKs that report a
    /// binary name instead of the name the worker registered with.
    pub service_aliases: BTreeMap<String, String>,
    /// `database` worker connection name.
    pub database: String,
    /// How long the worker/function registry snapshot is trusted.
    pub workers_ttl_ms: u64,
    pub archive: ArchiveConfigV1,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            sources: SourcesConfigV1::default(),
            ingest: IngestConfigV1::default(),
            fingerprint: FingerprintConfigV1::default(),
            ignore_services: Vec::new(),
            attribute_allowlist: Vec::new(),
            redaction: RedactionConfigV1::default(),
            evidence: EvidenceConfigV1::default(),
            retention: RetentionConfigV1::default(),
            investigation: InvestigationConfigV1::default(),
            triage: TriageConfigV1::default(),
            projects: Vec::new(),
            former_repositories: None,
            service_aliases: BTreeMap::new(),
            database: "primary".into(),
            workers_ttl_ms: 60_000,
            archive: ArchiveConfigV1::default(),
        }
    }
}

impl WorkerConfig {
    /// Move a value stored under a former key name to the current one. Both
    /// set is refused: which of the two is meant cannot be guessed.
    pub fn fold_former_keys(&mut self) -> Result<(), SentinelError> {
        let Some(former) = self.former_repositories.take() else {
            return Ok(());
        };
        if former.is_empty() {
            return Ok(());
        }
        if !self.projects.is_empty() {
            return Err(invalid(
                "both projects and its former name repositories are set; keep projects",
            ));
        }
        self.projects = former;
        Ok(())
    }

    /// Reject a configuration the worker cannot honour. A missing repository
    /// directory is deliberately *not* an error: it disables code access for
    /// those workers and shows as `exists: false` in `sentinel::status`,
    /// because a checkout that is moved or not yet cloned must not stop the
    /// monitor from grouping errors.
    pub fn validate(&self) -> Result<(), SentinelError> {
        self.validate_repositories()?;
        self.validate_sources()?;
        self.validate_evidence()?;
        self.validate_retention()?;

        for (index, pattern) in self.redaction.patterns.iter().enumerate() {
            regex::Regex::new(pattern).map_err(|error| {
                invalid(format!(
                    "redaction.patterns[{index}] is not a valid regular expression: {error}"
                ))
            })?;
        }

        for marker in &self.fingerprint.identity_numbers {
            if marker.trim().is_empty() || marker.split_whitespace().count() != 1 {
                return Err(invalid(
                    "fingerprint.identity_numbers entries must be single non-empty tokens",
                ));
            }
        }

        if self
            .investigation
            .provider
            .as_ref()
            .is_some_and(|provider| provider.trim().is_empty())
        {
            return Err(invalid("investigation.provider cannot be empty when set"));
        }

        // The judge refuses any other name, and a refused call only pauses
        // triage: better to say so where the value is typed.
        if self.triage.provider.as_ref().is_some_and(|provider| {
            provider.is_empty()
                || provider.len() > 64
                || !provider
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        }) {
            return Err(invalid(
                "triage.provider must be a judge-<provider> suffix: lowercase letters, digits and hyphens, at most 64",
            ));
        }

        for (span_service, worker) in &self.service_aliases {
            if span_service.trim().is_empty() || worker.trim().is_empty() {
                return Err(invalid("service_aliases keys and values cannot be empty"));
            }
        }

        if self.database.trim().is_empty() {
            return Err(invalid("database cannot be empty"));
        }
        if self.workers_ttl_ms < 1_000 {
            return Err(invalid("workers_ttl_ms must be at least 1000"));
        }
        if self.archive.bucket.trim().is_empty() && self.archive.prefix.is_some() {
            return Err(invalid("archive.prefix needs an archive.bucket"));
        }
        if self
            .archive
            .prefix
            .as_ref()
            .is_some_and(|prefix| prefix.contains("..") || prefix.contains('\\'))
        {
            return Err(invalid("archive.prefix cannot contain '..' or backslashes"));
        }
        Ok(())
    }

    fn validate_repositories(&self) -> Result<(), SentinelError> {
        let mut ids = HashSet::new();
        let mut workers = HashSet::new();
        for repository in &self.projects {
            if repository.id.trim().is_empty() {
                return Err(invalid("project id cannot be empty"));
            }
            if !ids.insert(repository.id.as_str()) {
                return Err(invalid(format!(
                    "project id {} is configured more than once",
                    repository.id
                )));
            }
            if !Path::new(&repository.path).is_absolute() {
                return Err(invalid(format!(
                    "project {} path must be absolute",
                    repository.id
                )));
            }
            for worker in &repository.workers {
                if worker.trim().is_empty() {
                    return Err(invalid(format!(
                        "repository {} lists an empty worker name",
                        repository.id
                    )));
                }
                if !workers.insert(worker.as_str()) {
                    return Err(invalid(format!(
                        "worker {worker} is mapped to more than one project"
                    )));
                }
            }
        }
        Ok(())
    }

    fn validate_sources(&self) -> Result<(), SentinelError> {
        if !(100..=60_000).contains(&self.sources.log.join_window_ms) {
            return Err(invalid(
                "sources.log.join_window_ms must be between 100 and 60000",
            ));
        }
        if self.ingest.breaker_failures == 0 {
            return Err(invalid("ingest.breaker_failures must be positive"));
        }
        if self.ingest.breaker_cooldown_ms < 1_000 {
            return Err(invalid("ingest.breaker_cooldown_ms must be at least 1000"));
        }
        Ok(())
    }

    fn validate_evidence(&self) -> Result<(), SentinelError> {
        if self.evidence.max_bytes < 65_536 {
            return Err(invalid("evidence.max_bytes must be at least 65536"));
        }
        if self.evidence.message_max_bytes < 4_096 {
            return Err(invalid("evidence.message_max_bytes must be at least 4096"));
        }
        if self.evidence.message_max_bytes > self.evidence.max_bytes {
            return Err(invalid(
                "evidence.message_max_bytes cannot exceed evidence.max_bytes",
            ));
        }
        if self.evidence.settle_delay_ms > 60_000 {
            return Err(invalid("evidence.settle_delay_ms cannot exceed 60000"));
        }
        Ok(())
    }

    fn validate_retention(&self) -> Result<(), SentinelError> {
        if self.retention.evidence_per_group == 0 {
            return Err(invalid("retention.evidence_per_group must be positive"));
        }
        if self.retention.occurrences_per_group == 0 {
            return Err(invalid("retention.occurrences_per_group must be positive"));
        }
        if self.retention.buckets_days == 0 {
            return Err(invalid("retention.buckets_days must be positive"));
        }
        if self.retention.resolved_ttl_days == 0 {
            return Err(invalid("retention.resolved_ttl_days must be positive"));
        }
        let expression = self.retention.cron.trim();
        if expression != self.retention.cron
            || !matches!(expression.split_whitespace().count(), 6 | 7)
        {
            return Err(invalid(
                "retention.cron must be a trimmed six- or seven-field UTC cron expression",
            ));
        }
        Schedule::from_str(expression)
            .map_err(|error| invalid(format!("retention.cron is invalid: {error}")))?;
        Ok(())
    }

    /// The repository holding a worker's source, when one is mapped.
    /// The repository a mapped id names, for a caller that already resolved
    /// one and only kept the id.
    pub fn repository_for_worker_id(&self, id: Option<&str>) -> Option<&RepositoryConfigV1> {
        let id = id?;
        self.projects.iter().find(|repository| repository.id == id)
    }

    pub fn repository_for_worker(&self, worker: &str) -> Option<&RepositoryConfigV1> {
        self.projects
            .iter()
            .find(|repository| repository.workers.iter().any(|name| name == worker))
    }

    /// The registered worker name a span's `service.name` stands for.
    pub fn resolve_service_alias<'a>(&'a self, service_name: &'a str) -> &'a str {
        self.service_aliases
            .get(service_name)
            .map(String::as_str)
            .unwrap_or(service_name)
    }
}

fn invalid(message: impl Into<String>) -> SentinelError {
    SentinelError::InvalidRequest(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mapped(id: &str, path: &str, workers: &[&str]) -> RepositoryConfigV1 {
        RepositoryConfigV1 {
            id: id.into(),
            path: path.into(),
            workers: workers.iter().map(|worker| worker.to_string()).collect(),
        }
    }

    #[test]
    fn shipped_defaults_are_idle_and_valid() {
        let config = WorkerConfig::default();
        assert!(config.projects.is_empty());
        assert!(config.investigation.model.is_empty());
        assert!(config.archive.bucket.is_empty());
        assert_eq!(config.database, "primary");
        config.validate().expect("shipped defaults validate");
    }

    #[test]
    fn a_partial_document_fills_in_from_the_shipped_defaults() {
        let config: WorkerConfig = serde_json::from_value(serde_json::json!({
            "investigation": { "model": "anthropic::claude-sonnet-5" }
        }))
        .expect("a partial document is valid");
        assert_eq!(config.investigation.model, "anthropic::claude-sonnet-5");
        assert_eq!(config.sources.log.join_window_ms, 2_000);
        assert_eq!(config.retention.evidence_per_group, 5);
    }

    #[test]
    fn an_unknown_key_is_rejected_rather_than_silently_ignored() {
        let error = serde_json::from_value::<WorkerConfig>(serde_json::json!({
            "investigaton": { "model": "x" }
        }))
        .expect_err("a typo must not parse");
        assert!(error.to_string().contains("investigaton"));
    }

    #[test]
    fn a_relative_repository_path_is_rejected() {
        let config = WorkerConfig {
            projects: vec![mapped("workers", "workspaces/workers", &["harness"])],
            ..WorkerConfig::default()
        };
        let error = config.validate().expect_err("relative path");
        assert!(error.to_string().contains("must be absolute"));
    }

    #[test]
    fn a_missing_directory_is_allowed_so_grouping_survives_a_moved_checkout() {
        let config = WorkerConfig {
            projects: vec![mapped("workers", "/nonexistent/workers", &["harness"])],
            ..WorkerConfig::default()
        };
        config.validate().expect("a missing checkout is not fatal");
    }

    #[test]
    fn a_value_stored_under_the_former_key_still_maps_its_projects() {
        let mut config: WorkerConfig = serde_json::from_value(serde_json::json!({
            "repositories": [{ "id": "workers", "path": "/w", "workers": ["harness"] }]
        }))
        .expect("the former key is still read");
        config.fold_former_keys().expect("folded");
        assert_eq!(config.projects[0].id, "workers");
        assert!(config.former_repositories.is_none());
        let written = serde_json::to_value(&config).unwrap();
        assert!(written.get("repositories").is_none(), "never written back");
        assert_eq!(written["projects"][0]["id"], "workers");

        let mut both: WorkerConfig = serde_json::from_value(serde_json::json!({
            "projects": [{ "id": "a", "path": "/a", "workers": [] }],
            "repositories": [{ "id": "b", "path": "/b", "workers": [] }]
        }))
        .unwrap();
        assert!(
            both.fold_former_keys().is_err(),
            "which one is meant cannot be guessed"
        );
    }

    #[test]
    fn a_setting_older_sentinels_refuse_is_written_only_when_it_is_set() {
        let written = |config: &WorkerConfig| serde_json::to_value(config).unwrap();
        let mut config = WorkerConfig::default();
        let retention = &written(&config)["retention"];
        assert!(retention.get("evidence_mb_per_day").is_none());
        assert_eq!(retention["evidence_per_group"], 5, "the others are");
        let read: WorkerConfig = serde_json::from_value(written(&config)).unwrap();
        assert_eq!(read, config);
        for set in [0, 1, 512] {
            config.retention.evidence_mb_per_day = set;
            assert_eq!(written(&config)["retention"]["evidence_mb_per_day"], set);
        }
    }

    #[test]
    fn a_worker_cannot_belong_to_two_repositories() {
        let config = WorkerConfig {
            projects: vec![
                mapped("workers", "/tmp/workers", &["harness"]),
                mapped("fork", "/tmp/fork", &["harness"]),
            ],
            ..WorkerConfig::default()
        };
        let error = config.validate().expect_err("duplicate worker mapping");
        assert!(error.to_string().contains("more than one project"));
    }

    #[test]
    fn an_invalid_redaction_pattern_is_rejected() {
        let config = WorkerConfig {
            redaction: RedactionConfigV1 {
                patterns: vec!["([unclosed".into()],
            },
            ..WorkerConfig::default()
        };
        let error = config.validate().expect_err("invalid regex");
        assert!(error.to_string().contains("redaction.patterns[0]"));
    }

    #[test]
    fn a_judge_provider_must_be_a_worker_name_suffix() {
        let mut config = WorkerConfig::default();
        config.triage.provider = Some("openai".into());
        config.validate().expect("a worker-name suffix");
        for bad in ["", "OpenAI", "judge::openai"] {
            config.triage.provider = Some(bad.into());
            let error = config.validate().expect_err(bad);
            assert!(error.to_string().contains("triage.provider"));
        }
    }

    #[test]
    fn an_invalid_prune_schedule_is_rejected() {
        let config = WorkerConfig {
            retention: RetentionConfigV1 {
                cron: "every tuesday".into(),
                ..RetentionConfigV1::default()
            },
            ..WorkerConfig::default()
        };
        let error = config.validate().expect_err("invalid cron");
        assert!(error.to_string().contains("retention.cron"));
    }

    #[test]
    fn the_message_digest_cannot_outgrow_the_bundle_it_comes_from() {
        let config = WorkerConfig {
            evidence: EvidenceConfigV1 {
                max_bytes: 65_536,
                message_max_bytes: 131_072,
                ..EvidenceConfigV1::default()
            },
            ..WorkerConfig::default()
        };
        let error = config.validate().expect_err("digest larger than bundle");
        assert!(error.to_string().contains("message_max_bytes"));
    }

    #[test]
    fn repository_and_alias_lookups_answer_what_the_ingest_asks() {
        let mut config = WorkerConfig {
            projects: vec![mapped("workers", "/tmp/workers", &["harness", "ade"])],
            ..WorkerConfig::default()
        };
        config
            .service_aliases
            .insert("sentinel-bin".into(), "sentinel".into());

        assert_eq!(
            config.repository_for_worker("ade").map(|r| r.id.as_str()),
            Some("workers")
        );
        assert!(config.repository_for_worker("queue").is_none());
        assert_eq!(config.resolve_service_alias("sentinel-bin"), "sentinel");
        assert_eq!(config.resolve_service_alias("queue"), "queue");
    }
}
