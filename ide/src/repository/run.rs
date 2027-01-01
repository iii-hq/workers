//! One clone: git fetches, the files are counted, then git writes them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::account::in_its_words;
use super::address::Address;
use super::failure::{Failure, Reason};
use super::follow::{Ended, Follow, Note, Stopped, Tell};
use super::guard::{Guard, Through, is_here};
use super::hosts;
use super::lines::ADDRESS;
use super::place::Made;
use super::progress::{Stage, step};
use super::redirect::{HOPS, next, refused};
use super::relay::Relay;
use super::text::shown;
use crate::config::ShellConfig;
use crate::worktree::git::At;

/// So many submodules are named.
const NAMED: usize = 100;
/// So much of a file's name is read, and so much of one is shown.
const NAME: usize = 1024;
const SHOWN: usize = 250;

/// What came with the repository.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct Found {
    /// The branch that is checked out, for people to read: characters nobody
    /// sees are replaced in it, as in the names below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// It has no commit yet.
    pub empty: bool,
    /// How many files it has.
    #[serde(default)]
    pub files: u64,
    /// The folders of repositories inside it, up to 100. They are not fetched:
    /// this repository chooses their addresses.
    pub submodules: Vec<String>,
    /// How many there are.
    pub submodule_count: u64,
    /// How many files are placeholders, as Git LFS downloads nothing here.
    /// Left out when git is too old to tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholders: Option<u64>,
    /// The server led to another address on the same host: the repository has
    /// a new name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_to: Option<String>,
    /// This computer's login could not see it over https, but its ssh key can:
    /// the repository's address is the one for ssh.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub over_ssh: bool,
}

pub struct Job<'a> {
    pub address: &'a Address,
    /// The empty folder to fill.
    pub made: &'a Made,
    /// Older versions of files come when they are needed.
    pub older_files_later: bool,
    pub cfg: &'a ShellConfig,
    pub through: Option<&'a Through>,
}

pub async fn run(
    job: &Job<'_>,
    relay: Option<Relay>,
    tell: &Tell<'_>,
    note: &Note<'_>,
    stop: &mut Stopped,
) -> Result<Found, Failure> {
    let at = At {
        dir: &job.made.place,
        cfg: job.cfg,
    };
    let mut follow = Follow::new(&job.made.place, job.cfg, stop, note);
    let through = relay.as_ref().map(|relay| &relay.through);
    let fetched = fetch(job, through.or(job.through), at, &mut follow, tell).await;
    let mut renamed_to = None;
    // However it ended, and before anything else runs here.
    let from = match relay {
        Some(relay) => {
            relay.open.close().await;
            renamed_to = relay.renamed_to;
            fetched.map_err(|failure| in_its_words(failure, &relay.login))?
        }
        None => fetched?,
    };

    // Anew: the person can have settings for repositories in some folders,
    // which count from now on. And files are written without anything of a
    // relay's around.
    let mut guard = Guard::new(at, job.address, None).await?;
    // Files can still come from there, when older ones come later.
    guard.goal(at, &from.address).await;
    if job.through.is_none() {
        guard.may_go(at, &from.address).await?;
    }
    let whole = guard.command(at, &["rev-parse", "--git-dir"])?;
    if !is_here(follow.answer(whole).await?.as_deref()) {
        return Err(Failure::failed("what git made cannot be read"));
    }
    let branch = guard.command(at, &["symbolic-ref", "--short", "HEAD"])?;
    let branch = follow.answer(branch).await?;
    let head = ["rev-parse", "--verify", "--quiet", "HEAD^{commit}"];
    let head = follow.answer(guard.command(at, &head)?).await?;
    // A mirror's new name says nothing about the address that was asked for.
    let led_to =
        (!from.rewritten && !from.address.same_as(job.address)).then(|| from.address.to_string());
    let renamed_to = renamed_to.or(led_to).filter(|new| new.len() <= ADDRESS);
    let mut found = Found {
        branch: branch.map(|name| shown(name.trim(), SHOWN)),
        empty: head.is_none(),
        renamed_to,
        over_ssh: from.over_ssh,
        ..Found::default()
    };
    if !found.empty {
        tell(step(Stage::Checkout));
        count(
            &mut follow,
            guard.command(at, &["ls-tree", "-r", "-z", "HEAD"])?,
            job.cfg,
            &mut found,
        )
        .await?;
        let checkout = ["checkout", "--force", "--progress", "HEAD", "--"];
        let checkout = guard.command(at, &checkout)?;
        follow.counters(checkout, tell, false).await?;
    }
    if from.address != *job.address && !from.over_ssh {
        // As git itself does it: it can lead somewhere else tomorrow.
        let typed = job.address.to_string();
        let origin = guard.command(at, &["config", "remote.origin.url", &typed])?;
        if follow.answer(origin).await?.is_none() {
            return Err(Failure::failed("its address could not be written down"));
        }
    }
    tell(step(Stage::Finishing));
    let large = ["ls-files", "-z", "--", ":(attr:filter=lfs)"];
    found.placeholders = names(&mut follow, guard.command(at, &large)?).await?;
    follow.whole().await?;
    Ok(found)
}

