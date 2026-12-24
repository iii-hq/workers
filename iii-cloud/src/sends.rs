//! What `iii-cloud::handoff::push` would do, written for the person whose OK it waits for. The gate asks
//! when it holds the call, and every place that shows it (the Console, the page, the chat, a channel, iii
//! cloud) says these same words. It is read from the call's own arguments, which are all that runs: a
//! push that does anything else is refused.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::changes::{clean, hide, named, said};
use crate::ctx::Ctx;
use crate::functions::parse_request;
use crate::handoff::env_values;
use crate::types::*;

const FILES_MAX: usize = 60;
const WHAT_MAX: usize = 160;
const MESSAGE_MAX: usize = 3_000;

/// `None`: the arguments can't be read, which is another answer.
pub(crate) async fn of(ctx: &Arc<Ctx>, call: &HandoffAllowsRequest) -> Option<Sends> {
    let request = parse_request::<HandoffPushRequest>(call.arguments.clone()).ok()?;
    let (what, its, pull, sent) = ctx.store.read(|s| {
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
            _ => ("the agent's changes".into(), "their"),
        };
        (what, its, pull, sent)
    });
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
    let secrets = env_values(ctx);
    let message = hide(&request.message, &secrets);
    let message: Vec<&str> = message.trim().lines().map(str::trim_end).collect();
    let message = message.iter().map(|line| without_address(line));
    let message: String = message.collect::<Vec<_>>().join("\n");
    let (changes, more_files) = changes_of(&request, since, &secrets);
    Some(Sends {
        title: format!("Send {what} to GitHub{again}{and}"),
        undo: undo.into(),
        changes,
        more_files,
        repository: clean(&request.repository, &secrets, WHAT_MAX),
        branch: clean(&request.branch, &secrets, WHAT_MAX),
        message: match message.char_indices().nth(MESSAGE_MAX) {
            Some((at, _)) => format!("{}…", &message[..at]),
            None => message,
        },
    })
}

/// One for each change the agent told of, then the files it said nothing of. With none told, the
/// commit's first line says what they all are. `since`: the only files that another sending adds, and what was
/// told of the others was told with the one before.
fn changes_of(
    request: &HandoffPushRequest,
    since: Option<BTreeSet<String>>,
    secrets: &[String],
) -> (Vec<FixChange>, u32) {
    let more = since.is_some();
    let going = since.unwrap_or_else(|| request.files.iter().map(|file| named(file)).collect());
    let mut left = going.clone();
    let file = |name: String| FixFile {
        file: clean(&name, secrets, WHAT_MAX),
        added: None,
        removed: None,
        is: None,
    };
    let mut all = vec![];
    for change in &request.changes {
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
    let first = first.filter(|_| all.is_empty());
    if first.is_some() || !left.is_empty() {
        all.push(FixChange {
            what: first.map(|line| clean(line, secrets, WHAT_MAX)),
            files: left.into_iter().map(file).collect(),
            ..FixChange::default()
        });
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
