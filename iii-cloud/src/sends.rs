//! What `iii-cloud::handoff::push` would do, written for the person whose OK it waits for. The gate asks
//! when it holds the call, and every place that shows it (the Console, the page, the chat, a channel, iii
//! cloud) says these same words. It is read from the call's own arguments, which are all that runs: a
//! push that does anything else is refused.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use crate::changes::{clean, hide, named, said};
use crate::ctx::Ctx;
use crate::functions::parse_request;
use crate::handoff::env_values;
use crate::types::*;

const FILES_MAX: usize = 60;
const WHAT_MAX: usize = 160;
const MESSAGE_MAX: usize = 3_000;
/// The person's commits told one by one, and how much of a name is in the title.
const COMMITS_MAX: usize = 10;
const NAME_MAX: usize = 80;

/// `None`: the arguments can't be read, which is another answer.
pub(crate) async fn of(ctx: &Arc<Ctx>, call: &HandoffAllowsRequest) -> Option<Sends> {
    let request = parse_request::<HandoffPushRequest>(call.arguments.clone()).ok()?;
    let (what, its, pull, sent, h) = ctx.store.read(|s| {
        let its = |h: &&Handoff| {
            h.is(&request.handoff_id) && h.agent.session_id.as_ref() == Some(&call.session_id)
        };
        let h = s.handoffs.iter().find(its);
        let fix = h.and_then(|h| h.fix.as_ref());
        let pull = fix.and_then(|fix| Some(fix.pull.as_ref()?.number));
        let sent = fix.is_some_and(|fix| fix.sent);
        let (what, its) = match h.map(|h| (h.kind, crate::fix::number_of(s, h))) {
            Some((_, Some(number))) => (format!("Fix #{number}"), "its"),
            Some((HandoffKind::LiveFix, _)) => ("the fix for the live app".into(), "its"),
            // As it began: git, asked below, says it as it is now.
            _ if fix.is_some_and(|fix| !fix.takes.is_empty()) => {
                let takes = fix.map_or(&[][..], |fix| &fix.takes);
                made(takes.len(), &takes[0].message)
            }
            _ => ("the agent's changes".into(), "their"),
        };
        (what, its, pull, sent, h.cloned())
    });
    let secrets = env_values(ctx);
    let theirs = match &h {
        Some(h) => {
            let read = Theirs::read(ctx, h, &request, &secrets);
            tokio::time::timeout(crate::push::LOOKS, read).await
        }
        None => Ok(None),
    };
    let theirs = theirs.ok().flatten();
    let (what, its) = match &theirs {
        Some(theirs) => theirs.title(),
        None => (what, its),
    };
    // Another sending adds only what changed since: with nothing, or when git does not say, it is what it names.
    let since = match sent {
        true => crate::push::changed_since(ctx, &request).await,
        false => None,
    };
    let since = since.filter(|files| !files.is_empty());
    let again = match (sent, since.as_ref().map(BTreeSet::len)) {
        (false, _) => String::new(),
        (true, None) => " again".into(),
        (true, Some(1)) => " again, with 1 file changed since".into(),
        (true, Some(n)) => format!(" again, with {n} files changed since"),
    };
    let comma = if since.is_some() { "," } else { "" };
    let and = match (request.pull_request, pull) {
        (false, _) => String::new(),
        (true, None) => format!("{comma} and open {its} pull request"),
        (true, Some(number)) => format!("{comma} and update pull request #{number}"),
    };
    let undo = match (request.pull_request, pull) {
        (false, _) if sent => {
            "It adds to a branch that is there already, which can be deleted. Nothing goes live."
        }
        (false, _) => "It makes a branch, which can be deleted. Nothing goes live.",
        (true, None) if sent => {
            "It adds to a branch that is there already, and makes a pull request, which can be closed. Nothing goes live."
        }
        (true, None) => {
            "It makes a branch and a pull request, which can be closed. Nothing goes live."
        }
        (true, Some(_)) => {
            "It adds to a branch and a pull request, which can be closed. Nothing goes live."
        }
    };
    let message = hide(&request.message, &secrets);
    let message: Vec<&str> = message.trim().lines().map(str::trim_end).collect();
    let message = message.iter().map(|line| without_address(line));
    let message: String = message.collect::<Vec<_>>().join("\n");
    let message = match message.char_indices().nth(MESSAGE_MAX) {
        Some((at, _)) => format!("{}…", &message[..at]),
        None => message,
    };
    let commits = theirs.as_ref().is_none_or(|theirs| theirs.commits);
    let (changes, more_files) = changes_of(&request, since, theirs, &secrets);
    Some(Sends {
        title: format!("Send {what} to GitHub{again}{and}"),
        undo: undo.into(),
        changes,
        more_files,
        repository: clean(&request.repository, &secrets, WHAT_MAX),
        branch: clean(&request.branch, &secrets, WHAT_MAX),
        message: commits.then_some(message),
    })
}

