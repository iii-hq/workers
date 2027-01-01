//! Which pull request or issue an address names. Pure: nothing is asked of
//! the service, so a private or self-hosted one works the same.
//!
//! A path only one service uses is believed on every host (`/pull/7` is
//! GitHub's, `/-/merge_requests/7` GitLab's). `/issues/7` is everybody's: it
//! counts on a host named after its service, or when the caller names it.

use url::Url;

use super::item::{ISSUE, PULL_REQUEST, host_of};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recognised {
    pub kind: String,
    pub provider: String,
    pub host: String,
    pub scope: String,
    pub key: String,
    pub label: String,
    /// The item's own page: no files tab, no comment anchor, no query.
    pub url: Option<String>,
}

/// The item `page` names; `provider` is the caller's word for the service.
pub fn recognise(page: &Url, provider: Option<&str>) -> Option<Recognised> {
    let host = host_of(page);
    let name = page.host_str()?.trim_end_matches('.');
    let path: Vec<&str> = page.path().split('/').filter(|s| !s.is_empty()).collect();
    let found = gitlab(&path)
        .or_else(|| linear(name, &path))
        .or_else(|| bitbucket_server(&path))
        .or_else(|| jira(name, &path, page))
        .or_else(|| forge(name, &path, provider))?;
    let mut own = page.clone();
    own.set_path(&found.path);
    own.set_query(None);
    own.set_fragment(None);
    Some(Recognised {
        kind: found.kind.into(),
        provider: found.provider,
        host,
        scope: found.scope,
        key: found.key,
        label: found.label,
        url: Some(own.into()),
    })
}

struct Found {
    kind: &'static str,
    provider: String,
    scope: String,
    key: String,
    label: String,
    path: String,
}

fn number(segment: &str) -> Option<u64> {
    let digits = !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit());
    digits
        .then(|| segment.parse().ok())
        .flatten()
        .filter(|n| *n > 0)
}

/// Whether a host is a service's own or a self-hosted one named after it
/// (`gitlab.example.com`).
fn named(host: &str, service: &str) -> bool {
    host.split('.').any(|label| label == service)
}

/// `<group>/…/<project>/-/merge_requests/12`, `issues`, `issues/incident` or
/// `work_items`, on any host and at any depth. What is below `/groups/` is
/// the group's own, not a project's.
fn gitlab(path: &[&str]) -> Option<Found> {
    let dash = path.iter().position(|segment| *segment == "-")?;
    let (project, rest) = (&path[..dash], &path[dash + 1..]);
    if project.len() < 2 || project[0] == "groups" {
        return None;
    }
    let (kind, mark, page, iid) = match rest {
        ["merge_requests", iid, ..] => (PULL_REQUEST, '!', "merge_requests", iid),
        ["issues", "incident", iid, ..] | ["issues", iid, ..] => (ISSUE, '#', "issues", iid),
        ["work_items", iid, ..] => (ISSUE, '#', "work_items", iid),
        _ => return None,
    };
    let iid = number(iid)?;
    let scope = project.join("/");
    Some(Found {
        kind,
        provider: "gitlab".into(),
        key: iid.to_string(),
        label: format!("{mark}{iid}"),
        path: format!("/{scope}/-/{page}/{iid}"),
        scope,
    })
}

/// `linear.app/<workspace>/issue/ENG-123/<title>`.
fn linear(host: &str, path: &[&str]) -> Option<Found> {
    let ("linear.app", [workspace, "issue", key, ..]) = (host, path) else {
        return None;
    };
    let key = ticket_key(key)?;
    Some(Found {
        kind: ISSUE,
        provider: "linear".into(),
        scope: workspace.to_string(),
        label: key.clone(),
        path: format!("/{workspace}/issue/{key}"),
        key,
    })
}

/// `SHOP-7`, as Jira and Linear write it.
fn ticket_key(segment: &str) -> Option<String> {
    let (project, n) = segment.rsplit_once('-')?;
    let project = project.to_ascii_uppercase();
    let valid = project.starts_with(|c: char| c.is_ascii_uppercase())
        && project
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    let n = number(n)?;
    valid.then(|| format!("{project}-{n}"))
}