/// Where the repository was in the end.
struct Source {
    address: Address,
    /// A rule of the person's led there, so nothing of it is shown.
    rewritten: bool,
    over_ssh: bool,
}

/// From the address, and once more over ssh when this computer's login cannot see
/// it there: many have a key and no login for https. Never with an account.
async fn fetch(
    job: &Job<'_>,
    through: Option<&Through>,
    at: At<'_>,
    follow: &mut Follow<'_>,
    tell: &Tell<'_>,
) -> Result<Source, Failure> {
    let unseen = match fetch_from(job.address, job, through, at, follow, tell).await {
        Err(why) if why.reason == Reason::NotFound && through.is_none() => why,
        done => return done,
    };
    let ssh = job.address.over_ssh();
    let Some(ssh) = ssh.filter(|ssh| hosts::typed(ssh, job.cfg).is_ok()) else {
        return Err(unseen);
    };
    match fetch_from(&ssh, job, None, at, follow, tell).await {
        Ok(from) => Ok(Source {
            over_ssh: true,
            ..from
        }),
        // Without a key it is as it was. Anything else is about the clone itself.
        Err(why) => Err(match why.reason {
            Reason::NotFound | Reason::UnknownHost | Reason::NoNetwork | Reason::Failed => unseen,
            _ => why,
        }),
    }
}

/// Fetches everything, and no file is written yet. When the server leads on, git
/// says so and ends, and the next address is asked anew.
async fn fetch_from(
    address: &Address,
    job: &Job<'_>,
    through: Option<&Through>,
    at: At<'_>,
    follow: &mut Follow<'_>,
    tell: &Tell<'_>,
) -> Result<Source, Failure> {
    let mut guard = Guard::new(at, address, through).await?;
    let mut from = Source {
        address: address.clone(),
        rewritten: false,
        over_ssh: false,
    };
    for _ in 0..=HOPS {
        let address = from.address.to_string();
        let mut args = vec![
            "clone",
            "--progress",
            "--no-checkout",
            "--no-recurse-submodules",
            "--template=",
            "--origin",
            "origin",
        ];
        if job.older_files_later {
            args.push("--filter=blob:none");
        }
        args.extend(["--", &address, "."]);
        // A relay is on this computer. The typed address was looked at before.
        if through.is_none() {
            guard.may_go(at, &from.address).await?;
        }
        let goal = guard.goal(at, &from.address).await;
        let clone = guard.command(at, &args)?;
        let ended = follow.counters(clone, tell, goal.is_some()).await?;
        let Some(mut goal) = goal else {
            return Ok(from);
        };
        goal.rewritten |= from.rewritten;
        from.rewritten = goal.rewritten;
        if ended == Ended::Whole {
            return Ok(from);
        }
        let said = follow.location(guard.look(at, &address)?).await?;
        from.address = next(said.as_deref(), &goal)?;
    }
    Err(refused(
        "The server leads from one address to the next, and that comes to no end.",
    ))
}

/// Before any file is written: a few folders that hold each other many times
/// make a small repository with more files than any disk has room for.
async fn count(
    follow: &mut Follow<'_>,
    git: tokio::process::Command,
    cfg: &ShellConfig,
    found: &mut Found,
) -> Result<(), Failure> {
    let most = cfg.repositories.max_files;
    let mut entry = Vec::new();
    let done = follow
        .stream(git, |bytes| {
            for byte in bytes {
                if *byte != 0 {
                    if entry.len() < NAME {
                        entry.push(*byte);
                    }
                    continue;
                }
                // `<mode> <kind> <id> TAB <name>`, and this mode is a commit
                // of another repository.
                if entry.starts_with(b"160000 ") {
                    found.submodule_count += 1;
                    let name = entry.iter().position(|b| *b == b'\t');
                    if let Some(tab) = name.filter(|_| found.submodules.len() < NAMED) {
                        let name = String::from_utf8_lossy(&entry[tab + 1..]);
                        found.submodules.push(shown(&name, SHOWN));
                    }
                } else {
                    found.files += 1;
                }
                entry.clear();
                if most > 0 && found.files + found.submodule_count > most {
                    let message = format!(
                        "The repository has more than {most} files (setting \
                         repositories.max_files)."
                    );
                    return Some(Failure::new(Reason::TooLarge, message));
                }
            }
            None
        })
        .await?;
    if done {
        Ok(())
    } else {
        Err(Failure::failed("its files cannot be listed"))
    }
}

/// How many names git lists. `None` when it does not understand.
async fn names(
    follow: &mut Follow<'_>,
    git: tokio::process::Command,
) -> Result<Option<u64>, Failure> {
    let mut count = 0;
    let done = follow
        .stream(git, |bytes| {
            count += bytes.iter().filter(|byte| **byte == 0).count() as u64;
            None
        })
        .await?;
    Ok(done.then_some(count))
}
