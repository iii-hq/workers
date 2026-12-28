//! `tailscale::policy::*`: the tailnet's access policy file.
//!
//! A wrong policy can cut a person off from their own machines, so saving is
//! guarded three ways:
//!
//! 1. **Validated first.** `set` and `rollback` run the policy and its tests
//!    through the API's validator, plus the operator's
//!    `api.policy_required_tests`, and save nothing when any fails.
//! 2. **No lost update.** `set` takes the `etag` `policy::get` returned and
//!    refuses when the policy changed since.
//! 3. **One-call rollback.** Before saving, the version being replaced is kept
//!    in a `state` scope this worker claims (`state::claim-namespace`), which the
//!    public `state::*` functions no longer reach; `rollback` puts it back with
//!    the id `set` returned, validating it like any save. Nothing is saved until
//!    the `state` worker says that version is persisted.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use iii_sdk::IIIClient;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::{FunctionSpec, register_api_fn, spec};
use crate::api::credentials::lists_function;
use crate::api::{Api, Body, HUJSON, Request, WORKER_NAME, hujson, own_namespace};

pub const GET_ID: &str = "tailscale::policy::get";
pub const VALIDATE_ID: &str = "tailscale::policy::validate";
pub const PREVIEW_ID: &str = "tailscale::policy::preview";
pub const SET_ID: &str = "tailscale::policy::set";
pub const ROLLBACK_ID: &str = "tailscale::policy::rollback";

const GET_DESC: &str =
    "Read the tailnet's access policy file as HuJSON text, with the etag policy::set needs.";
const VALIDATE_DESC: &str = "Check a policy file without saving it: Tailscale parses it and runs its tests, plus the worker's required tests. Changes nothing.";
const PREVIEW_DESC: &str = "Show which rules of a policy file (not saved) would match a user (type=user, preview_for=login) or a destination (type=ipport, preview_for=100.64.0.1:22). Changes nothing.";
const SET_DESC: &str = "Save a new access policy. It is validated first (its tests and the worker's required tests) and nothing is saved if any fails; `etag` from policy::get makes it refuse when someone changed the policy since. The replaced version is kept: policy::rollback with the returned rollback_id restores it. A policy can cut devices off, including the one you are on.";
const ROLLBACK_DESC: &str = "Restore the policy that the last policy::set replaced, by the rollback_id it returned. Refuses when the policy was changed again since, unless force=true. The version it replaces is kept in turn.";

const SCOPE: &str = "tailscale-policy";
/// The one kept version, whichever tailnet it is of: the record says which.
const KEPT_KEY: &str = "previous";
/// Says that what was in the scope before it was claimed is gone.
const CLEAN_KEY: &str = "clean";

/// Held for a whole `set` or `rollback`. Two at once would each take the other's staged record
/// for the earlier rollback point, and lose the real one when both are refused.
static SAVING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct GetInput {}

