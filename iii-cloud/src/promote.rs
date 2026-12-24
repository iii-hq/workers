//! `iii-cloud::promote`: open the pull request that takes one environment's branch into another's (dev into
//! production), with the person's own `gh` in their project folder. Merging it and the deploy stay the person's.
//! With a `commit` it takes the branch up to that commit: the pull request's branch is made there, so what is
//! pushed to the environment's branch afterwards doesn't join it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::bounded::{self, Bounds, Done, NETWORK, READ};
use crate::ctx::Ctx;
use crate::error::{CloudError, Res, cut};
use crate::place;
use crate::project::parse_remote;
use crate::propose::text;
use crate::tool;
use crate::types::{EnvironmentBrief, PromoteRequest, Promoted};

/// The commits of the body, at most.
const LISTED: usize = 30;
/// What `gh` may take for one answer.
const GH: Duration = Duration::from_secs(60);

/// One at a time: two calls at once would each find no pull request open, and open one.
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The two environments, and where their project is.
struct Ends {
    from: EnvironmentBrief,
    to: EnvironmentBrief,
    dir: PathBuf,
    /// `owner/name`.
    repo: String,
}

/// Of the project in use, else of any project of the person's teams that has a folder here.
async fn ends(ctx: &Ctx, request: &PromoteRequest) -> Res<Ends> {
    let ids = [&request.from_environment_id, &request.to_environment_id];
    let project = ctx.store.read(|s| s.project.clone());
    if let Some(p) = &project {
        let env = |id: &String| p.environments.iter().find(|e| e.id == *id).cloned();
        if let (Some(from), Some(to)) = (env(ids[0]), env(ids[1])) {
            return Ok(Ends {
                from,
                to,
                dir: PathBuf::from(&p.path),
                repo: p.repository.clone(),
            });
        }
    }
    crate::generate::only_the_person("promotes in a project that isn't in use")?;
    let (from, to) = tokio::join!(asked(ctx, ids[0]), asked(ctx, ids[1]));
    let ((from, of), (to, other)) = (from?, to?);
    if of != other {
        return Err(CloudError::invalid(format!(
            "{} and {} are of two projects.",
            from.name, to.name
        )));
    }
    let dir = place::folder(ctx, &of).ok_or_else(|| {
        CloudError::new(
            "NO_FOLDER",
            "This project's code isn't on this machine, so its pull request can't be opened from here.",
        )
    })?;
    let path = dir.to_string_lossy();
    let repo = ctx.store.read(|s| {
        let recent = s.recent_projects.iter();
        recent
            .filter(|r| r.cloud_project_id == of && r.path == path)
            .map(|r| r.repository.clone())
            .next()
            .or_else(|| {
                let here = s.project.as_ref().filter(|p| p.path == path);
                here.map(|p| p.repository.clone())
            })
    });
    let repo = repo.ok_or_else(|| {
        CloudError::new(
            "NO_REPOSITORY",
            "This project's repository on GitHub isn't known.",
        )
    })?;
    Ok(Ends {
        from,
        to,
        dir,
        repo,
    })
}

/// An environment as iii cloud has it, and its project.
async fn asked(ctx: &Ctx, id: &str) -> Res<(EnvironmentBrief, String)> {
    let unknown = || CloudError::invalid("no such environment in this project");
    let place = place::find(ctx, id).await.map_err(|e| {
        if e.code == "NO_ENVIRONMENT" {
            unknown()
        } else {
            e
        }
    })?;
    let found = place::environment(ctx, &place).await?;
    let name = text(&found, "name").ok_or_else(unknown)?;
    let branch = text(&found, "branch")
        .filter(|b| !b.is_empty())
        .ok_or_else(|| CloudError::invalid(format!("{name} deploys no branch.")))?;
    let project = text(&found, "project_id").ok_or_else(unknown)?;
    Ok((
        EnvironmentBrief {
            id: id.to_string(),
            name,
            production: found.get("production").and_then(Value::as_bool) == Some(true),
            branch,
        },
        project,
    ))
}

async fn gh(bin: &str, dir: &Path, args: &[&str]) -> Res<String> {
    tokio::time::timeout(GH, tool::gh(bin, dir, args))
        .await
        .unwrap_or_else(|_| {
            Err(CloudError::new(
                "GH_FAILED",
                format!("gh took more than {} s and was stopped.", GH.as_secs()),
            ))
        })
}

