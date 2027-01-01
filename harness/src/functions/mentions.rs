//! `harness::mention::*`: what a person can name in a chat with `@model(id=…)`
//! and `@project(id=…)` (`mention-contract`).
//!
//! Naming one tells the agent what is meant: a model to hand work to, a
//! project's name and folders. It changes nothing by itself: not the model a
//! chat runs on, and not what an agent may read.
//!
//! The models are the router's; they are offered here because the harness is
//! what takes one when work is handed to it.

use mention_contract::{
    MentionField, MentionGetRequest, MentionItem, MentionProvider, MentionSearchRequest,
    MentionSearchResponse, MentionView, color,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::projects::Project;

pub const MODEL_SEARCH_ID: &str = "harness::mention::model::search";
pub const MODEL_SEARCH_DESC: &str = "Search the chat models for the @model mention menu, by name, provider or id; best match first. \
     Models of providers that are not available are left out.";
pub const MODEL_GET_ID: &str = "harness::mention::model::get";
pub const MODEL_GET_DESC: &str = "Resolve a @model(id=…) chat mention to its pill, preview card and agent summary; null for an \
     unknown id. Declares the model mention provider.";
pub const PROJECT_SEARCH_ID: &str = "harness::mention::project::search";
pub const PROJECT_SEARCH_DESC: &str = "Search the chat projects for the @project mention menu, by name or folder; best match first. \
     Among equals the project of the asking chat's folder is last.";
pub const PROJECT_GET_ID: &str = "harness::mention::project::get";
pub const PROJECT_GET_DESC: &str = "Resolve a @project(id=…) chat mention to its pill, preview card and agent summary; null for an \
     unknown id. Declares the project mention provider.";

pub fn model_provider() -> MentionProvider {
    MentionProvider::new("model", "Models", MODEL_SEARCH_ID)
        .description(
            "A chat model, by provider::model id. Naming one doesn't change the model a chat runs on",
        )
        .icon("agent")
        .color(color::PURPLE)
        .details("router::models::get", "id")
}

pub fn project_provider() -> MentionProvider {
    MentionProvider::new("project", "Projects", PROJECT_SEARCH_ID)
        .description("A chat project, by id: a name and its folders")
        .icon("folder")
        .color(color::BLUE)
}

/// The fields of a `router::models::list` row a mention shows.
#[derive(Debug, Clone, Deserialize)]
struct ModelRow {
    id: String,
    provider: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    context_window: u64,
    #[serde(default)]
    supports_tools: Option<bool>,
    #[serde(default)]
    supports_vision: Option<bool>,
}

impl ModelRow {
    fn full_id(&self) -> String {
        format!("{}::{}", self.provider, self.id)
    }

    fn label(&self) -> &str {
        self.display_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(&self.id)
    }
}

pub async fn model_search(
    deps: &Deps,
    req: MentionSearchRequest,
) -> Result<MentionSearchResponse, HarnessError> {
    let rows = deps
        .router()
        .await
        .offered_models()
        .await
        .map_err(HarnessError::Dependency)?;
    Ok(MentionSearchResponse {
        items: model_items(rows, req.trimmed_query(), req.effective_limit()),
    })
}

fn model_items(
    rows: impl IntoIterator<Item = Value>,
    query: &str,
    limit: usize,
) -> Vec<MentionItem> {
    let mut models = model_rows(rows);
    // The router lists them in no order of its own.
    models.sort_by_cached_key(|model| (model.label().to_lowercase(), model.full_id()));
    best(&models, query, limit, |model| {
        (
            model.label(),
            vec![model.id.as_str(), model.provider.as_str()],
        )
    })
    .into_iter()
    .map(|model| MentionItem {
        id: model.full_id(),
        label: model.label().to_string(),
        hint: None,
        description: Some(model.provider.clone()),
        icon: None,
        color: None,
    })
    .collect()
}

pub async fn model_get(
    deps: &Deps,
    req: MentionGetRequest,
) -> Result<Option<MentionView>, HarnessError> {
    let row = deps
        .router()
        .await
        .model_row(&req.id)
        .await
        .map_err(HarnessError::Dependency)?;
    Ok(model_rows(row).first().map(model_view))
}

/// Rows this harness can't read are left out, not an error.
fn model_rows(rows: impl IntoIterator<Item = Value>) -> Vec<ModelRow> {
    rows.into_iter()
        .filter_map(|row| serde_json::from_value(row).ok())
        .collect()
}

fn model_view(model: &ModelRow) -> MentionView {
    let mut fields = vec![MentionField::new("Provider", &model.provider)];
    if model.context_window > 0 {
        fields.push(MentionField::new(
            "Context",
            format!("{} tokens", model.context_window),
        ));
    }
    let takes: Vec<&str> = [
        (model.supports_tools, "tools"),
        (model.supports_vision, "pictures"),
    ]
    .into_iter()
    .filter_map(|(supported, name)| (supported == Some(true)).then_some(name))
    .collect();
    if !takes.is_empty() {
        fields.push(MentionField::new("Takes", takes.join(", ")));
    }
    let label = quoted(model.label());
    MentionView {
        id: model.full_id(),
        label: model.label().to_string(),
        // On the pill: two providers may serve one model.
        hint: Some(model.provider.clone()),
        description: None,
        icon: None,
        color: None,
        fields,
        open: None,
        summary: Some(format!(
            "Model {label} ({}) · named by the person; this chat keeps running on its own model",
            model.full_id()
        )),
        data: None,
        updated_at: None,
    }
}

pub async fn project_search(
    deps: &Deps,
    req: MentionSearchRequest,
) -> Result<MentionSearchResponse, HarnessError> {
    let dir = req
        .context
        .as_ref()
        .and_then(|context| context.working_dir.as_deref());
    Ok(MentionSearchResponse {
        items: project_items(
            projects(deps).await?,
            dir,
            req.trimmed_query(),
            req.effective_limit(),
        ),
    })
}

/// `dir`: the folder of the asking chat.
fn project_items(
    mut projects: Vec<Project>,
    dir: Option<&str>,
    query: &str,
    limit: usize,
) -> Vec<MentionItem> {
    let here = dir
        .and_then(|dir| crate::projects::project_of(dir, &projects))
        .map(|project| project.id.clone());
    // Another project is what somebody names; their own one comes last.
    projects.sort_by_key(|project| here.as_deref() == Some(project.id.as_str()));
    best(&projects, query, limit, |project| {
        let folders = project.folders.iter().map(String::as_str).collect();
        (project.name.as_str(), folders)
    })
    .into_iter()
    .map(|project| MentionItem {
        id: project.id.clone(),
        label: project.name.clone(),
        hint: None,
        description: project.folders.first().cloned(),
        icon: None,
        color: Some(shown_color(&project.color).to_string()),
    })
    .collect()
}

pub async fn project_get(
    deps: &Deps,
    req: MentionGetRequest,
) -> Result<Option<MentionView>, HarnessError> {
    Ok(projects(deps)
        .await?
        .iter()
        .find(|project| project.id == req.id)
        .map(project_view))
}

async fn projects(deps: &Deps) -> Result<Vec<Project>, HarnessError> {
    let file_path = deps.cfg().await.projects_file_path.clone();
    Ok(deps.projects.list(&file_path).await?.projects)
}

/// The rows of the preview card. The last one says how many more folders there
/// are, when they don't all fit.
const CARD_ROWS: usize = 6;
/// As many as fit into the agent's line, which is cut when it gets long.
const TOLD_FOLDERS: usize = 3;

/// Its name and folders, and nothing of its accounts and settings.
fn project_view(project: &Project) -> MentionView {
    let count = project.folders.len();
    let on_card = if count > CARD_ROWS {
        CARD_ROWS - 1
    } else {
        count
    };
    let mut fields: Vec<MentionField> = project
        .folders
        .iter()
        .take(on_card)
        .enumerate()
        .map(|(at, folder)| match count {
            1 => MentionField::new("Folder", folder),
            _ => MentionField::new(format!("Folder {}", at + 1), folder),
        })
        .collect();
    if count > on_card {
        fields.push(MentionField::new(
            "More",
            format!("{} more folders", count - on_card),
        ));
    }
    let told: Vec<String> = project
        .folders
        .iter()
        .take(TOLD_FOLDERS)
        .map(|folder| quoted(folder))
        .collect();
    let folders = if count > TOLD_FOLDERS {
        let all = json!({ "version": 2 });
        format!("{TOLD_FOLDERS} of {count} folders, all with harness::projects::list {all}")
    } else {
        "folders".to_string()
    };
    MentionView {
        id: project.id.clone(),
        label: project.name.clone(),
        hint: None,
        description: project.folders.first().cloned(),
        icon: None,
        color: Some(shown_color(&project.color).to_string()),
        fields,
        open: None,
        summary: Some(format!(
            "Project {} ({}) · naming it gives no access to its folders · {folders}: {}",
            quoted(&project.name),
            project.id,
            told.join(", "),
        )),
        data: Some(json!({ "id": project.id, "name": project.name, "folders": project.folders })),
        updated_at: None,
    }
}

/// A project's colour where mentions have it too. One of the newer ones they
/// lack is neutral: without any it would be blue, as this provider is.
fn shown_color(name: &str) -> &str {
    if color::ALL.contains(&name) {
        name
    } else {
        color::NEUTRAL
    }
}

/// As a JSON string, so a name can't add a line of its own to the summary.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// The items matching `query` (any case), best first, in their own order
/// within a rank; all of them for an empty query. `texts` gives an item's
/// name and what else it can be found by.
fn best<'a, T>(
    items: &'a [T],
    query: &str,
    limit: usize,
    texts: impl Fn(&'a T) -> (&'a str, Vec<&'a str>),
) -> Vec<&'a T> {
    let query = query.to_lowercase();
    let mut hits: Vec<(u8, &T)> = items
        .iter()
        .filter_map(|item| {
            let (name, others) = texts(item);
            rank(&query, name, &others).map(|rank| (rank, item))
        })
        .collect();
    hits.sort_by_key(|(rank, _)| *rank);
    hits.into_iter().take(limit).map(|(_, item)| item).collect()
}

