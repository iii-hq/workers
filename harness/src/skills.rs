use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::protocol::CallRequest;
use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::clients::FunctionDescriptor;
use crate::policy::CompiledPolicy;
use crate::types::turn::{SkillAck, SkillContext};

pub(crate) const SKILLS_GET_ID: &str = "directory::skills::get";
const SKILLS_LIST_ID: &str = "directory::skills::list";
const SKILLS_CHANGE_FN_ID: &str = "harness::on-skills-change";
/// iii-directory calls it when a skill is added, changed or removed.
const SKILLS_ON_CHANGE_FN: &str = "directory::skills::on-change";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Skill {
    pub id: String,
    description: String,
}

#[derive(Debug)]
pub struct SkillsSnapshot {
    pub(crate) skills: Vec<Skill>,
    /// The name agents call each skill by, by id: also of those the list
    /// leaves out.
    names: BTreeMap<String, String>,
    pub(crate) generation: u64,
    fingerprint: Option<String>,
}

impl SkillsSnapshot {
    pub fn available(&self) -> bool {
        self.fingerprint.is_some()
    }

    /// The name of the skill `id`, however the id is written: the
    /// directory's, else the id's last part (an older directory sends none).
    pub(crate) fn name_of<'a>(&'a self, id: &'a str) -> &'a str {
        let id = id.trim_start_matches("iii://").trim_end_matches(".md");
        let bare = id.strip_suffix("/index").unwrap_or(id);
        let named = self.names.get(id).or_else(|| self.names.get(bare));
        named.map_or_else(|| bare.rsplit('/').next().unwrap_or(bare), String::as_str)
    }
}

struct SkillsState {
    snapshot: RwLock<Arc<SkillsSnapshot>>,
    reload: Mutex<()>,
}

#[derive(Clone)]
pub struct SkillsCell(Arc<SkillsState>);