pub async fn promote(ctx: &Arc<Ctx>, request: PromoteRequest) -> Res<Promoted> {
    // It pushes a branch with the person's git.
    if request.commit.is_some() {
        crate::generate::only_the_person("promotes up to a commit")?;
    }
    if request.commit.as_deref().is_some_and(|c| !short_sha(c)) {
        return Err(CloudError::invalid(
            "commit is not a commit's id: 7 to 40 hexadecimal digits",
        ));
    }
    let Ends {
        from,
        to,
        dir,
        repo,
    } = ends(ctx, &request).await?;
    if from.branch == to.branch {
        return Err(CloudError::invalid(format!(
            "{} and {} deploy the same branch.",
            from.name, to.name
        )));
    }
    // A branch name is an argument of `gh` and `git`: never an option.
    if [&from.branch, &to.branch]
        .iter()
        .any(|b| b.starts_with('-'))
    {
        return Err(CloudError::invalid("a branch name can't start with `-`"));
    }
    let (dir, repo, base) = (dir.as_path(), &repo, &to.branch);
    let _one = ONE.lock().await;
    // Up to a commit: a branch of its own, made at it.
    let up_to = match &request.commit {
        Some(commit) => {
            only_of(dir, repo).await?;
            Some(up_to(dir, &from.branch, base, commit).await?)
        }
        None => None,
    };
    let own = up_to.as_deref().map(branch_at);
    let head = own.as_ref().unwrap_or(&from.branch);
    if let Some(sha) = &up_to {
        publish(dir, sha, head).await?;
    }

    // One already open for this head and base: that one.
    let gh_bin = ctx.config().await.gh_bin.clone();
    let open = gh(
        &gh_bin,
        dir,
        &[
            "pr",
            "list",
            "--repo",
            repo,
            "--head",
            head,
            "--base",
            base,
            "--state",
            "open",
            "--json",
            "number,url,title",
            "--limit",
            "1",
        ],
    )
    .await?;
    let found: Vec<Value> = serde_json::from_str(&open)
        .map_err(|_| CloudError::new("GH_FAILED", "gh printed no JSON."))?;
    if let Some(pr) = found.first() {
        let open = Promoted {
            number: pr.get("number").and_then(Value::as_u64).unwrap_or(0),
            url: text(pr, "url").unwrap_or_default(),
            title: text(pr, "title").unwrap_or_default(),
            head: head.clone(),
            base: base.clone(),
            created: false,
        };
        if let Some(sha) = &up_to {
            ends_at(&gh_bin, dir, repo, &open, sha).await?;
        }
        return Ok(open);
    }

    let (commits, until) = match &up_to {
        Some(sha) => {
            let until = format!(" up to {}", &sha[..7]);
            (listed(dir, base, sha).await, until)
        }
        None => (
            commits_between(dir, base, head, NETWORK).await,
            String::new(),
        ),
    };
    let title = match commits.len() {
        0 => format!("Promote {} to {}{until}", from.name, to.name),
        1 => format!("Promote {} to {}{until}: 1 commit", from.name, to.name),
        n => format!("Promote {} to {}{until}: {n} commits", from.name, to.name),
    };
    let mut body = format!(
        "Takes `{}` ({}){until} into `{base}` ({}).",
        from.branch, from.name, to.name
    );
    if !commits.is_empty() {
        body.push_str("\n\n");
        for c in commits.iter().take(LISTED) {
            body.push_str(&format!("- {c}\n"));
        }
        if commits.len() > LISTED {
            body.push_str(&format!("- and {} more\n", commits.len() - LISTED));
        }
    }
    body.push_str("\nOpened from the iii cloud page.");
    let (number, url) = open_pull(&gh_bin, dir, repo, head, base, &title, &body).await?;
    let made = Promoted {
        number,
        url,
        title,
        head: head.clone(),
        base: base.clone(),
        created: true,
    };
    if let Some(sha) = &up_to {
        ends_at(&gh_bin, dir, repo, &made, sha).await?;
    }
    Ok(made)
}

/// Opens a pull request with the person's `gh`: its number and its address.
pub(crate) async fn open_pull(
    gh_bin: &str,
    dir: &Path,
    repo: &str,
    head: &str,
    base: &str,
    title: &str,
    body: &str,
) -> Res<(u64, String)> {
    let out = gh(
        gh_bin,
        dir,
        &[
            "pr", "create", "--repo", repo, "--head", head, "--base", base, "--title", title,
            "--body", body,
        ],
    )
    .await?;
    // gh prints the pull request's URL last.
    let url = out
        .lines()
        .rev()
        .find(|l| l.starts_with("http"))
        .unwrap_or("")
        .trim()
        .to_string();
    let number = url
        .rsplit('/')
        .next()
        .and_then(|n| n.parse::<u64>().ok())
        .ok_or_else(|| CloudError::new("GH_FAILED", "gh printed no pull request URL."))?;
    Ok((number, url))
}