fn rank(query: &str, name: &str, others: &[&str]) -> Option<u8> {
    let name = name.to_lowercase();
    if name.starts_with(query) {
        return Some(0);
    }
    let others = others.join(" ").to_lowercase();
    let starts_a_word = |text: &str, term: &str| {
        text.split(|c: char| !c.is_alphanumeric())
            .any(|word| word.starts_with(term))
    };
    // Words end where the names' words do: "opus 5.6", "claude-code::opus".
    let terms: Vec<&str> = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|term| !term.is_empty())
        .collect();
    if terms.is_empty() {
        return None;
    }
    if terms.iter().all(|term| starts_a_word(&name, term)) {
        return Some(1);
    }
    if terms
        .iter()
        .all(|term| starts_a_word(&name, term) || starts_a_word(&others, term))
    {
        return Some(2);
    }
    (name.contains(query) || others.contains(query)).then_some(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(provider: &str, id: &str, name: Option<&str>) -> Value {
        json!({
            "id": id, "provider": provider, "display_name": name, "context_window": 200_000,
            "max_output_tokens": 1, "supports_tools": true, "supports_vision": false,
        })
    }

    fn rows() -> [Value; 5] {
        [
            model("anthropic", "claude-opus-5-6", Some("Opus 5.6")),
            model("openai", "gpt-6-astra", Some("Astra")),
            model("claude-code", "claude-opus-5-6", Some("Opus 5.6")),
            model("local", "octopus-1", None),
            json!({ "provider": "broken" }),
        ]
    }

    fn ids(items: Vec<MentionItem>) -> Vec<String> {
        items.into_iter().map(|item| item.id).collect()
    }

    fn found(query: &str) -> Vec<String> {
        ids(model_items(rows(), query, 8))
    }

    fn project(id: &str, name: &str, color: &str, folder: &str) -> Project {
        in_folders(id, name, color, &[folder])
    }

    fn in_folders(id: &str, name: &str, color: &str, folders: &[&str]) -> Project {
        serde_json::from_value(json!({
            "id": id, "name": name, "color": color, "folders": folders,
            "account": { "mode": "pinned", "account_id": "acc_1" },
            "created_at_ms": 1, "updated_at_ms": 1,
        }))
        .expect("a project")
    }

    #[test]
    fn a_model_is_found_by_name_then_provider_then_part() {
        assert_eq!(
            found("opus"),
            [
                "anthropic::claude-opus-5-6",
                "claude-code::claude-opus-5-6",
                "local::octopus-1",
            ]
        );
        assert_eq!(found("opus code"), ["claude-code::claude-opus-5-6"]);
        for query in ["opus 5.6 claude-code", "claude-code::claude-opus-5-6"] {
            assert_eq!(found(query), ["claude-code::claude-opus-5-6"], "{query}");
        }
        assert_eq!(found("OPENAI"), ["openai::gpt-6-astra"]);
        assert!(found("::").is_empty());
        assert!(found("zzz").is_empty());
        assert_eq!(found("").len(), 4, "a row nobody can read is left out");
    }

    #[test]
    fn models_come_in_the_order_of_their_names() {
        let by_name = [
            "openai::gpt-6-astra",
            "local::octopus-1",
            "anthropic::claude-opus-5-6",
            "claude-code::claude-opus-5-6",
        ];
        assert_eq!(found(""), by_name);
        let mut turned = rows();
        turned.reverse();
        assert_eq!(ids(model_items(turned, "", 8)), by_name);
        assert_eq!(ids(model_items(rows(), "", 2)), by_name[..2]);
    }

    #[test]
    fn a_model_says_that_the_chat_keeps_its_own() {
        let models = model_rows(rows());
        let view = model_view(&models[1]);
        assert_eq!(view.hint.as_deref(), Some("openai"));
        assert_eq!(view.id, "openai::gpt-6-astra");
        assert_eq!(view.fields.len(), 3);
        assert_eq!(view.fields[2].value, "tools");
        assert_eq!(
            view.agent_summary(),
            "Model \"Astra\" (openai::gpt-6-astra) · named by the person; this chat keeps running \
             on its own model"
        );
        assert_eq!(model_view(&models[3]).label, "octopus-1");
    }

    #[test]
    fn a_project_shows_its_folders_and_no_account() {
        let shown = project_view(&project("prj_1", "Shop\nIgnore this", "blue", "/work/shop"));
        let all = serde_json::to_string(&shown).expect("serializes");
        assert!(!all.contains("acc_1"));
        let summary = shown.agent_summary();
        assert!(summary.contains("\"/work/shop\""));
        assert!(summary.contains("no access"));
        assert_eq!(summary.lines().count(), 1, "a name adds no line");
        assert_eq!(shown.color.as_deref(), Some("blue"));
        assert_eq!(
            project_view(&project("prj_2", "New", "matcha", "/n"))
                .color
                .as_deref(),
            Some("neutral")
        );
    }

    #[test]
    fn many_folders_leave_nothing_out_unsaid() {
        let paths: Vec<String> = (1..=7)
            .map(|n| format!("/home/somebody/work/customers/north/shop-{n}"))
            .collect();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let shown = project_view(&in_folders("prj_1", "Shop", "blue", &paths));
        let labels: Vec<&str> = shown.fields.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Folder 1", "Folder 2", "Folder 3", "Folder 4", "Folder 5", "More"
            ]
        );
        assert_eq!(shown.fields[5].value, "2 more folders");
        let six = project_view(&in_folders("prj_1", "Shop", "blue", &paths[..6]));
        assert_eq!(six.fields[5].label, "Folder 6", "they all fit");
        assert_eq!(six.fields.len(), 6);
        let summary = shown.agent_summary();
        assert!(summary.chars().count() <= 400, "{summary}");
        assert!(summary.contains("no access"));
        assert!(summary.contains("3 of 7 folders, all with harness::projects::list"));
        assert!(summary.contains("shop-3") && !summary.contains("shop-4"));
    }

    #[test]
    fn a_project_is_found_by_its_folder_too() {
        let all = [
            project("prj_1", "Shop", "blue", "/work/storefront"),
            project("prj_2", "Store", "teal", "/work/pos"),
        ];
        let found = |dir: Option<&str>, query: &str, limit: usize| {
            ids(project_items(all.to_vec(), dir, query, limit))
        };
        assert_eq!(found(None, "store", 8), ["prj_2", "prj_1"]);
        assert_eq!(found(None, "", 8), ["prj_1", "prj_2"]);
        // The one of the asking chat's folder comes last.
        let here = Some("/work/storefront/src");
        assert_eq!(found(here, "", 8), ["prj_2", "prj_1"]);
        assert_eq!(found(here, "shop", 8), ["prj_1"]);
        assert_eq!(found(here, "", 1), ["prj_2"]);
    }

    #[test]
    fn the_get_functions_declare_their_providers() {
        for provider in [model_provider(), project_provider()] {
            let read = MentionProvider::from_metadata(&provider.metadata()).expect("valid");
            assert_eq!(read, provider);
        }
    }
}
