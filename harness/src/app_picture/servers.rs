//! Whose apps show: `harness::app::servers` and `harness::app::choose`.
//!
//! The person can turn the pictures off, for one server or for all. The
//! choice belongs to the server and not to its name: the harness notes which
//! one stands behind each name (`mcp.identity`, which mcp-client writes on a
//! server's tools), also where nobody ever chose. When another one turns up
//! under a known name, none of its apps shows until the person has answered.
//! At "don't show" nobody asks, and it stays that way.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::deps::Deps;
use crate::error::HarnessError;

pub const SERVERS_ID: &str = "harness::app::servers";
pub const SERVERS_DESC: &str = "Whose MCP Apps show in the chat: the setting for all servers, and \
     each connected server's own choice.";
pub const CHOOSE_ID: &str = "harness::app::choose";
pub const CHOOSE_DESC: &str = "The person's choice whether a server's MCP Apps show in the chat, or \
     those of all servers without a choice of their own.";
/// One row, [`ROW`]: [`Known`].
pub const SCOPE: &str = "harness_app_servers";
const ROW: &str = "all";
const READ_MS: u64 = 20_000;

/// Reads and writes of the row take turns: this harness is its only writer.
static ROW_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    Show,
    DontShow,
}

/// What is noted of the server behind a name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Note {
    /// The one the person knows by this name. Absent while nobody could say
    /// which one it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    choice: Option<Choice>,
}

impl Note {
    fn is_another(&self, now: &str) -> bool {
        self.identity.as_deref().is_some_and(|known| known != now)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Known {
    /// No app of a server without a choice of its own shows.
    #[serde(default)]
    none_shows: bool,
    /// By `<namespace>/<server>`. A removed server's note stays.
    #[serde(default)]
    servers: BTreeMap<String, Note>,
}

/// Where a server stands when one of its apps could show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stand {
    Shows,
    /// The person doesn't want them. Nothing asks.
    Hidden,
    /// Another server behind a known name: the person is asked.
    Changed,
    /// Nobody can say which server this is.
    Unread,
}

fn key(namespace: &str, server: &str) -> String {
    format!("{namespace}/{server}")
}

impl Known {
    pub(super) fn hides(&self, namespace: &str, server: &str) -> bool {
        let own = self
            .servers
            .get(&key(namespace, server))
            .and_then(|note| note.choice);
        match own {
            Some(choice) => choice == Choice::DontShow,
            None => self.none_shows,
        }
    }

    pub(super) fn stand(&self, namespace: &str, server: &str, identity: Option<&str>) -> Stand {
        if self.hides(namespace, server) {
            return Stand::Hidden;
        }
        let Some(identity) = identity else {
            return Stand::Unread;
        };
        match self.servers.get(&key(namespace, server)) {
            Some(note) if note.is_another(identity) => Stand::Changed,
            _ => Stand::Shows,
        }
    }

    /// Notes the servers nobody has seen yet. A known name keeps its note.
    fn note(&mut self, live: &[Live]) -> bool {
        let mut noted = false;
        for server in live.iter().filter(|server| server.identity.is_some()) {
            let at = key(&server.namespace, &server.server);
            let note = self.servers.entry(at).or_default();
            if note.identity.is_none() {
                note.identity.clone_from(&server.identity);
                noted = true;
            }
        }
        noted
    }

    /// The person's choice for one server, or without one for all of them.
    /// `live` is the server that stands behind the name now.
    fn choose(&mut self, request: &ChooseRequest, live: Option<&Live>) -> Result<(), HarnessError> {
        let Some(server) = &request.server else {
            self.none_shows = request.choice == Some(Choice::DontShow);
            return Ok(());
        };
        let refused = |code: &str, why: &str| Err(HarnessError::rejected(code, why, json!({})));
        let now = live.and_then(|live| live.identity.as_deref());
        let at = key(request.namespace.as_deref().unwrap_or("default"), server);
        let note = self.servers.get(&at);
        let known = note.and_then(|note| note.identity.as_deref());
        let identity = match request.choice {
            Some(Choice::Show) => {
                let Some(now) = now else {
                    return refused("unread", "nobody can say which server this is");
                };
                // A yes is for the server the person was asked about. Where it
                // doesn't say which one that is, it's the one they know.
                if request.identity.as_deref().or(known).unwrap_or(now) != now {
                    return refused(
                        "changed_again",
                        "another server stands behind this name now",
                    );
                }
                Some(now.to_string())
            }
            // Without a yes a changed server stays a changed one.
            _ if note.is_none() && live.is_none() => {
                return refused("not_found", "no such server");
            }
            _ => known.or(now).map(str::to_string),
        };
        self.servers.insert(
            at,
            Note {
                identity,
                choice: request.choice,
            },
        );
        Ok(())
    }
}

/// A connected server, by what its tools are registered with.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Live {
    namespace: String,
    server: String,
    identity: Option<String>,
}

