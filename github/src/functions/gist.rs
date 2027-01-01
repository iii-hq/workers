//! `github::gist::*` — typed wrappers over GitHub's gist REST endpoints,
//! called through `gh api`. `gh gist list` has no `--json` output and no
//! comment count, and gh has no command for a gist's revisions or comments,
//! so every call is `gh api -X <METHOD> gists/…`.
//!
//! A gist id is checked while deserializing ([`GistId`]), so it can never put
//! a path or a query into the endpoint. Request bodies are JSON piped on stdin
//! (`--input -`), never argv: a gist's content can exceed the argv limit.
//! Lists are read page by page until `limit` is reached; `--paginate` would
//! read every page first.
//!
//! One file, like the other gh groups: requests, argv builders, the GitHub
//! response shapes and their conversion are one surface that changes together.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

use chrono::{DateTime, SecondsFormat, Utc};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use schemars::r#gen::SchemaGenerator;
use schemars::schema::{InstanceType, Schema, SchemaObject, StringValidation};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{OK, TextResponse, argv, expect_ok, parse_stdout};
use crate::config::Config;
use crate::configuration::ConfigCell;
use crate::events::{self, CalledEmitter};
use crate::gh::{self, GhError, GhOutcome};
use crate::titles;

pub const LIST_ID: &str = "github::gist::list";
pub const LIST_DESC: &str = "List the authenticated user's gists, secret ones included. Returns each gist's metadata, comment count and files (name, size, language, raw_url) without their contents; github::gist::view reads those.";

pub const VIEW_ID: &str = "github::gist::view";
pub const VIEW_DESC: &str = "View one gist by id, with its files' contents: any gist the token can read, other people's public gists included. A file's `encoding` says whether its content is text (utf-8) or base64 (a binary file). GitHub's API returns about 900 KB of content per response: the file it cuts and every file after it come back `truncated`, the later ones with empty content whatever their size (their `encoding` then means nothing, and their `language` is null). raw_url serves a whole file up to 10 MB, and git_pull_url clones larger files and a gist of more than 300 files (the gist's `truncated`). include_content: false returns the metadata, links and per-file flags only; so does a gist whose contents exceed the worker's max_output_bytes, and `content_omitted` says which. At the default 1 MiB, a cut text gist usually comes back with its partial content (about 0.9 MB) and a cut binary gist, inflated by base64 to about 1.3 MB, comes back without contents: check each file's `truncated` either way.";

pub const CREATE_ID: &str = "github::gist::create";
pub const CREATE_DESC: &str = "Create a gist from files given as a map of filename to content. The API takes each content as JSON text, so a binary file cannot be sent through it, and GitHub rejects an empty file. Secret unless public is true. Returns the gist's id and html_url.";

pub const EDIT_ID: &str = "github::gist::edit";
pub const EDIT_DESC: &str = "Change a gist's description or files. In files, each current filename maps to { content } to add or replace the file, { filename } to rename it (both to do both), or null to delete it; files not named are kept. Contents are JSON text, so a binary file cannot be sent. GitHub's API cannot change a gist's visibility: a secret gist can be made public on the web, never the reverse. Returns the gist's metadata.";

pub const DELETE_ID: &str = "github::gist::delete";
pub const DELETE_DESC: &str = "Delete a gist.";

pub const REVISIONS_ID: &str = "github::gist::revisions";
pub const REVISIONS_DESC: &str = "List the revisions of a gist the token can read, by id, newest first: version, commit time, line changes and the author's login.";

pub const COMMENTS_ID: &str = "github::gist::comments";
pub const COMMENTS_DESC: &str = "List the comments on a gist the token can read, by id, oldest first, with their authors and times. limit counts from the oldest: the default 30 returns the 30 oldest comments.";

pub const COMMENT_ID: &str = "github::gist::comment";
pub const COMMENT_DESC: &str = "Comment on a gist the token can read, by id, another user's public gist included. Returns the new comment.";

pub const COMMENT_EDIT_ID: &str = "github::gist::comment::edit";
pub const COMMENT_EDIT_DESC: &str = "Change the body of a gist comment. Returns the comment.";

pub const COMMENT_DELETE_ID: &str = "github::gist::comment::delete";
pub const COMMENT_DELETE_DESC: &str = "Delete a gist comment.";

/// `--jq` for create: only the id and URL come back, not the content just sent.
pub const CREATE_JQ: &str = "{id, html_url}";
/// `--jq` for edit: the gist without its files' contents and its history.
pub const EDIT_JQ: &str = "del(.files[].content, .history, .forks)";
/// `--jq` for a list page: the fields a [`Gist`] keeps, without each gist's
/// owner and git URLs, so a page of 100 stays well under the output cap.
pub const LIST_JQ: &str = "map({id, description, public, html_url, created_at, updated_at, comments, files: (.files | map_values({size, language, raw_url}))})";
/// `--jq` for a revisions page: the fields a [`GistRevision`] keeps, without
/// each author's profile URLs.
pub const REVISIONS_JQ: &str =
    "map({version, committed_at, change_status, user: (.user | if . then {login} else null end)})";
/// `--jq` for a comments page: the fields a [`GistComment`] keeps, without
/// each author's profile URLs.
pub const COMMENTS_JQ: &str = "map({id, body, user: (.user | if . then {login, avatar_url} else null end), created_at, updated_at, author_association})";
/// `--jq` for view: the gist without its history and forks.
pub const VIEW_JQ: &str = "del(.history, .forks)";
/// `--jq` for a view without contents: also without the files' content.
pub const VIEW_META_JQ: &str = "del(.history, .forks, .files[].content)";

/// Rows a list reads when `limit` is omitted.
pub const DEFAULT_LIMIT: u32 = 30;
/// The most rows one list reads.
pub const MAX_LIMIT: u32 = 1000;
/// GitHub serves at most 100 rows per page.
const PAGE_MAX: u32 = 100;

const ID_PATTERN: &str = "^[0-9a-fA-F]{1,64}$";

/// A gist id: hex digits, as GitHub issues them. Anything else is rejected
/// while deserializing, so an id cannot carry a path or a query into the
/// endpoint it is put in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct GistId(String);

/// What a refused id is told. It never repeats the id: errors go into the
/// traces.
const ID_REFUSAL: &str =
    "gist id must be a string of 1 to 64 hex digits, the last part of the gist's URL";