/// `abc1234 subject` for each commit of `head` that `base` doesn't have, newest first, as origin has them.
/// Nothing (not an error) when git can't say: the pull request is still worth opening.
async fn commits_between(dir: &Path, base: &str, head: &str, bounds: Bounds) -> Vec<String> {
    let _ = fetch(dir, head, base, bounds).await;
    listed(dir, base, &format!("refs/remotes/origin/{head}")).await
}

async fn listed(dir: &Path, base: &str, tip: &str) -> Vec<String> {
    let range = format!("refs/remotes/origin/{base}..{tip}");
    let args = ["log", "--no-notes", "--format=%h %s", &range, "--"];
    let log = bounded::git_text(dir, &args, READ).await;
    log.unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// Origin's two branches, as it has them now.
async fn fetch(dir: &Path, head: &str, base: &str, bounds: Bounds) -> Res<()> {
    let track = |b: &str| format!("+refs/heads/{b}:refs/remotes/origin/{b}");
    let (heads, bases) = (track(head), track(base));
    let args = [
        "fetch",
        "--quiet",
        "--no-tags",
        "--no-recurse-submodules",
        "--no-write-fetch-head",
        "origin",
        &heads,
        &bases,
    ];
    let fetched = bounded::git_remote(Some(dir), &args, bounds).await?;
    if fetched.ok() {
        return Ok(());
    }
    Err(CloudError::new(
        "GIT_FAILED",
        format!("git fetch: {}", cut(fetched.why(), 300)),
    ))
}

// ── Up to a commit ──────────────────────────────────────────────────────────────────────────────

fn short_sha(text: &str) -> bool {
    (7..=40).contains(&text.len()) && text.bytes().all(|c| c.is_ascii_hexdigit())
}

/// The branch of the pull request that stops at `sha`: the same one for the same commit.
fn branch_at(sha: &str) -> String {
    format!("iii-cloud/promote-{}", &sha[..12])
}

/// The full id of `commit`, once origin says it is in `head` and not yet in `base`.
async fn up_to(dir: &Path, head: &str, base: &str, commit: &str) -> Res<String> {
    fetch(dir, head, base, NETWORK).await?;
    let short = &commit[..7];
    let missing = || {
        CloudError::new(
            "NOT_IN_BRANCH",
            format!("{short} isn't in `{head}`, so it can't be promoted from there."),
        )
    };
    let sha = resolve(dir, &commit.to_ascii_lowercase())
        .await?
        .ok_or_else(missing)?;
    if !ancestor(dir, &sha, head).await? {
        let shallow = ["rev-parse", "--is-shallow-repository"];
        if bounded::git_text(dir, &shallow, READ).await?.trim() == "true" {
            return Err(CloudError::new(
                "GIT_FAILED",
                format!("The project's folder has only the last commits, so {short} can't be found in `{head}`."),
            )
            .with_fix(Some("Run `git fetch --unshallow` in the project's folder.".into())));
        }
        return Err(missing());
    }
    if ancestor(dir, &sha, base).await? {
        return Err(CloudError::new(
            "NOTHING_TO_PROMOTE",
            format!("`{base}` already has {short}."),
        ));
    }
    Ok(sha)
}

/// The commit whose id starts with `prefix`. A branch of that name is never read for it.
async fn resolve(dir: &Path, prefix: &str) -> Res<Option<String>> {
    let named = if prefix.len() == 40 {
        format!("{prefix}\n")
    } else {
        let ask = format!("--disambiguate={prefix}");
        bounded::git_text(dir, &["rev-parse", &ask], READ).await?
    };
    let check = ["cat-file", "--batch-check"];
    let kinds = bounded::git(dir, &check, Some(named.as_bytes()), READ).await?;
    let kinds = kinds.text();
    let mut commits = kinds.lines().filter_map(|l| {
        let mut words = l.split(' ');
        let sha = words.next()?;
        (words.next() == Some("commit")).then(|| sha.to_string())
    });
    let found = commits.next();
    if commits.next().is_some() {
        return Err(CloudError::invalid(format!(
            "more than one commit starts with {prefix}: give more of its id"
        )));
    }
    Ok(found)
}

/// `sha` is in origin's `branch`.
async fn ancestor(dir: &Path, sha: &str, branch: &str) -> Res<bool> {
    let tip = format!("refs/remotes/origin/{branch}");
    let args = ["merge-base", "--is-ancestor", sha, &tip];
    let done = bounded::git(dir, &args, None, READ).await?;
    match done.code {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(CloudError::new(
            "GIT_FAILED",
            format!("git merge-base: {}", cut(done.why(), 300)),
        )),
    }
}

/// What is pushed from `dir` goes to `repo`, where the pull request is made: the folder may be another repository's by
/// now, or push somewhere else.
async fn only_of(dir: &Path, repo: &str) -> Res<()> {
    let urls = |args: &'static [&'static str]| bounded::git(dir, args, None, READ);
    // As they are written, and as the person's own rules for addresses have them.
    let (own, push, from, to) = tokio::try_join!(
        urls(&["config", "--get-all", "remote.origin.url"]),
        urls(&["config", "--get-all", "remote.origin.pushurl"]),
        urls(&["remote", "get-url", "--all", "origin"]),
        urls(&["remote", "get-url", "--push", "--all", "origin"]),
    )?;
    let whole = all_told(&own) && all_told(&from) && all_told(&to);
    let whole = whole && (all_told(&push) || none_told(&push));
    let no_remote = none_told(&own);
    let [own, push, from, to] = [own, push, from, to].map(|done| done.text());
    let ours = |name: &String| name.eq_ignore_ascii_case(repo);
    let other = |urls: &str| urls.lines().filter_map(parse_remote).find(|r| !ours(r));
    let known = |url: &str| parse_remote(url).is_some_and(|name| ours(&name));
    let origin = other(&own).or_else(|| other(&from));
    let origin = origin.or_else(|| no_remote.then(|| "no remote".into()));
    // What is fetched may come from a mirror, which has no name of GitHub's.
    let read = own.lines().chain(from.lines()).any(known);
    let origin = origin.or_else(|| (whole && !read).then(|| "another place".into()));
    let (what, fix) = if let Some(other) = origin {
        (
            format!("its folder's `origin` is {other}"),
            format!(
                "If {repo} has another name on GitHub now, pick the project's folder again. Else point `origin` there at {repo}, or use a folder of that repository."
            ),
        )
    } else if let Some(other) = other(&push).or_else(|| other(&to)) {
        (
            format!("its folder pushes to {other}"),
            format!(
                "`git remote get-url --push --all origin` in that folder says where it pushes to: point it at {repo}."
            ),
        )
    } else if !whole || to.trim().is_empty() || !to.lines().all(known) {
        (
            "where its folder pushes to can't be read".into(),
            format!(
                "`git remote get-url --push --all origin` in that folder says where: write it as GitHub does, `git@github.com:{repo}.git`, then try again."
            ),
        )
    } else {
        return Ok(());
    };
    Err(CloudError::new(
        "REPOSITORY_MISMATCH",
        format!("The project is {repo}, and {what}: nothing was pushed."),
    )
    .with_fix(Some(fix)))
}

