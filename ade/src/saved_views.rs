//! `ade::saved-views::*` — the views people saved under a name on the pull
//! requests and issues pages, in `<data_dir>/saved-views.json` beside the
//! workspace layout, so that every browser has them.
//!
//! What a view holds is the page's own: it is kept as it comes, and the page
//! fills in what an older one lacks.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::workspace_store::{WorkspaceStore, replace_file};

const FILE: &str = "saved-views.json";
/// Of one kind.
const MOST_VIEWS: usize = 100;
const LONGEST_ID: usize = 64;
const LONGEST_NAME: usize = 80;
const LARGEST_VIEW: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    PullRequest,
    Issue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SavedView {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// The search, the filters and the order, as the page has them.
    pub view: BTreeMap<String, Value>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Document {
    views: Vec<SavedView>,
}

/// Why nothing was changed.
#[derive(Debug, PartialEq)]
enum Refused {
    Invalid(String),
    Unavailable(String),
}

impl From<Refused> for Error {
    fn from(refused: Refused) -> Self {
        let (code, message) = match refused {
            Refused::Invalid(why) => ("SAVED_VIEWS_INVALID", why),
            Refused::Unavailable(why) => ("SAVED_VIEWS_UNAVAILABLE", why),
        };
        Error::Remote {
            code: code.to_string(),
            message,
            stacktrace: None,
        }
    }
}

fn check(view: &SavedView) -> Result<(), Refused> {
    let refuse = |why: String| Err(Refused::Invalid(why));
    if view.id.is_empty() || view.id.len() > LONGEST_ID {
        return refuse(format!("`id` has 1 to {LONGEST_ID} bytes"));
    }
    if view.name.trim().is_empty() || view.name.chars().count() > LONGEST_NAME {
        return refuse(format!("a name has 1 to {LONGEST_NAME} characters"));
    }
    let size = serde_json::to_vec(&view.view).map_or(usize::MAX, |body| body.len());
    if size > LARGEST_VIEW {
        return refuse("this view is too large to be saved".into());
    }
    Ok(())
}

/// A file that can't be read is an error and stays as it is: it is somebody's
/// work. Where it is stands in the log.
async fn load(dir: &Path) -> Result<Vec<SavedView>, Refused> {
    let path = dir.join(FILE);
    let unreadable = |error: &dyn std::fmt::Display| {
        tracing::warn!(path = %path.display(), %error, "saved views can't be read");
        Refused::Unavailable("the saved views can't be read; the ADE worker's log says why".into())
    };
    let bytes = match tokio::fs::read(&path).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(unreadable(&error)),
    };
    serde_json::from_slice::<Document>(&bytes)
        .map(|document| document.views)
        .map_err(|error| unreadable(&error))
}

async fn store(dir: &Path, views: Vec<SavedView>) -> Result<(), Refused> {
    let body = serde_json::to_vec_pretty(&Document { views })
        .map_err(|error| Refused::Unavailable(error.to_string()))?;
    replace_file(dir, FILE, &body).await.map_err(|error| {
        tracing::warn!(%error, "view not saved");
        Refused::Unavailable("the saved views can't be written".into())
    })
}

async fn list(place: &WorkspaceStore, kind: Kind) -> Result<Vec<SavedView>, Refused> {
    let mut views = load(&place.dir().await).await?;
    views.retain(|view| view.kind == kind);
    Ok(views)
}

/// A new view, or one in the place of the view with its id.
async fn save(place: &WorkspaceStore, view: SavedView) -> Result<(), Refused> {
    check(&view)?;
    let _guard = place.lock().await;
    let dir = place.dir().await;
    let mut views = load(&dir).await?;
    match views
        .iter_mut()
        .find(|one| one.kind == view.kind && one.id == view.id)
    {
        Some(there) => *there = view,
        None => {
            if views.iter().filter(|one| one.kind == view.kind).count() >= MOST_VIEWS {
                return Err(Refused::Invalid(format!(
                    "{MOST_VIEWS} saved views is the most; delete one first"
                )));
            }
            views.push(view);
        }
    }
    store(&dir, views).await
}

