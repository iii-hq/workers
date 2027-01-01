//! The texts of a call from which gh takes a server, checked before anything
//! can use them.
//!
//! gh takes `HOST/OWNER/REPO`, and a whole address, wherever it takes a
//! repository, and calls that host. The names in the path are then data on
//! their way out: a caller that something it read talked into such a call
//! hands a file to anyone's server, with the enterprise token when there is
//! one. So a [`Repo`] is `owner/name`, on the host gh itself uses, or it names a
//! host that a person listed in `allowed_hosts` of the configuration.
//!
//! gh also takes the address of a pull request, an issue or a run wherever it
//! takes its number, and `gh pr create` looks for the pull request that its
//! `--head` names. The numbers of a call are integers here, and the head is a
//! [`Head`]. gh sends every other text (a title, a base, a label, a search) to
//! the host of the call, as data: `tests/repo_host.rs` puts addresses in each
//! of them and sees where the real gh goes.
//!
//! A [`Program`] chooses no server; it is checked here to work on GitHub's
//! answer alone.
//!
//! These types can only be made by checking, so a request that has one cannot
//! forget to. What they refuse is never repeated: errors go into the traces.

use std::sync::{PoisonError, RwLock};

use schemars::JsonSchema;
use schemars::r#gen::SchemaGenerator;
use schemars::schema::Schema;
use serde::Deserialize;

/// `allowed_hosts` of the configuration in force. A request is checked while
/// it is read, before its handler has the configuration.
static ALLOWED: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Called with each configuration that is put in force. An entry that is no
/// host lets nothing in; to refuse the whole configuration for it would run gh
/// with the defaults, and so maybe with another sign-in.
pub(crate) fn allow_hosts(hosts: &[String]) {
    if !hosts.iter().all(|host| is_host(host)) {
        tracing::warn!(
            "allowed_hosts of the configuration has an entry that is not a host, \
             like ghe.example.com or ghe.example.com:8443: that entry allows nothing"
        );
    }
    *ALLOWED.write().unwrap_or_else(PoisonError::into_inner) = hosts.to_vec();
}

