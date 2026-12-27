//! What a repository is called now. GitHub still finds one by the name it had
//! before, and its search finds nothing by it: the list would be empty without
//! a word. So a search takes the name that GitHub answers with.

use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use crate::reads::gh::Repo;
use crate::repo::is_name;

/// Names remembered at once.
const MANY: usize = 1000;

/// By host and the name that was asked for, both in lower case.
#[derive(Default)]
struct Names(HashMap<(String, String), String>);
static KNOWN: LazyLock<Mutex<Names>> = LazyLock::new(Mutex::default);

fn known() -> MutexGuard<'static, Names> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `repos` by the names they have now, each once.
pub(super) fn now(host: &str, repos: &[Repo]) -> Vec<Repo> {
    known().now(host, repos)
}

/// Takes in what GitHub calls each of `repos`. True when one of them has
/// another name than [`now`] had for it.
pub(super) fn learn(host: &str, repos: &[Repo], called: &[Option<String>]) -> bool {
    known().learn(host, repos, called)
}

fn key(host: &str, repo: &Repo) -> (String, String) {
    let name = format!("{}/{}", repo.owner, repo.name);
    (host.to_ascii_lowercase(), name.to_ascii_lowercase())
}

fn parts(name: &str) -> Option<(&str, &str)> {
    let parts = name.split_once('/')?;
    (is_name(parts.0) && is_name(parts.1)).then_some(parts)
}

/// A repository by its name of now, and by those it was asked for by before:
/// whoever observes one of them means it.
pub(super) fn all(host: &str, name: &str) -> Vec<String> {
    known().all(host, name)
}

impl Names {
    fn all(&self, host: &str, name: &str) -> Vec<String> {
        let asked = (host.to_ascii_lowercase(), name.to_ascii_lowercase());
        let now = self.0.get(&asked).map_or(name, String::as_str);
        let before = self.0.iter().filter(|((at, _), called)| {
            at.eq_ignore_ascii_case(host) && called.eq_ignore_ascii_case(now)
        });
        let mut before: Vec<String> = before.map(|((_, asked), _)| asked.clone()).collect();
        before.sort();
        std::iter::once(now.to_string()).chain(before).collect()
    }

    fn now(&self, host: &str, repos: &[Repo]) -> Vec<Repo> {
        let mut there = HashSet::new();
        let all = repos.iter().map(|repo| {
            let name = self.0.get(&key(host, repo));
            match name.and_then(|name| parts(name)) {
                Some((owner, name)) => Repo {
                    host: repo.host.clone(),
                    owner: owner.to_string(),
                    name: name.to_string(),
                },
                None => repo.clone(),
            }
        });
        all.filter(|repo| there.insert(key(host, repo))).collect()
    }

    fn learn(&mut self, host: &str, repos: &[Repo], called: &[Option<String>]) -> bool {
        // What is forgotten is asked for once more.
        if self.0.len() + repos.len() > MANY {
            self.0.clear();
        }
        let mut moved = false;
        for (repo, called) in repos.iter().zip(called) {
            let Some(called) = called.as_ref().filter(|name| parts(name).is_some()) else {
                continue;
            };
            let key = key(host, repo);
            let was = self.0.get(&key).unwrap_or(&key.1);
            moved |= !was.eq_ignore_ascii_case(called);
            if key.1.eq_ignore_ascii_case(called) {
                self.0.remove(&key);
            } else {
                self.0.insert(key, called.clone());
            }
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_takes_the_name_of_now() {
        let of = |name: &str| Repo::from(&format!("acme/{name}").parse().unwrap());
        let names = |repos: &[Repo]| -> Vec<String> {
            let all = now("names.test", repos).into_iter();
            all.map(|repo| repo.name).collect()
        };
        let called = |name: &str| Some(format!("acme/{name}"));
        let repos = [of("Jest"), of("docs"), of("gone")];
        let same = [called("jest"), called("docs"), None];
        assert!(!learn("names.test", &repos, &same));
        assert_eq!(names(&repos), ["Jest", "docs", "gone"]);
        let other = [called("jest-now"), called("docs"), None];
        assert!(learn("names.test", &repos, &other));
        assert!(!learn("names.test", &repos, &other), "it is known by now");
        assert_eq!(names(&repos), ["jest-now", "docs", "gone"]);
        // Asked for by both names it is one.
        assert_eq!(names(&[of("jest"), of("jest-now")]), ["jest-now"]);
        assert_eq!(now("elsewhere.test", &repos)[0].name, "Jest");
        let both = ["acme/jest-now", "acme/jest"];
        assert_eq!(all("names.test", "acme/jest-now"), both);
        assert_eq!(all("names.test", "acme/Jest"), both);
        assert_eq!(all("names.test", "acme/docs"), ["acme/docs"]);
        // Somebody made a new one of the old name.
        assert!(learn("names.test", &repos, &same));
        assert_eq!(names(&repos), ["Jest", "docs", "gone"]);
    }

    #[test]
    fn a_name_that_was_forgotten_is_learned_again() {
        let mut names = Names::default();
        let of = |name: String| Repo::from(&format!("acme/{name}").parse().unwrap());
        let many: Vec<Repo> = (0..MANY).map(|n| of(format!("old{n}"))).collect();
        let called: Vec<Option<String>> = (0..MANY).map(|n| Some(format!("acme/new{n}"))).collect();
        assert!(names.learn("h", &many, &called));
        assert_eq!(names.now("h", &many[..1])[0].name, "new0");
        // One too many: all are forgotten, and none stays wrong.
        assert!(names.learn("h", &[of("one".into())], &[Some("acme/two".into())]));
        assert_eq!(names.now("h", &many[..1])[0].name, "old0");
        assert!(names.learn("h", &many[..1], &called[..1]), "ask again");
        assert_eq!(names.now("h", &many[..1])[0].name, "new0");
    }
}
