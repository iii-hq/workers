//! Put an open pull request in a GitHub stack, on request.
//! Ported from T3 Code's githubStackLink.ts. See NOTICE.

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::Config;
use crate::reads::gh::{Repo, args, classify, failure, push_host, rest, run};
use crate::repo;

pub const ID: &str = "github::pr::stack";
pub const DESC: &str = "Put an open pull request in a GitHub stack with the open pull requests below it. Follow their base branches and extend the stack below or create one. Nothing is merged.";

const MAX_LAYERS: usize = 30;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct StackRequest {
    /// Target repository, "owner/name".
    pub repo: repo::Repo,
    /// Pull request number.
    pub number: u64,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Stack {
    pub number: u64,
    /// The stack's page on GitHub.
    pub url: String,
    /// The branch the bottom pull request goes into.
    pub base: String,
    /// Pull request numbers, bottom to top.
    pub pull_requests: Vec<u64>,
}

#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct StackResponse {
    /// The existing or new stack, or null when there is none.
    pub stack: Option<Stack>,
    /// Numbers added by this call, bottom to top.
    pub added: Vec<u64>,
    /// `nothing_below` or `stacks_unavailable` when there is no stack.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn invalid() -> Error {
    failure(
        "github_error",
        "GitHub sent an incomplete stack or pull request.",
    )
}

fn read_stack(repo: &Repo, value: &Value) -> Result<Stack, Error> {
    let number = value["number"].as_u64().ok_or_else(invalid)?;
    let base = &value["base"];
    let base = base
        .as_str()
        .or_else(|| base["ref"].as_str())
        .ok_or_else(invalid)?;
    let pull_requests = value["pull_requests"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .map(|pr| pr["number"].as_u64().ok_or_else(invalid))
        .collect::<Result<Vec<_>, _>>()?;
    // GitHub gives the API address. The page is at /stack/N on the web host.
    let api = crate::reads::facts::host_of(value);
    let host = repo.host.as_deref().unwrap_or(match api.as_str() {
        "" => "github.com",
        api => api.strip_prefix("api.").unwrap_or(api),
    });
    Ok(Stack {
        number,
        url: format!("https://{host}/{}/{}/stack/{number}", repo.owner, repo.name),
        base: base.into(),
        pull_requests,
    })
}

// `None`: this host has no stacks. Only a read says that; GitHub also answers a
// write with 404 when the login may not write there.
async fn stacks(
    cfg: &Config,
    repo: &Repo,
    path: &str,
    added: &[u64],
) -> Result<Option<Value>, Error> {
    let mut argv = args(["api", &repo.path(path)]);
    push_host(&mut argv, repo.host.as_deref());
    let body = (!added.is_empty()).then(|| {
        argv.extend(args(["-X", "POST", "--input", "-"]));
        json!({ "pull_requests": added }).to_string()
    });
    let out = run(cfg, &argv, body).await?;
    if out.exit_code != Some(0) {
        if added.is_empty() && out.stderr.contains("HTTP 404") {
            return Ok(None);
        }
        return Err(classify(&out));
    }
    serde_json::from_str(&out.stdout)
        .map(Some)
        .map_err(|_| invalid())
}

// A base branch always belongs to the target, even when the head is in a fork.
fn local_head<'a>(repo: &Repo, pull: &'a Value) -> Option<&'a str> {
    let head = &pull["head"];
    let target = format!("{}/{}", repo.owner, repo.name);
    if !head["repo"]["full_name"]
        .as_str()?
        .eq_ignore_ascii_case(&target)
    {
        return None;
    }
    head["ref"].as_str()
}

async fn below(cfg: &Config, repo: &Repo, branch: &str) -> Result<Option<Value>, Error> {
    // Let gh quote the branch as a query parameter, including any & or #.
    let mut argv = args([
        "api",
        &repo.path("pulls"),
        "-X",
        "GET",
        "-f",
        "state=open",
        "-f",
        &format!("head={}:{branch}", repo.owner),
        "-f",
        // A fork of the same owner can have the branch too.
        "per_page=100",
    ]);
    push_host(&mut argv, repo.host.as_deref());
    let out = run(cfg, &argv, None).await?;
    if out.exit_code != Some(0) {
        return Err(classify(&out));
    }
    let pulls: Vec<Value> = serde_json::from_str(&out.stdout).map_err(|_| invalid())?;
    Ok(pulls
        .into_iter()
        .find(|pr| pr["state"] == "open" && local_head(repo, pr) == Some(branch)))
}