/// The servers by what all their tools and the reader of their apps' pages
/// say; the functions for prompts and resources say nothing of it. One whose
/// tools don't say the same has no identity: nobody can say which one it is.
fn live(functions: &Value) -> Vec<Live> {
    let mut found: BTreeMap<String, Live> = BTreeMap::new();
    let rows = functions["functions"].as_array().into_iter().flatten();
    for row in rows {
        let mcp = &row["metadata"]["mcp"];
        let Some(server) = mcp["server"].as_str() else {
            continue;
        };
        if mcp["tool"].is_null() && mcp["views"].is_null() {
            continue;
        }
        let its_own = row["function_id"]
            .as_str()
            .and_then(|id| id.strip_prefix("mcp::"))
            .and_then(|rest| rest.strip_prefix(server))
            .is_some_and(|rest| rest.starts_with("::"));
        if !its_own {
            continue;
        }
        let namespace = row["namespace"].as_str().unwrap_or("default");
        let said = mcp["identity"].as_str().map(str::to_string);
        let one = found.entry(key(namespace, server)).or_insert_with(|| Live {
            namespace: namespace.into(),
            server: server.into(),
            identity: said.clone(),
        });
        if one.identity != said {
            one.identity = None;
        }
    }
    found.into_values().collect()
}

async fn connected(deps: &Deps) -> Result<Vec<Live>, HarnessError> {
    super::draw::call(
        deps,
        "engine::functions::list",
        json!({ "include_internal": true }),
        READ_MS,
    )
    .await
    .map(|functions| live(&functions))
    .map_err(HarnessError::Dependency)
}

/// Which server stands behind a name now. `None` when nobody can say.
pub(super) async fn identity(deps: &Deps, namespace: &str, server: &str) -> Option<String> {
    let live = connected(deps).await.ok()?;
    live.into_iter()
        .find(|one| one.namespace == namespace && one.server == server)?
        .identity
}

pub(super) async fn known(deps: &Deps, ms: u64) -> Result<Known, HarnessError> {
    let value = crate::state::state_get(&deps.iii, SCOPE, ROW, ms).await?;
    if value.is_null() {
        return Ok(Known::default());
    }
    // What the person chose is never read as "nothing chosen".
    serde_json::from_value(value)
        .map_err(|e| HarnessError::State(format!("app servers don't read: {e}")))
}

async fn keep(deps: &Deps, known: &Known, ms: u64) -> Result<(), HarnessError> {
    let value = serde_json::to_value(known)
        .map_err(|e| HarnessError::State(format!("app servers serialize: {e}")))?;
    crate::state::state_set(&deps.iii, SCOPE, ROW, value, ms).await
}

/// Notes who stands behind each name that is new.
async fn note_new(deps: &Deps) -> Result<(), HarnessError> {
    let ms = deps.cfg().await.session_timeout_ms;
    let live = connected(deps).await?;
    let _alone = ROW_GATE.lock().await;
    let mut known = known(deps, ms).await?;
    if known.note(&live) {
        keep(deps, &known, ms).await?;
    }
    Ok(())
}

/// Notes the connected servers now, and again whenever functions change, so
/// that a swapped one is noticed also where none of its apps ever showed.
pub fn watch(deps: std::sync::Arc<Deps>) {
    let mut changes = crate::discovery::subscribe_changes();
    tokio::spawn(async move {
        loop {
            if let Err(error) = note_new(&deps).await {
                tracing::warn!(%error, "the servers behind the MCP names were not noted");
            }
            if changes.changed().await.is_err() {
                return;
            }
            changes.borrow_and_update();
        }
    });
}