/// Git told every address there is. One missing at the end of a list may be another repository's.
fn all_told(list: &Done) -> bool {
    list.ok() && !list.cut
}

/// `git config` ends so when there is no such setting.
fn none_told(list: &Done) -> bool {
    list.code == Some(1) && list.stdout.is_empty()
}

/// `pull` ends at `sha`, as GitHub has it: its branch is a name that anybody who may push can move.
async fn ends_at(gh_bin: &str, dir: &Path, repo: &str, pull: &Promoted, sha: &str) -> Res<()> {
    let number = pull.number.to_string();
    let ask = [
        "pr",
        "view",
        &number,
        "--repo",
        repo,
        "--json",
        "headRefOid",
    ];
    let told = gh(gh_bin, dir, &ask).await;
    let told = told.and_then(|told| {
        let told: Option<Value> = serde_json::from_str(&told).ok();
        told.and_then(|told| text(&told, "headRefOid"))
            .ok_or_else(|| CloudError::new("GH_FAILED", "gh printed no commit."))
    });
    let (short, url) = (&sha[..7], &pull.url);
    match told {
        Ok(at) if at == sha => Ok(()),
        Ok(_) => Err(CloudError::new(
            "BRANCH_MOVED",
            format!("Pull request #{number} is open, but it doesn't end at {short}: somebody moved its branch."),
        )
        .with_fix(Some(format!("See what is in {url} before you merge or close it.")))),
        Err(e) => Err(CloudError::new(
            "GH_FAILED",
            format!("Pull request #{number} is open, but GitHub didn't say whether it ends at {short}: {}", e.message),
        )
        .with_fix(Some(format!("Try again, or see what is in {url} before you merge it.")))),
    }
}

