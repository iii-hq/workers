//! `github::comment::reactions`: who reacted how, for the comments on a
//! screen. It is no part of [`super::item`], where a count for each of 3,000
//! comments would take thirty times the points of all the rest.

use std::sync::LazyLock;
use std::time::Duration;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::gh::{Problem, Repo, failure, graphql};
use super::kept::Kept;
use super::who::answered;
use crate::config::Config;
use crate::functions::comments::Reaction;
use crate::repo;

pub const REACTIONS_ID: &str = "github::comment::reactions";
pub const REACTIONS_DESC: &str = "Read-only. The reactions to comments, reviews, issues or pull requests, 50 at most, by the `node_id` that github::item gives them: how many of each, and which are the signed-in person's own.";

/// Things one call may ask about.
const MOST: usize = 50;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReactionsRequest {
    /// The repository they are in, "owner/name".
    pub repo: repo::Repo,
    /// What to look at, by `node_id`: 50 at most.
    pub node_ids: Vec<String>,
    /// Read GitHub again instead of answering what was read in the last 20
    /// seconds.
    pub fresh: Option<bool>,
}

/// `github::comment::reactions` response.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ReactionsResponse {
    /// When GitHub was read (RFC 3339).
    pub read_at: String,
    /// Why this is an older answer, when GitHub did not give a new one.
    pub late: Option<Problem>,
    /// What was asked about, in the same order, without what is `gone`.
    pub subjects: Vec<Reacted>,
    /// By `node_id`: deleted meanwhile, not for this login to see, or nothing
    /// that takes reactions. Not the same as having none.
    pub gone: Vec<String>,
    /// Why GitHub kept some of those back.
    pub problems: Vec<Problem>,
}

/// The reactions to one thing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Reacted {
    pub node_id: String,
    /// Only those that somebody gave.
    pub reactions: Vec<Count>,
}

/// How often a reaction was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Count {
    pub reaction: Reaction,
    pub count: u64,
    /// True when the signed-in person is among them.
    pub mine: bool,
}

/// Each has a name of its own (`r0`, `r1`…), so that one that is gone does not
/// take the others along.
pub(crate) fn query(things: usize) -> String {
    let vars: Vec<String> = (0..things).map(|n| format!("$i{n}: ID!")).collect();
    let nodes: Vec<String> = (0..things)
        .map(|n| format!("  r{n}: node(id: $i{n}) {{ ...Reacted }}"))
        .collect();
    format!(
        "query({}) {{
{}
}}
fragment Reacted on Reactable {{ reactionGroups {{ content viewerHasReacted reactors(first: 1) {{ totalCount }} }} }}",
        vars.join(", "),
        nodes.join("\n")
    )
}

fn assess(data: &Value, ids: &[String]) -> ReactionsResponse {
    let (mut subjects, mut gone) = (Vec::new(), Vec::new());
    for (n, id) in ids.iter().enumerate() {
        // GitHub has a list for each that takes any, also when nobody gave one.
        let Some(groups) = data[format!("r{n}")]["reactionGroups"].as_array() else {
            gone.push(id.clone());
            continue;
        };
        let counts = groups.iter().filter_map(|group| {
            Some(Count {
                reaction: Reaction::read(&group["content"])?,
                count: group["reactors"]["totalCount"]
                    .as_u64()
                    .filter(|n| *n > 0)?,
                mine: group["viewerHasReacted"] == true,
            })
        });
        subjects.push(Reacted {
            node_id: id.clone(),
            reactions: counts.collect(),
        });
    }
    ReactionsResponse {
        read_at: String::new(),
        late: None,
        subjects,
        gone,
        problems: Vec::new(),
    }
}

pub(crate) static KEPT: LazyLock<Kept<ReactionsResponse>> = LazyLock::new(Kept::new);

pub(crate) async fn reactions(
    cfg: &Config,
    r: &ReactionsRequest,
) -> Result<ReactionsResponse, Error> {
    let ids = &r.node_ids;
    if ids.is_empty() || ids.len() > MOST {
        let why = format!("node_ids takes 1 to {MOST} of them, not {}", ids.len());
        return Err(failure("too_many", why));
    }
    let repo = Repo::from(&r.repo);
    let host = repo.host.as_deref();
    let of = json!([repo.host, ids]);
    let got = answered(&KEPT, cfg, host, &of, r.fresh == Some(true), || async {
        let all = ids.iter().enumerate();
        let vars: Map<String, Value> = all.map(|(n, id)| (format!("i{n}"), json!(id))).collect();
        let answer = graphql(cfg, host, &query(ids.len()), Value::Object(vars)).await?;
        let mut found = assess(&answer.data, ids);
        // One that was deleted is no problem.
        let others = answer.missing.into_iter().map(|(_, problem)| problem);
        found.problems = answer.problems;
        found
            .problems
            .extend(others.filter(|p| p.code != "not_found"));
        Ok((found, Duration::from_secs(20)))
    })
    .await?;
    Ok(ReactionsResponse {
        read_at: got.read_at(),
        late: got.late,
        ..(*got.value).clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_gone_is_said_and_takes_nothing_along() {
        let group = |content: &str, count: u64, mine: bool| json!({ "content": content, "viewerHasReacted": mine, "reactors": { "totalCount": count } });
        let data = json!({
            "r0": { "reactionGroups": [group("HEART", 2, true), group("EYES", 0, false)] },
            "r1": null,
            // Kept back, and nothing that takes one.
            "r2": { "reactionGroups": null },
            "r3": {},
            "r4": { "reactionGroups": [group("EYES", 0, false)] }
        });
        let ids = ["a", "b", "c", "d", "e"].map(String::from);
        let got = assess(&data, &ids);
        assert_eq!(got.gone, ["b", "c", "d"]);
        let heart = Count {
            reaction: Reaction::Heart,
            count: 2,
            mine: true,
        };
        assert_eq!(got.subjects[0].reactions, [heart]);
        assert_eq!(got.subjects[1].node_id, "e");
        assert!(got.subjects[1].reactions.is_empty());
    }
}
