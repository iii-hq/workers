//! Where a piece of work came from, with a way back to it (company view
//! addendum G1.1, D71): the root's `started_from` and, for the root only, a
//! link resolved on this machine. The channels' native ids never leave it:
//! only the channel worker turns its opaque ref into an address.

use iii_activity::channel::{LinkRequest, LinkResponse};
use iii_sdk::{CallRequest, Error};
use rusqlite::OptionalExtension;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::authority::Scope;
use crate::ctx::Ctx;
use crate::functions::{db, remote};

#[derive(Debug, Deserialize, JsonSchema)]
pub struct OriginRequest {
    pub activity_id: String,
}

/// An address to open (a thread, iii cloud) or a Console page with its context.
#[derive(Debug, Clone, Serialize, JsonSchema, PartialEq)]
#[serde(untagged)]
pub enum OriginLink {
    Url { url: String },
    Page { page_id: String, context: Value },
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct OriginResponse {
    /// The root's, as `ActivitySummary.started_from` shows it.
    pub started_from: Option<String>,
    /// Only on a root: a child shows its parent instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<OriginLink>,
}

/// What the root says about itself.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Root {
    pub is_root: bool,
    pub kind: String,
    pub external_id: String,
    pub started_from: Option<String>,
    pub started_from_ref: Option<String>,
    pub pane: Option<String>,
    pub cloud_chat: bool,
    /// The schedule a fire of the cron names in `started_from_ref`, when it
    /// is an activity of the cron that exists (A21 f).
    pub schedule: Option<String>,
}

fn root(ctx: &Ctx, id: &str, scope: Option<&Scope>) -> Result<Option<Root>, Error> {
    ctx.store
        .with_conn(|c| {
            let found = c
                .query_row(
                    "SELECT a.project_id, a.kind, COALESCE(a.root_id, a.id) FROM activities a WHERE a.id = ?1",
                    [id],
                    |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
                )
                .optional()?;
            let Some((project, kind, root_id)) = found else {
                return Ok(None);
            };
            if scope.is_some_and(|s| !s.allows(project.as_deref(), &kind)) {
                return Ok(None);
            }
            c.query_row(
                "SELECT a.kind, a.external_id, a.started_from, a.started_from_ref,
                        json_extract(a.attributes, '$.pane'),
                        EXISTS (SELECT 1 FROM chat_scopes s WHERE s.activity_id = a.id AND s.created_by = 'cloud'),
                        (SELECT c.id FROM activities c WHERE c.id = a.started_from_ref AND c.provider = 'cron')
                 FROM activities a WHERE a.id = ?1",
                [&root_id],
                |r| {
                    Ok(Root {
                        is_root: root_id == id,
                        kind: r.get(0)?,
                        external_id: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                        started_from: r.get(2)?,
                        started_from_ref: r.get(3)?,
                        pane: r.get::<_, Option<String>>(4).ok().flatten(),
                        cloud_chat: r.get(5)?,
                        schedule: r.get(6)?,
                    })
                },
            )
            .optional()
        })
        .map_err(db)
}

/// The Console's page, where an activity of this machine opens.
const CONSOLE_PAGE: &str = "control-plane";

/// The link of a root, when its origin has one. `cloud_url` and `machine_id`
/// come from the `iii-cloud` worker; `channel_link` asks a channel worker.
pub(crate) fn page_link(root: &Root) -> Option<OriginLink> {
    let page = |page_id: &str, context: Value| OriginLink::Page {
        page_id: page_id.into(),
        context,
    };
    match root.started_from.as_deref()? {
        "chat" if root.kind == "agent.session" && !root.external_id.is_empty() => {
            Some(page("chat", json!({ "session_id": root.external_id })))
        }
        "kanban" if root.kind == "ticket" => {
            Some(page("kanban", json!({ "ticket": root.external_id })))
        }
        "kanban" => root
            .started_from_ref
            .as_ref()
            .map(|ticket| page("kanban", json!({ "ticket": ticket }))),
        "terminal" => root
            .pane
            .as_ref()
            .map(|pane| page("tmux", json!({ "pane": pane }))),
        // The schedule's own row, in this Console (D-33).
        "cron" => root
            .schedule
            .as_ref()
            .map(|schedule| page(CONSOLE_PAGE, json!({ "activity_id": schedule }))),
        _ => None,
    }
}

/// The pages of My work (§5.2.1), once iii cloud is known to have them. The older addresses
/// go there by themselves, so not knowing yet costs a redirect.
pub(crate) fn cloud_link(
    root: &Root,
    url: &str,
    machine_id: Option<&str>,
    my_work: bool,
) -> Option<OriginLink> {
    if root.started_from.as_deref() != Some("cloud") {
        return None;
    }
    let base = url.trim_end_matches('/');
    let url = match machine_id.filter(|_| root.cloud_chat) {
        Some(machine) if my_work => format!("{base}/my-work?chat={machine}"),
        Some(machine) => format!("{base}/account/devices?chat={machine}"),
        None if my_work => format!("{base}/my-work/sent"),
        None => format!("{base}/account/machines/work"),
    };
    Some(OriginLink::Url { url })
}