/// The path a self-hosted service is mounted below, for the scope: two on
/// one host are two. Empty at the root.
fn mount(base: &[&str]) -> String {
    base.iter().map(|segment| format!("{segment}/")).collect()
}

/// `<any path>/projects/<KEY>/repos/<name>/pull-requests/12` of a self-hosted
/// Bitbucket, and the same below `/users/<name>/`.
fn bitbucket_server(path: &[&str]) -> Option<Found> {
    // The whole route: the path it is mounted below can have these words too.
    let at = path.windows(6).position(|part| {
        matches!(
            part,
            ["projects" | "users", _, "repos", _, "pull-requests", _]
        )
    })?;
    let (base, rest) = path.split_at(at);
    let [
        holder @ ("projects" | "users"),
        owner,
        _,
        name,
        "pull-requests",
        n,
        ..,
    ] = rest
    else {
        return None;
    };
    let n = number(n)?;
    let mount = mount(base);
    // A person's repositories are not those of a project with their name.
    let person = if *holder == "users" { "~" } else { "" };
    Some(Found {
        kind: PULL_REQUEST,
        provider: "bitbucket".into(),
        scope: format!("{mount}{person}{owner}/{name}"),
        key: n.to_string(),
        label: format!("#{n}"),
        path: format!("/{mount}{holder}/{owner}/repos/{name}/pull-requests/{n}"),
    })
}

/// `<any path>/browse/SHOP-7` on every host. On Atlassian's also
/// `/jira/software/c/projects/SHOP/issues/SHOP-7`, and an issue opened over a
/// board (`?selectedIssue=SHOP-7`): the same one, so the same address.
fn jira(host: &str, path: &[&str], page: &Url) -> Option<Found> {
    let (base, key) = match path {
        // Below `repos` it is a file of a self-hosted Bitbucket.
        [base @ .., "browse", key] if !base.contains(&"repos") => (base, ticket_key(key)?),
        _ if host.ends_with(".atlassian.net") => {
            let listed = match path {
                ["jira", .., "issues", key] => ticket_key(key),
                _ => None,
            };
            let selected = || {
                let (_, key) = page
                    .query_pairs()
                    .find(|(name, _)| name == "selectedIssue")?;
                ticket_key(&key)
            };
            (&[][..], listed.or_else(selected)?)
        }
        _ => return None,
    };
    let mount = mount(base);
    Some(Found {
        kind: ISSUE,
        provider: "jira".into(),
        scope: format!("{mount}{}", key.rsplit_once('-')?.0),
        label: key.clone(),
        path: format!("/{mount}browse/{key}"),
        key,
    })
}

/// `<owner>/<name>/<page>/7` on GitHub, Forgejo, Gitea and Bitbucket.
/// Another service can name its own host for the shared issues path.
fn forge(host: &str, path: &[&str], provider: Option<&str>) -> Option<Found> {
    let [owner, name, page, n, ..] = path else {
        return None;
    };
    let n = number(n)?;
    let forgejo = if provider == Some("gitea") || named(host, "gitea") {
        "gitea"
    } else {
        "forgejo"
    };
    let on_github =
        provider == Some("github") || named(host, "github") || host.ends_with(".ghe.com");
    let (kind, provider) = match *page {
        "pull" => (PULL_REQUEST, "github"),
        // On GitHub that is the list of them.
        "pulls" if !on_github => (PULL_REQUEST, forgejo),
        "pull-requests" => (PULL_REQUEST, "bitbucket"),
        "issues" => (
            ISSUE,
            match provider {
                _ if named(host, "github") || host.ends_with(".ghe.com") => "github",
                _ if named(host, "bitbucket") => "bitbucket",
                _ if host == "codeberg.org" || named(host, "forgejo") => "forgejo",
                _ if named(host, "gitea") => "gitea",
                Some("github") => "github",
                Some("bitbucket") => "bitbucket",
                Some("forgejo" | "gitea") => forgejo,
                Some(service) if host.split('.').next() == Some(service) => service,
                _ => return None,
            },
        ),
        _ => return None,
    };
    let scope = format!("{owner}/{name}");
    Some(Found {
        kind,
        provider: provider.into(),
        key: n.to_string(),
        label: format!("#{n}"),
        path: format!("/{scope}/{page}/{n}"),
        scope,
    })
}