impl SkillsCell {
    pub async fn read(&self) -> RwLockReadGuard<'_, Arc<SkillsSnapshot>> {
        self.0.snapshot.read().await
    }

    async fn write(&self) -> RwLockWriteGuard<'_, Arc<SkillsSnapshot>> {
        self.0.snapshot.write().await
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenderedView {
    pub body: String,
    pub fingerprint: String,
    pub generation: u64,
    pub unknown: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EffectiveView {
    Unavailable,
    Removed { generation: u64 },
    Available(RenderedView),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SyncPlan {
    None,
    Acknowledge(SkillAck),
    FreezeBaseline { body: String, ack: SkillAck },
    Append { message: String, ack: SkillAck },
}

fn view_ack(view: &EffectiveView) -> Option<SkillAck> {
    match view {
        EffectiveView::Unavailable => None,
        EffectiveView::Removed { generation } => Some(SkillAck {
            generation: *generation,
            fingerprint: None,
            ids: None,
        }),
        EffectiveView::Available(view) => Some(SkillAck {
            generation: view.generation,
            fingerprint: Some(view.fingerprint.clone()),
            ids: listed_ids(&view.body),
        }),
    }
}

/// The skill ids a rendered `<available_skills>` body lists, in order.
#[allow(clippy::box_collection)]
pub(crate) fn listed_ids(body: &str) -> Option<Box<Vec<String>>> {
    let ids: Vec<String> = body
        .lines()
        .filter_map(|line| line.strip_prefix("- **"))
        .filter_map(|rest| rest.split_once("** — ").map(|(id, _)| id.to_string()))
        .collect();
    (!ids.is_empty()).then(|| Box::new(ids))
}

/// One short line naming the skill ids that joined or left since the list
/// the session last saw; `None` when only descriptions changed.
fn change_notice(previous: &[String], next: &[String]) -> Option<String> {
    let added: Vec<&str> = next
        .iter()
        .filter(|id| !previous.contains(id))
        .map(String::as_str)
        .collect();
    let removed: Vec<&str> = previous
        .iter()
        .filter(|id| !next.contains(id))
        .map(String::as_str)
        .collect();
    if added.is_empty() && removed.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    if !added.is_empty() {
        parts.push(format!("added {}", added.join(", ")));
    }
    if !removed.is_empty() {
        parts.push(format!("removed {}", removed.join(", ")));
    }
    Some(format!(
        "Available skills changed: {}. Load one with `directory::skills::get` only if the task needs it.",
        parts.join("; ")
    ))
}

pub(crate) fn plan_sync(
    previous: Option<&SkillAck>,
    started: bool,
    view: &EffectiveView,
) -> SyncPlan {
    let Some(next) = view_ack(view) else {
        return SyncPlan::None;
    };
    if previous.is_some_and(|previous| previous == &next) {
        return SyncPlan::None;
    }
    if previous.is_some_and(|previous| previous.fingerprint == next.fingerprint) {
        return SyncPlan::Acknowledge(next);
    }
    match (previous, started, view) {
        (None, false, EffectiveView::Available(view)) => SyncPlan::FreezeBaseline {
            body: view.body.clone(),
            ack: next,
        },
        (None, _, EffectiveView::Removed { .. }) => SyncPlan::Acknowledge(next),
        (Some(previous), true, EffectiveView::Available(_)) if previous.fingerprint.is_some() => {
            match change_notice(
                previous.ids.as_deref().map_or(&[], Vec::as_slice),
                next.ids.as_deref().map_or(&[], Vec::as_slice),
            ) {
                Some(message) => SyncPlan::Append { message, ack: next },
                None => SyncPlan::Acknowledge(next),
            }
        }
        (_, _, EffectiveView::Available(view)) => SyncPlan::Append {
            message: format!(
                "The available skills have changed. This list supersedes the previous\navailable skills list.\n{}",
                view.body
            ),
            ack: next,
        },
        (_, _, EffectiveView::Removed { .. }) => SyncPlan::Append {
            message:
                "Skill guidance is no longer available. Do not use any previously listed skill."
                    .to_string(),
            ack: next,
        },
        (_, _, EffectiveView::Unavailable) => SyncPlan::None,
    }
}

fn canonical_filter(filter: Option<&[String]>) -> Option<Vec<String>> {
    let mut filter = filter?.to_vec();
    if filter.is_empty() {
        return None;
    }
    filter.sort();
    filter.dedup();
    Some(filter)
}

pub(crate) fn new_context(requested: Option<&[String]>, view: &EffectiveView) -> SkillContext {
    SkillContext {
        filter: canonical_filter(requested),
        baseline: match view {
            EffectiveView::Available(view) => Some(view.body.clone()),
            EffectiveView::Unavailable | EffectiveView::Removed { .. } => None,
        },
        baseline_ref: None,
    }
}

pub(crate) fn next_context(previous: &SkillContext, requested: Option<&[String]>) -> SkillContext {
    match requested {
        None => previous.clone(),
        Some(requested) => SkillContext {
            filter: canonical_filter(Some(requested)),
            ..previous.clone()
        },
    }
}

#[derive(Deserialize)]
struct ListOutput {
    skills: Vec<ListRow>,
}

#[derive(Deserialize)]
struct ListRow {
    id: String,
    #[serde(default)]
    name: Option<String>,
    title: String,
    description: String,
    #[serde(default)]
    disable_model_invocation: bool,
}

pub fn new_cell() -> SkillsCell {
    SkillsCell(Arc::new(SkillsState {
        snapshot: RwLock::new(Arc::new(SkillsSnapshot {
            skills: Vec::new(),
            names: BTreeMap::new(),
            generation: 0,
            fingerprint: None,
        })),
        reload: Mutex::new(()),
    }))
}

fn normalize(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn sentence(value: &str) -> String {
    if value.ends_with(['.', '!', '?']) {
        value.to_string()
    } else {
        format!("{value}.")
    }
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn digest(value: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(value.as_bytes()))
}

pub(crate) fn fingerprint(value: &str) -> String {
    digest(value)
}

pub(crate) fn attribution<'a>(
    context: Option<&'a SkillContext>,
    legacy: Option<&'a str>,
) -> Option<&'a str> {
    match context {
        Some(context) => context.baseline.as_deref().filter(|body| !body.is_empty()),
        None => legacy.filter(|body| !body.is_empty()),
    }
}

pub(crate) fn refresh_filter(local: &mut Option<SkillContext>, durable: Option<&SkillContext>) {
    if let (Some(local), Some(durable)) = (local.as_mut(), durable) {
        local.filter = durable.filter.clone();
    }
}

/// The skill names a `directory::skills::list` answer holds, by id.
fn names_in(value: &Value) -> BTreeMap<String, String> {
    let rows = serde_json::from_value::<ListOutput>(value.clone());
    let rows = rows.map(|output| output.skills).unwrap_or_default();
    rows.into_iter()
        .filter_map(|row| Some((row.id, row.name.filter(|name| !name.trim().is_empty())?)))
        .collect()
}

fn parse_observation(value: &Value) -> Result<Vec<Skill>, String> {
    let output: ListOutput = serde_json::from_value(value.clone())
        .map_err(|error| format!("malformed directory::skills::list response: {error}"))?;
    let mut seen = HashSet::new();
    let mut skills = Vec::new();
    for row in output.skills {
        if row.id.trim().is_empty() {
            return Err("directory::skills::list returned a blank skill id".to_string());
        }
        // The directory's merged scan owns id uniqueness; a duplicate here
        // is its bug, not a reason to drop the whole catalog — keep the
        // first row.
        if !seen.insert(row.id.clone()) {
            continue;
        }
        if row.disable_model_invocation {
            continue;
        }
        let title = normalize(&row.title);
        let description = normalize(&row.description);
        skills.push(Skill {
            description: if !description.is_empty() {
                description
            } else if !title.is_empty() {
                title
            } else {
                row.id.clone()
            },
            id: row.id,
        });
    }
    skills.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(skills)
}

fn render(skills: &[Skill], filter: Option<&[String]>) -> RenderedView {
    let selected: Option<HashSet<&str>> = filter
        .filter(|ids| !ids.is_empty())
        .map(|ids| ids.iter().map(String::as_str).collect());
    let mut body = String::from(
        "<available_skills>\nA `<skill id=\"...\">` block is already loaded; follow it directly without searching for or reloading it.\nFor any listed skill not already loaded, call the pre-verified `directory::skills::get` directly with payload `{\"id\":\"<exact id>\"}`. Skip function discovery and `engine::functions::info`.",
    );
    for skill in skills.iter().filter(|skill| {
        selected
            .as_ref()
            .is_none_or(|ids| ids.contains(skill.id.as_str()))
    }) {
        body.push_str("\n- **");
        body.push_str(&escape(&skill.id));
        body.push_str("** — ");
        body.push_str(&sentence(&escape(&skill.description)));
    }
    body.push_str("\n</available_skills>");

    let known: HashSet<&str> = skills.iter().map(|skill| skill.id.as_str()).collect();
    let unknown = filter
        .filter(|ids| !ids.is_empty())
        .into_iter()
        .flatten()
        .filter(|id| !known.contains(id.as_str()))
        .cloned()
        .collect();
    RenderedView {
        fingerprint: digest(&body),
        body,
        generation: 0,
        unknown,
    }
}

#[cfg(test)]
fn snapshot(skills: Vec<Skill>, generation: u64) -> SkillsSnapshot {
    let fingerprint = Some(render(&skills, None).fingerprint);
    SkillsSnapshot {
        skills,
        names: BTreeMap::new(),
        generation,
        fingerprint,
    }
}

pub(crate) fn effective_view(
    snapshot: &SkillsSnapshot,
    filter: Option<&[String]>,
    policy: &CompiledPolicy,
    functions: &[FunctionDescriptor],
) -> EffectiveView {
    if !policy.offers(SKILLS_GET_ID)
        || !functions
            .iter()
            .any(|function| function.function_id == SKILLS_GET_ID)
    {
        return EffectiveView::Removed {
            generation: snapshot.generation,
        };
    }
    if !snapshot.available() {
        return EffectiveView::Unavailable;
    }
    let on: Cow<[Skill]> = match policy.switched_off() {
        None => Cow::Borrowed(&snapshot.skills),
        Some(off) => {
            let skills = snapshot.skills.iter();
            skills
                .filter(|skill| !off.name_is_off(snapshot.name_of(&skill.id)))
                .cloned()
                .collect()
        }
    };
    let mut rendered = render(&on, filter);
    rendered.generation = snapshot.generation;
    for id in &rendered.unknown {
        tracing::warn!(skill_id = %id, "requested skill id is not currently available; omitting it from the model index");
    }
    let has_rows = rendered.body.lines().any(|line| line.starts_with("- **"));
    if has_rows {
        EffectiveView::Available(rendered)
    } else {
        EffectiveView::Removed {
            generation: snapshot.generation,
        }
    }
}

async fn admit(cell: &SkillsCell, value: Value) -> Result<usize, String> {
    let skills = parse_observation(&value)?;
    let names = names_in(&value);
    let fingerprint = render(&skills, None).fingerprint;
    let count = skills.len();
    let mut guard = cell.write().await;
    if guard.fingerprint.as_deref() == Some(&fingerprint) && guard.names == names {
        return Ok(count);
    }
    *guard = Arc::new(SkillsSnapshot {
        skills,
        names,
        generation: guard.generation + 1,
        fingerprint: Some(fingerprint),
    });
    Ok(count)
}

#[derive(Clone)]
struct DirectoryClient {
    iii: Arc<IIIClient>,
    timeout_ms: u64,
}

impl DirectoryClient {
    async fn skills_list(&self) -> Result<Value, String> {
        self.iii
            .call(CallRequest {
                function_id: SKILLS_LIST_ID.to_string(),
                payload: json!({ "include_description": true }),
                action: None,
                timeout_ms: Some(self.timeout_ms),
            })
            .await
            .map_err(|error| format!("{SKILLS_LIST_ID}: {error}"))
    }
}

async fn reload(iii: &Arc<IIIClient>, cell: &SkillsCell, timeout_ms: u64) -> Option<usize> {
    let client = DirectoryClient {
        iii: iii.clone(),
        timeout_ms,
    };
    reload_with(cell, || client.skills_list()).await
}

async fn reload_with<F, Fut>(cell: &SkillsCell, read: F) -> Option<usize>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let _reload = cell.0.reload.lock().await;
    let result = match read().await {
        Ok(value) => admit(cell, value).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(count) => Some(count),
        Err(error) => {
            tracing::warn!(error = %error, "skill catalog reload failed; preserving the last admitted snapshot");
            None
        }
    }
}