#[derive(Debug, Serialize, JsonSchema)]
pub struct GetOutput {
    /// The policy file, HuJSON, exactly as stored.
    pub policy: String,
    /// Version tag; pass it to policy::set.
    pub etag: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PolicyInput {
    /// A whole policy file, HuJSON or JSON.
    pub policy: String,
    /// The engine adds this to every call; declared so that it is not refused as unknown.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    _caller_worker_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct TestFailure {
    /// The source the test ran as (a user, group, tag or address).
    pub src: String,
    /// Failed tests; any error makes the policy invalid.
    pub errors: Vec<String>,
    /// Warnings, which do not stop a save (for example a group not synced yet).
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ValidateOutput {
    /// Whether the policy parses and every test passes.
    pub valid: bool,
    /// Tailscale's summary of what it found; warnings give a valid policy one too.
    pub message: Option<String>,
    /// What it found, per source: errors, and warnings a valid policy can have as well.
    pub failures: Vec<TestFailure>,
    /// How many of the worker's required tests were run with it.
    pub required_tests: usize,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PreviewType {
    /// Rules matching a user (`preview_for` is a login name).
    User,
    /// Rules matching a destination (`preview_for` is `ip:port`).
    Ipport,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewInput {
    /// A whole policy file, HuJSON or JSON.
    pub policy: String,
    /// `user` or `ipport`.
    #[serde(rename = "type")]
    pub kind: PreviewType,
    /// A login name, or `ip:port`.
    pub preview_for: String,
    /// The engine adds this to every call; declared so that it is not refused as unknown.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    _caller_worker_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RuleMatch {
    /// Users (or sources) the rule covers.
    pub users: Vec<String>,
    /// Destinations and ports it allows.
    pub ports: Vec<String>,
    /// Line of the rule in the policy file.
    pub line: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PreviewOutput {
    /// Rules that match.
    pub matches: Vec<RuleMatch>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetInput {
    /// The whole new policy file, HuJSON or JSON; saved exactly as given.
    pub policy: String,
    /// The etag policy::get returned; the save is refused when the policy changed since.
    pub etag: String,
    /// The engine adds this to every call; declared so that it is not refused as unknown.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    _caller_worker_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RollbackInput {
    /// The rollback_id policy::set (or a previous rollback) returned.
    pub rollback_id: String,
    /// Restore even though the policy was changed again since.
    #[serde(default)]
    pub force: bool,
    /// The engine adds this to every call; declared so that it is not refused as unknown.
    #[serde(rename = "_caller_worker_id", default)]
    #[schemars(skip)]
    _caller_worker_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SaveOutput {
    /// The validation the save passed.
    pub validation: ValidateOutput,
    /// The new version's etag; absent when the API did not say (read it with policy::get).
    pub etag: Option<String>,
    /// Pass to policy::rollback to restore the version this replaced.
    pub rollback_id: String,
    /// The replaced version's etag.
    pub previous_etag: String,
    /// Whether the new version was noted beside the kept one. The policy is saved either way;
    /// when false, policy::rollback may ask for force=true.
    pub recorded: bool,
    /// Why it was not noted. Do not save the policy again for this.
    pub record_error: Option<String>,
}

/// The version a save replaced, kept for rollback.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Kept {
    id: String,
    policy: String,
    etag: String,
    /// The etag of the version that replaced it; a different current etag means someone changed it since.
    replaced_by: Option<String>,
    kept_at: u64,
    /// Which tailnet saved it ([`tailnet_identity`]). `tailnet: "-"` names whichever tailnet
    /// the credentials reach; a version kept on another is never restored, even with force.
    #[serde(default)]
    tailnet: String,
    /// The versions kept before this one, newest first, until a save is known to have gone
    /// through: while one may not have, any of them can be the one to go back to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    earlier: Vec<Kept>,
}

pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<GetInput, GetOutput>(GET_ID, GET_DESC),
        spec::<PolicyInput, ValidateOutput>(VALIDATE_ID, VALIDATE_DESC),
        spec::<PreviewInput, PreviewOutput>(PREVIEW_ID, PREVIEW_DESC),
        spec::<SetInput, SaveOutput>(SET_ID, SET_DESC),
        spec::<RollbackInput, SaveOutput>(ROLLBACK_ID, ROLLBACK_DESC),
    ]
}

pub fn register(iii: &IIIClient, api: &Arc<Api>) {
    // Claim the rollback scope at start, so nothing can be put there before the first save.
    let claiming = api.clone();
    tokio::spawn(async move {
        if let Err(error) = claim(&claiming).await {
            tracing::warn!(%error, "the policy rollback scope is not claimed yet; the first save claims it");
        }
    });
    // Not observable: an observer would get the policy without the approval a call needs.
    register_api_fn!(
        iii,
        api,
        GET_ID,
        GET_DESC,
        GetInput,
        get,
        "Read the access policy"
    );
    register_api_fn!(
        iii,
        api,
        VALIDATE_ID,
        VALIDATE_DESC,
        PolicyInput,
        validate,
        "Check an access policy"
    );
    register_api_fn!(
        iii,
        api,
        PREVIEW_ID,
        PREVIEW_DESC,
        PreviewInput,
        preview,
        "Preview the rules that match"
    );
    register_api_fn!(
        iii,
        api,
        SET_ID,
        SET_DESC,
        SetInput,
        set,
        "Save the access policy"
    );
    register_api_fn!(
        iii,
        api,
        ROLLBACK_ID,
        ROLLBACK_DESC,
        RollbackInput,
        rollback,
        "Restore the previous access policy"
    );
}

fn hujson_body(policy: &str) -> Body {
    Body::Text {
        content_type: HUJSON,
        text: policy.to_string(),
    }
}

pub async fn get(api: &Api, _: GetInput) -> Result<GetOutput, String> {
    let mut request = Request::get(api.tailnet_path("/acl"));
    request.accept = Some(HUJSON);
    let response = api.send(request).await?;
    let policy = match response.body {
        Value::String(text) => text,
        // A tailnet always has a policy, and this one would become the version to roll back to.
        Value::Null => return Err("api_error: the admin API answered an empty policy".to_string()),
        other => serde_json::to_string_pretty(&other).unwrap_or_default(),
    };
    let etag = response
        .etag
        .ok_or("api_error: the admin API answered the policy without an etag")?;
    Ok(GetOutput { policy, etag })
}

pub async fn validate(api: &Api, input: PolicyInput) -> Result<ValidateOutput, String> {
    check(api, &input.policy).await
}

async fn check(api: &Api, policy: &str) -> Result<ValidateOutput, String> {
    let required = api.settings().policy_required_tests;
    let parsed = match hujson::parse(policy) {
        Ok(Value::Object(object)) => Ok(object),
        // The validator takes a list too: tests it runs against the policy in force, not this one.
        Ok(_) => {
            return Ok(invalid(
                "invalid_policy: a policy file is an object".into(),
                required.len(),
            ));
        }
        Err(error) => Err(error),
    };
    let body = if required.is_empty() {
        // What does not parse here is left to Tailscale to explain.
        hujson_body(policy)
    } else {
        let mut object = match parsed {
            Ok(object) => object,
            Err(error) => return Ok(invalid(error, required.len())),
        };
        // Of two keys that differ only in capitals, this copy could check another one than the
        // text that is saved puts in force.
        let mut seen = std::collections::HashMap::new();
        for key in object.keys() {
            if let Some(other) = seen.insert(key.to_ascii_lowercase(), key) {
                return Ok(invalid(
                    format!("invalid_policy: `{other}` and `{key}` differ only in capitals"),
                    required.len(),
                ));
            }
        }
        let own = seen.get("tests").map(|key| key.to_string());
        let mut tests = match own.and_then(|key| object.remove(&key)) {
            None => Vec::new(),
            Some(Value::Array(own)) => own,
            Some(_) => {
                return Ok(invalid(
                    "invalid_policy: `tests` must be a list".into(),
                    required.len(),
                ));
            }
        };
        tests.extend(required.iter().cloned());
        object.insert("tests".to_string(), Value::Array(tests));
        Body::Json(Value::Object(object))
    };
    let mut request = Request::new(reqwest::Method::POST, api.tailnet_path("/acl/validate"));
    request.body = body;
    match api.send(request).await {
        Ok(response) => read_validation(&response.body, required.len()),
        // The validator answers a policy that does not parse with 400.
        Err(error) if error.starts_with("invalid_request:") => Ok(invalid(error, required.len())),
        Err(error) => Err(error),
    }
}

fn invalid(message: String, required_tests: usize) -> ValidateOutput {
    ValidateOutput {
        valid: false,
        message: Some(message),
        failures: Vec::new(),
        required_tests,
    }
}

/// What `/acl/validate` answers when it has something to say.
#[derive(Default, Deserialize)]
struct Verdict {
    message: Option<String>,
    data: Option<Vec<Finding>>,
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

#[derive(Deserialize)]
struct Finding {
    user: Option<String>,
    src: Option<String>,
    errors: Option<Vec<String>>,
    warnings: Option<Vec<String>>,
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

/// Reads the validator's answer. Tailscale documents two that mean yes: an empty body, and an
/// object without a `message`. A no may say more than this knows, but a yes with something
/// unknown in it is an error: it is what stands between a wrong policy and a save.
fn read_validation(body: &Value, required_tests: usize) -> Result<ValidateOutput, String> {
    const UNKNOWN: &str = "api_error: Tailscale's validator answered in a way this worker does not know, so whether the policy is valid is unknown; nothing was saved";
    let verdict = match body {
        Value::Null => Verdict::default(),
        Value::Object(_) => serde_json::from_value(body.clone()).map_err(|_| UNKNOWN)?,
        _ => return Err(UNKNOWN.to_string()),
    };
    let message = verdict.message.filter(|m| !m.is_empty());
    let findings = verdict.data.unwrap_or_default();
    let understood =
        verdict.unknown.is_empty() && findings.iter().all(|finding| finding.unknown.is_empty());
    let failures: Vec<TestFailure> = findings
        .into_iter()
        .map(|finding| TestFailure {
            src: finding.user.or(finding.src).unwrap_or_default(),
            errors: finding.errors.unwrap_or_default(),
            warnings: finding.warnings.unwrap_or_default(),
        })
        .collect();
    // A message with per-source findings is a summary of them ("warning(s) found"); one
    // without any is a failure of its own. So is a finding that says neither what failed nor
    // what it warns of.
    let only_warnings = failures
        .iter()
        .all(|f| f.errors.is_empty() && !f.warnings.is_empty());
    let unexplained = message.is_some() && failures.is_empty();
    let valid = only_warnings && !unexplained;
    if valid && !understood {
        return Err(UNKNOWN.to_string());
    }
    Ok(ValidateOutput {
        valid,
        message,
        failures,
        required_tests,
    })
}

/// One rule in the answer of `/acl/preview`.
#[derive(Deserialize)]
struct Match {
    users: Option<Vec<String>>,
    ports: Option<Vec<String>>,
    #[serde(rename = "lineNumber")]
    line: Option<i64>,
}

pub async fn preview(api: &Api, input: PreviewInput) -> Result<PreviewOutput, String> {
    let kind = match input.kind {
        PreviewType::User => "user",
        PreviewType::Ipport => "ipport",
    };
    let mut request = Request::new(reqwest::Method::POST, api.tailnet_path("/acl/preview"))
        .query("type", kind)
        .query("previewFor", input.preview_for);
    request.body = hujson_body(&input.policy);
    let response = api.send(request).await?;
    // Tailscale writes no match as an empty list or `null`. Anything else is no answer, which
    // must not read as "no rule matches".
    let matches: Option<Vec<Match>> = response
        .body
        .get("matches")
        .and_then(|matches| serde_json::from_value(matches.clone()).ok())
        .filter(|matches: &Option<Vec<Match>>| {
            // A rule names somebody or something.
            matches
                .iter()
                .flatten()
                .all(|found| found.users.is_some() || found.ports.is_some())
        })
        .ok_or("api_error: Tailscale answered the preview in a way this worker does not know, so which rules match is unknown")?;
    let matches = matches
        .unwrap_or_default()
        .into_iter()
        .map(|found| RuleMatch {
            users: found.users.unwrap_or_default(),
            ports: found.ports.unwrap_or_default(),
            line: found.line.and_then(|line| line.try_into().ok()),
        })
        .collect();
    Ok(PreviewOutput { matches })
}

pub async fn set(api: &Api, input: SetInput) -> Result<SaveOutput, String> {
    let _one_at_a_time = SAVING.lock().await;
    let api = &api.held().await?;
    let tailnet = tailnet_identity(api).await?;
    save(api, input.policy, Some(input.etag), tailnet).await
}

pub async fn rollback(api: &Api, input: RollbackInput) -> Result<SaveOutput, String> {
    let _one_at_a_time = SAVING.lock().await;
    let api = &api.held().await?;
    let (mut kept, _) = read_kept(api)
        .await?
        .ok_or("nothing_to_roll_back: this worker has kept no version of the policy")?;
    let tailnet = tailnet_identity(api).await?;
    let mut versions = std::mem::take(&mut kept.earlier);
    versions.insert(0, kept);
    let ids: Vec<String> = versions.iter().map(|v| format!("`{}`", v.id)).collect();
    versions.retain(|version| version.id == input.rollback_id.trim());
    let Some(kept) = versions.into_iter().next() else {
        return Err(format!(
            "conflict: `{}` is not a version kept for rollback; kept, newest first: {}",
            input.rollback_id,
            ids.join(", ")
        ));
    };
    if kept.tailnet.is_empty() {
        return Err(
            "conflict: the kept version does not say which tailnet saved it; it is not restored, even with force=true"
                .to_string(),
        );
    }
    if kept.tailnet != tailnet {
        return Err(
            "conflict: the kept version was saved on another tailnet, or with another api.tailnet; it is not restored, even with force=true. With api.tailnet as it was then, it can be"
                .to_string(),
        );
    }
    let expected = if input.force {
        None
    } else {
        kept.replaced_by.clone()
    };
    if !input.force && expected.is_none() {
        return Err(
            "conflict: the last save did not finish recording what it saved; check policy::get and pass force=true"
                .to_string(),
        );
    }
    save(api, kept.policy, expected, tailnet).await
}

/// Validate, check the version, keep what is replaced, then save. `api` is a held client, so
/// every request reaches `tailnet`.
async fn save(
    api: &Api,
    policy: String,
    expected_etag: Option<String>,
    tailnet: String,
) -> Result<SaveOutput, String> {
    let validation = check(api, &policy).await?;
    if !validation.valid {
        return Err(format!(
            "policy_invalid: nothing was saved. {}{}",
            validation.message.clone().unwrap_or_default(),
            validation
                .failures
                .iter()
                .map(|f| format!(" [{}: {}]", f.src, f.errors.join("; ")))
                .collect::<String>()
        ));
    }
    let current = get(api, GetInput {}).await?;
    if let Some(expected) = &expected_etag
        && expected != &current.etag
    {
        return Err(format!(
            "conflict: the policy changed since it was read (etag {} is now {}); nothing was saved. Read it again with policy::get",
            expected, current.etag
        ));
    }
    require_state_that_admits_memory(api).await?;
    let id = rollback_id(&tailnet, &current.policy, &current.etag);
    let (before, previous) = read_kept(api).await?.unzip();
    let earlier = before.map_or_else(Vec::new, |mut before| {
        let mut versions = std::mem::take(&mut before.earlier);
        versions.insert(0, before);
        // The version kept now is not repeated, so tries again do not make the list longer.
        versions.retain(|version| version.id != id);
        versions
    });
    let kept = Kept {
        id: id.clone(),
        policy: current.policy,
        etag: current.etag.clone(),
        replaced_by: None,
        kept_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        tailnet,
        earlier,
    };
    let staged = serde_json::to_value(&kept).expect("kept policy serializes");
    match write_kept(api, previous.as_ref(), &staged).await {
        Ok(()) => {}
        Err(NotKept::Conflict) => {
            return Err(
                "conflict: another save of the policy is under way; nothing was saved".to_string(),
            );
        }
        // The write may have reached memory and not the disk, so undo it there too.
        Err(failed) => {
            let stored = !matches!(failed, NotKept::Failed(_));
            let why = failed.why();
            let unsure = put_back(api, &staged, previous, stored).await;
            return Err(format!(
                "rollback_unavailable: the version to roll back to could not be kept ({why}); the policy was not changed{unsure}"
            ));
        }
    }

    // A 2xx status alone says the policy was saved, whatever becomes of the answer's body.
    let mut request = Request::new(reqwest::Method::POST, api.tailnet_path("/acl")).discard_body();
    request.body = hujson_body(&policy);
    request.accept = Some(HUJSON);
    request.if_match = Some(current.etag.clone());
    let response = match api.send(request).await {
        Ok(response) => response,
        // The save may have landed, or may still land after a timeout, whatever the policy reads
        // now. So the version it replaced stays kept, and those from before as well.
        Err(error) if may_have_landed(&error) => {
            let or_else = if kept.earlier.is_empty() {
                ""
            } else {
                ". If it was not, what was kept before is still kept, under the rollback_id it had"
            };
            return Err(format!(
                "{error}. The policy may have been saved: read it with policy::get. If it was, policy::rollback with rollback_id `{id}` and force=true undoes that{or_else}"
            ));
        }
        // Nothing was saved, so the earlier rollback point is the right one.
        Err(error) => {
            let unsure = put_back(api, &staged, previous, true).await;
            return Err(format!("{error}{unsure}"));
        }
    };
    let etag = match response.etag {
        Some(etag) => Some(etag),
        // Only this save's own version: someone may have changed the policy again since.
        None => get(api, GetInput {})
            .await
            .ok()
            .filter(|read| read.policy == policy)
            .map(|read| read.etag),
    };
    // The policy is saved from here on: a failure below is reported beside that, not as an error.
    let record_error = match &etag {
        None => Some("the admin API did not say which version it saved".to_string()),
        Some(etag) => {
            let recorded = serde_json::to_value(Kept {
                replaced_by: Some(etag.clone()),
                // Saving the text that was there already replaced nothing.
                earlier: if kept.policy == policy {
                    kept.earlier
                } else {
                    Vec::new()
                },
                ..kept
            })
            .expect("kept policy serializes");
            match write_kept(api, Some(&staged), &recorded).await {
                Ok(()) => None,
                Err(failed) => Some(failed.why()),
            }
        }
    };
    Ok(SaveOutput {
        validation,
        etag,
        rollback_id: id,
        previous_etag: current.etag,
        recorded: record_error.is_none(),
        record_error,
    })
}

/// The save reached the admin API and its outcome is unknown: no answer, or a 5xx.
/// Anything else (a 4xx, no credential, an unreachable token endpoint) saved nothing.
fn may_have_landed(error: &str) -> bool {
    error.starts_with("unavailable: the Tailscale admin API")
        || error.starts_with("unavailable: reading the admin API's answer")
}

/// Of the tailnet too: another one can have the same policy with the same etag, and this id must
/// not pick the version kept there.
fn rollback_id(tailnet: &str, policy: &str, etag: &str) -> String {
    let digest = Sha256::new()
        .chain_update(tailnet.as_bytes())
        .chain_update([0])
        .chain_update(policy.as_bytes())
        .chain_update([0])
        .chain_update(etag.as_bytes())
        .finalize();
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Which tailnet a kept version belongs to. A tailnet named in `api.tailnet` is that name: the
/// API refuses its paths to credentials of another. For `-` (whichever tailnet the credentials
/// reach), its MagicDNS domain, read from its own devices; when that cannot be read, nothing is
/// saved or restored, rather than tie a version to something that does not tell tailnets apart.
async fn tailnet_identity(api: &Api) -> Result<String, String> {
    let named = api.settings().tailnet.trim().to_ascii_lowercase();
    if named != "-" {
        return Ok(format!("name:{named}"));
    }
    let unknown = |why: String| {
        format!(
            "rollback_unavailable: which tailnet the credentials reach could not be read ({why}); name it in api.tailnet, or let the credentials read devices. Nothing was changed"
        )
    };
    let answer = api
        .send(Request::get(api.tailnet_path("/devices")))
        .await
        .map_err(unknown)?;
    answer
        .body
        .get("devices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        // A device shared in from another tailnet carries that tailnet's name.
        .filter(|device| device.get("isExternal").and_then(Value::as_bool) != Some(true))
        .filter_map(|device| device.get("name").and_then(Value::as_str))
        .find_map(|name| name.trim_end_matches('.').split_once('.'))
        .map(|(_, domain)| format!("tailnet:{}", domain.to_ascii_lowercase()))
        .ok_or_else(|| unknown("it has no device of its own to tell it by".to_string()))
}

/// Refuses a `state` worker from before 0.24.0: it answers `durable: true` for a record it holds
/// in memory alone, and nothing in that answer gives it away. `state::entries` came in the same
/// release as `volatile`, which does. The version a worker reports is no proof: a released one
/// can report the release before it.
async fn require_state_that_admits_memory(api: &Api) -> Result<(), String> {
    const SINCE_0_24: &str = "state::entries";
    let listed = (api.engine())(
        "engine::functions::list".to_string(),
        json!({ "prefix": "state::" }),
    )
    .await
    .map_err(|error| {
        format!("rollback_unavailable: which `state` worker is there could not be read ({error}); nothing was saved")
    })?;
    if lists_function(&listed, SINCE_0_24, &own_namespace()) {
        return Ok(());
    }
    Err("rollback_unavailable: this needs a `state` worker of 0.24.0 or newer, since an older one does not say when it keeps everything in memory; nothing was saved".to_string())
}

/// Make the scope this worker's alone, so no other worker can plant a version to "roll back" to.
/// Takes the scope out of the public `state::*` functions, then, once, drops a record
/// that was there before: it may have been written while the scope was still public.
/// A marker says the cleanup ran, so a cleanup cut short by a failure runs again on
/// the next call. (Only a marker planted before the claim, with that failure on top,
/// gets past it; a worker that could do that can call the scope's accessors as well.)
async fn claim(api: &Api) -> Result<(), String> {
    // One at a time: a second cleanup could otherwise drop what a save kept after the first.
    static CLAIMING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one_at_a_time = CLAIMING.lock().await;
    let unavailable = |error: String| {
        format!(
            "rollback_unavailable: the state worker could not reserve a place for the previous policy ({error}); nothing was saved"
        )
    };
    let call = |function: &str, payload: Value| {
        (api.engine())(format!("{WORKER_NAME}::state::{function}"), payload)
    };
    let claim = (api.engine())(
        "state::claim-namespace".to_string(),
        json!({ "functions_prefix": WORKER_NAME, "scopes": [SCOPE] }),
    )
    .await
    .map_err(unavailable)?;
    let cleaned = call("get", json!({ "scope": SCOPE, "key": CLEAN_KEY }))
        .await
        .map_err(unavailable)?;
    // A marker found by the call that first claims the scope was put there by someone else.
    let first = claim.get("claimed").and_then(Value::as_bool) == Some(true);
    if !cleaned.is_null() && !first {
        return Ok(());
    }
    let found = call("get", json!({ "scope": SCOPE, "key": KEPT_KEY }))
        .await
        .map_err(unavailable)?;
    if !found.is_null() {
        call(
            "compare-and-set",
            json!({ "scope": SCOPE, "key": KEPT_KEY, "expected": found, "value": null }),
        )
        .await
        .map_err(unavailable)?;
    }
    call(
        "compare-and-set",
        json!({ "scope": SCOPE, "key": CLEAN_KEY, "value": true }),
    )
    .await
    .map_err(unavailable)?;
    Ok(())
}

/// The kept version, and the record as stored: a compare-and-set compares against that, which a
/// record of an older shape would not equal once read and written again.
async fn read_kept(api: &Api) -> Result<Option<(Kept, Value)>, String> {
    claim(api).await?;
    let value = (api.engine())(
        format!("{WORKER_NAME}::state::get"),
        json!({ "scope": SCOPE, "key": KEPT_KEY }),
    )
    .await
    .map_err(|error| format!("rollback_unavailable: reading the kept policy failed: {error}"))?;
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(value.clone())
        .map(|kept| Some((kept, value)))
        .map_err(|error| format!("rollback_unavailable: the kept policy is unreadable: {error}"))
}

/// Why a record is not safely kept.
enum NotKept {
    /// Another record is stored; this one was not written.
    Conflict,
    /// Stored, by a `state` worker that does not say it is persisted.
    Unpersisted(&'static str),
    /// The call failed. The record may be in the `state` worker's memory all the same.
    Failed(String),
}

impl NotKept {
    fn why(self) -> String {
        match self {
            Self::Conflict => "another save replaced the record".to_string(),
            Self::Unpersisted(why) => why.to_string(),
            Self::Failed(why) => why,
        }
    }
}

/// Replaces `expected` (`None`: nothing stored) with `record` (`null` removes it), and answers
/// `Ok` only when the `state` worker says the change is persisted.
async fn write_kept(api: &Api, expected: Option<&Value>, record: &Value) -> Result<(), NotKept> {
    let mut payload = json!({
        "scope": SCOPE,
        "key": KEPT_KEY,
        "value": record,
        "durable": true,
    });
    if let Some(expected) = expected {
        payload["expected"] = expected.clone();
    }
    let answer = (api.engine())(format!("{WORKER_NAME}::state::compare-and-set"), payload)
        .await
        .map_err(NotKept::Failed)?;
    let flag = |name: &str| answer.get(name).and_then(Value::as_bool);
    match flag("swapped") {
        Some(false) => Err(NotKept::Conflict),
        None => Err(NotKept::Failed(
            "the state worker did not say whether it kept it".to_string(),
        )),
        Some(true) if flag("volatile") == Some(true) => Err(NotKept::Unpersisted(
            "the state worker keeps everything in memory",
        )),
        Some(true) if flag("durable") != Some(true) => Err(NotKept::Unpersisted(
            "the state worker did not confirm that it is persisted; it may be too old",
        )),
        Some(true) => Ok(()),
    }
}

/// Undoes a staged record: the rollback point before it is stored again, or none if there was
/// none. Answers what to add to the error when an earlier rollback point may be lost.
/// `stored` says that the staged record is known to have been stored: when it is no longer
/// there, someone replaced it. Otherwise it never got there, and the earlier point still is.
async fn put_back(
    api: &Api,
    staged: &Value,
    previous: Option<Value>,
    stored: bool,
) -> &'static str {
    let had_one = previous.is_some();
    let back = match write_kept(api, Some(staged), &previous.unwrap_or(Value::Null)).await {
        Ok(()) => true,
        Err(NotKept::Conflict) => !stored,
        Err(NotKept::Failed(_) | NotKept::Unpersisted(_)) => false,
    };
    if had_one && !back {
        "; the state worker did not confirm that the earlier rollback point is back"
    } else {
        ""
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_reads_failures() {
        let out = read_validation(&json!({}), 0).unwrap();
        assert!(out.valid);
        let out = read_validation(
            &json!({"message": "test(s) failed", "data": [{"user": "tag:tv", "errors": ["tag:hub:49134 should be denied"]}]}),
            2,
        )
        .unwrap();
        assert!(!out.valid);
        assert_eq!(out.failures[0].src, "tag:tv");
        assert_eq!(out.required_tests, 2);
        // Warnings alone do not stop a save.
        let out = read_validation(
            &json!({"message": "warning(s) found", "data": [{"user": "group:eng", "warnings": ["group not synced"]}]}),
            0,
        )
        .unwrap();
        assert!(out.valid);
        assert_eq!(out.failures[0].warnings, vec!["group not synced"]);
        // A message with nothing behind it is a failure.
        let out = read_validation(&json!({"message": "something is wrong"}), 0).unwrap();
        assert!(!out.valid);
        // So is a finding whose errors are somewhere else than expected.
        let elsewhere = json!({"message": "test(s) failed", "data": [
            {"user": "group:eng", "warnings": ["group not synced"]},
            {"user": "tag:tv", "problems": ["tag:hub:49134 should be denied"]},
        ]});
        assert!(!read_validation(&elsewhere, 0).unwrap().valid);
        // A no stays one, whatever else it says.
        let more = json!({"message": "test(s) failed", "id": 7, "data": [{"user": "tag:tv", "errors": ["no"]}]});
        assert!(!read_validation(&more, 0).unwrap().valid);
    }

    #[test]
    fn only_a_documented_answer_is_a_yes() {
        // An empty body, and an object without a message.
        for yes in [
            json!(null),
            json!({}),
            json!({"message": ""}),
            json!({"data": []}),
        ] {
            assert!(read_validation(&yes, 0).unwrap().valid, "{yes}");
        }
        for unknown in [
            json!("ok"),
            json!(true),
            json!(200),
            json!([]),
            json!({"message": {"text": "test(s) failed"}}),
            json!({"message": "test(s) failed", "data": "tag:tv"}),
            json!({"message": "test(s) failed", "data": [{"user": "tag:tv", "errors": "denied"}]}),
            json!({"message": "warning(s) found", "data": [{"errors": [5], "warnings": ["w"]}]}),
            // A yes, but for something nobody here has heard of.
            json!({"error": "the policy is wrong"}),
            json!({"message": "warning(s) found", "data": [{"warnings": ["w"], "problems": ["p"]}]}),
        ] {
            let error = read_validation(&unknown, 0).unwrap_err();
            assert!(error.starts_with("api_error:"), "{unknown}: {error}");
        }
    }

    #[test]
    fn only_an_unanswered_save_may_have_landed() {
        assert!(may_have_landed(
            "unavailable: the Tailscale admin API answered 503"
        ));
        assert!(may_have_landed(
            "unavailable: the Tailscale admin API did not answer: timeout"
        ));
        for nothing_sent in [
            "conflict: the Tailscale admin API answered 412",
            "api_error: the Tailscale admin API answered 418",
            "no_credentials: …",
            "secret_unavailable: …",
            "unavailable: the OAuth token endpoint did not answer: …",
        ] {
            assert!(!may_have_landed(nothing_sent), "{nothing_sent}");
        }
    }

    #[test]
    fn rollback_ids_are_short_and_stable() {
        let id = rollback_id("name:a", "{}", "\"e1\"");
        assert_eq!(id.len(), 16);
        assert_eq!(id, rollback_id("name:a", "{}", "\"e1\""));
        assert_ne!(id, rollback_id("name:a", "{ }", "\"e1\""));
        assert_ne!(id, rollback_id("name:b", "{}", "\"e1\""));
    }
}
