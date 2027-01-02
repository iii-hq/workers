//! Whether a shell command may have failed to open its pull request, and an
//! address it printed be from something else, such as the `cat body.md` before a
//! `gh pr create --body-file body.md`.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

use super::shell::{
    BACKGROUND, SHOWS, STARTS_CREATE, code_of, code_with, creates_in, regex, script_of,
};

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
/// `git log --oneline` and `git diff --stat` have a hash or a space before all
/// they show, as long as no other flag is there.
static QUIET: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^\s*(?:(?:cd|export|set|echo|sleep|exit|gh\s+pr\s+(?:checks|merge|ready)",
        r"|git\s+(?:-C\s+\S+\s+)?(?:add|commit|push|switch|checkout|fetch|pull|rebase|status",
        r"|stash\s+(?:push|pop|apply|drop)))(?:\s|$)",
        r"|(?:git\s+(?:-C\s+\S+\s+)?(?:log\s+(?:-n?\s*\d+\s+)?--oneline|diff\s+--stat)",
        r"(?:\s+(?:-n?\s*\d+|[\w.@/][\w.@/~^-]*))*",
        r"|git\s+stash|(?:tail|head)(?:\s+(?:-\S+|\d+))*",
        r"|cat\s*(?:<<-?\s*\S+\s*)?>>?\s*[^\s&]\S*(?:\s*<<-?\s*\S+)?)\s*$)",
    ))
});

/// Commands that show text from elsewhere, wherever they stand in a pipe.
static SHOWS_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^[\s({!]*(?:(?:if|then|elif|else|do|while|until|env|time|command|\w+=\S*)\s+)*",
        r"(?:(?:cat|less|more|bat|head|tail)\s+\S|(?:gh|glab|curl|wget)\s",
        r"|git\s+(?:-[Cc]\s+\S+\s+|-\S+\s+)*(?:log|show|diff|stash\s+(?:show|list))(?:\s|$))",
    ))
});
/// Those that do so at the start of a pipe, where they read a file: later in it
/// they only pass on.
static SEARCHES: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^[\s({!]*(?:(?:if|then|elif|else|do|while|until|env|time|command|\w+=\S*)\s+)*",
        r"(?:(?:rg|awk|jq)\s|grep\s+(?:[^-\s]|-[^q\s])|sed\s+(?:[^-\s]|-[^i\s]))",
    ))
});
static SAYS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^[\s({!]*(?:(?:then|else|do)\s+)?(?:echo|printf)\s"));
/// Output that goes to a file: not that of errors, and not to another stream.
static TO_FILE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?:^|[^\d&>])>>?\s*[^\s&(>]"));
static AND_OR: LazyLock<Regex> = LazyLock::new(|| regex(r"&&|\|\|"));
/// What a text or a command takes from a variable or another command.
static TAKES: LazyLock<Regex> = LazyLock::new(|| regex(r"`|\$\(|\$\{?[\w?]*"));
/// Variables that only have how a command ended, `$?` and `${PIPESTATUS[0]}`.
const ENDINGS: [&str; 3] = ["?", "PIPESTATUS", "pipestatus"];
/// `URL=$(gh pr create …)`: the variable that has the create command's output.
static KEEPS: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*(?:export\s+)?(\w+)=\$\("));

/// How a command ended, as far as its result says it.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum End {
    Well,
    Badly,
    /// It was stopped, so nobody knows how far it came.
    Killed,
}

/// Whether the create command of `command` may have failed, and an address in
/// the output be something else's.
pub(super) fn may_have_failed(command: &str, end: End) -> bool {
    let script = script_of(command);
    // Of a text only what it takes from elsewhere counts.
    let code = code_with(&script, |text| {
        let taken = text.starts_with('"').then(|| TAKES.find_iter(text));
        let taken: String = taken
            .into_iter()
            .flatten()
            .map(|all| all.as_str())
            .collect();
        format!("'{taken}'")
    });
    let code = GOES_ON.replace_all(&code, "$1 ");
    let creates = |part: &&str| !creates_in(part).is_empty();
    let blank = |c: char| c.is_whitespace() || c == '\'';
    let lists: Vec<&str> = code
        .split(['\n', ';'])
        .filter(|list| !list.trim_matches(blank).is_empty())
        .collect();
    let Some(at) = lists.iter().position(creates) else {
        return true;
    };
    let steps: Vec<&str> = lists[at].split("&&").collect();
    let create = steps.iter().position(creates).unwrap_or_default();
    let (own, after) = (&steps[create..], &lists[at + 1..]);
    let before = || lists[..at].iter().chain(&steps[..create]);
    // The flags of a shell that the script is given to, `bash -ec '…'`.
    let flags = match &script {
        Cow::Owned(_) => code_of(command),
        Cow::Borrowed(_) => String::new(),
    };
    // Within a list of `&&` an error doesn't end a script that stops at errors.
    let ends = steps.len() == 1
        && (STOPS.is_match(&flags) || before().any(|list| STOPS.is_match(list)))
        && !code.contains("set +");
    // Its status is its own, and what `&&` joins to it only runs when it is good.
    let plain = STARTS_CREATE.is_match(own[0])
        && !own
            .iter()
            .any(|step| step.contains('|') || BACKGROUND.is_match(step));

    // What the create command printed itself is from nowhere else, and how a
    // command ended is a number.
    let kept = KEEPS.captures(own[0]).and_then(|found| found.get(1));
    let kept = kept.map(|name| name.as_str());
    let kept = kept.filter(|name| code.matches(&format!("{name}=")).count() == 1);
    let takes = |step: &str| {
        let mut taken = TAKES.find_iter(step);
        taken.any(|one| {
            let name = one.as_str().trim_start_matches(['$', '{']);
            Some(name) != kept && !ENDINGS.contains(&name)
        })
    };

    let unclear = UNCLEAR.is_match(&code) || code.contains("$?");
    let stops = STOPS.is_match(&flags) || STOPS.is_match(&code);
    let last = lists.last().is_some_and(creates);
    if end == End::Well || (end == End::Badly && !(stops || unclear || last)) {
        // It went on after the create command, or ended well: that says nothing
        // of the create command, unless the script would have ended with it.
        let well = plain && (ends || (end == End::Well && after.is_empty()));
        let shows = |step: &str, first: bool| {
            let shown = if SAYS.is_match(step) {
                takes(step)
            } else {
                // How often the ones of `SHOWS` did is counted elsewhere.
                (SHOWS_TEXT.is_match(step) || (first && SEARCHES.is_match(step)))
                    && !(QUIET.is_match(step) || SHOWS.is_match(step))
            };
            shown && !TO_FILE.is_match(step)
        };
        let shown = |pipe: &str| {
            let parts: Vec<&str> = pipe.split('|').collect();
            // What goes into the create command is not printed.
            let from = parts.iter().position(creates).map_or(0, |at| at + 1);
            (from..parts.len()).any(|at| shows(parts[at], at == 0))
        };
        return !well && lists.iter().any(|list| AND_OR.split(list).any(shown));
    }
    // Unless nothing else would have printed one, had it failed:
    // `git push && gh pr create && gh pr checks`.
    let quiet = |list: &&str| {
        !(BACKGROUND.is_match(list) || list.contains(">("))
            && BETWEEN
                .split(list)
                .all(|step| QUIET.is_match(step) && !(SAYS.is_match(step) && takes(step)))
    };
    let alone = plain
        && (own.len() > 1 || !after.is_empty())
        && before().all(quiet)
        && (ends || after.iter().all(quiet));
    !alone
}