/// Make `branch` at `sha` on origin. One that is there at another commit is somebody's: it is
/// neither moved nor used.
async fn publish(dir: &Path, sha: &str, branch: &str) -> Res<()> {
    let full = format!("refs/heads/{branch}");
    let mut there = at_origin(dir, &full).await?;
    if there.is_none() {
        // Only where there is still none: a plain push would move one made meanwhile.
        let absent = format!("--force-with-lease={full}:");
        let refspec = format!("{sha}:{full}");
        // A repository's own `pre-push` is a program of whoever writes to it: not run with the person's way into GitHub.
        let push = [
            "push",
            "--quiet",
            "--no-verify",
            "--no-follow-tags",
            "--recurse-submodules=no",
            &absent,
            "origin",
            &refspec,
        ];
        let pushed = bounded::git_remote(Some(dir), &push, NETWORK).await?;
        if pushed.ok() {
            return Ok(());
        }
        there = at_origin(dir, &full).await?;
        if there.is_none() {
            return Err(CloudError::new(
                "GIT_FAILED",
                format!("git push: {}", cut(pushed.why(), 300)),
            ));
        }
    }
    if there.as_deref() == Some(sha) {
        return Ok(());
    }
    Err(CloudError::new(
        "BRANCH_MOVED",
        format!("`{branch}` is on GitHub at another commit."),
    )
    .with_fix(Some(
        "Delete that branch on GitHub if nobody uses it, then try again.".into(),
    )))
}

/// The commit that origin has `full` at.
async fn at_origin(dir: &Path, full: &str) -> Res<Option<String>> {
    let ask = ["ls-remote", "origin", full];
    let there = bounded::git_remote(Some(dir), &ask, NETWORK).await?;
    if !there.ok() {
        return Err(CloudError::new(
            "GIT_FAILED",
            format!("git ls-remote: {}", cut(there.why(), 300)),
        ));
    }
    let there = there.text();
    Ok(there.split_whitespace().next().map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_list_of_addresses_that_was_cut_or_failed_is_not_all_of_them() {
        let list = |code, text: &str, cut| Done {
            code,
            stdout: text.into(),
            stderr: String::new(),
            cut,
        };
        let ours = "git@github.com:ada/hello-iii.git\n";
        assert!(all_told(&list(Some(0), ours, false)));
        for (code, cut) in [
            (Some(1), false),
            (Some(128), false),
            (None, false),
            (None, true),
            (Some(0), true),
        ] {
            assert!(!all_told(&list(code, ours, cut)), "{code:?} {cut}");
            assert!(!none_told(&list(code, ours, cut)), "{code:?} {cut}");
        }
        assert!(none_told(&list(Some(1), "", false)));
        assert!(!none_told(&list(Some(128), "", false)));
        assert!(!none_told(&list(None, "", false)));
    }

    /// The others wait while it is asked: what never answers is given up, and what is known is listed.
    #[tokio::test]
    async fn an_origin_that_never_answers_is_not_waited_for() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let git = async |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@example.test"];
            let all = [&who[..], args].concat();
            tool::git(dir, &all).await.unwrap();
        };
        git(&["init", "-q", "-b", "main"]).await;
        git(&["commit", "-q", "--allow-empty", "-m", "first"]).await;
        git(&["update-ref", "refs/remotes/origin/main", "HEAD"]).await;
        git(&["commit", "-q", "--allow-empty", "-m", "Add one"]).await;
        git(&["update-ref", "refs/remotes/origin/dev", "HEAD"]).await;
        let silent = dir.join("silent");
        std::fs::write(&silent, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&silent, std::fs::Permissions::from_mode(0o755)).unwrap();
        git(&["remote", "add", "origin", &dir.to_string_lossy()]).await;
        git(&[
            "config",
            "remote.origin.uploadpack",
            &silent.to_string_lossy(),
        ])
        .await;
        let started = std::time::Instant::now();
        let bounds = Bounds {
            limit: Duration::from_secs(1),
            ..NETWORK
        };
        let commits = commits_between(dir, "main", "dev", bounds).await;
        assert!(started.elapsed() < Duration::from_secs(30));
        assert_eq!(commits.len(), 1, "{commits:?}");
        assert!(commits[0].ends_with(" Add one"));
    }
}