impl GistId {
    pub fn parse(id: &str) -> Result<Self, String> {
        if !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
            Ok(Self(id.to_string()))
        } else {
            Err(ID_REFUSAL.into())
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for GistId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let id = String::deserialize(d).map_err(|_| serde::de::Error::custom(ID_REFUSAL))?;
        Self::parse(&id).map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for GistId {
    fn schema_name() -> String {
        "GistId".to_string()
    }

    fn is_referenceable() -> bool {
        false
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        SchemaObject {
            instance_type: Some(InstanceType::String.into()),
            string: Some(Box::new(StringValidation {
                pattern: Some(ID_PATTERN.to_string()),
                ..Default::default()
            })),
            ..Default::default()
        }
        .into()
    }
}

// ---- requests and argv builders ----

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// Only gists updated after this time (ISO 8601, e.g. "2026-01-31T00:00:00Z").
    pub since: Option<DateTime<Utc>>,
    /// Maximum number of gists, 1 to 1000 (default 30). All pages share one
    /// timeout (default_timeout_ms) and one max_output_bytes.
    #[serde(default, deserialize_with = "limit")]
    #[schemars(range(min = 1, max = 1000), default = "default_limit")]
    pub limit: Option<u32>,
}

/// `gh api` argv for page `page` of the gist list.
pub fn list_args(r: &ListRequest, page: u32) -> Vec<String> {
    let since = r
        .since
        .map(|t| format!("since={}", t.to_rfc3339_opts(SecondsFormat::Secs, true)));
    let mut a = page_args("gists", since, limit_of(r.limit), page);
    a.extend(["--jq".to_string(), LIST_JQ.to_string()]);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ViewRequest {
    /// Gist id (hex).
    pub id: GistId,
    /// Return the files' contents (default true). False returns the
    /// metadata, links and per-file flags only.
    pub include_content: Option<bool>,
}

pub fn view_args(r: &ViewRequest) -> Vec<String> {
    let jq = if r.include_content == Some(false) {
        VIEW_META_JQ
    } else {
        VIEW_JQ
    };
    argv(["api", "-X", "GET", &gist_path(&r.id), "--jq", jq])
}

/// The view without contents, after one whose contents exceeded the cap.
fn view_meta_args(r: &ViewRequest) -> Vec<String> {
    argv(["api", "-X", "GET", &gist_path(&r.id), "--jq", VIEW_META_JQ])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CreateRequest {
    /// The gist's files: filename to text content. At least one.
    #[serde(deserialize_with = "new_files")]
    pub files: BTreeMap<String, String>,
    /// The gist's description.
    pub description: Option<String>,
    /// Public: listed on the owner's profile and searchable. Default false: a
    /// secret gist, which anyone with its URL can still read. The API cannot
    /// change this later; a secret gist can be made public on the web, never
    /// the reverse.
    pub public: Option<bool>,
}

/// `files` of a new gist. As in [`FileEdits`], a refusal repeats no content.
fn new_files<'de, D: serde::Deserializer<'de>>(d: D) -> Result<BTreeMap<String, String>, D::Error> {
    BTreeMap::deserialize(d).map_err(|_| {
        serde::de::Error::custom("files: each filename maps to its text content, a string")
    })
}

pub fn create_args(_: &CreateRequest) -> Vec<String> {
    argv([
        "api", "-X", "POST", "gists", "--input", "-", "--jq", CREATE_JQ,
    ])
}

/// The JSON body piped to `POST gists`.
pub fn create_body(r: &CreateRequest) -> Result<Value, String> {
    if r.files.is_empty() {
        return Err("files must hold at least one file".to_string());
    }
    let files: serde_json::Map<String, Value> = r
        .files
        .iter()
        .map(|(name, content)| (name.clone(), json!({ "content": content })))
        .collect();
    let mut body = json!({ "public": r.public.unwrap_or(false), "files": files });
    if let Some(description) = &r.description {
        body["description"] = json!(description);
    }
    Ok(body)
}

/// One file's change in `github::gist::edit`.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FileEdit {
    /// The file's new content.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// The file's new name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EditRequest {
    /// Gist id (hex).
    pub id: GistId,
    /// New description.
    pub description: Option<String>,
    /// Files to change, by current filename: { content } adds or replaces the
    /// file, { filename } renames it, null deletes it. Files not named are kept.
    pub files: Option<FileEdits>,
    /// Any other field, kept only so [`edit_body`] can refuse `public` with
    /// the reason. Not in the schema.
    #[serde(flatten)]
    #[schemars(skip)]
    other: BTreeMap<String, Value>,
}

/// `files` of an edit, by current filename. A refusal never repeats what was
/// given: a content put where a `{ content }` belongs would land in the
/// error, and errors go into the traces.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct FileEdits(pub BTreeMap<String, Option<FileEdit>>);

impl std::ops::Deref for FileEdits {
    type Target = BTreeMap<String, Option<FileEdit>>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<'de> Deserialize<'de> for FileEdits {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        BTreeMap::deserialize(d).map(Self).map_err(|_| {
            serde::de::Error::custom(
                "files: each current filename maps to { content }, { filename }, both, or null",
            )
        })
    }
}

/// The schema of the map itself.
impl JsonSchema for FileEdits {
    fn is_referenceable() -> bool {
        false
    }
    fn schema_name() -> String {
        BTreeMap::<String, Option<FileEdit>>::schema_name()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        BTreeMap::<String, Option<FileEdit>>::json_schema(generator)
    }
}

pub fn edit_args(r: &EditRequest) -> Vec<String> {
    argv([
        "api",
        "-X",
        "PATCH",
        &gist_path(&r.id),
        "--input",
        "-",
        "--jq",
        EDIT_JQ,
    ])
}

/// The JSON body piped to `PATCH gists/{id}`.
pub fn edit_body(r: &EditRequest) -> Result<Value, String> {
    if r.other.contains_key("public") {
        return Err(
            "public cannot be changed: GitHub's API cannot change a gist's visibility \
             (a secret gist can be made public on the web, never the reverse)"
                .to_string(),
        );
    }
    let files = r.files.as_ref().filter(|f| !f.is_empty());
    if r.description.is_none() && files.is_none() {
        return Err("nothing to change: give description or files".to_string());
    }
    let mut body = json!({});
    if let Some(description) = &r.description {
        body["description"] = json!(description);
    }
    if let Some(files) = files {
        for edit in files.values() {
            if let Some(FileEdit {
                content: None,
                filename: None,
            }) = edit
            {
                return Err(
                    "a file in files has neither content nor filename: give one, or null to delete it"
                        .to_string(),
                );
            }
            // What GitHub does with empty content is undocumented: it may
            // delete the file. Deleting is null's job.
            if let Some(FileEdit {
                content: Some(content),
                ..
            }) = edit
                && content.is_empty()
            {
                return Err(
                    "a file in files has empty content; give null to delete the file".to_string(),
                );
            }
            // Nor with an empty name: GitHub deletes a file whose entry has
            // neither content nor filename, and may read "" as none.
            if let Some(FileEdit {
                filename: Some(filename),
                ..
            }) = edit
                && filename.is_empty()
            {
                return Err(
                    "a file in files has an empty filename: give the new name, or leave filename out to keep the current one"
                        .to_string(),
                );
            }
        }
        body["files"] = serde_json::to_value(files).map_err(|e| e.to_string())?;
    }
    Ok(body)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteRequest {
    /// Gist id (hex).
    pub id: GistId,
}

pub fn delete_args(r: &DeleteRequest) -> Vec<String> {
    argv(["api", "-X", "DELETE", &gist_path(&r.id)])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RevisionsRequest {
    /// Gist id (hex).
    pub id: GistId,
    /// Maximum number of revisions, 1 to 1000 (default 30). All pages share one
    /// timeout (default_timeout_ms) and one max_output_bytes.
    #[serde(default, deserialize_with = "limit")]
    #[schemars(range(min = 1, max = 1000), default = "default_limit")]
    pub limit: Option<u32>,
}

pub fn revisions_args(r: &RevisionsRequest, page: u32) -> Vec<String> {
    let path = format!("{}/commits", gist_path(&r.id));
    let mut a = page_args(&path, None, limit_of(r.limit), page);
    a.extend(["--jq".to_string(), REVISIONS_JQ.to_string()]);
    a
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentsRequest {
    /// Gist id (hex).
    pub id: GistId,
    /// Maximum number of comments, 1 to 1000 (default 30). All pages share one
    /// timeout (default_timeout_ms) and one max_output_bytes.
    #[serde(default, deserialize_with = "limit")]
    #[schemars(range(min = 1, max = 1000), default = "default_limit")]
    pub limit: Option<u32>,
}

pub fn comments_args(r: &CommentsRequest, page: u32) -> Vec<String> {
    let path = format!("{}/comments", gist_path(&r.id));
    let mut a = page_args(&path, None, limit_of(r.limit), page);
    a.extend(["--jq".to_string(), COMMENTS_JQ.to_string()]);
    a
}

/// A comment's text. As with a file's content, a refusal does not repeat it.
fn comment_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    String::deserialize(d).map_err(|_| serde::de::Error::custom("body must be a string"))
}

/// A comment's id. As with a gist's, a refusal does not repeat it.
fn comment_number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    u64::deserialize(d).map_err(|_| serde::de::Error::custom("comment_id must be a whole number"))
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentRequest {
    /// Gist id (hex).
    pub id: GistId,
    /// Comment body (markdown).
    #[serde(deserialize_with = "comment_text")]
    pub body: String,
}

pub fn comment_args(r: &CommentRequest) -> Vec<String> {
    let path = format!("{}/comments", gist_path(&r.id));
    argv(["api", "-X", "POST", &path, "--input", "-"])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentEditRequest {
    /// Gist id (hex).
    pub id: GistId,
    /// Comment id.
    #[serde(deserialize_with = "comment_number")]
    pub comment_id: u64,
    /// New comment body (markdown).
    #[serde(deserialize_with = "comment_text")]
    pub body: String,
}

pub fn comment_edit_args(r: &CommentEditRequest) -> Vec<String> {
    let path = format!("{}/comments/{}", gist_path(&r.id), r.comment_id);
    argv(["api", "-X", "PATCH", &path, "--input", "-"])
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct CommentDeleteRequest {
    /// Gist id (hex).
    pub id: GistId,
    /// Comment id.
    #[serde(deserialize_with = "comment_number")]
    pub comment_id: u64,
}

pub fn comment_delete_args(r: &CommentDeleteRequest) -> Vec<String> {
    let path = format!("{}/comments/{}", gist_path(&r.id), r.comment_id);
    argv(["api", "-X", "DELETE", &path])
}

fn gist_path(id: &GistId) -> String {
    format!("gists/{}", id.as_str())
}

/// Rows a page of a read of `limit` rows asks for.
fn per_page(limit: u32) -> u32 {
    limit.min(PAGE_MAX)
}

/// The `limit` a list's schema shows as its default.
fn default_limit() -> Option<u32> {
    Some(DEFAULT_LIMIT)
}

/// A list's `limit`, or the default.
fn limit_of(limit: Option<u32>) -> u32 {
    limit.unwrap_or(DEFAULT_LIMIT)
}

/// A request's `limit`: 1 to [`MAX_LIMIT`], refused otherwise rather than
/// read as something else.
fn limit<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    match Option::<u32>::deserialize(d) {
        Ok(n) if n.is_none_or(|n| (1..=MAX_LIMIT).contains(&n)) => Ok(n),
        _ => Err(serde::de::Error::custom(format!(
            "limit must be 1 to {MAX_LIMIT}"
        ))),
    }
}

/// `gh api` argv for one page of `path`, sized to `limit` (GitHub serves at
/// most 100 rows a page). `filter` is an extra `key=value` query parameter.
fn page_args(path: &str, filter: Option<String>, limit: u32, page: u32) -> Vec<String> {
    let mut endpoint = format!("{path}?per_page={}&page={page}", per_page(limit));
    if let Some(filter) = filter {
        endpoint.push('&');
        endpoint.push_str(&filter);
    }
    argv(["api", "-X", "GET", &endpoint])
}

// ---- responses ----

/// A gist's file, without its content.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GistFile {
    /// Filename.
    pub name: String,
    /// Size in bytes.
    pub size: u64,
    /// Language GitHub detected; null when it detected none, and for the
    /// files past about the first 900 KB of a gist, in lists too.
    pub language: Option<String>,
    /// URL of the file's whole raw content.
    pub raw_url: String,
}

/// A gist's metadata, in GitHub's field names.
#[derive(Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct GistMeta {
    /// Gist id.
    pub id: String,
    /// Description; null when the gist has none (GitHub sends null or "").
    #[serde(deserialize_with = "non_empty")]
    pub description: Option<String>,
    /// True for a public gist, false for a secret one.
    pub public: bool,
    /// The gist's page.
    pub html_url: String,
    /// When the gist was created (ISO 8601).
    pub created_at: String,
    /// When the gist last changed (ISO 8601).
    pub updated_at: String,
    /// Number of comments.
    pub comments: u64,
}

/// A gist's metadata and its files, without their contents.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Gist {
    #[serde(flatten)]
    pub meta: GistMeta,
    /// The gist's files, by name.
    pub files: Vec<GistFile>,
}

/// A gist's file with its content.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GistFileContent {
    #[serde(flatten)]
    pub file: GistFile,
    /// True when GitHub cut `content` or sent none: it returns about 900 KB of
    /// content per response, so this file and every file after it come back
    /// truncated, the later ones empty whatever their size. raw_url serves
    /// the whole file up to 10 MB; clone git_pull_url for a larger one.
    pub truncated: bool,
    /// How `content` is encoded: "utf-8" for text, "base64" for a binary
    /// file (in 60-column lines, as GitHub sends it). Means nothing when
    /// `content` is empty and `truncated`.
    pub encoding: Option<String>,
    /// The file's content, as `encoding` says; null when GitHub sent none
    /// or the view omitted contents.
    pub content: Option<String>,
}

/// A gist with its files' contents.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GistDetail {
    #[serde(flatten)]
    pub meta: GistMeta,
    /// The owner's login; null for an anonymous gist.
    pub owner: Option<String>,
    /// True when the gist has more than 300 files and only the first 300 are
    /// listed; clone git_pull_url for all of them.
    pub truncated: bool,
    /// The gist's git URL, to clone it whole.
    pub git_pull_url: Option<String>,
    /// The gist's files, by name.
    pub files: Vec<GistFileContent>,
    /// Why the files carry no content, when they carry none.
    pub content_omitted: Option<ContentOmitted>,
}

