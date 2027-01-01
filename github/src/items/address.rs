//! Where an item is, by its id.

use iii_sdk::errors::Error;

use super::format::{Kind, Problem};
use super::me::{Host, hosts, learn};
use super::problems::invalid;
use crate::config::Config;
use crate::reads::gh::Repo;
use crate::repo::is_name;

/// Host, repository and number of an id, as they are written there.
pub(super) fn address(item: &str) -> Option<(&str, Repo, u64)> {
    let (_, address) = item
        .split_once(':')
        .filter(|(kind, _)| matches!(*kind, "pull_request" | "issue"))?;
    let (address, number) = address.split_once('#')?;
    let mut parts = address.split('/');
    let (name, owner, repo) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || !is_name(owner) || !is_name(repo) {
        return None;
    }
    // GitHub takes no larger one.
    let number = number.parse::<u32>().ok().filter(|n| *n > 0)?;
    let repo = Repo {
        host: None,
        owner: owner.to_string(),
        name: repo.to_string(),
    };
    Some((name, repo, number.into()))
}

/// The same with the host that it is on. Which host a worker calls is never up
/// to a text: it is one of `hosts`.
fn place(item: &str, hosts: &[Host]) -> Option<(Host, Repo, u64)> {
    let (name, repo, number) = address(item)?;
    let host = hosts.iter().find(|host| host.is_called(name))?.clone();
    let repo = Repo {
        host: host.told.clone(),
        ..repo
    };
    Some((host, repo, number))
}

pub(super) async fn find(cfg: &Config, id: &str) -> Result<(Host, Repo, u64), Error> {
    let (mut hosts, unnamed) = hosts(cfg).await;
    let mut found = place(id, &hosts);
    if found.is_none() && address(id).is_some() {
        // By the name that a listed host gives itself.
        learn(cfg, &mut hosts).await;
        found = place(id, &hosts);
    }
    found.ok_or_else(|| match unnamed {
        // It may be on gh's own host, which did not say its name.
        Some(e) if address(id).is_some() => {
            Problem::of(cfg, &Host::unnamed().asked(None), &e, None).into_error()
        }
        _ => invalid(
            "This is not the `id` of an item on a host this worker reads. A list gives them, such as pull_request:github.com/acme/shop#482.",
        ),
    })
}

/// [`find`] for what only a pull request has.
pub(super) async fn find_pull(cfg: &Config, id: &str) -> Result<(Host, Repo, u64), Error> {
    let found = find(cfg, id).await?;
    if id.split(':').next() != Some(Kind::PullRequest.name()) {
        return Err(invalid(
            "Only a pull request has files and reports, and this is an issue.",
        ));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_reaches_only_a_host_that_is_read() {
        let hosts = || {
            vec![
                Host {
                    told: None,
                    name: Some("github.com".into()),
                },
                Host {
                    told: Some("ghe.example.com".into()),
                    name: None,
                },
            ]
        };
        let hosts = hosts();
        let at = |id: &str| place(id, &hosts);
        let (host, repo, number) = at("pull_request:github.com/acme/shop#482").unwrap();
        assert_eq!((host.told, repo.full().as_str()), (None, "acme/shop"));
        assert_eq!(number, 482);
        let (_, repo, _) = at("issue:ghe.example.com/acme/shop#7").unwrap();
        assert_eq!(repo.full(), "ghe.example.com/acme/shop");
        for wrong in [
            "",
            "pull_request:evil.test/acme/shop#1",
            "pull_request:github.com:8443/acme/shop#1",
            "pull_request:github.com/acme/shop",
            "pull_request:github.com/acme/shop#0",
            "pull_request:github.com/acme/shop#-1",
            "pull_request:github.com/acme/shop/x#1",
            "pull_request:github.com/acme/..#1",
            "pull_request:github.com/-R/shop#1",
            "commit:github.com/acme/shop#1",
            "https://github.com/acme/shop/pull/1",
        ] {
            assert!(at(wrong).is_none(), "{wrong}");
        }
    }
}