pub(crate) async fn link(cfg: &Config, request: &StackRequest) -> Result<StackResponse, Error> {
    let repo = Repo::from(&request.repo);
    let too_tall = || {
        failure(
            "stack_too_tall",
            format!("This worker stacks at most {MAX_LAYERS} pull requests."),
        )
    };
    let mut number = request.number;
    let mut added = Vec::new();
    let mut heads = Vec::new();
    // Read first: a repository the login can't see is no host without stacks.
    let path = repo.path(&format!("pulls/{number}"));
    let mut pull = rest(cfg, repo.host.as_deref(), &path).await?;
    let onto = loop {
        if pull["state"] != "open" {
            return Err(failure(
                "pr_not_open",
                format!("Pull request #{number} is not open."),
            ));
        }
        let Some(head) = local_head(&repo, &pull) else {
            return Err(failure(
                "stack_fork",
                format!(
                    "Pull request #{number} comes from a fork. GitHub stacks only branches of one repository."
                ),
            ));
        };
        let lookup = format!("stacks?pull_request={number}");
        let Some(found) = stacks(cfg, &repo, &lookup, &[]).await? else {
            return Ok(StackResponse {
                reason: Some("stacks_unavailable".into()),
                ..Default::default()
            });
        };
        if let Some(value) = found.as_array().ok_or_else(invalid)?.first() {
            let stack = read_stack(&repo, value)?;
            let layers = &stack.pull_requests;
            let pos = layers
                .iter()
                .position(|&n| n == number)
                .ok_or_else(invalid)?;
            if added.is_empty() {
                return Ok(StackResponse {
                    stack: Some(stack),
                    ..Default::default()
                });
            }
            if let Some(above) = layers.get(pos + 1) {
                return Err(failure(
                    "stack_branched",
                    format!(
                        "Pull request #{number} already has #{above} above it in stack #{}.",
                        stack.number
                    ),
                ));
            }
            if layers.len() + added.len() > MAX_LAYERS {
                return Err(too_tall());
            }
            if heads.contains(&stack.base) {
                return Err(failure(
                    "stack_cycle",
                    "The stack leads back to a branch above it.",
                ));
            }
            break Some(stack.number);
        }
        added.push(number);
        heads.push(head.to_string());
        let base = &pull["base"];
        let branch = base["ref"].as_str().ok_or_else(invalid)?;
        if branch
            == base["repo"]["default_branch"]
                .as_str()
                .ok_or_else(invalid)?
        {
            break None;
        }
        let Some(next) = below(cfg, &repo, branch).await? else {
            break None;
        };
        number = next["number"].as_u64().ok_or_else(invalid)?;
        if added.contains(&number) {
            return Err(failure(
                "stack_cycle",
                format!("The base branches lead back to #{number}."),
            ));
        }
        if added.len() == MAX_LAYERS {
            return Err(too_tall());
        }
        pull = next;
    };
    let path = match onto {
        Some(stack) => format!("stacks/{stack}/add"),
        None if added.len() > 1 => "stacks".to_string(),
        None => {
            return Ok(StackResponse {
                reason: Some("nothing_below".into()),
                ..Default::default()
            });
        }
    };
    added.reverse();
    let value = stacks(cfg, &repo, &path, &added).await?;
    let stack = value
        .and_then(|value| read_stack(&repo, &value).ok())
        .filter(|stack| {
            stack.pull_requests.ends_with(&added) && onto.is_none_or(|n| n == stack.number)
        })
        .ok_or_else(|| {
            failure(
                "github_error",
                "GitHub took the stack and sent an answer nobody can read. Look at the pull request before you call this again.",
            )
        })?;
    Ok(StackResponse {
        stack: Some(stack),
        added,
        reason: None,
    })
}
