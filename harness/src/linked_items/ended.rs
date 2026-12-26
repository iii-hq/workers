//! Whether a shell command that ended with an error may have failed to open its
//! pull request. An address it printed can then be from something else, such as
//! the `cat body.md` before a `gh pr create --body-file body.md`.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

use super::shell::{BACKGROUND, STARTS_CREATE, code_of, creates_in, regex, script_of};

/// A line that the next one goes on with.
static GOES_ON: LazyLock<Regex> = LazyLock::new(|| regex(r"(&&|\|)[^\S\n]*\n\s*"));
/// A script that stops at the first error, by its shell's flags or its own.
static STOPS: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?:^\s*(?:\S*/)?(?:ba|z|da|k)?sh|\bset)\s+",
        r"(?:-\w+\s+(?:pipefail\s+)?)*-(?:\w*e\w*|o\s+errexit)\b",
    ))
});
/// Conditions, loops, groups, waiting and a script's own end: whose status is
/// the script's can't be read from the order of its commands.
static UNCLEAR: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"(?:^|[^$])\(|(?:^|[\n;&|(])\s*(?:if|case|for|while|until|select|function",
        r"|\{|exit|return|exec|wait|trap)(?:[\s;]|$)",
    ))
});
/// What goes between two commands of one list.
static BETWEEN: LazyLock<Regex> = LazyLock::new(|| regex(r"&&|\|\|?"));
/// Commands that print no pull request's address on a line of its own. One that
/// ends a pipe, such as `tail -2`, only passes on what these print, and a `cat`
/// is one when all it does is write a file: a heredoc's body is not in the code.
static QUIET: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^\s*(?:(?:cd|export|set|echo|sleep|exit|gh\s+pr\s+checks",
        r"|git\s+(?:-C\s+\S+\s+)?(?:add|commit|push|switch|checkout|fetch|pull|rebase|status",
        r"|stash\s+(?:push|pop|apply|drop)))(?:\s|$)",
        r"|(?:git\s+stash|(?:tail|head)(?:\s+(?:-\S+|\d+))*",
        r"|cat\s*(?:<<-?\s*\S+\s*)?>>?\s*[^\s&]\S*(?:\s*<<-?\s*\S+)?)\s*$)",
    ))
});

/// Whether the error with which `command` ended may be its create command's,
/// and an address in the output something else's. `killed`: it was stopped, so
/// nobody knows how far it came.
pub(super) fn may_have_failed(command: &str, killed: bool) -> bool {
    let script = script_of(command);
    let code = code_of(&script);
    let code = GOES_ON.replace_all(&code, "$1 ");
    let creates = |part: &&str| !creates_in(part).is_empty();
    let blank = |c: char| c.is_whitespace() || c == '\'';
    let lists: Vec<&str> = code
        .split(['\n', ';'])
        .filter(|list| !list.trim_matches(blank).is_empty())
        .collect();
    let unclear = UNCLEAR.is_match(&code) || script.contains("$?");
    // The flags of a shell that the script is given to, `bash -ec '…'`.
    let flags = match &script {
        Cow::Owned(_) => code_of(command),
        Cow::Borrowed(_) => String::new(),
    };
    let stops = STOPS.is_match(&flags) || STOPS.is_match(&code);
    if !(killed || stops || unclear || lists.last().is_some_and(creates)) {
        // It went on after the create command, and the error is a later one's.
        return false;
    }
    // Unless nothing else would have printed one, had it failed:
    // `git push && gh pr create && gh pr checks`.
    let Some(at) = lists.iter().position(creates) else {
        return true;
    };
    let steps: Vec<&str> = lists[at].split("&&").collect();
    let create = steps.iter().position(creates).unwrap_or_default();
    let (own, after) = (&steps[create..], &lists[at + 1..]);
    let before = || lists[..at].iter().chain(&steps[..create]);
    // An `echo` may print what a variable or another command has.
    let echoes = script.contains(['$', '`']);
    let quiet = |list: &&str| {
        !(BACKGROUND.is_match(list) || list.contains(">("))
            && BETWEEN.split(list).all(|step| {
                QUIET.is_match(step) && !(echoes && step.trim_start().starts_with("echo"))
            })
    };
    // Within a list of `&&` an error doesn't end a script that stops at errors.
    let ends = steps.len() == 1
        && (STOPS.is_match(&flags) || before().any(|list| STOPS.is_match(list)))
        && !code.contains("set +");
    let alone = STARTS_CREATE.is_match(own[0])
        && !own
            .iter()
            .any(|step| step.contains('|') || BACKGROUND.is_match(step))
        && (own.len() > 1 || !after.is_empty())
        && before().all(quiet)
        && (ends || after.iter().all(quiet));
    !alone
}