/// Only what is named changes, so that a new name in one window and new filters
/// in another both stay. One that was deleted doesn't come back.
async fn change(place: &WorkspaceStore, input: ChangeInput) -> Result<(), Refused> {
    let _guard = place.lock().await;
    let dir = place.dir().await;
    let mut views = load(&dir).await?;
    let there = views
        .iter_mut()
        .find(|one| one.kind == input.kind && one.id == input.id)
        .ok_or_else(|| Refused::Invalid("this view is no longer there".into()))?;
    if let Some(name) = input.name {
        there.name = name;
    }
    if let Some(view) = input.view {
        there.view = view;
    }
    check(there)?;
    store(&dir, views).await
}

/// False when there was no such view.
async fn delete(place: &WorkspaceStore, kind: Kind, id: &str) -> Result<bool, Refused> {
    let _guard = place.lock().await;
    let dir = place.dir().await;
    let mut views = load(&dir).await?;
    let before = views.len();
    views.retain(|view| view.kind != kind || view.id != id);
    if views.len() == before {
        return Ok(false);
    }
    store(&dir, views).await?;
    Ok(true)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListInput {
    pub kind: Kind,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListOutput {
    /// In the order they were first saved.
    pub views: Vec<SavedView>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ChangeInput {
    pub kind: Kind,
    pub id: String,
    /// Left out, it stays as it is.
    #[serde(default)]
    pub name: Option<String>,
    /// Left out, it stays as it is.
    #[serde(default)]
    pub view: Option<BTreeMap<String, Value>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteInput {
    pub kind: Kind,
    pub id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Done {
    /// False when there was nothing to do.
    pub ok: bool,
}

pub fn register(iii: &Arc<IIIClient>, place: Arc<WorkspaceStore>) {
    let internal = || json!({ "internal": true });

    let views = place.clone();
    iii.register_function(
        "ade::saved-views::list",
        RegisterFunction::new_async(move |input: ListInput| {
            let place = views.clone();
            async move {
                let views = list(&place, input.kind).await?;
                Ok::<_, Error>(ListOutput { views })
            }
        })
        .description(
            "The views the person saved under a name on the console's pull requests or issues \
             page: what each one filters, sorts and groups by. Read only. They can name private \
             repositories.",
        ),
    );

    let views = place.clone();
    iii.register_function(
        "ade::saved-views::save",
        RegisterFunction::new_async(move |view: SavedView| {
            let place = views.clone();
            async move {
                save(&place, view).await?;
                Ok::<_, Error>(Done { ok: true })
            }
        })
        .description("Internal: a person saves a view under a name.")
        .metadata(internal()),
    );

    let views = place.clone();
    iii.register_function(
        "ade::saved-views::change",
        RegisterFunction::new_async(move |input: ChangeInput| {
            let place = views.clone();
            async move {
                change(&place, input).await?;
                Ok::<_, Error>(Done { ok: true })
            }
        })
        .description("Internal: a person renames a saved view or gives it other filters.")
        .metadata(internal()),
    );

    iii.register_function(
        "ade::saved-views::delete",
        RegisterFunction::new_async(move |input: DeleteInput| {
            let place = place.clone();
            async move {
                let ok = delete(&place, input.kind, &input.id).await?;
                Ok::<_, Error>(Done { ok })
            }
        })
        .description("Internal: a person deletes one saved view.")
        .metadata(internal()),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench() -> (tempfile::TempDir, WorkspaceStore) {
        let dir = tempfile::tempdir().unwrap();
        let place = WorkspaceStore::new(dir.path().into());
        (dir, place)
    }

    fn view(kind: Kind, id: &str, name: &str) -> SavedView {
        SavedView {
            id: id.into(),
            kind,
            name: name.into(),
            view: BTreeMap::from([("query".into(), json!("label:bug"))]),
        }
    }

    #[tokio::test]
    async fn a_view_is_saved_renamed_and_deleted() {
        let (_dir, place) = bench();
        let kind = Kind::PullRequest;
        assert_eq!(list(&place, kind).await, Ok(vec![]));
        for (id, name) in [("a", "Mine"), ("b", "Bugs"), ("a", "Waits for me")] {
            save(&place, view(kind, id, name)).await.unwrap();
        }
        let kept = vec![view(kind, "a", "Waits for me"), view(kind, "b", "Bugs")];
        assert_eq!(list(&place, kind).await, Ok(kept));
        assert_eq!(delete(&place, kind, "a").await, Ok(true));
        assert_eq!(delete(&place, kind, "a").await, Ok(false));
        assert_eq!(list(&place, kind).await, Ok(vec![view(kind, "b", "Bugs")]));
    }

    #[tokio::test]
    async fn a_change_leaves_the_rest_as_it_is_now() {
        let (_dir, place) = bench();
        let kind = Kind::Issue;
        let change_to = |id: &str, name: Option<&str>, query: Option<&str>| ChangeInput {
            kind,
            id: id.into(),
            name: name.map(Into::into),
            view: query.map(|query| BTreeMap::from([("query".into(), json!(query))])),
        };
        save(&place, view(kind, "a", "Bugs")).await.unwrap();
        // One window has new filters, the other a new name.
        for input in [
            change_to("a", None, Some("label:crash")),
            change_to("a", Some("Crashes"), None),
        ] {
            change(&place, input).await.unwrap();
        }
        let kept = list(&place, kind).await.unwrap();
        assert_eq!(kept[0].name, "Crashes");
        assert_eq!(kept[0].view["query"], json!("label:crash"));

        let nameless = change(&place, change_to("a", Some(" "), None)).await;
        assert!(matches!(nameless, Err(Refused::Invalid(_))));
        delete(&place, kind, "a").await.unwrap();
        let gone = change(&place, change_to("a", Some("Back"), None)).await;
        assert!(matches!(gone, Err(Refused::Invalid(_))));
        assert_eq!(list(&place, kind).await, Ok(vec![]));
    }

    #[tokio::test]
    async fn the_two_pages_have_their_own() {
        let (_dir, place) = bench();
        let issue = view(Kind::Issue, "a", "Mine");
        save(&place, view(Kind::PullRequest, "a", "Mine"))
            .await
            .unwrap();
        save(&place, issue.clone()).await.unwrap();
        assert_eq!(delete(&place, Kind::PullRequest, "a").await, Ok(true));
        assert_eq!(list(&place, Kind::Issue).await, Ok(vec![issue]));
    }

    #[tokio::test]
    async fn a_file_that_cannot_be_read_is_left_alone() {
        let (dir, place) = bench();
        let path = dir.path().join(FILE);
        std::fs::write(&path, "{ half").unwrap();
        let kind = Kind::Issue;
        for refused in [
            list(&place, kind).await.map(drop),
            save(&place, view(kind, "a", "Mine")).await,
            delete(&place, kind, "a").await.map(drop),
        ] {
            assert!(matches!(refused, Err(Refused::Unavailable(_))));
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ half");
    }

    #[tokio::test]
    async fn what_is_too_much_is_refused() {
        let (_dir, place) = bench();
        let kind = Kind::Issue;
        let mut large = view(kind, "a", "Mine");
        large
            .view
            .insert("query".into(), json!("x".repeat(LARGEST_VIEW)));
        for wrong in [
            view(kind, "", "Mine"),
            view(kind, "a", "  "),
            view(kind, "a", &"n".repeat(LONGEST_NAME + 1)),
            large,
        ] {
            let refused = save(&place, wrong).await;
            assert!(matches!(refused, Err(Refused::Invalid(_))));
        }
        for number in 0..MOST_VIEWS {
            let id = number.to_string();
            save(&place, view(kind, &id, &id)).await.unwrap();
        }
        let one_more = save(&place, view(kind, "more", "More")).await;
        assert!(matches!(one_more, Err(Refused::Invalid(_))));
        // One that is there can still change, and the other page has room.
        save(&place, view(kind, "0", "First")).await.unwrap();
        save(&place, view(Kind::PullRequest, "more", "More"))
            .await
            .unwrap();
    }
}