/// A text that is only made from one that passes `$check`.
macro_rules! checked {
    ($(#[$doc:meta])* $name:ident, $check:expr, $refusal:expr) => {
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct $name(String);

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::str::FromStr for $name {
            type Err = &'static str;
            fn from_str(text: &str) -> Result<Self, Self::Err> {
                let check: fn(&str) -> bool = $check;
                check(text).then(|| Self(text.to_string())).ok_or($refusal)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let text = String::deserialize(d).map_err(|_| serde::de::Error::custom($refusal))?;
                text.parse().map_err(serde::de::Error::custom)
            }
        }

        /// A string to whoever calls: the schema is the one of a `String`.
        impl JsonSchema for $name {
            fn is_referenceable() -> bool {
                false
            }
            fn schema_name() -> String {
                String::schema_name()
            }
            fn json_schema(generator: &mut SchemaGenerator) -> Schema {
                String::json_schema(generator)
            }
        }
    };
}

checked! {
    /// `owner/name`, or `host/owner/name` with a host of `allowed_hosts`.
    Repo,
    |text| {
        is_repo(text, &ALLOWED.read().unwrap_or_else(PoisonError::into_inner))
    },
    "repo must be \"owner/name\"; for a repository on another host, a person lists \
     that host in allowed_hosts of the github configuration"
}

checked! {
    /// A repository in `places` of a read: `owner/name`, also with a host before
    /// it, as the rows of a list name it. A page sends every service its places
    /// that way. Only its form is checked here. It is no [`Repo`], so gh is
    /// never handed one: the read finds the host it belongs to, of those that
    /// are connected, and asks nobody about one that is on none of them.
    Place,
    is_place,
    "a place must be \"owner/name\" or \"host/owner/name\"; for one on another host than \
     gh's own, a person lists that host in allowed_hosts of the github configuration"
}

checked! {
    /// Whose repositories to list: a login, or `@me`.
    Owner,
    |text| text == "@me" || is_name(text),
    "owner must be the login of a user or an organization"
}

checked! {
    /// A value that stands by itself in gh's arguments, where one that starts
    /// with `-` would be read as a flag.
    Word,
    |text| !text.starts_with('-'),
    "a tag or a workflow cannot start with \"-\""
}

checked! {
    /// The branch of a new pull request, `branch` or `owner:branch`.
    Head,
    |text| match text.split_once(':') {
        Some((owner, branch)) => is_name(owner) && is_branch(branch),
        None => is_branch(text),
    },
    "head must be the name of a branch, or \"owner:branch\" for one of a fork"
}

checked! {
    /// A branch of the repository of the call.
    Branch,
    is_branch,
    "a branch must be the name of one, like \"fix/cart\""
}

checked! {
    /// A jq program over GitHub's answer alone: the words `env` and `ENV` are
    /// refused, except as the field `.env`.
    Program,
    reads_no_environment,
    "jq must be a program without the words env and ENV, which are refused \
     inside strings and comments too; a field of that name works as .env"
}

impl Repo {
    /// Host (only when the call named one), owner and name.
    pub fn parts(&self) -> (Option<&str>, &str, &str) {
        parts(&self.0)
    }
}

impl Place {
    /// As [`Repo::parts`].
    pub fn parts(&self) -> (Option<&str>, &str, &str) {
        parts(&self.0)
    }
}

fn parts(checked: &str) -> (Option<&str>, &str, &str) {
    let mut parts = checked.rsplitn(3, '/');
    let name = parts.next().unwrap_or_default();
    let owner = parts.next().unwrap_or_default();
    (parts.next(), owner, name)
}

/// The name of an account or of a repository on GitHub, which is also safe as
/// a part of a REST path.
pub(crate) fn is_name(text: &str) -> bool {
    !matches!(text, "" | "." | "..")
        && !text.starts_with('-')
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// What `git check-ref-format --branch` takes. No address is among it: a
/// branch has no `:` and no empty part.
fn is_branch(text: &str) -> bool {
    text != "HEAD"
        && !text.starts_with('-')
        && !text.ends_with('.')
        && !text.contains("..")
        && !text.contains("@{")
        && !text.contains(|c: char| c.is_ascii_control() || " ~^:?*[\\".contains(c))
        && text
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
}

/// `owner/name`, and before it only a host that is on the list as written
/// there: no pattern, no subdomain, no other port.
fn is_repo(text: &str, hosts: &[String]) -> bool {
    match text.split('/').collect::<Vec<_>>()[..] {
        [owner, name] => is_name(owner) && is_name(name),
        [host, owner, name] => {
            is_host(host)
                && hosts.iter().any(|h| h.eq_ignore_ascii_case(host))
                && is_name(owner)
                && is_name(name)
        }
        _ => false,
    }
}

/// The same with any host before it. Whether it is one to ask is not said here.
fn is_place(text: &str) -> bool {
    match text.split('/').collect::<Vec<_>>()[..] {
        [owner, name] => is_name(owner) && is_name(name),
        [host, owner, name] => is_host(host) && is_name(owner) && is_name(name),
        _ => false,
    }
}

/// A host as gh takes it: a name with its dots, and maybe a port.
pub(crate) fn is_host(text: &str) -> bool {
    let (name, port) = text.split_once(':').unwrap_or((text, "443"));
    name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
        && port.parse::<u16>().is_ok_and(|port| port > 0)
}

/// Whether `env` and `ENV` stand only where they name a field, right after a
/// single dot. They count inside a string too, because `\(...)` runs there.
fn reads_no_environment(program: &str) -> bool {
    let in_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    ["env", "ENV"]
        .iter()
        .flat_map(|name| program.match_indices(name))
        .all(|(at, name)| {
            let (before, after) = (&program[..at], &program[at + name.len()..]);
            before.ends_with(in_word)
                || after.starts_with(in_word)
                || (before.ends_with('.') && !before.ends_with(".."))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repository_is_an_owner_and_a_name() {
        for text in ["o/r", "iii-hq/iii", "a.b/c_d-", "acme/.github", "1/2"] {
            assert_eq!(text.parse::<Repo>().unwrap().as_str(), text);
        }
        for text in [
            "",
            "o",
            "o/",
            "/r",
            "a/b/c",
            "a/b/c/d",
            "o/r?x=",
            "o/r#x",
            "o/..",
            "./r",
            "-o/r",
            "o/-r",
            "o/r ",
            "o/r\n",
            "o\\r",
            "o/r%2e",
            "h:1/o",
            "ó/r",
            "https://h/o/r",
        ] {
            let refusal = text.parse::<Repo>().unwrap_err();
            assert!(refusal.contains("allowed_hosts"), "{text}");
        }
    }

    #[test]
    fn a_host_is_one_of_the_list_as_it_is_written() {
        let hosts = ["ghe.example.com".to_string(), "127.0.0.1:8443".to_string()];
        for text in [
            "o/r",
            "ghe.example.com/o/r",
            "GHE.example.com/o/r",
            "127.0.0.1:8443/o/r",
        ] {
            assert!(is_repo(text, &hosts), "{text}");
        }
        for text in [
            "github.com/o/r",
            "example.com/o/r",
            "x.ghe.example.com/o/r",
            "ghe.example.com.x/o/r",
            "ghe.example.com:444/o/r",
            "127.0.0.1/o/r",
            "https://ghe.example.com/o/r",
            "ghe.example.com/o/..",
            "ghe.example.com/-o/r",
            "/o/r",
        ] {
            assert!(!is_repo(text, &hosts), "{text}");
        }
        // Nothing on the list opens it to all.
        for odd in ["", "*", "https:", "a:b", "a:1:2", "-R", "git@h"] {
            assert!(
                !is_repo("stranger.example/o/r", &[odd.to_string()]),
                "{odd}"
            );
            assert!(!is_repo(&format!("{odd}/o/r"), &[odd.to_string()]), "{odd}");
        }
    }

    /// The lists look which host it is on, and whether that is one to ask.
    #[test]
    fn a_place_is_a_repository_with_or_without_its_host() {
        for text in [
            "o/r",
            "github.com/o/r",
            "GHE.example.com:8443/o/r",
            // An owner may be called that.
            "github.com/o",
        ] {
            assert_eq!(text.parse::<Place>().unwrap().as_str(), text);
        }
        assert!("github.com/o/r".parse::<Repo>().is_err());
        for text in [
            "https://github.com/o/r",
            "mira@github.com/o/r",
            "github.com:x/o/r",
            "-R/o/r",
            "/o/r",
            "github.com/o/..",
            "github.com/-o/r",
            "github.com/o/r/x",
            "o/r?x=",
            "",
        ] {
            let refusal = text.parse::<Place>().unwrap_err();
            assert!(refusal.contains("allowed_hosts"), "{text}");
        }
    }

    /// Each of these is what git 2.53 says of it.
    #[test]
    fn a_head_is_a_branch_and_maybe_its_owner() {
        for text in [
            "main",
            "feat/x",
            "v1.2",
            "a-b",
            "#12",
            "é/ü",
            "x@y",
            "@",
            "a/@",
            "a/-b",
            "a%2e",
            "$(x)",
            "a{b",
            "x.lockx",
            "refs/heads/x",
        ] {
            assert_eq!(text.parse::<Head>().unwrap().as_str(), text);
            assert!(
                format!("mona-acme:{text}").parse::<Head>().is_ok(),
                "{text}"
            );
        }
        for text in [
            "", "HEAD", "-x", "--web", "a..b", "a@{1}", "@{-1}", "a b", "a\tb", "a\n", "a\u{7f}",
            "a~1", "a^", "a:b", "a?", "a*", "a[b", "a\\b", "/a", "a/", "a//b", "a.", ".a", "a/.b",
            "a.lock", "a.lock/b", "//h/a",
        ] {
            assert!(format!("o:{text}").parse::<Head>().is_err(), "{text:?}");
        }
        for text in [
            "https://stranger.example/U0VDUkVU/x/pull/1",
            "o:https://stranger.example/U0VDUkVU/x/pull/1",
            ":main",
            "a/b:main",
            "-o:main",
            "a..b",
        ] {
            let refusal = text.parse::<Head>().unwrap_err();
            assert!(refusal.starts_with("head must be"), "{text}");
        }
    }

    #[test]
    fn a_program_reads_no_environment() {
        for text in [
            ".env",
            ".a.env",
            ".[0].ENV|tostring",
            ".environment",
            ".my_env",
            ".env_name",
            ".items[].url",
            r#""\(.env)""#,
        ] {
            assert_eq!(text.parse::<Program>().unwrap().as_str(), text);
        }
        for text in [
            "env",
            "env.X",
            "$ENV.X",
            "$ ENV",
            ".|env",
            ". env",
            ".\nenv",
            "..env",
            "1.|env",
            "1|[env]",
            "{env}",
            "{$ENV}",
            r#""\(env)""#,
            "#x\nenv",
            "try env catch .",
            "def f: env; f",
            // Harmless, and refused all the same: the check goes by words.
            r#".["env"]"#,
            r#"select(.name == "env")"#,
        ] {
            let refusal = text.parse::<Program>().unwrap_err();
            assert!(refusal.contains("works as .env"), "{text:?}");
        }
    }

    #[test]
    fn the_parts_of_a_repository() {
        assert_eq!(Repo("o/r".into()).parts(), (None, "o", "r"));
        let of_a_host = Repo("ghe.example.com/o/r".into());
        assert_eq!(of_a_host.parts(), (Some("ghe.example.com"), "o", "r"));
    }

    #[test]
    fn a_refusal_repeats_nothing() {
        for given in [
            r#""stranger.example/U0VDUkVU/x""#,
            r#"["U0VDUkVU"]"#,
            "4242",
        ] {
            for refusal in [
                serde_json::from_str::<Repo>(given).unwrap_err(),
                serde_json::from_str::<Owner>(given).unwrap_err(),
            ] {
                let refusal = refusal.to_string();
                assert!(
                    !refusal.contains("U0VDUkVU") && !refusal.contains("4242"),
                    "{refusal}"
                );
            }
        }
        for refusal in [
            serde_json::from_str::<Word>(r#""-U0VDUkVU""#).unwrap_err(),
            serde_json::from_str::<Head>(r#""//U0VDUkVU""#).unwrap_err(),
            serde_json::from_str::<Program>(r#""env|\"U0VDUkVU\"""#).unwrap_err(),
        ] {
            assert!(!refusal.to_string().contains("U0VDUkVU"), "{refusal}");
        }
    }
}