/// Why a view returned no file contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContentOmitted {
    /// The request said include_content: false.
    NotRequested,
    /// The contents exceeded the worker's max_output_bytes.
    TooLarge,
}

/// GitHub's `null` or `""` description, as none.
fn non_empty<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|s| !s.is_empty()))
}

/// A created gist.
#[derive(Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct GistCreated {
    /// Gist id.
    pub id: String,
    /// The gist's page.
    pub html_url: String,
}

/// Lines a revision changed.
#[derive(Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct ChangeStatus {
    /// Lines changed in all.
    #[serde(default)]
    pub total: u64,
    /// Lines added.
    #[serde(default)]
    pub additions: u64,
    /// Lines deleted.
    #[serde(default)]
    pub deletions: u64,
}

/// One revision of a gist.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GistRevision {
    /// The revision's commit SHA.
    pub version: String,
    /// When it was committed (ISO 8601).
    pub committed_at: String,
    /// Lines it changed.
    pub change_status: ChangeStatus,
    /// The author's login; null when GitHub reports none.
    pub user: Option<String>,
}

/// One comment on a gist.
#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct GistComment {
    /// Comment id: the `comment_id` of github::gist::comment::edit and ::delete.
    pub id: u64,
    /// Comment body (markdown).
    pub body: String,
    /// The author's login; null for a deleted account.
    pub user: Option<String>,
    /// The author's avatar.
    pub avatar_url: Option<String>,
    /// When the comment was written (ISO 8601).
    pub created_at: String,
    /// When the comment last changed (ISO 8601).
    pub updated_at: String,
    /// The author's relation to the gist (OWNER, NONE, …).
    pub author_association: Option<String>,
}

