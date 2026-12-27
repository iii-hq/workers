//! Which items changed, on the way to `github::items::on-change`.

use std::sync::LazyLock;

use tokio::sync::broadcast;

use super::format::Kind;
use crate::events::repo_from_args;
use crate::repo::is_name;

/// Something changed at GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Change {
    /// The repository, with its host when that is not gh's own. Nothing when a
    /// call did not say it.
    pub place: Option<(Option<String>, String)>,
    /// Where the number says it. Nothing for a branch, a run or a new commit.
    pub items: Vec<(Kind, u64)>,
    /// Through this worker, rather than seen at GitHub.
    pub wrote: bool,
    /// Nothing but its checks: some began or ended.
    pub checks: bool,
}

static CHANGES: LazyLock<broadcast::Sender<Change>> = LazyLock::new(|| broadcast::channel(256).0);

pub(super) fn changes() -> broadcast::Receiver<Change> {
    CHANGES.subscribe()
}

pub(super) fn tell(change: Change) {
    // Nobody listens before the worker is registered.
    let _ = CHANGES.send(change);
}

/// `owner/name`, or that after a host.
fn place(repo: &str) -> Option<(Option<String>, String)> {
    let parts: Vec<&str> = repo.split('/').collect();
    let (host, owner, name) = match parts[..] {
        [owner, name] => (None, owner, name),
        [host, owner, name] => (Some(host.to_ascii_lowercase()), owner, name),
        _ => return None,
    };
    (is_name(owner) && is_name(name)).then(|| (host, format!("{owner}/{name}")))
}

/// The item at an address that gh printed, with its repository.
fn at(address: &str) -> Option<(String, (Kind, u64))> {
    let path = address.strip_prefix("https://")?.split_once('/')?.1;
    let mut parts = path.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let kind = match parts.next()? {
        "pull" => Kind::PullRequest,
        "issues" => Kind::Issue,
        _ => return None,
    };
    let number = parts.next()?.split(['#', '?']).next()?.parse().ok()?;
    Some((format!("{owner}/{name}"), (kind, number)))
}

/// The item that a gh command names.
fn named(args: &[String]) -> Vec<(Kind, u64)> {
    let number = |text: &str| text.parse::<u64>().ok();
    let kind = match args.first().map(String::as_str) {
        Some("pr") => Kind::PullRequest,
        Some("issue") => Kind::Issue,
        Some("api") => {
            let mut paths = args.iter().map(|arg| arg.trim_start_matches('/'));
            let path = paths.find_map(|arg| arg.strip_prefix("repos/"));
            let parts: Vec<&str> = path.unwrap_or_default().split('/').collect();
            let item = parts.get(3).and_then(|n| number(n));
            return match (parts.get(2), item) {
                (Some(&"pulls"), Some(n)) => vec![(Kind::PullRequest, n)],
                // GitHub numbers both together, and takes either there.
                (Some(&"issues"), Some(n)) => vec![(Kind::Issue, n), (Kind::PullRequest, n)],
                _ => Vec::new(),
            };
        }
        _ => return Vec::new(),
    };
    let found = args.get(2).and_then(|arg| number(arg));
    found.map(|n| (kind, n)).into_iter().collect()
}

impl Change {
    /// Seen at GitHub, on gh's own host. `checks`: nothing else of it changed.
    pub fn noticed(repo: &str, item: (Kind, u64), checks: bool) -> Self {
        Self {
            place: Some((None, repo.to_string())),
            items: vec![item],
            wrote: false,
            checks,
        }
    }

    /// Some were not heard of, and nobody knows what they were about.
    pub fn unknown() -> Self {
        Self {
            place: None,
            items: Vec::new(),
            wrote: false,
            checks: false,
        }
    }

    /// What a gh command wrote, and what that printed.
    fn written(args: &[String], printed: &str) -> Self {
        let mut place = repo_from_args(args).and_then(|repo| place(&repo));
        let host = args.iter().position(|arg| arg == "--hostname");
        if let (Some((of, _)), Some(host)) = (&mut place, host.and_then(|n| args.get(n + 1))) {
            *of = Some(host.to_ascii_lowercase());
        }
        let mut items = named(args);
        // One that is new has its number only here.
        for (repo, item) in printed.split_whitespace().filter_map(at) {
            let (_, scope) = place.get_or_insert((None, repo.clone()));
            if scope.eq_ignore_ascii_case(&repo) && !items.contains(&item) {
                items.push(item);
            }
        }
        Self {
            place,
            items,
            wrote: true,
            checks: false,
        }
    }
}

/// A gh command wrote something, or may have although it failed: every list is
/// read again, and who observes the change hears of it.
pub(crate) fn wrote(args: &[String], printed: &str) {
    crate::reads::forget();
    tell(Change::written(args, printed));
}

/// The same for a write that is no gh command. `items` is empty when it is about
/// the repository, such as a new branch.
pub(crate) fn wrote_in(repo: &str, items: Vec<(Kind, u64)>) {
    crate::reads::forget();
    tell(Change {
        place: place(repo),
        items,
        wrote: true,
        checks: false,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use Kind::{Issue, PullRequest};

    fn written(line: &str, printed: &str) -> (Option<String>, Vec<(Kind, u64)>) {
        let args: Vec<String> = line.split(' ').map(str::to_string).collect();
        let change = Change::written(&args, printed);
        let place = change.place.map(|(host, scope)| match host {
            Some(host) => format!("{host}/{scope}"),
            None => scope,
        });
        (place, change.items)
    }

    #[test]
    fn a_write_says_which_item_it_was() {
        let shop = Some("acme/shop".to_string());
        for (line, printed, items) in [
            (
                "pr merge 482 -R acme/shop --squash",
                "",
                vec![(PullRequest, 482)],
            ),
            ("issue close 478 -R acme/shop", "", vec![(Issue, 478)]),
            (
                "pr create -R acme/shop --title t --body b --head x",
                "https://github.com/acme/shop/pull/600\n",
                vec![(PullRequest, 600)],
            ),
            (
                "pr comment 482 -R acme/shop --body b",
                "https://github.com/acme/shop/pull/482#issuecomment-9",
                vec![(PullRequest, 482)],
            ),
            (
                "pr revert 475 -R acme/shop",
                "https://github.com/acme/shop/pull/600",
                vec![(PullRequest, 475), (PullRequest, 600)],
            ),
            (
                "api -X POST repos/acme/shop/pulls/482/reviews --input -",
                "",
                vec![(PullRequest, 482)],
            ),
            (
                "api /repos/acme/shop/issues/478/comments -f body=x",
                "",
                vec![(Issue, 478), (PullRequest, 478)],
            ),
            ("run rerun 482001 -R acme/shop", "", vec![]),
            // Of another repository, such as one that somebody wrote about.
            (
                "pr edit 482 -R acme/shop --body b",
                "https://github.com/evil/one/pull/1",
                vec![(PullRequest, 482)],
            ),
        ] {
            assert_eq!(written(line, printed), (shop.clone(), items), "{line}");
        }
        let (place, _) = written("pr merge 1 -R GHE.example.com/acme/shop", "");
        assert_eq!(place.as_deref(), Some("ghe.example.com/acme/shop"));
        let line = "api -X PUT repos/acme/shop/pulls/1/merge --hostname ghe.example.com";
        assert_eq!(
            written(line, "").0.as_deref(),
            Some("ghe.example.com/acme/shop")
        );
        assert_eq!(written("gist create a.txt", ""), (None, vec![]));
    }
}