/// The person's own commits that a sending takes, told apart from what the agent changed: they made them, and the
/// agent's words for them were read as its own work (D-236).
struct Theirs {
    /// The newest first.
    made: Vec<Made>,
    /// How many there are.
    count: usize,
    /// The files the agent changed.
    its: BTreeSet<String>,
    /// The call commits something of the agent's.
    commits: bool,
}

/// One of them, by its name.
struct Made {
    name: String,
    files: BTreeSet<String>,
    /// The sending before this one had it.
    went: bool,
}

impl Theirs {
    /// `None`: none goes, or git did not say. What fixes a failure begins from what is deployed.
    async fn read(
        ctx: &Arc<Ctx>,
        h: &Handoff,
        request: &HandoffPushRequest,
        secrets: &[String],
    ) -> Option<Self> {
        if matches!(h.kind, HandoffKind::DeployFix | HandoffKind::LiveFix) {
            return None;
        }
        let copy = crate::push::its_copy(ctx, h).await.ok()?;
        let ws = copy.sel.workspace.as_path();
        let all = crate::check::theirs_to_go(ctx, ws, &copy.sel.env).await;
        if all.is_empty() {
            return None;
        }
        let named = request.files.iter().map(|file| named(file)).collect();
        let tips = crate::check::of_the_person(ctx, ws, "HEAD").await;
        let picked = crate::check::picked(ws, "HEAD").await;
        let (its, commits) = crate::push::by_the_agent(ctx, ws, &tips, &picked, &named).await?;
        let new = ["rev-list", "HEAD", "--not", "--remotes=origin"];
        let new = crate::tool::git(ws, &new).await.ok()?;
        let mut made = vec![];
        for commit in all.iter().take(COMMITS_MAX) {
            let files = files_of(ws, &commit.sha).await;
            let files = files.into_iter().filter(|file| named.contains(file));
            made.push(Made {
                name: clean(&commit.message, secrets, WHAT_MAX),
                files: files.collect(),
                went: !new.lines().any(|sha| sha == commit.sha),
            });
        }
        Some(Self {
            made,
            count: all.len(),
            its,
            commits,
        })
    }

    /// What goes, for the line of the request, and "its" or "their" of it.
    fn title(&self) -> (String, &'static str) {
        let (what, its) = made(self.count, &self.made[0].name);
        match self.its.is_empty() {
            true => (what, its),
            false => (format!("{what} and the agent's changes"), "their"),
        }
    }
}

/// The person's commits in a few words: how many, and the name of the last one.
fn made(count: usize, last: &str) -> (String, &'static str) {
    let last = clean(last, &[], NAME_MAX);
    match count {
        1 => (format!("your commit \u{201c}{last}\u{201d}"), "its"),
        n => (
            format!("your {n} commits (the last one is \u{201c}{last}\u{201d})"),
            "their",
        ),
    }
}

/// The files a commit changed.
async fn files_of(ws: &Path, sha: &str) -> Vec<String> {
    let args = [
        "show",
        "-z",
        "--name-only",
        "--no-renames",
        "--format=",
        sha,
    ];
    let out = crate::tool::git(ws, &args).await.unwrap_or_default();
    let files = out.split('\0').map(|f| f.trim_start_matches('\n'));
    files.filter(|f| !f.is_empty()).map(str::to_owned).collect()
}