async fn channel_link(ctx: &Ctx, channel: &str, origin_ref: &str) -> Option<OriginLink> {
    let functions = crate::providers::list_functions(&ctx.iii).await.ok()?;
    let found = crate::channels::channels_in(&functions)
        .into_iter()
        .find(|f| f.manifest.channel == channel)?;
    let function_id = found.manifest.link?;
    let answer = ctx
        .iii
        .call(CallRequest {
            function_id,
            payload: serde_json::to_value(LinkRequest {
                origin_ref: origin_ref.to_owned(),
            })
            .ok()?,
            action: None,
            timeout_ms: Some(2_000),
        })
        .await
        .ok()?;
    let url = serde_json::from_value::<LinkResponse>(answer).ok()?.url?;
    (url.starts_with("https://") || url.starts_with("http://")).then_some(OriginLink::Url { url })
}

/// `control-plane::activities::origin`.
pub async fn origin(
    ctx: &Ctx,
    request: OriginRequest,
    scope: Option<Scope>,
) -> Result<OriginResponse, Error> {
    let Some(root) = root(ctx, &request.activity_id, scope.as_ref())? else {
        return Err(remote("not_found", "no such activity"));
    };
    let started_from = root.started_from.clone();
    if !root.is_root {
        return Ok(OriginResponse {
            started_from,
            link: None,
        });
    }
    let link = match root.started_from.as_deref() {
        Some("cloud") => {
            let cloud = crate::federation::link(ctx).await;
            let my_work = ctx.federation.names.taken(iii_activity::now_ms());
            cloud
                .url
                .as_deref()
                .and_then(|url| cloud_link(&root, url, cloud.machine_id.as_deref(), my_work))
        }
        Some(channel @ ("slack" | "telegram" | "whatsapp" | "email")) => {
            match &root.started_from_ref {
                Some(origin_ref) => channel_link(ctx, channel, origin_ref).await,
                None => None,
            }
        }
        _ => page_link(&root),
    };
    Ok(OriginResponse { started_from, link })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(kind: &str, from: &str) -> Root {
        Root {
            is_root: true,
            kind: kind.into(),
            external_id: "x-1".into(),
            started_from: Some(from.into()),
            started_from_ref: None,
            pane: None,
            cloud_chat: false,
            schedule: None,
        }
    }

    /// D-33: an agent a schedule started links to that schedule's row; a ref
    /// that is no schedule of the cron links nowhere.
    #[test]
    fn a_fire_of_the_cron_links_to_its_schedule() {
        let mut fired = root("agent.session", "cron");
        assert_eq!(page_link(&fired), None);
        fired.schedule = Some("default:cron:schedule:sch_1".into());
        assert_eq!(
            page_link(&fired),
            Some(OriginLink::Page {
                page_id: "control-plane".into(),
                context: json!({ "activity_id": "default:cron:schedule:sch_1" })
            })
        );
    }

    #[test]
    fn each_origin_links_back_where_it_came_from() {
        assert_eq!(
            page_link(&root("agent.session", "chat")),
            Some(OriginLink::Page {
                page_id: "chat".into(),
                context: json!({ "session_id": "x-1" })
            })
        );
        assert_eq!(
            page_link(&root("ticket", "kanban")),
            Some(OriginLink::Page {
                page_id: "kanban".into(),
                context: json!({ "ticket": "x-1" })
            })
        );
        let mut terminal = root("terminal.agent", "terminal");
        assert_eq!(page_link(&terminal), None, "no pane, no link");
        terminal.pane = Some("%3".into());
        assert_eq!(
            page_link(&terminal),
            Some(OriginLink::Page {
                page_id: "tmux".into(),
                context: json!({ "pane": "%3" })
            })
        );
        assert_eq!(
            page_link(&root("agent.session", "console")),
            None,
            "started here"
        );
        assert_eq!(page_link(&root("agent.session", "cron")), None);
    }

    #[test]
    fn work_from_iii_cloud_links_to_send_work_or_to_the_chat_on_this_machine() {
        let sent = root("agent.session", "cloud");
        let mut chat = sent.clone();
        chat.cloud_chat = true;
        for (root, my_work, url) in [
            (&sent, true, "https://cloud.example/my-work/sent"),
            (&chat, true, "https://cloud.example/my-work?chat=m_1"),
            // An iii cloud from before My work.
            (&sent, false, "https://cloud.example/account/machines/work"),
            (
                &chat,
                false,
                "https://cloud.example/account/devices?chat=m_1",
            ),
        ] {
            assert_eq!(
                cloud_link(root, "https://cloud.example/", Some("m_1"), my_work),
                Some(OriginLink::Url { url: url.into() })
            );
        }
        assert_eq!(
            cloud_link(
                &root("agent.session", "chat"),
                "https://cloud.example",
                None,
                true
            ),
            None
        );
    }
}