/// Where the server of an app stands, noted if it is new.
pub(super) async fn stand(
    deps: &Deps,
    namespace: &str,
    server: &str,
    identity: Option<&str>,
    ms: u64,
) -> Result<Stand, HarnessError> {
    let _alone = ROW_GATE.lock().await;
    let mut known = known(deps, ms).await?;
    let stand = known.stand(namespace, server, identity);
    let one = Live {
        namespace: namespace.into(),
        server: server.into(),
        identity: identity.map(str::to_string),
    };
    if known.note(&[one]) {
        keep(deps, &known, ms).await?;
    }
    Ok(stand)
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ServersRequest {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ServerRow {
    /// The server's name in this installation's settings.
    pub server: String,
    pub namespace: String,
    /// Absent while the setting for all servers counts for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice: Option<Choice>,
    /// Another server than the one the person knows stands behind the name.
    pub changed: bool,
    /// Which server stands there now: what a yes to it is sent with. Absent
    /// when nobody can say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ServersResponse {
    /// The setting for every server without a choice of its own.
    pub all: Choice,
    /// The connected servers.
    pub servers: Vec<ServerRow>,
}

fn rows(known: &Known, live: Vec<Live>) -> ServersResponse {
    ServersResponse {
        all: if known.none_shows {
            Choice::DontShow
        } else {
            Choice::Show
        },
        servers: live
            .into_iter()
            .map(|one| {
                let note = known.servers.get(&key(&one.namespace, &one.server));
                ServerRow {
                    choice: note.and_then(|note| note.choice),
                    changed: note
                        .zip(one.identity.as_deref())
                        .is_some_and(|(note, now)| note.is_another(now)),
                    server: one.server,
                    namespace: one.namespace,
                    identity: one.identity,
                }
            })
            .collect(),
    }
}

pub async fn servers(deps: &Deps, _: ServersRequest) -> Result<ServersResponse, HarnessError> {
    let ms = deps.cfg().await.session_timeout_ms;
    let live = connected(deps).await?;
    Ok(rows(&known(deps, ms).await?, live))
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ChooseRequest {
    /// Without a server the choice counts for every one that has none of its
    /// own.
    #[serde(default)]
    pub server: Option<String>,
    #[serde(default)]
    pub namespace: Option<String>,
    /// Always given. `null` takes a server's own choice back; for all servers
    /// it is no choice.
    #[serde(deserialize_with = "Option::deserialize")]
    pub choice: Option<Choice>,
    /// The server the person says yes to (`changed.identity` of
    /// `harness::app::picture`, `identity` of `harness::app::servers`). `show`
    /// is refused as `changed_again` when another one stands behind the name
    /// by now, and for a changed server also without it.
    #[serde(default)]
    pub identity: Option<String>,
    /// What was sent beside these.
    #[serde(flatten)]
    #[schemars(skip)]
    pub more: BTreeMap<String, Value>,
}

impl ChooseRequest {
    /// A request that leaves open whom it is for never becomes one for every
    /// server.
    fn check(&self) -> Result<(), HarnessError> {
        let invalid = |why: String| Err(HarnessError::InvalidRequest(why));
        // The engine adds who calls, as `_caller_worker_id`.
        if let Some(field) = self.more.keys().find(|field| !field.starts_with('_')) {
            return invalid(format!("unknown field `{field}`"));
        }
        if self.server.is_some() {
            return Ok(());
        }
        if self.namespace.is_some() || self.identity.is_some() {
            return invalid(
                "`namespace` and `identity` are of one server: name it as `server`".into(),
            );
        }
        if self.choice.is_none() {
            return invalid("the choice for all servers is `show` or `dont_show`".into());
        }
        Ok(())
    }
}

pub async fn choose(deps: &Deps, request: ChooseRequest) -> Result<ServersResponse, HarnessError> {
    request.check()?;
    let ms = deps.cfg().await.session_timeout_ms;
    let live = connected(deps).await?;
    let _alone = ROW_GATE.lock().await;
    let mut known = known(deps, ms).await?;
    let namespace = request.namespace.as_deref().unwrap_or("default");
    let one = live
        .iter()
        .find(|one| one.namespace == namespace && Some(&one.server) == request.server.as_ref());
    known.choose(&request, one)?;
    keep(deps, &known, ms).await?;
    Ok(rows(&known, live))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn garden(identity: &str) -> Live {
        Live {
            namespace: "default".into(),
            server: "garden".into(),
            identity: Some(identity.into()),
        }
    }

    fn asked(choice: Option<Choice>) -> ChooseRequest {
        ChooseRequest {
            server: Some("garden".into()),
            choice,
            ..ChooseRequest::default()
        }
    }

    /// A yes to the server the person was asked about.
    fn yes(identity: &str) -> ChooseRequest {
        ChooseRequest {
            identity: Some(identity.into()),
            ..asked(Some(Choice::Show))
        }
    }

    fn all(choice: Choice) -> ChooseRequest {
        ChooseRequest {
            choice: Some(choice),
            ..ChooseRequest::default()
        }
    }

    fn stand(known: &Known, identity: &str) -> Stand {
        known.stand("default", "garden", Some(identity))
    }

    #[test]
    fn a_new_server_shows_and_another_one_behind_its_name_asks() {
        let mut known = Known::default();
        assert_eq!(stand(&known, "one"), Stand::Shows);
        assert!(known.note(&[garden("one")]));
        assert_eq!(stand(&known, "one"), Stand::Shows);
        // Seeing the other one is no yes to it.
        assert!(!known.note(&[garden("two")]));
        assert_eq!(stand(&known, "two"), Stand::Changed);
        // Another name is another server.
        assert_eq!(known.stand("default", "shed", Some("two")), Stand::Shows);
        assert_eq!(known.stand("laptop", "garden", Some("two")), Stand::Shows);

        known.choose(&yes("two"), Some(&garden("two"))).unwrap();
        assert_eq!(stand(&known, "two"), Stand::Shows);
        // The first one is the changed one now.
        assert_eq!(stand(&known, "one"), Stand::Changed);
    }

    #[test]
    fn a_servers_own_choice_comes_before_the_one_for_all() {
        for (own, everyone, shows) in [
            (None, Choice::Show, true),
            (None, Choice::DontShow, false),
            (Some(Choice::Show), Choice::DontShow, true),
            (Some(Choice::DontShow), Choice::Show, false),
        ] {
            let mut known = Known::default();
            known.note(&[garden("one")]);
            known.choose(&asked(own), Some(&garden("one"))).unwrap();
            known.choose(&all(everyone), None).unwrap();
            let expected = if shows { Stand::Shows } else { Stand::Hidden };
            assert_eq!(stand(&known, "one"), expected, "{own:?} {everyone:?}");
            // A changed one is asked about only where apps showed.
            let expected = if shows { Stand::Changed } else { Stand::Hidden };
            assert_eq!(stand(&known, "two"), expected, "{own:?} {everyone:?}");
        }
    }

    #[test]
    fn a_request_that_leaves_open_whom_it_is_for_changes_nothing() {
        let read = |sent: Value| {
            let request = serde_json::from_value::<ChooseRequest>(sent);
            request.map_err(|e| e.to_string()).and_then(|request| {
                let checked = request.check();
                checked.map(|()| request).map_err(|e| e.to_string())
            })
        };
        for taken in [
            json!({ "choice": "dont_show" }),
            json!({ "server": null, "choice": "show", "_caller_worker_id": "ade" }),
            json!({ "server": "garden", "namespace": "default", "choice": null }),
            json!({ "server": "garden", "choice": "show", "identity": "two" }),
        ] {
            assert!(read(taken.clone()).is_ok(), "{taken}");
        }
        for (refused, why) in [
            (json!({}), "choice"),
            (json!({ "server": "garden" }), "choice"),
            (json!({ "choice": null }), "all servers"),
            (
                json!({ "sever": "garden", "choice": "dont_show" }),
                "`sever`",
            ),
            (
                json!({ "namespace": "default", "choice": "show" }),
                "name it",
            ),
            (json!({ "identity": "two", "choice": "show" }), "name it"),
            (json!({ "choice": "hide" }), "hide"),
        ] {
            let said = read(refused.clone()).unwrap_err();
            assert!(said.contains(why), "{refused}: {said}");
        }
    }

    #[test]
    fn silence_is_no_yes() {
        let mut known = Known::default();
        known.note(&[garden("one")]);
        known.choose(&all(Choice::DontShow), None).unwrap();
        assert_eq!(stand(&known, "two"), Stand::Hidden);
        known.choose(&all(Choice::Show), None).unwrap();
        assert_eq!(stand(&known, "two"), Stand::Changed);
        // Nor is "don't show", nor taking a choice back.
        for choice in [Some(Choice::DontShow), None] {
            known.choose(&asked(choice), Some(&garden("two"))).unwrap();
        }
        assert_eq!(stand(&known, "two"), Stand::Changed);
    }

    #[test]
    fn a_yes_is_for_the_server_that_was_asked_about() {
        let mut known = Known::default();
        known.note(&[garden("one")]);
        let error = known
            .choose(&yes("two"), Some(&garden("three")))
            .unwrap_err();
        assert!(error.to_string().contains("changed_again"), "{error}");
        assert_eq!(stand(&known, "three"), Stand::Changed);
        known.choose(&yes("two"), Some(&garden("two"))).unwrap();
        assert_eq!(stand(&known, "two"), Stand::Shows);
    }

    #[test]
    fn a_yes_to_a_changed_server_says_which_one_it_means() {
        let mut known = Known::default();
        known.note(&[garden("one")]);
        let show = asked(Some(Choice::Show));
        let error = known.choose(&show, Some(&garden("two"))).unwrap_err();
        assert!(error.to_string().contains("changed_again"), "{error}");
        assert_eq!(stand(&known, "two"), Stand::Changed);
        // For the one the person knows nothing has to be said.
        known.choose(&show, Some(&garden("one"))).unwrap();
        assert_eq!(stand(&known, "one"), Stand::Shows);
        // "Don't show" counts whoever stands there.
        let no = ChooseRequest {
            identity: Some("two".into()),
            ..asked(Some(Choice::DontShow))
        };
        known.choose(&no, Some(&garden("three"))).unwrap();
        assert_eq!(stand(&known, "three"), Stand::Hidden);
    }

    #[test]
    fn a_server_nobody_can_name_shows_nothing_and_gets_no_yes() {
        let nobody = Live {
            identity: None,
            ..garden("")
        };
        let mut known = Known::default();
        assert!(!known.note(std::slice::from_ref(&nobody)));
        assert_eq!(known.stand("default", "garden", None), Stand::Unread);
        for live in [None, Some(&nobody)] {
            assert!(known.choose(&asked(Some(Choice::Show)), live).is_err());
        }
        // A no needs no name, and is for a server that is there.
        let no = asked(Some(Choice::DontShow));
        assert!(known.choose(&no, None).is_err());
        known.choose(&no, Some(&nobody)).unwrap();
        assert_eq!(known.stand("default", "garden", None), Stand::Hidden);
        // The first one that has a name is the known one, still hidden.
        assert!(known.note(&[garden("one")]));
        assert_eq!(stand(&known, "one"), Stand::Hidden);
        known.choose(&asked(None), Some(&garden("one"))).unwrap();
        assert_eq!(stand(&known, "one"), Stand::Shows);
        assert_eq!(stand(&known, "two"), Stand::Changed);
    }

    #[test]
    fn the_connected_servers_are_read_from_their_own_tools() {
        let row = |id: &str, server: &str, identity: &str| {
            json!({ "function_id": id, "namespace": "default",
                "metadata": { "mcp": { "server": server, "tool": id, "identity": identity } } })
        };
        let functions = json!({ "functions": [
            row("mcp::garden::beds", "garden", "one"),
            row("mcp::garden::water", "garden", "one"),
            // Somebody else's function can't speak for a server.
            row("shed::beds", "shed", "x"),
            row("mcp::gardener::beds", "garden", "x"),
            json!({ "function_id": "mcp::old::beds",
                "metadata": { "mcp": { "server": "old", "tool": "beds" } } }),
            // As mcp-client registers them, without an identity.
            json!({ "function_id": "mcp::garden::resources::read",
                "metadata": { "mcp": { "server": "garden", "resource": "read" } } }),
            json!({ "function_id": "mcp::garden::prompts::plan",
                "metadata": { "mcp": { "server": "garden", "prompt": "plan" } } }),
            json!({ "function_id": "shell::exec" }),
        ] });
        let found = live(&functions);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], garden("one"));
        assert_eq!(
            (found[1].server.as_str(), &found[1].identity),
            ("old", &None)
        );

        let mut known = Known::default();
        known.note(&[garden("two")]);
        let told = rows(&known, found);
        assert_eq!(told.all, Choice::Show);
        assert_eq!(told.servers[0].identity.as_deref(), Some("one"));
        assert!(told.servers[0].changed && !told.servers[1].changed);
    }

    #[test]
    fn a_server_whose_tools_disagree_is_nobody() {
        let tool = |id: &str, mcp: Value| json!({ "function_id": format!("mcp::garden::{id}"), "metadata": { "mcp": mcp } });
        let one = json!({ "server": "garden", "tool": "beds", "identity": "one" });
        let two = json!({ "server": "garden", "tool": "beds", "identity": "two" });
        let silent = json!({ "server": "garden", "tool": "beds" });
        let page = json!({ "server": "garden", "views": true, "identity": "two" });
        for said in [
            [&one, &one, &page],
            [&one, &two, &one],
            [&two, &one, &one],
            [&one, &one, &silent],
            [&silent, &one, &one],
        ] {
            let tools: Vec<Value> = ["a", "b", "c"]
                .iter()
                .zip(said)
                .map(|(id, mcp)| tool(id, mcp.clone()))
                .collect();
            let found = live(&json!({ "functions": tools }));
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].identity, None, "{said:?}");
        }
    }

    #[test]
    fn what_is_kept_reads_back() {
        let mut known = Known::default();
        known.note(&[garden("one")]);
        known
            .choose(&asked(Some(Choice::DontShow)), Some(&garden("one")))
            .unwrap();
        let value = serde_json::to_value(&known).unwrap();
        assert_eq!(serde_json::from_value::<Known>(value).unwrap(), known);
    }
}