/// One for each change the agent told of, then the files it said nothing of. With none told, the
/// commit's first line says what they all are. `since`: the only files that another sending adds, and what was
/// told of the others was told with the one before. `theirs`: the agent's words are of its own changes, and each
/// commit of the person's comes after them.
fn changes_of(
    request: &HandoffPushRequest,
    since: Option<BTreeSet<String>>,
    theirs: Option<Theirs>,
    secrets: &[String],
) -> (Vec<FixChange>, u32) {
    let again = since.is_some();
    let more = again || theirs.is_some();
    let mut going = since.unwrap_or_else(|| request.files.iter().map(|file| named(file)).collect());
    let sent = going.clone();
    if let Some(theirs) = &theirs {
        going.retain(|file| theirs.its.contains(file));
    }
    let mut left = going.clone();
    let file = |name: String| FixFile {
        file: clean(&name, secrets, WHAT_MAX),
        added: None,
        removed: None,
        is: None,
    };
    let mut all = vec![];
    // With nothing of the agent's in it, its words are of what the person did.
    let own = theirs.is_none() || !going.is_empty();
    for change in request.changes.iter().filter(|_| own) {
        let files: BTreeSet<String> = change.files.iter().map(|file| named(file)).collect();
        let what = change
            .what
            .as_deref()
            .map(|what| clean(what, secrets, WHAT_MAX));
        let what = what.filter(|what| !what.is_empty());
        let went = more && !files.is_empty() && files.is_disjoint(&going);
        if what.is_none() || went {
            continue;
        }
        left.retain(|file| !files.contains(file));
        let (tested, with) = said(change.tested.as_deref(), secrets);
        all.push(FixChange {
            what,
            files: files.intersection(&going).cloned().map(file).collect(),
            tested,
            with,
            ..FixChange::default()
        });
    }
    let first = request.message.lines().find(|line| !line.trim().is_empty());
    let first = first.filter(|_| own && all.is_empty());
    if first.is_some() || !left.is_empty() {
        all.push(FixChange {
            what: first.map(|line| clean(line, secrets, WHAT_MAX)),
            files: left.into_iter().map(file).collect(),
            ..FixChange::default()
        });
    }
    if let Some(theirs) = theirs {
        let others = theirs.count - theirs.made.len();
        let mut rest = sent.clone();
        rest.retain(|file| !going.contains(file));
        for Made { name, files, went } in theirs.made {
            rest.retain(|file| !files.contains(file));
            if again && went {
                continue;
            }
            all.push(FixChange {
                what: Some(name),
                yours: true,
                files: files.intersection(&sent).cloned().map(file).collect(),
                ..FixChange::default()
            });
        }
        if !rest.is_empty() || others > 0 && !again {
            all.push(FixChange {
                what: Some(match others {
                    0 => "Other files".to_owned(),
                    1 => "And 1 more commit of yours".to_owned(),
                    n => format!("And {n} more commits of yours"),
                }),
                yours: true,
                files: rest.into_iter().map(file).collect(),
                ..FixChange::default()
            });
        }
    }
    let (mut room, mut more) = (FILES_MAX, 0);
    for change in &mut all {
        more += change.files.len().saturating_sub(room);
        change.files.truncate(room);
        room -= change.files.len();
    }
    all.retain(|change| change.what.is_some() || !change.files.is_empty());
    (all, more as u32)
}

/// "Co-authored-by: Ana <ana@loja.com>" without the address: it is nothing to decide on.
fn without_address(line: &str) -> String {
    let address = line.rfind('<').and_then(|from| {
        let to = from + line[from..].find('>')?;
        line[from..to].contains('@').then_some(from..=to)
    });
    match address {
        Some(at) => {
            let (before, after) = (&line[..*at.start()], &line[at.end() + 1..]);
            format!("{}{after}", before.trim_end())
        }
        None => line.to_owned(),
    }
}