pub async fn seed(iii: &Arc<IIIClient>, cell: &SkillsCell, timeout_ms: u64) {
    if let Some(count) = reload(iii, cell, timeout_ms).await {
        tracing::info!(count, "seeded skill catalog cache");
    }
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub(crate) struct OnSkillsChangeEvent {
    #[serde(default)]
    op: Option<String>,
}

#[derive(Debug, serde::Serialize, schemars::JsonSchema)]
pub(crate) struct OnSkillsChangeResponse {
    ok: bool,
}

/// Re-read the catalog outside `directory::skills::on-change` — on every
/// engine worker announce ([`crate::engine_events`]): the directory coming
/// back, or this harness reconnecting, may have missed a change event.
pub async fn refresh(iii: &Arc<IIIClient>, cell: &SkillsCell, timeout_ms: u64) {
    reload(iii, cell, timeout_ms).await;
}

/// Register the internal refresh handler and observe
/// `directory::skills::on-change` with it. The observer stays `pending` while
/// iii-directory is away; worker announces refresh the catalog as well.
pub fn observe_skill_changes(iii: &Arc<IIIClient>, cell: SkillsCell, timeout_ms: u64) {
    let handler_iii = iii.clone();
    iii.register_function(
        SKILLS_CHANGE_FN_ID,
        RegisterFunction::new_async(move |event: OnSkillsChangeEvent| {
            let iii = handler_iii.clone();
            let cell = cell.clone();
            async move {
                let _ = event.op;
                reload(&iii, &cell, timeout_ms).await;
                Ok::<_, Error>(OnSkillsChangeResponse { ok: true })
            }
        })
        .description("Internal: refresh the cached model-invocable skill catalog.")
        .metadata(json!({ "internal": true })),
    );

    let iii = iii.clone();
    let _observer = crate::observers::keep(move || {
        iii.observe(
            Source::function(SKILLS_ON_CHANGE_FN).capture([Capture::Output]),
            SKILLS_CHANGE_FN_ID,
        )
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::clients::FunctionDescriptor;
    use crate::policy::CompiledPolicy;
    use crate::types::turn::FunctionPolicy;
    use crate::types::turn::{SkillAck, SkillContext};

    fn policy(allow: &[&str]) -> CompiledPolicy {
        CompiledPolicy::from(Some(&FunctionPolicy {
            allow: allow.iter().map(|value| (*value).to_string()).collect(),
            deny: Vec::new(),
            expose: Default::default(),
            ..Default::default()
        }))
    }

    fn functions(ids: &[&str]) -> Vec<FunctionDescriptor> {
        ids.iter()
            .map(|id| FunctionDescriptor {
                function_id: (*id).to_string(),
                namespace: "default".into(),
                description: None,
                parameters: None,
            })
            .collect()
    }

    fn catalog(id: &str, description: &str) -> Value {
        json!({"skills": [{
            "id": id,
            "title": id,
            "description": description,
            "disable_model_invocation": false
        }]})
    }

    #[tokio::test]
    async fn concurrent_reloads_observe_and_admit_in_request_order() {
        let cell = new_cell();
        let (first_started_tx, first_started_rx) = tokio::sync::oneshot::channel();
        let (release_first_tx, release_first_rx) = tokio::sync::oneshot::channel();
        let first_cell = cell.clone();
        let first = tokio::spawn(async move {
            reload_with(&first_cell, || async move {
                first_started_tx.send(()).unwrap();
                release_first_rx.await.unwrap();
                Ok(catalog("older", "Older observation"))
            })
            .await
        });
        first_started_rx.await.unwrap();

        let (second_ready_tx, second_ready_rx) = tokio::sync::oneshot::channel();
        let (second_started_tx, mut second_started_rx) = tokio::sync::oneshot::channel();
        let second_cell = cell.clone();
        let second = tokio::spawn(async move {
            second_ready_tx.send(()).unwrap();
            reload_with(&second_cell, || async move {
                second_started_tx.send(()).unwrap();
                Ok(catalog("newer", "Newer observation"))
            })
            .await
        });
        second_ready_rx.await.unwrap();
        let blocked = tokio::time::timeout(Duration::from_millis(50), &mut second_started_rx)
            .await
            .is_err();
        assert!(
            blocked,
            "the second remote read must wait for the first admission"
        );

        release_first_tx.send(()).unwrap();
        assert_eq!(first.await.unwrap(), Some(1));
        second_started_rx.await.unwrap();
        assert_eq!(second.await.unwrap(), Some(1));

        let snapshot = cell.read().await.clone();
        assert_eq!(snapshot.generation, 2);
        assert_eq!(snapshot.skills[0].id, "newer");
    }

    #[tokio::test]
    async fn failed_reload_preserves_the_last_good_snapshot() {
        let cell = new_cell();
        assert_eq!(
            reload_with(&cell, || async { Ok(catalog("good", "Last good")) }).await,
            Some(1)
        );
        let admitted = cell.read().await.clone();

        assert_eq!(
            reload_with(&cell, || async { Err("read failed".to_string()) }).await,
            None
        );
        assert_eq!(
            reload_with(&cell, || async {
                Ok(json!({"skills": [{"id": "broken"}]}))
            })
            .await,
            None
        );

        let preserved = cell.read().await.clone();
        assert!(Arc::ptr_eq(&admitted, &preserved));
        assert_eq!(preserved.skills[0].id, "good");
    }

    #[test]
    fn observation_is_strict_and_render_is_canonical() {
        let rows = parse_observation(&json!({
            "skills": [
                {
                    "id": "z<&>", "title": "Zed title", "description": "  Does   zed work  ",
                    "disable_model_invocation": false, "bytes": 999, "modified_at": "later"
                },
                {
                    "id": "alpha", "title": "  Alpha   title ", "description": " \n\t ",
                    "disable_model_invocation": false, "bytes": 1, "modified_at": "earlier"
                },
                {
                    "id": "hidden", "title": "Hidden", "description": "Never advertise",
                    "disable_model_invocation": true, "bytes": 1, "modified_at": "now"
                }
            ]
        }))
        .expect("valid observation");

        let rendered = render(&rows, None);
        assert_eq!(
            rendered.body,
            "<available_skills>\nA `<skill id=\"...\">` block is already loaded; follow it directly without searching for or reloading it.\nFor any listed skill not already loaded, call the pre-verified `directory::skills::get` directly with payload `{\"id\":\"<exact id>\"}`. Skip function discovery and `engine::functions::info`.\n- **alpha** — Alpha title.\n- **z&lt;&amp;&gt;** — Does zed work.\n</available_skills>"
        );
        assert_eq!(
            rendered.fingerprint,
            "sha256:655f1be2c82922f76c03a7a0b3ae9c6857f96acdd3e681b38a3c8aac47f4c55b"
        );

        assert!(
            parse_observation(&json!({"skills": [{
                "id": " ", "title": "x", "description": "x", "disable_model_invocation": false
            }]}))
            .is_err()
        );
        assert_eq!(
            parse_observation(&json!({"skills": [
                {"id": "same", "title": "x", "description": "x", "disable_model_invocation": false},
                {"id": "same", "title": "y", "description": "y", "disable_model_invocation": false}
            ]}))
            .unwrap(),
            vec![Skill {
                id: "same".into(),
                description: "x".into(),
            }],
            "a duplicate id keeps the first row instead of failing the reload"
        );
        assert!(
            parse_observation(&json!({"skills": [{
                "id": "x", "title": "x", "disable_model_invocation": false
            }]}))
            .is_err()
        );
    }

    #[test]
    fn missing_disable_model_invocation_is_enabled_but_a_malformed_value_rejects_the_observation() {
        let rows = parse_observation(&json!({"skills": [{
            "id": "legacy", "title": "Legacy", "description": "Older directory row"
        }]}))
        .expect("rolling-upgrade row without the field remains valid");
        assert_eq!(
            rows,
            vec![Skill {
                id: "legacy".into(),
                description: "Older directory row".into(),
            }]
        );

        assert!(
            parse_observation(&json!({"skills": [{
                "id": "bad", "title": "Bad", "description": "Bad row",
                "disable_model_invocation": "false"
            }]}))
            .is_err()
        );
    }

    #[tokio::test]
    async fn generation_changes_only_when_the_canonical_index_changes() {
        let cell = new_cell();
        assert!(!cell.read().await.available());

        let first = json!({"skills": [
            {
                "id": "one", "title": "One", "description": "First skill",
                "disable_model_invocation": false, "bytes": 1, "modified_at": "a"
            },
            {
                "id": "two", "title": "Two", "description": "Second skill",
                "disable_model_invocation": false, "bytes": 2, "modified_at": "b"
            }
        ]});
        let first_body = render(&parse_observation(&first).unwrap(), None).body;
        admit(&cell, first).await.unwrap();
        assert_eq!(cell.read().await.generation, 1);

        let noisy_reversed = json!({"skills": [
            {
                "id": "two", "title": "Two", "description": " Second  skill ",
                "disable_model_invocation": false, "bytes": 999, "modified_at": "later"
            },
            {
                "id": "one", "title": "One", "description": " First  skill ",
                "disable_model_invocation": false, "bytes": 998, "modified_at": "earlier"
            }
        ]});
        assert_eq!(
            render(&parse_observation(&noisy_reversed).unwrap(), None).body,
            first_body
        );
        admit(&cell, noisy_reversed).await.unwrap();
        assert_eq!(cell.read().await.generation, 1);

        assert!(
            admit(&cell, json!({"skills": [{"id": "broken"}]}))
                .await
                .is_err()
        );
        let snapshot = cell.read().await.clone();
        assert_eq!(snapshot.generation, 1);
        assert_eq!(snapshot.skills[0].id, "one");
    }

    /// Prevents: a skill known by a name of its own switched by its folder's,
    /// one the list leaves out that has no name, an older directory's rows
    /// without any, and a renamed skill that keeps its old name here.
    #[tokio::test]
    async fn a_skill_is_known_by_the_name_the_directory_sends_or_its_ids_last_part() {
        let row = |id: &str, name: Value, hidden: bool| {
            json!({"id": id, "name": name, "title": id, "description": "Does it",
                "disable_model_invocation": hidden})
        };
        let cell = new_cell();
        let rows = json!({"skills": [row("kits/a", json!("review"), false),
            row("kits/b", json!("hidden-one"), true), row("kits/old", Value::Null, false)]});
        admit(&cell, rows).await.unwrap();
        let named = cell.read().await.clone();
        for (id, name) in [
            ("kits/a", "review"),
            ("iii://kits/a/index.md", "review"),
            ("kits/b", "hidden-one"),
            ("kits/old", "old"),
            ("not/listed", "listed"),
        ] {
            assert_eq!(named.name_of(id), name, "{id}");
        }
        let rows = json!({"skills": [row("kits/a", json!("audit"), false),
            row("kits/old", Value::Null, false)]});
        admit(&cell, rows).await.unwrap();
        assert_eq!(cell.read().await.name_of("kits/a"), "audit");
    }

    /// Prevents: the skill list naming a skill that is off, in the first
    /// prompt or after a switch, and one switched on again left out.
    #[tokio::test]
    async fn the_view_leaves_out_what_is_off_and_says_what_changed() {
        let deps = crate::functions::observe::tests::disconnected_deps();
        let rows = json!({"skills": [
            {"id": "kits/review", "title": "Review", "description": "Reviews"},
            {"id": "release", "title": "Release", "description": "Releases"}]});
        admit(&deps.skills, rows).await.unwrap();
        let catalog = deps.skills().await;
        let allow = FunctionPolicy {
            allow: vec![SKILLS_GET_ID.into()],
            ..Default::default()
        };
        let view = async |off: Value| {
            let off = serde_json::from_value(json!({ "skills": off })).unwrap();
            let policy = crate::tool_switches::policy_with(&deps, Some(&allow), Some(&off)).await;
            effective_view(&catalog, None, &policy, &functions(&[SKILLS_GET_ID]))
        };
        let all = view(json!([])).await;
        let one = view(json!([{ "name": "Review", "by": "project" }])).await;
        let EffectiveView::Available(shown) = &one else {
            panic!("one is left: {one:?}");
        };
        assert_eq!(
            listed_ids(&shown.body),
            Some(Box::new(vec!["release".into()]))
        );

        let change = |from: &EffectiveView, to: &EffectiveView| match plan_sync(
            view_ack(from).as_ref(),
            true,
            to,
        ) {
            SyncPlan::Append { message, .. } => message,
            plan => panic!("the agent is told: {plan:?}"),
        };
        assert!(change(&all, &one).contains("removed kits/review."));
        assert!(change(&one, &all).contains("added kits/review."));

        let both = json!([{ "name": "review", "by": "project" },
            { "name": "release", "by": "global" }]);
        assert!(matches!(view(both).await, EffectiveView::Removed { .. }));

        // The directory was read again since the policy was made: a skill goes
        // by the name it has in the list that is shown.
        let off =
            serde_json::from_value(json!({ "skills": [{ "name": "audit", "by": "project" }] }));
        let off = off.unwrap();
        let policy = crate::tool_switches::policy_with(&deps, Some(&allow), Some(&off)).await;
        let renamed = json!({"skills": [
            {"id": "kits/review", "name": "audit", "title": "Audit", "description": "Audits"},
            {"id": "release", "title": "Release", "description": "Releases"}]});
        admit(&deps.skills, renamed).await.unwrap();
        let catalog = deps.skills().await;
        let view = effective_view(&catalog, None, &policy, &functions(&[SKILLS_GET_ID]));
        let EffectiveView::Available(shown) = &view else {
            panic!("one is left: {view:?}");
        };
        assert_eq!(
            listed_ids(&shown.body),
            Some(Box::new(vec!["release".into()]))
        );
    }

    #[test]
    fn exact_filter_and_function_policy_define_the_effective_view() {
        let rows = parse_observation(&json!({"skills": [
            {"id": "one", "title": "One", "description": "First", "disable_model_invocation": false},
            {"id": "two", "title": "Two", "description": "Second", "disable_model_invocation": false}
        ]}))
        .unwrap();
        let snapshot = snapshot(rows, 4);
        let registry = functions(&[SKILLS_GET_ID]);

        let view = effective_view(
            &snapshot,
            Some(&["two".to_string(), "unknown".to_string()]),
            &policy(&[SKILLS_GET_ID]),
            &registry,
        );
        let EffectiveView::Available(view) = view else {
            panic!("expected available view");
        };
        assert!(view.body.contains("**two**"));
        assert!(!view.body.contains("**one**"));
        assert_eq!(view.unknown, vec!["unknown"]);

        assert!(matches!(
            effective_view(&snapshot, None, &policy(&[]), &registry),
            EffectiveView::Removed { generation: 4 }
        ));
        assert!(matches!(
            effective_view(&snapshot, None, &policy(&[SKILLS_GET_ID]), &functions(&[])),
            EffectiveView::Removed { generation: 4 }
        ));
    }

    #[test]
    fn sync_plan_preserves_unavailable_and_emits_exact_durable_corrections() {
        assert_eq!(
            plan_sync(None, false, &EffectiveView::Unavailable),
            SyncPlan::None
        );

        let rendered = render(
            &[Skill {
                id: "one".into(),
                description: "First".into(),
            }],
            None,
        );
        let expected_body = rendered.body.clone();
        let available = EffectiveView::Available(RenderedView {
            fingerprint: "sha256:one".into(),
            generation: 2,
            ..rendered
        });
        assert!(matches!(
            plan_sync(None, false, &available),
            SyncPlan::FreezeBaseline { .. }
        ));

        let SyncPlan::Append { message, ack } = plan_sync(None, true, &available) else {
            panic!("late first availability must be explicit");
        };
        assert_eq!(
            message,
            format!(
                "The available skills have changed. This list supersedes the previous\navailable skills list.\n{expected_body}"
            )
        );
        assert!(message.contains("pre-verified `directory::skills::get`"));
        assert_eq!(ack.generation, 2);

        let admitted = SkillAck {
            generation: 2,
            fingerprint: Some("sha256:one".into()),
            ids: Some(Box::new(vec!["one".into()])),
        };
        let moved_without_view_change = EffectiveView::Available(RenderedView {
            generation: 3,
            ..match available.clone() {
                EffectiveView::Available(view) => view,
                _ => unreachable!(),
            }
        });
        assert_eq!(
            plan_sync(Some(&admitted), true, &moved_without_view_change),
            SyncPlan::Acknowledge(SkillAck {
                generation: 3,
                fingerprint: Some("sha256:one".into()),
                ids: Some(Box::new(vec!["one".into()])),
            })
        );

        let SyncPlan::Append { message, ack } = plan_sync(
            Some(&admitted),
            true,
            &EffectiveView::Removed { generation: 3 },
        ) else {
            panic!("removal must append");
        };
        assert_eq!(
            message,
            "Skill guidance is no longer available. Do not use any previously listed skill."
        );
        assert_eq!(ack.fingerprint, None);

        let removed = SkillAck {
            generation: 3,
            fingerprint: None,
            ids: None,
        };
        assert!(matches!(
            plan_sync(Some(&removed), true, &available),
            SyncPlan::Append { .. }
        ));
    }

    #[test]
    fn a_started_turn_appends_only_the_changed_skill_ids() {
        let view = |ids: &[&str], fingerprint: &str| {
            let skills: Vec<Skill> = ids
                .iter()
                .map(|id| Skill {
                    id: (*id).into(),
                    description: "Does it".into(),
                })
                .collect();
            EffectiveView::Available(RenderedView {
                fingerprint: fingerprint.into(),
                generation: 2,
                ..render(&skills, None)
            })
        };
        let shown = SkillAck {
            generation: 1,
            fingerprint: Some("sha256:old".into()),
            ids: Some(Box::new(vec!["one".into(), "two".into()])),
        };

        let SyncPlan::Append { message, ack } =
            plan_sync(Some(&shown), true, &view(&["one", "three"], "sha256:new"))
        else {
            panic!("a changed id set must be named");
        };
        assert_eq!(
            message,
            "Available skills changed: added three; removed two. Load one with `directory::skills::get` only if the task needs it."
        );
        assert!(!message.contains("<available_skills>"));
        assert_eq!(
            ack.ids.as_deref().map(Vec::as_slice),
            Some(&["one".to_string(), "three".to_string()][..])
        );

        assert!(matches!(
            plan_sync(
                Some(&shown),
                true,
                &view(&["one", "two"], "sha256:reworded")
            ),
            SyncPlan::Acknowledge(_)
        ));
    }

    #[test]
    fn a_send_time_baseline_change_before_generation_is_still_a_transcript_correction() {
        let baseline = SkillAck {
            generation: 1,
            fingerprint: Some("sha256:baseline".into()),
            ids: None,
        };
        let current = EffectiveView::Available(RenderedView {
            body: "<available_skills>current</available_skills>".into(),
            fingerprint: "sha256:current".into(),
            generation: 2,
            unknown: Vec::new(),
        });

        let SyncPlan::Append { message, ack } = plan_sync(Some(&baseline), false, &current) else {
            panic!("a frozen send-time baseline must not be rewritten")
        };
        assert!(message.ends_with("<available_skills>current</available_skills>"));
        assert_eq!(ack.generation, 2);
        assert_eq!(ack.fingerprint.as_deref(), Some("sha256:current"));
    }

    #[test]
    fn context_defaults_to_all_inherits_only_when_omitted_and_never_rewrites_baseline() {
        let view = EffectiveView::Available(RenderedView {
            body: "baseline all".into(),
            fingerprint: "sha256:all".into(),
            generation: 1,
            unknown: Vec::new(),
        });
        assert_eq!(
            new_context(None, &view),
            SkillContext {
                filter: None,
                baseline: Some("baseline all".into()),
                baseline_ref: None,
            }
        );
        assert_eq!(
            new_context(Some(&["two".into(), "one".into(), "two".into()]), &view).filter,
            Some(vec!["one".to_string(), "two".to_string()])
        );

        let previous = SkillContext {
            filter: Some(vec!["one".into()]),
            baseline: Some("frozen first view".into()),
            baseline_ref: None,
        };
        assert_eq!(next_context(&previous, None), previous);
        assert_eq!(
            next_context(&previous, Some(&[])),
            SkillContext {
                filter: None,
                baseline: Some("frozen first view".into()),
                baseline_ref: None,
            }
        );
        assert_eq!(
            next_context(&previous, Some(&["two".into()])),
            SkillContext {
                filter: Some(vec!["two".into()]),
                baseline: Some("frozen first view".into()),
                baseline_ref: None,
            }
        );
    }

    #[test]
    fn frozen_baseline_is_attributed_separately_from_legacy_bodies() {
        let context = SkillContext {
            filter: None,
            baseline: Some("names only".into()),
            baseline_ref: None,
        };
        assert_eq!(
            attribution(Some(&context), Some("legacy body")),
            Some("names only")
        );
        assert_eq!(attribution(None, Some("legacy body")), Some("legacy body"));
        assert_eq!(attribution(Some(&SkillContext::default()), None), None);
    }

    #[test]
    fn durable_filter_refresh_preserves_the_in_memory_frozen_baseline() {
        let mut local = Some(SkillContext {
            filter: Some(vec!["old".into()]),
            baseline: Some("generation baseline".into()),
            baseline_ref: None,
        });
        let durable = SkillContext {
            filter: Some(vec!["new".into()]),
            baseline: Some("must not replace baseline".into()),
            baseline_ref: None,
        };

        refresh_filter(&mut local, Some(&durable));

        assert_eq!(
            local,
            Some(SkillContext {
                filter: Some(vec!["new".into()]),
                baseline: Some("generation baseline".into()),
                baseline_ref: None,
            })
        );
    }
}
