//! What a palette lists: rows, of a kind each, under the heads of their groups.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where a match is in a text: `[start, end)`, in UTF-16 units, as the apps
/// and `session::search` count.
pub type Range = [usize; 2];

/// What a row is. The order here is the one the groups come in.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A screen of the app.
    Page,
    /// What is open to work in: a workspace, a tmux session, a folder.
    Workspace,
    Chat,
    Worker,
    File,
    /// What the screen on view offers to do.
    Command,
    /// What the app does wherever it is.
    Action,
    /// What a search of a worker found.
    Item,
    Function,
}

impl Kind {
    /// The order the groups come in, whatever matched best.
    pub const ORDER: [Kind; 9] = [
        Kind::Page,
        Kind::Workspace,
        Kind::Chat,
        Kind::Worker,
        Kind::File,
        Kind::Command,
        Kind::Action,
        Kind::Item,
        Kind::Function,
    ];

    /// Its titles are ids or paths, where the letters of a name in order
    /// (`ewl` for `engine::workers::list`) are a habit. A title in prose goes
    /// by its words, so that "ping" never finds "Open settings".
    pub fn by_letters(self) -> bool {
        matches!(self, Kind::Worker | Kind::Function | Kind::File)
    }
}

/// The head a group of rows goes under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum GroupId {
    /// What was picked last, with nothing typed.
    Recent,
    /// The row that matched best, when the order of the groups would put
    /// another first.
    Best,
    Page,
    Workspace,
    Chat,
    Worker,
    File,
    Command,
    Action,
    Item,
    Function,
}

impl GroupId {
    pub fn title(self) -> &'static str {
        match self {
            GroupId::Recent => "Recent",
            GroupId::Best => "Best match",
            GroupId::Page => "Pages",
            GroupId::Workspace => "Workspaces",
            GroupId::Chat => "Chats",
            GroupId::Worker => "Workers",
            GroupId::File => "Files",
            GroupId::Command => "Commands",
            GroupId::Action => "Actions",
            GroupId::Item => "Results",
            GroupId::Function => "Functions",
        }
    }
}

impl From<Kind> for GroupId {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Page => GroupId::Page,
            Kind::Workspace => GroupId::Workspace,
            Kind::Chat => GroupId::Chat,
            Kind::Worker => GroupId::Worker,
            Kind::File => GroupId::File,
            Kind::Command => GroupId::Command,
            Kind::Action => GroupId::Action,
            Kind::Item => GroupId::Item,
            Kind::Function => GroupId::Function,
        }
    }
}

/// A row the caller has: the caller opens or runs it, this worker only says
/// where it goes.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct Offered {
    /// The caller's own, the same each time the row is offered: what was picked
    /// is remembered by it.
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// A second line: where it is, or what it does.
    pub detail: Option<String>,
    /// Words that find it and are not shown.
    #[serde(default)]
    pub keywords: Vec<String>,
}

/// A line of a chat that holds what was typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Snippet {
    pub text: String,
    pub ranges: Vec<Range>,
}

/// A row of the answer.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Row {
    /// The caller's; for a row found here `chat:<session id>`, `worker:<name>`
    /// or `function:<function id>`.
    pub id: String,
    pub kind: Kind,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// What to light in the title.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub title_ranges: Vec<Range>,
    /// The message a chat was found by.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<Snippet>,
    /// When a chat was last used (epoch ms).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
    /// The worker that has a function.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    /// A worker's version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Words that find it and are not shown.
    #[serde(skip)]
    pub keywords: Vec<String>,
}

impl Row {
    pub fn new(id: impl Into<String>, kind: Kind, title: impl Into<String>) -> Self {
        Row {
            id: id.into(),
            kind,
            title: title.into(),
            detail: None,
            title_ranges: Vec::new(),
            snippet: None,
            updated_at: None,
            worker: None,
            version: None,
            keywords: Vec::new(),
        }
    }
}

impl From<Offered> for Row {
    fn from(row: Offered) -> Self {
        Row {
            detail: row.detail.filter(|detail| !detail.is_empty()),
            keywords: row.keywords,
            ..Row::new(row.id, row.kind, row.title)
        }
    }
}