/// `github::gist::list` response.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResponse {
    /// The gists, at most `limit`.
    pub value: Vec<Gist>,
}

/// `github::gist::view` response.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ViewResponse {
    /// The gist.
    pub value: GistDetail,
}

/// `github::gist::create` response.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CreateResponse {
    /// The new gist.
    pub value: GistCreated,
}

/// `github::gist::edit` response.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EditResponse {
    /// The gist after the change.
    pub value: Gist,
}

/// `github::gist::revisions` response.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RevisionsResponse {
    /// The revisions, at most `limit`.
    pub value: Vec<GistRevision>,
}

/// `github::gist::comments` response.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CommentsResponse {
    /// The comments, at most `limit`.
    pub value: Vec<GistComment>,
}

/// `github::gist::comment` and `github::gist::comment::edit` response.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CommentResponse {
    /// The comment.
    pub value: GistComment,
}

// ---- GitHub's shapes ----

#[derive(Debug, Deserialize)]
struct WireUser {
    login: String,
    avatar_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireFile {
    #[serde(default)]
    size: u64,
    language: Option<String>,
    #[serde(default)]
    raw_url: String,
    #[serde(default)]
    truncated: bool,
    encoding: Option<String>,
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireGist {
    #[serde(flatten)]
    meta: GistMeta,
    #[serde(default)]
    files: BTreeMap<String, WireFile>,
    owner: Option<WireUser>,
    #[serde(default)]
    truncated: bool,
    git_pull_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireRevision {
    version: String,
    committed_at: String,
    #[serde(default)]
    change_status: ChangeStatus,
    user: Option<WireUser>,
}

#[derive(Debug, Deserialize)]
struct WireComment {
    id: u64,
    #[serde(default)]
    body: String,
    user: Option<WireUser>,
    created_at: String,
    updated_at: String,
    author_association: Option<String>,
}

impl WireFile {
    /// The file's metadata, leaving its content fields.
    fn take_file(&mut self, name: String) -> GistFile {
        GistFile {
            name,
            size: self.size,
            language: self.language.take(),
            raw_url: std::mem::take(&mut self.raw_url),
        }
    }
}

impl From<WireGist> for Gist {
    fn from(g: WireGist) -> Self {
        Gist {
            meta: g.meta,
            files: g
                .files
                .into_iter()
                .map(|(name, mut f)| f.take_file(name))
                .collect(),
        }
    }
}

impl From<WireGist> for GistDetail {
    fn from(g: WireGist) -> Self {
        GistDetail {
            meta: g.meta,
            owner: g.owner.map(|o| o.login),
            truncated: g.truncated,
            git_pull_url: g.git_pull_url,
            content_omitted: None,
            files: g
                .files
                .into_iter()
                .map(|(name, mut f)| GistFileContent {
                    file: f.take_file(name),
                    truncated: f.truncated,
                    encoding: f.encoding,
                    content: f.content,
                })
                .collect(),
        }
    }
}

impl From<WireRevision> for GistRevision {
    fn from(r: WireRevision) -> Self {
        GistRevision {
            version: r.version,
            committed_at: r.committed_at,
            change_status: r.change_status,
            user: r.user.map(|u| u.login),
        }
    }
}

impl From<WireComment> for GistComment {
    fn from(c: WireComment) -> Self {
        let (user, avatar_url) = match c.user {
            Some(u) => (Some(u.login), u.avatar_url),
            None => (None, None),
        };
        GistComment {
            id: c.id,
            body: c.body,
            user,
            avatar_url,
            created_at: c.created_at,
            updated_at: c.updated_at,
            author_association: c.author_association,
        }
    }
}

// ---- running ----

fn invalid(id: &str, message: String) -> Error {
    Error::Handler(format!("{id}: {message}"))
}

/// Run one `gh api` call, piping `body` as JSON when given, and read its
/// answer as `T`.
async fn call<T: DeserializeOwned>(
    cfg: &Config,
    id: &str,
    args: &[String],
    body: Option<&Value>,
) -> Result<T, Error> {
    let out = gh::run(cfg, args, body.map(Value::to_string), None)
        .await
        .map_err(Error::from)?;
    let out = expect_ok(id, out, OK)?;
    if out.stdout_truncated {
        return Err(Error::Handler(too_large(cfg, id)));
    }
    answer(id, &out)
}

/// A completed call's answer as `T`.
fn answer<T: DeserializeOwned>(id: &str, out: &GhOutcome) -> Result<T, Error> {
    let value = parse_stdout(id, out)?;
    serde_json::from_value(value)
        .map_err(|e| Error::Handler(format!("{id}: unexpected GitHub response: {e}")))
}

fn too_large(cfg: &Config, id: &str) -> String {
    format!(
        "{id}: GitHub's answer is larger than max_output_bytes ({} bytes); \
         raise max_output_bytes in the github configuration",
        cfg.max_output_bytes
    )
}

/// Run a `gh api` call whose answer is empty (a 204).
async fn call_text(cfg: &Config, id: &str, args: &[String]) -> Result<TextResponse, Error> {
    let out = gh::run(cfg, args, None, None).await.map_err(Error::from)?;
    let out = expect_ok(id, out, OK)?;
    Ok(TextResponse::printed(out.stdout.trim().to_string()))
}

/// Read pages 1, 2, … until `limit` rows are in or a page comes back short.
/// The pages share one call's bounds: together they get default_timeout_ms,
/// and the rows kept get max_output_bytes, as one gh call would. A page is
/// one gh call, so each has to fit in max_output_bytes by itself too.
async fn read_pages<W: DeserializeOwned>(
    cfg: &Config,
    id: &str,
    limit: Option<u32>,
    page_args: impl Fn(u32) -> Vec<String>,
) -> Result<Vec<W>, Error> {
    let limit = limit_of(limit);
    let size = per_page(limit) as usize;
    let limit = limit as usize;
    let budget = cfg.resolve_timeout(None);
    let started = std::time::Instant::now();
    let mut bytes = 0;
    let mut rows = Vec::new();
    let mut page = 1;
    loop {
        let left = budget.saturating_sub(started.elapsed().as_millis() as u64);
        if left == 0 {
            return Err(GhError::timeout(budget).into());
        }
        let out = gh::run(cfg, &page_args(page), None, Some(left))
            .await
            .map_err(Error::from)?;
        if out.timed_out {
            // The read ran out of the budget its pages share, not this page.
            return Err(GhError::timeout(budget).into());
        }
        let out = expect_ok(id, out, OK)?;
        if out.stdout_truncated {
            let message = too_large(cfg, id);
            return Err(Error::Handler(format!("{message}, or lower limit")));
        }
        let batch: Vec<Value> = answer(id, &out)?;
        let short = batch.len() < size;
        // Across the pages only the rows kept count: a last page fetched
        // whole may hold rows past `limit`.
        for row in batch.into_iter().take(limit - rows.len()) {
            bytes += row.to_string().len();
            if bytes > cfg.max_output_bytes {
                let message = too_large(cfg, id);
                return Err(Error::Handler(format!("{message}, or lower limit")));
            }
            rows.push(
                serde_json::from_value(row).map_err(|e| {
                    Error::Handler(format!("{id}: unexpected GitHub response: {e}"))
                })?,
            );
        }
        if short || rows.len() >= limit {
            break;
        }
        page += 1;
    }
    Ok(rows)
}

pub async fn list(cfg: &Config, r: &ListRequest) -> Result<ListResponse, Error> {
    let rows: Vec<WireGist> = read_pages(cfg, LIST_ID, r.limit, |p| list_args(r, p)).await?;
    Ok(ListResponse {
        value: rows.into_iter().map(Gist::from).collect(),
    })
}

pub async fn view(cfg: &Config, r: &ViewRequest) -> Result<ViewResponse, Error> {
    // The view and its fallback without contents share one call's timeout.
    let budget = cfg.resolve_timeout(None);
    let started = std::time::Instant::now();
    let omitted = if r.include_content == Some(false) {
        Some(ContentOmitted::NotRequested)
    } else {
        let out = gh::run(cfg, &view_args(r), None, Some(budget))
            .await
            .map_err(Error::from)?;
        if out.timed_out {
            return Err(GhError::timeout(budget).into());
        }
        let out = expect_ok(VIEW_ID, out, OK)?;
        if !out.stdout_truncated {
            let gist: WireGist = answer(VIEW_ID, &out)?;
            return Ok(ViewResponse { value: gist.into() });
        }
        Some(ContentOmitted::TooLarge)
    };
    // Without contents: the metadata, links and per-file flags.
    let left = budget.saturating_sub(started.elapsed().as_millis() as u64);
    if left == 0 {
        return Err(GhError::timeout(budget).into());
    }
    let out = gh::run(cfg, &view_meta_args(r), None, Some(left))
        .await
        .map_err(Error::from)?;
    if out.timed_out {
        return Err(GhError::timeout(budget).into());
    }
    let out = expect_ok(VIEW_ID, out, OK)?;
    if out.stdout_truncated {
        return Err(Error::Handler(too_large(cfg, VIEW_ID)));
    }
    let gist: WireGist = answer(VIEW_ID, &out)?;
    let mut value = GistDetail::from(gist);
    value.content_omitted = omitted;
    Ok(ViewResponse { value })
}

pub async fn create(cfg: &Config, r: &CreateRequest) -> Result<CreateResponse, Error> {
    let body = create_body(r).map_err(|e| invalid(CREATE_ID, e))?;
    let value = call(cfg, CREATE_ID, &create_args(r), Some(&body)).await?;
    Ok(CreateResponse { value })
}

pub async fn edit(cfg: &Config, r: &EditRequest) -> Result<EditResponse, Error> {
    let body = edit_body(r).map_err(|e| invalid(EDIT_ID, e))?;
    let gist: WireGist = call(cfg, EDIT_ID, &edit_args(r), Some(&body)).await?;
    Ok(EditResponse { value: gist.into() })
}

pub async fn delete(cfg: &Config, r: &DeleteRequest) -> Result<TextResponse, Error> {
    call_text(cfg, DELETE_ID, &delete_args(r)).await
}

pub async fn revisions(cfg: &Config, r: &RevisionsRequest) -> Result<RevisionsResponse, Error> {
    let rows: Vec<WireRevision> =
        read_pages(cfg, REVISIONS_ID, r.limit, |p| revisions_args(r, p)).await?;
    Ok(RevisionsResponse {
        value: rows.into_iter().map(GistRevision::from).collect(),
    })
}

pub async fn comments(cfg: &Config, r: &CommentsRequest) -> Result<CommentsResponse, Error> {
    let rows: Vec<WireComment> =
        read_pages(cfg, COMMENTS_ID, r.limit, |p| comments_args(r, p)).await?;
    Ok(CommentsResponse {
        value: rows.into_iter().map(GistComment::from).collect(),
    })
}

pub async fn comment(cfg: &Config, r: &CommentRequest) -> Result<CommentResponse, Error> {
    let body = json!({ "body": r.body });
    let c: WireComment = call(cfg, COMMENT_ID, &comment_args(r), Some(&body)).await?;
    Ok(CommentResponse { value: c.into() })
}

pub async fn comment_edit(cfg: &Config, r: &CommentEditRequest) -> Result<CommentResponse, Error> {
    let body = json!({ "body": r.body });
    let c: WireComment = call(cfg, COMMENT_EDIT_ID, &comment_edit_args(r), Some(&body)).await?;
    Ok(CommentResponse { value: c.into() })
}

pub async fn comment_delete(cfg: &Config, r: &CommentDeleteRequest) -> Result<TextResponse, Error> {
    call_text(cfg, COMMENT_DELETE_ID, &comment_delete_args(r)).await
}

// ---- registration ----

/// The `github::on-called` echo of a gist call's argv, without the `--jq`
/// program (plumbing, like `--json` for the other typed functions) and the
/// gist's id: a secret gist opens without a login for whoever has it.
fn summarize_args(argv: &[String]) -> String {
    let mut kept = Vec::with_capacity(argv.len());
    let mut words = argv.iter();
    while let Some(word) = words.next() {
        if word == "--jq" {
            words.next();
        } else if let Some(path) = word.strip_prefix("gists/") {
            let rest = path.find(['/', '?']).map_or("", |at| &path[at..]);
            kept.push(format!("gists/…{rest}"));
        } else {
            kept.push(word.clone());
        }
    }
    events::summarize_args(&kept)
}

/// Register one gist function: `args` is the first gh call's argv, echoed in
/// the `github::on-called` event; `wrote` says whether the call changes a
/// gist; `op` does the work inside one `run_and_emit`, however many pages it
/// reads.
#[allow(clippy::too_many_arguments)]
fn register_op<Req, Resp, F, Fut>(
    iii: &IIIClient,
    cell: &ConfigCell,
    emitter: &CalledEmitter,
    id: &'static str,
    desc: &'static str,
    wrote: bool,
    args: fn(&Req) -> Vec<String>,
    op: F,
) where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Config>, Req) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = Result<Resp, Error>> + Send + 'static,
{
    let cell = cell.clone();
    let emitter = emitter.clone();
    iii.register_function(
        id,
        RegisterFunction::new_async(move |req: Req| {
            let cell = cell.clone();
            let emitter = emitter.clone();
            let op = op.clone();
            async move {
                let args_summary = summarize_args(&args(&req));
                // A gist belongs to no repository.
                events::run_and_emit(&emitter, id, args_summary, None, wrote, async move {
                    let cfg = cell.read().await.clone();
                    op(cfg, req).await
                })
                .await
            }
        })
        .description(desc)
        .metadata(titles::metadata(id)),
    );
}

/// Register every `github::gist::*` function, in catalog order.
pub(crate) fn register(iii: &IIIClient, cell: &ConfigCell, emitter: &CalledEmitter) {
    register_op(
        iii,
        cell,
        emitter,
        LIST_ID,
        LIST_DESC,
        false,
        |r| list_args(r, 1),
        |cfg, r: ListRequest| async move { list(&cfg, &r).await },
    );
    register_op(
        iii,
        cell,
        emitter,
        VIEW_ID,
        VIEW_DESC,
        false,
        view_args,
        |cfg, r: ViewRequest| async move { view(&cfg, &r).await },
    );
    register_op(
        iii,
        cell,
        emitter,
        CREATE_ID,
        CREATE_DESC,
        true,
        create_args,
        |cfg, r: CreateRequest| async move { create(&cfg, &r).await },
    );
    register_op(
        iii,
        cell,
        emitter,
        EDIT_ID,
        EDIT_DESC,
        true,
        edit_args,
        |cfg, r: EditRequest| async move { edit(&cfg, &r).await },
    );
    register_op(
        iii,
        cell,
        emitter,
        DELETE_ID,
        DELETE_DESC,
        true,
        delete_args,
        |cfg, r: DeleteRequest| async move { delete(&cfg, &r).await },
    );
    register_op(
        iii,
        cell,
        emitter,
        REVISIONS_ID,
        REVISIONS_DESC,
        false,
        |r| revisions_args(r, 1),
        |cfg, r: RevisionsRequest| async move { revisions(&cfg, &r).await },
    );
    register_op(
        iii,
        cell,
        emitter,
        COMMENTS_ID,
        COMMENTS_DESC,
        false,
        |r| comments_args(r, 1),
        |cfg, r: CommentsRequest| async move { comments(&cfg, &r).await },
    );
    register_op(
        iii,
        cell,
        emitter,
        COMMENT_ID,
        COMMENT_DESC,
        true,
        comment_args,
        |cfg, r: CommentRequest| async move { comment(&cfg, &r).await },
    );
    register_op(
        iii,
        cell,
        emitter,
        COMMENT_EDIT_ID,
        COMMENT_EDIT_DESC,
        true,
        comment_edit_args,
        |cfg, r: CommentEditRequest| async move { comment_edit(&cfg, &r).await },
    );
    register_op(
        iii,
        cell,
        emitter,
        COMMENT_DELETE_ID,
        COMMENT_DELETE_DESC,
        true,
        comment_delete_args,
        |cfg, r: CommentDeleteRequest| async move { comment_delete(&cfg, &r).await },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> GistId {
        GistId::parse(s).unwrap()
    }

    #[test]
    fn a_gist_id_is_hex_digits_only() {
        for ok in [
            "aa5a315d61ae9438b18d",
            "0123456789abcdefABCDEF0123456789",
            "1234567",
        ] {
            let r: ViewRequest = serde_json::from_value(json!({ "id": ok })).unwrap();
            assert_eq!(r.id.as_str(), ok);
        }
        let long = "a".repeat(65);
        for bad in [
            "",
            "../user",
            "abc/comments",
            "abc?per_page=1",
            "abc#x",
            " abc",
            "abcg",
            "ab%2F",
            long.as_str(),
        ] {
            let err = serde_json::from_value::<ViewRequest>(json!({ "id": bad })).unwrap_err();
            assert!(err.to_string().contains("1 to 64 hex digits"), "{err}");
            assert!(
                bad.is_empty() || !err.to_string().contains(bad),
                "the refused id is echoed: {err}"
            );
        }
        // An old all-digit id sent as a number is refused without repeating it.
        let refused = serde_json::from_value::<ViewRequest>(json!({ "id": 1595572 }))
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("hex digits") && !refused.contains("1595572"),
            "{refused}"
        );
    }

    #[test]
    fn list_reads_one_page_sized_to_the_limit() {
        let r: ListRequest = serde_json::from_value(json!({})).unwrap();
        assert_eq!(
            list_args(&r, 1),
            vec![
                "api",
                "-X",
                "GET",
                "gists?per_page=30&page=1",
                "--jq",
                LIST_JQ
            ]
        );
        let r: ListRequest = serde_json::from_value(json!({ "limit": 1 })).unwrap();
        assert_eq!(list_args(&r, 1)[3], "gists?per_page=1&page=1");
        for bad in [json!(0), json!(1001), json!(-1), json!("hunter2")] {
            let err = serde_json::from_value::<ListRequest>(json!({ "limit": bad })).unwrap_err();
            assert_eq!(err.to_string(), "limit must be 1 to 1000");
        }
        let r: CommentsRequest =
            serde_json::from_value(json!({ "id": "abc", "limit": null })).unwrap();
        assert_eq!(r.limit, None);
    }

    #[test]
    fn list_caps_the_page_at_100_and_passes_since_in_utc() {
        let r: ListRequest = serde_json::from_value(json!({
            "limit": 250, "since": "2026-01-31T10:00:00+02:00"
        }))
        .unwrap();
        assert_eq!(
            list_args(&r, 3)[3],
            "gists?per_page=100&page=3&since=2026-01-31T08:00:00Z"
        );
        assert!(serde_json::from_value::<ListRequest>(json!({ "since": "yesterday" })).is_err());
    }

    #[test]
    fn view_drops_history_and_forks() {
        let r = ViewRequest {
            id: id("abc123"),
            include_content: None,
        };
        assert_eq!(
            view_args(&r),
            vec!["api", "-X", "GET", "gists/abc123", "--jq", VIEW_JQ]
        );
        let r = ViewRequest {
            id: id("abc123"),
            include_content: Some(false),
        };
        assert_eq!(view_args(&r)[5], VIEW_META_JQ);
        assert_eq!(view_meta_args(&r)[5], VIEW_META_JQ);
    }

    #[test]
    fn create_pipes_the_files_and_is_secret_by_default() {
        let r: CreateRequest = serde_json::from_value(json!({
            "files": { "a.md": "# hi", "b.rs": "fn main() {}" }
        }))
        .unwrap();
        let args = create_args(&r);
        assert_eq!(
            args,
            vec![
                "api", "-X", "POST", "gists", "--input", "-", "--jq", CREATE_JQ
            ]
        );
        assert!(!args.iter().any(|a| a.contains("# hi")));
        assert_eq!(
            create_body(&r).unwrap(),
            json!({
                "public": false,
                "files": { "a.md": { "content": "# hi" }, "b.rs": { "content": "fn main() {}" } }
            })
        );
        let r: CreateRequest = serde_json::from_value(json!({
            "files": { "a": "x" }, "description": "d", "public": true
        }))
        .unwrap();
        assert_eq!(
            create_body(&r).unwrap(),
            json!({ "public": true, "description": "d", "files": { "a": { "content": "x" } } })
        );
    }

    #[test]
    fn create_refuses_files_of_another_shape_without_repeating_them() {
        for files in [
            json!("TOKEN=hunter2"),
            json!({ "pin.txt": 123456 }),
            json!({ ".env": { "content": "TOKEN=hunter2" } }),
        ] {
            let refused = serde_json::from_value::<CreateRequest>(json!({ "files": files }))
                .unwrap_err()
                .to_string();
            assert_eq!(
                refused,
                "files: each filename maps to its text content, a string"
            );
        }
    }

    #[test]
    fn a_comment_of_another_shape_is_refused_without_repeating_it() {
        let refused = |comment_id: Value, body: Value| {
            let given = json!({ "id": "abc", "comment_id": comment_id, "body": body });
            serde_json::from_value::<CommentEditRequest>(given)
                .unwrap_err()
                .to_string()
        };
        assert_eq!(
            refused(json!("hunter2"), json!("hi")),
            "comment_id must be a whole number"
        );
        assert_eq!(refused(json!(7), json!(123456)), "body must be a string");
    }

    #[test]
    fn create_without_files_is_refused() {
        let r: CreateRequest = serde_json::from_value(json!({ "files": {} })).unwrap();
        assert!(create_body(&r).unwrap_err().contains("at least one file"));
    }

    #[test]
    fn edit_maps_replace_rename_and_delete() {
        let r: EditRequest = serde_json::from_value(json!({
            "id": "abc",
            "description": "new",
            "files": {
                "keep.md": { "content": "v2" },
                "old.txt": { "filename": "new.txt" },
                "both.rs": { "filename": "lib.rs", "content": "x" },
                "gone.txt": null
            }
        }))
        .unwrap();
        assert_eq!(
            edit_args(&r),
            vec![
                "api",
                "-X",
                "PATCH",
                "gists/abc",
                "--input",
                "-",
                "--jq",
                EDIT_JQ
            ]
        );
        assert_eq!(
            edit_body(&r).unwrap(),
            json!({
                "description": "new",
                "files": {
                    "both.rs": { "content": "x", "filename": "lib.rs" },
                    "gone.txt": null,
                    "keep.md": { "content": "v2" },
                    "old.txt": { "filename": "new.txt" }
                }
            })
        );
    }

    #[test]
    fn edit_refuses_public_with_the_reason() {
        let r: EditRequest =
            serde_json::from_value(json!({ "id": "abc", "description": "d", "public": true }))
                .unwrap();
        assert!(
            edit_body(&r)
                .unwrap_err()
                .contains("cannot change a gist's visibility")
        );
        // The engine's metadata, like any other field, is ignored.
        let r: EditRequest = serde_json::from_value(
            json!({ "id": "abc", "description": "d", "_caller_worker_id": "harness" }),
        )
        .unwrap();
        assert_eq!(edit_body(&r).unwrap(), json!({ "description": "d" }));
    }

    #[test]
    fn edit_refuses_nothing_to_change_and_an_empty_file_entry() {
        for nothing in [json!({ "id": "abc" }), json!({ "id": "abc", "files": {} })] {
            let r: EditRequest = serde_json::from_value(nothing).unwrap();
            assert!(edit_body(&r).unwrap_err().contains("nothing to change"));
        }
        let r: EditRequest =
            serde_json::from_value(json!({ "id": "abc", "files": { "a.txt": {} } })).unwrap();
        let refused = edit_body(&r).unwrap_err();
        assert!(
            refused.contains("neither content nor filename"),
            "{refused}"
        );
        assert!(!refused.contains("a.txt"), "{refused}");
        let r: EditRequest = serde_json::from_value(
            json!({ "id": "abc", "files": { "a.txt": { "content": "", "filename": "b.txt" } } }),
        )
        .unwrap();
        assert!(
            edit_body(&r)
                .unwrap_err()
                .contains("empty content; give null")
        );
        for unnamed in [
            json!({ "filename": "" }),
            json!({ "content": "x", "filename": "" }),
        ] {
            let r: EditRequest =
                serde_json::from_value(json!({ "id": "abc", "files": { "a.txt": unnamed } }))
                    .unwrap();
            let refused = edit_body(&r).unwrap_err();
            assert!(
                refused.contains("empty filename: give the new name"),
                "{refused}"
            );
            assert!(!refused.contains("a.txt"), "{refused}");
        }
        // A misspelled key would otherwise drop the rename silently.
        let typo = json!({ "id": "abc", "files": { "a.txt": { "file_name": "b.txt" } } });
        assert!(serde_json::from_value::<EditRequest>(typo).is_err());
        // create's shape on edit: the content is not repeated in the refusal.
        let shape = json!({ "id": "abc", "files": { ".env": "TOKEN=hunter2" } });
        let refused = serde_json::from_value::<EditRequest>(shape)
            .unwrap_err()
            .to_string();
        assert!(
            !refused.contains("hunter2") && !refused.contains(".env"),
            "{refused}"
        );
        let r: EditRequest =
            serde_json::from_value(json!({ "id": "abc", "description": "" })).unwrap();
        assert_eq!(edit_body(&r).unwrap(), json!({ "description": "" }));
    }

    #[test]
    fn delete_revisions_and_comment_paths() {
        assert_eq!(
            delete_args(&DeleteRequest { id: id("abc") }),
            vec!["api", "-X", "DELETE", "gists/abc"]
        );
        let r = RevisionsRequest {
            id: id("abc"),
            limit: Some(5),
        };
        assert_eq!(
            revisions_args(&r, 2),
            vec![
                "api",
                "-X",
                "GET",
                "gists/abc/commits?per_page=5&page=2",
                "--jq",
                REVISIONS_JQ
            ]
        );
        let r = CommentsRequest {
            id: id("abc"),
            limit: None,
        };
        assert_eq!(
            comments_args(&r, 1),
            vec![
                "api",
                "-X",
                "GET",
                "gists/abc/comments?per_page=30&page=1",
                "--jq",
                COMMENTS_JQ
            ]
        );
        let r = CommentRequest {
            id: id("abc"),
            body: "looks good".into(),
        };
        let args = comment_args(&r);
        assert_eq!(
            args,
            vec!["api", "-X", "POST", "gists/abc/comments", "--input", "-"]
        );
        assert!(!args.iter().any(|a| a.contains("looks good")));
        let r = CommentEditRequest {
            id: id("abc"),
            comment_id: 9,
            body: "x".into(),
        };
        assert_eq!(
            comment_edit_args(&r),
            vec!["api", "-X", "PATCH", "gists/abc/comments/9", "--input", "-"]
        );
        let r = CommentDeleteRequest {
            id: id("abc"),
            comment_id: 9,
        };
        assert_eq!(
            comment_delete_args(&r),
            vec!["api", "-X", "DELETE", "gists/abc/comments/9"]
        );
    }

    fn wire_gist() -> WireGist {
        serde_json::from_value(json!({
            "id": "abc",
            "description": null,
            "public": false,
            "html_url": "https://gist.github.com/abc",
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-02T00:00:00Z",
            "comments": 2,
            "owner": { "login": "octocat", "avatar_url": "https://example.com/a.png" },
            "truncated": false,
            "git_pull_url": "https://gist.github.com/abc.git",
            "history": [{ "version": "ignored" }],
            "files": {
                "z.png": { "filename": "z.png", "size": 3, "language": null,
                           "raw_url": "https://example.com/z", "truncated": false,
                           "encoding": "base64", "content": "enp6\n" },
                "a.rs": { "filename": "a.rs", "size": 1, "language": "Rust",
                          "raw_url": "https://example.com/a", "truncated": false,
                          "encoding": "utf-8", "content": "x" }
            }
        }))
        .unwrap()
    }

    #[test]
    fn a_gist_lists_its_files_by_name_without_content() {
        let g = Gist::from(wire_gist());
        assert_eq!(g.meta.comments, 2);
        assert_eq!(g.meta.description, None);
        let blank: WireGist = serde_json::from_value(json!({
            "id": "abc", "description": "", "public": true, "html_url": "h",
            "created_at": "t0", "updated_at": "t1", "comments": 0
        }))
        .unwrap();
        assert_eq!(Gist::from(blank).meta.description, None);
        assert_eq!(
            g.files,
            vec![
                GistFile {
                    name: "a.rs".into(),
                    size: 1,
                    language: Some("Rust".into()),
                    raw_url: "https://example.com/a".into(),
                },
                GistFile {
                    name: "z.png".into(),
                    size: 3,
                    language: None,
                    raw_url: "https://example.com/z".into(),
                },
            ]
        );
    }

    #[test]
    fn a_detail_keeps_contents_owner_and_truncation() {
        let d = GistDetail::from(wire_gist());
        assert_eq!(d.owner.as_deref(), Some("octocat"));
        assert!(!d.truncated);
        assert_eq!(d.files[0].content.as_deref(), Some("x"));
        assert_eq!(d.files[0].encoding.as_deref(), Some("utf-8"));
        assert!(!d.files[0].truncated);
        // A binary file's content stays base64, as GitHub sent it, labelled.
        assert_eq!(d.files[1].content.as_deref(), Some("enp6\n"));
        assert_eq!(d.files[1].encoding.as_deref(), Some("base64"));
        assert!(!d.files[1].truncated);
        assert_eq!(
            d.git_pull_url.as_deref(),
            Some("https://gist.github.com/abc.git")
        );
    }

    #[test]
    fn the_event_echo_drops_the_jq_program() {
        let r = ListRequest {
            since: None,
            limit: None,
        };
        assert_eq!(
            summarize_args(&list_args(&r, 1)),
            "api -X GET gists?per_page=30&page=1"
        );
        let r = EditRequest {
            id: id("abc"),
            description: Some("d".into()),
            files: None,
            other: BTreeMap::new(),
        };
        assert_eq!(
            summarize_args(&edit_args(&r)),
            "api -X PATCH gists/… --input …"
        );
        let r = CommentsRequest {
            id: id("abc"),
            limit: None,
        };
        assert_eq!(
            summarize_args(&comments_args(&r, 1)),
            "api -X GET gists/…/comments?per_page=30&page=1"
        );
    }

    #[test]
    fn a_comment_of_a_deleted_account_has_no_user() {
        let c: WireComment = serde_json::from_value(json!({
            "id": 7, "body": "hi", "user": null,
            "created_at": "t0", "updated_at": "t1", "author_association": "NONE"
        }))
        .unwrap();
        let c = GistComment::from(c);
        assert_eq!(c.id, 7);
        assert_eq!(c.user, None);
        assert_eq!(c.avatar_url, None);
    }

    #[test]
    fn a_revision_defaults_missing_line_counts_to_zero() {
        let r: WireRevision = serde_json::from_value(json!({
            "version": "57a7f021", "committed_at": "2026-01-01T00:00:00Z",
            "change_status": {}, "user": { "login": "octocat" }
        }))
        .unwrap();
        assert_eq!(
            GistRevision::from(r),
            GistRevision {
                version: "57a7f021".into(),
                committed_at: "2026-01-01T00:00:00Z".into(),
                change_status: ChangeStatus::default(),
                user: Some("octocat".into()),
            }
        );
    }
}
