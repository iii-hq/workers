//! What a ready fix changed, and what of it was tested. The files and their numbers are git's; what
//! each change is, and what tests it, are the agent's words, given with `iii-cloud::handoff::push`.
//!
//! "Tested" is said only of a command this machine has in the fix's own chat, run in the fix's copy
//! after the last edit of every file of the change, that ended well; or of the run here of that very
//! commit. Which change a command tests is the agent's word: that is why the command goes with it.
//! Everything short of that is what the agent says, and nothing here holds a fix back. A command that the
//! chat never ran is not even that: nothing is known of its test (D-324).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};
use std::time::{Duration, UNIX_EPOCH};

use iii_secret_shapes::SHAPES;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::check::Picked;
use crate::ctx::Ctx;
use crate::error::Res;
use crate::handoff::{blocks, env_values, first_text, is_call};
use crate::tool::git;
use crate::types::*;

/// The files a fix names, at most; the others are counted.
const FILES_MAX: usize = 60;
const CHANGES_MAX: usize = 60;
const WHAT_MAX: usize = 240;
const COMMAND_MAX: usize = 200;
/// How far back a command is looked for: steps of the chat, and calls whose command is read.
const STEPS: usize = 50;
const CALLS_MAX: usize = 200;
const PAGE: usize = 50;
/// The person's fix waits for this, and never longer.
const READ_IN: Duration = Duration::from_secs(5);

const NO: &str = "no";
const RUN: &str = "run";
const YES: &str = "yes";

// --- what the agent says --------------------------------------------------------------------------

/// The `changes` of a call, as far as they can be read: what is wrong in them never refuses it.
pub(crate) fn lenient<'de, D: serde::Deserializer<'de>>(
    from: D,
) -> Result<Vec<SaidChange>, D::Error> {
    let all = Value::deserialize(from)?;
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let read = |change: &Value| SaidChange {
        what: text(&change["what"]),
        files: match &change["files"] {
            Value::Array(files) => files.iter().filter_map(text).collect(),
            one => text(one).into_iter().collect(),
        },
        tested: match &change["tested"] {
            Value::Bool(true) => Some(YES.into()),
            Value::Bool(false) => Some(NO.into()),
            other => text(other),
        },
    };
    let all = all.as_array().into_iter().flatten();
    Ok(all.take(CHANGES_MAX).map(read).collect())
}

/// `no`, `run`, `yes` (a test it does not name) or the command.
fn tested(said: &str) -> Option<String> {
    let said = said.trim();
    Some(match said.to_ascii_lowercase().as_str() {
        "" => return None,
        "no" | "none" | "false" | "not tested" | "untested" => NO.into(),
        "yes" | "true" | "tested" => YES.into(),
        RUN => RUN.into(),
        _ => said.to_owned(),
    })
}

/// Whether a change is said to be tested, and with what, before this machine looks for it.
pub(crate) fn said(how: Option<&str>, secrets: &[String]) -> (Option<Tested>, Option<String>) {
    match how.and_then(tested).as_deref() {
        None => (None, None),
        Some(NO) => (Some(Tested::No), None),
        Some(YES) => (Some(Tested::Said), None),
        Some(with) => (Some(Tested::Said), Some(clean(with, secrets, COMMAND_MAX))),
    }
}

/// When each file was last changed, before the commit: a commit does not touch them, and what is done
/// to one after its test makes the test older than it.
pub(crate) fn changed_at(ws: &Path, changes: &[SaidChange]) -> BTreeMap<String, Option<i64>> {
    let files = changes.iter().flat_map(|c| &c.files);
    files.map(|f| (named(f), touched(ws, &named(f)))).collect()
}

pub(crate) fn named(file: &str) -> String {
    file.trim().trim_start_matches("./").to_owned()
}

/// The hour, in ms, of the last change of a file. Of one that is gone, of the folder it was in.
fn touched(ws: &Path, file: &str) -> Option<i64> {
    let path = ws.join(file);
    let there = path.ancestors().take_while(|above| above.starts_with(ws));
    let meta = there.into_iter().find_map(|p| p.symlink_metadata().ok())?;
    let written = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let written = written.as_millis() as i64;
    // A file put in place of another keeps the hour it was written at.
    #[cfg(unix)]
    let written = {
        use std::os::unix::fs::MetadataExt;
        written.max(meta.ctime() * 1000 + meta.ctime_nsec() / 1_000_000)
    };
    Some(written)
}

/// Keeps what the agent said when it sent `commit`, with what this machine saw of it. What it said before of the
/// files that this call does not name stays (D-330).
pub(crate) async fn tell(
    ctx: &Ctx,
    h: &Handoff,
    ws: &Path,
    changes: &[SaidChange],
    changed_at: &BTreeMap<String, Option<i64>>,
    commit: &str,
) {
    let Some(before) = ctx.store.read(|s| {
        let h = s.handoffs.iter().find(|x| x.id == h.id)?;
        Some(h.fix.as_ref()?.told_changes.clone())
    }) else {
        return;
    };
    let mut told: Vec<ToldChange> = changes
        .iter()
        .map(|change| ToldChange {
            what: change.what.clone().filter(|what| !what.trim().is_empty()),
            files: change.files.iter().map(|file| named(file)).collect(),
            tested: change.tested.as_deref().and_then(tested),
            seen: None,
        })
        .filter(|change| !change.files.is_empty())
        .collect();
    let before = match before {
        Some(before) => still_said(ws, before, commit).await,
        None if told.is_empty() => return,
        None => vec![],
    };
    if !told.is_empty() {
        let commands: BTreeSet<&str> = told.iter().filter_map(command).collect();
        let session = h.agent.session_id.as_deref().unwrap_or_default();
        let mut runs = match commands.is_empty() {
            true => Runs::default(),
            false => {
                let runs = runs_of(ctx, session, ws, &commands);
                let runs = tokio::time::timeout(READ_IN, runs).await.ok().flatten();
                runs.unwrap_or_default()
            }
        };
        // The chat is read a while back only: what was seen at an earlier call was seen.
        let earlier = before.iter();
        let earlier = earlier.filter_map(|c| Some((c.tested.clone()?, c.seen?)));
        runs.ended.extend(earlier);
        for change in &mut told {
            let edited = change
                .files
                .iter()
                .map(|f| changed_at.get(f).copied().flatten());
            // One of them can't be read: nothing says the test came after it.
            let edited: Option<Vec<i64>> = edited.collect();
            let last = edited.and_then(|all| all.into_iter().max());
            change.seen = command(change).zip(last).and_then(|(command, last)| {
                let its = runs.ended.iter().filter(|(of, _)| of == command);
                its.map(|(_, run)| *run).find(|run| run.began > last)
            });
            let since = |from: i64| last.is_some_and(|last| last >= from);
            if change.seen.is_none()
                && command(change).is_some_and(|c| runs.never.contains(c))
                && runs.read_from.is_none_or(since)
            {
                change.tested = None;
            }
        }
        let secrets = env_values(ctx);
        for change in &mut told {
            change.what = change
                .what
                .as_deref()
                .map(|what| clean(what, &secrets, WHAT_MAX));
            change.tested = change
                .tested
                .as_deref()
                .map(|t| clean(t, &secrets, COMMAND_MAX));
        }
    }
    let told = joined(before, told);
    ctx.store.update(|s| {
        let h = s.handoffs.iter_mut().find(|x| x.id == h.id);
        if let Some(fix) = h.and_then(|h| h.fix.as_mut()) {
            let of_the_ready = |told: &ToldChanges| {
                told.commit != commit && fix.pull.as_ref().is_some_and(|p| p.commit == told.commit)
            };
            // Whoever follows it still reads what is ready, until this commit is.
            if let Some(before) = fix.told_changes.take_if(|told| of_the_ready(told)) {
                fix.ready_changes = Some(before);
            }
            fix.told_changes = Some(ToldChanges {
                commit: commit.to_owned(),
                changes: told,
            });
        }
    });
}

/// What was said of the commit before, as it stands for this one: a test of files that changed since is of what they
/// were.
async fn still_said(ws: &Path, before: ToldChanges, commit: &str) -> Vec<ToldChange> {
    let since = names_since(ws, &before.commit, commit).await;
    let same = |change: &ToldChange| {
        let since = since.as_ref();
        since.is_some_and(|since| !change.files.iter().any(|f| since.contains(f)))
    };
    let mut said = before.changes;
    for change in &mut said {
        if !same(change) {
            change.seen = None;
            change.tested.take_if(|tested| tested != NO);
        }
    }
    said
}

/// What the agent said before and what it says now, which is what counts of the files that both name: it takes the
/// place of what it was said of, and the rest comes after, in its order.
fn joined(before: Vec<ToldChange>, now: Vec<ToldChange>) -> Vec<ToldChange> {
    let named: BTreeSet<String> = now.iter().flat_map(|c| c.files.clone()).collect();
    let (mut all, mut now) = (vec![], now);
    for mut change in before {
        let of_it = |new: &mut ToldChange| new.files.iter().any(|f| change.files.contains(f));
        all.extend(now.extract_if(.., of_it));
        change.files.retain(|f| !named.contains(f));
        if !change.files.is_empty() {
            all.push(change);
        }
    }
    all.extend(now);
    all.truncate(CHANGES_MAX);
    all
}

/// Puts first the change that the work is about: the one of the file that the error names, and of many, of the one that is
/// the nearest to the end of the trace, where it broke. With none, what the agent said first is.
pub(crate) fn main_first<T>(
    changes: &mut [T],
    evidence: &[String],
    files: impl Fn(&T) -> Vec<&str>,
) {
    let trace = trace_of(evidence);
    let rank = |change: &T| {
        let named = files(change);
        named.into_iter().filter_map(|f| named_at(&trace, f)).max()
    };
    let ranks: Vec<_> = changes.iter().map(rank).collect();
    let last = ranks.iter().flatten().max();
    let main = last.and_then(|last| ranks.iter().position(|rank| rank.as_ref() == Some(last)));
    if let Some(main) = main {
        changes[..=main].rotate_right(1);
    }
}

/// The lines of an error, with the one where it broke last: a stack of JavaScript or Java begins with it.
fn trace_of(evidence: &[String]) -> Vec<&str> {
    let bare = |line: &str| {
        let text = line.trim_start();
        let text = text.strip_prefix('[').and_then(|t| t.split_once(']'));
        text.map_or(line, |(_, text)| text).trim_start().to_owned()
    };
    let is_a_call = |line: &&str| bare(line).starts_with("at ");
    let lines: Vec<&str> = evidence.iter().map(String::as_str).collect();
    let stacks = lines.chunk_by(|a, b| is_a_call(a) == is_a_call(b));
    let turned = stacks.flat_map(|stack| {
        let mut stack = stack.to_vec();
        if stack.first().is_some_and(is_a_call) {
            stack.reverse();
        }
        stack
    });
    turned.collect()
}

/// The last line that names this file of the repository, and how much of its path the line has. The path of a file in
/// its container begins elsewhere; one of a dependency is not the app's.
fn named_at(trace: &[&str], file: &str) -> Option<(usize, usize)> {
    let own: Vec<&str> = file.rsplit('/').collect();
    let of_a_path = |c: char| c.is_alphanumeric() || "/._-@+".contains(c);
    let shared = |said: &str| {
        let said = said.trim_end_matches('.').trim_start_matches("./");
        let elsewhere = ["node_modules/", "site-packages/", "lib/python"];
        if elsewhere.iter().any(|dir| said.contains(dir)) {
            return None;
        }
        let path: Vec<&str> = said.rsplit('/').collect();
        let same = own.iter().zip(&path).take_while(|(a, b)| a == b).count();
        let (own, path) = (&own[same..], &path[same..]);
        let its = own.is_empty()
            || path.is_empty()
            || said.starts_with('/') && !path.iter().any(|dir| own.contains(dir));
        (same > 0 && its).then_some(same)
    };
    trace.iter().enumerate().rev().find_map(|(at, line)| {
        let said = line.split(|c| !of_a_path(c)).filter_map(shared).max()?;
        Some((at, said))
    })
}

fn command(change: &ToldChange) -> Option<&str> {
    let said = change.tested.as_deref()?;
    (![NO, RUN, YES].contains(&said)).then_some(said)
}

/// The text with no secret this machine knows, of a known shape or that its words tell: what is hidden
/// in a commit's message on the page of a version is hidden here too.
pub(crate) fn hide(text: &str, secrets: &[String]) -> String {
    let text = crate::redact::redact(&crate::redact::redact_urls(text), secrets);
    let mut text = crate::veil::veil("commit.md", &text);
    for shape in SHAPES.iter() {
        for span in shape.find(&text).into_iter().rev() {
            text.replace_range(span, "[redacted]");
        }
    }
    text
}

/// One line, with no secret this machine knows or of a known shape, cut at `max`.
pub(crate) fn clean(text: &str, secrets: &[String], max: usize) -> String {
    let text = hide(text, secrets);
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut line: String = line.chars().filter(|c| !c.is_control()).collect();
    if line.chars().count() > max {
        line = line.chars().take(max - 1).collect::<String>() + "…";
    }
    line
}

// --- what this machine saw --------------------------------------------------------------------------

/// What the chat has of the commands the agent named.
#[derive(Default)]
struct Runs {
    /// Of each, its newest run that has ended, when it ended well and was a test in the fix's copy.
    ended: Vec<(String, TestRun)>,
    /// The ones that no call there has in it, however it was written.
    never: BTreeSet<String>,
    /// The chat was read from this hour on. None: all of it.
    read_from: Option<i64>,
}

/// `None`: the chat was not read.
async fn runs_of(ctx: &Ctx, session: &str, ws: &Path, commands: &BTreeSet<&str>) -> Option<Runs> {
    let ws = ws.canonicalize().ok()?;
    let mut wanted: BTreeMap<&str, Vec<Vec<String>>> = BTreeMap::new();
    for command in commands {
        if let Some(steps) = steps_of(command) {
            wanted.insert(command, steps);
        }
    }
    let tail = json!({
        "session_id": session, "limit": STEPS, "include_custom": false, "include_image_data": false,
    });
    let tail = ctx.plat.call("session::messages-tail", tail).await.ok()?;
    let entries = tail["messages"].as_array()?;
    let calls = entries.iter().filter(|e| {
        let mut calls = blocks(&e["message"]).iter().filter(|b| is_call(b));
        calls.any(|call| shell_of(call).is_some())
    });
    let calls: Vec<&Value> = calls.collect();
    let newest = &calls[calls.len().saturating_sub(CALLS_MAX)..];
    let first = match newest.len() < calls.len() {
        true => newest.first().copied(),
        false => entries.first().filter(|_| tail["has_more"] == true),
    };
    let read_from = first.map(|e| e["message"]["timestamp"].as_i64().unwrap_or(i64::MAX));
    let mut out = vec![];
    let mut lines = vec![];
    // The newest first, and no further back than the last run of each command.
    for page in newest.rchunks(PAGE) {
        if wanted.is_empty() {
            break;
        }
        let whole = whole(ctx, session, page).await?;
        for entry in whole.iter().rev() {
            let Some(began) = entry["message"]["timestamp"].as_i64() else {
                continue;
            };
            let calls = blocks(&entry["message"]).iter().filter(|b| is_call(b));
            for call in calls.rev() {
                lines.extend(shell_of(call).map(|shell| shell.line()));
                let Some(ran) = shell_of(call).and_then(|shell| shell.ran(&ws)) else {
                    continue;
                };
                let its: Vec<&str> = wanted
                    .iter()
                    .filter(|(_, steps)| is_in(steps, &ran))
                    .map(|(command, _)| *command)
                    .collect();
                if its.is_empty() {
                    continue;
                }
                let of = |e: &&Value| {
                    e["message"]["role"] == "function_result"
                        && e["message"]["function_call_id"] == call["id"]
                };
                // It still goes, or its end is further than what was read.
                let Some(result) = entries.iter().find(of) else {
                    continue;
                };
                let result = self::whole(ctx, session, &[result]).await?;
                let ended = result.first().and_then(|r| passed(&r["message"]));
                for command in its {
                    wanted.remove(command);
                    if let Some(ended) = ended {
                        out.push((command.to_owned(), TestRun { began, ended }));
                    }
                }
            }
        }
    }
    // Every call was read for the ones that are left.
    let never = |steps: &[Vec<String>]| {
        // One that can't be read may be it.
        let is_there = |line: &String| {
            line.is_empty() || steps.iter().all(|words| line.contains(&words.join(" ")))
        };
        !lines.iter().any(is_there)
    };
    let left = wanted.iter().filter(|(_, steps)| never(steps));
    Some(Runs {
        ended: out,
        never: left.map(|(command, _)| (*command).to_owned()).collect(),
        read_from,
    })
}

/// The entries with what a page of the chat leaves out of them.
async fn whole(ctx: &Ctx, session: &str, entries: &[&Value]) -> Option<Vec<Value>> {
    let left_out = entries.iter().filter(|e| e["elided"] == true);
    let ids: Vec<&Value> = left_out.map(|e| &e["entry_id"]).collect();
    if ids.is_empty() {
        return Some(entries.iter().map(|e| (*e).clone()).collect());
    }
    let range = json!({
        "session_id": session, "entry_ids": ids, "limit": PAGE, "include_image_data": false,
    });
    let range = ctx.plat.call("session::messages-range", range).await.ok()?;
    let read = range["messages"].as_array()?;
    let of = |e: &&Value| read.iter().find(|r| r["entry_id"] == e["entry_id"]);
    Some(entries.iter().map(|e| of(e).unwrap_or(e).clone()).collect())
}

/// When a command ended, if it ended well.
fn passed(result: &Value) -> Option<i64> {
    let details = &result["details"];
    let well = match result["function_id"].as_str()? {
        SHELL => details["exit_code"] == 0 && details["timed_out"] != true,
        // Claude Code gives a command that takes too long back as one that goes on, with no error.
        CLAUDE_CODE => {
            !first_text(result).contains("in background")
                && !first_text(result).contains("in the background")
        }
        _ => false,
    };
    (well && result["is_error"] != true).then(|| result["timestamp"].as_i64())?
}

const SHELL: &str = "shell::exec";
const CLAUDE_CODE: &str = "claude-code::Bash";

/// A command as a chat has it.
struct Shell<'a> {
    function: &'a str,
    arguments: &'a Value,
}

/// The command of a call, on this machine. A call whose arguments are left out has an empty one.
fn shell_of(call: &Value) -> Option<Shell<'_>> {
    let (mut function, mut arguments) = (call["function_id"].as_str()?, &call["arguments"]);
    if let Some(inner) = arguments["function"].as_str() {
        if !arguments["namespace"].is_null() {
            return None;
        }
        (function, arguments) = (inner, &arguments["payload"]);
    }
    [SHELL, CLAUDE_CODE].contains(&function).then_some(Shell {
        function,
        arguments,
    })
}

impl Shell<'_> {
    /// All its words, with no quotes: what a command is looked for in, when it is not plain what ran.
    fn line(&self) -> String {
        let args = self.arguments["args"].as_array().into_iter().flatten();
        let words = std::iter::once(&self.arguments["command"]).chain(args);
        let line: Vec<&str> = words.filter_map(Value::as_str).collect();
        let line = line.join(" ").replace(['\'', '"'], "");
        line.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The tests among its steps, each with the words the agent may name it by: the steps of a
    /// command that ended well all did. `None` when it is not plain what ran, or where.
    fn ran(&self, ws: &Path) -> Option<Vec<Step>> {
        let args = self.arguments;
        let line = args["command"].as_str()?;
        let (steps, cwd) = match self.function {
            CLAUDE_CODE if args["run_in_background"] == true => return None,
            // It works in its own folder, the copy, and is taken back there when it leaves.
            CLAUDE_CODE => (steps_of(line)?, None),
            _ if !args["target"].is_null() && args["target"]["kind"] != "host" => return None,
            _ => {
                let list: Option<Vec<&str>> = match &args["args"] {
                    Value::Null => Some(vec![]),
                    list => list.as_array()?.iter().map(Value::as_str).collect(),
                };
                let steps = match (name_of(line), list?.as_slice()) {
                    ("sh" | "bash" | "zsh", ["-c" | "-lc" | "-ec", script]) => steps_of(script)?,
                    // Split in words and run with no shell: `&&` in it is a word like another.
                    (_, []) => steps_of(line).filter(|steps| steps.len() == 1)?,
                    (_, list) => {
                        let words = std::iter::once(&line).chain(list);
                        vec![words.map(|word| (*word).to_owned()).collect()]
                    }
                };
                (steps, args["cwd"].as_str())
            }
        };
        let mut folder = ws.join(cwd.unwrap_or_default());
        let mut out = vec![];
        for words in steps {
            match words[0].as_str() {
                "cd" => match &words[1..] {
                    [to] if !to.starts_with(['-', '~']) => folder.push(to),
                    _ => return None,
                },
                // What comes after may never run, or not be what its name says.
                "exit" | "return" | "exec" | "eval" | "trap" | "alias" | "set" | "kill" | "!" => {
                    return None;
                }
                _ => {
                    let test = is_test(&words)
                        && stays_in(&words, ws)
                        && folder.canonicalize().is_ok_and(|f| f.starts_with(ws));
                    out.push(Step { words, test });
                }
            }
        }
        Some(out)
    }
}

struct Step {
    words: Vec<String>,
    /// It is a test, or the app run, in the fix's copy.
    test: bool,
}

/// What the agent named is in what ran: its steps, one after the other, with a test among them.
fn is_in(named: &[Vec<String>], ran: &[Step]) -> bool {
    let named: Vec<&Vec<String>> = named.iter().filter(|words| words[0] != "cd").collect();
    !named.is_empty()
        && ran.windows(named.len()).any(|steps| {
            steps
                .iter()
                .zip(&named)
                .all(|(step, words)| step.words == **words)
                && steps.iter().any(|step| step.test)
        })
}

/// The steps of a line whose end says how each of them went: words, and `&&` between commands. `None`
/// for all the rest: of `a | b` or `a; b`, the end is only the last one's.
fn steps_of(line: &str) -> Option<Vec<Vec<String>>> {
    let mut steps: Vec<Vec<String>> = vec![vec![]];
    let mut word: Option<String> = None;
    let mut rest = line.trim();
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            ' ' | '\t' => steps.last_mut()?.extend(word.take()),
            '&' => {
                rest = rest.strip_prefix('&')?;
                steps.last_mut()?.extend(word.take());
                steps.push(vec![]);
            }
            '\'' | '"' => {
                let (inside, after) = rest.split_once(c)?;
                if inside.contains('\n') || (c == '"' && inside.contains(['$', '`', '\\'])) {
                    return None;
                }
                word.get_or_insert_default().push_str(inside);
                rest = after;
            }
            // Its errors beside what it prints: it ends the same.
            '2' if word.is_none() && is_word_end(rest.strip_prefix(">&1")) => {
                rest = &rest[3..];
            }
            '#' if word.is_none() => return None,
            '|' | ';' | '<' | '>' | '(' | ')' | '$' | '`' | '\\' => return None,
            c if c.is_control() => return None,
            c => word.get_or_insert_default().push(c),
        }
    }
    steps.last_mut()?.extend(word);
    steps.iter().all(|words| !words.is_empty()).then_some(steps)
}

fn is_word_end(rest: Option<&str>) -> bool {
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
}

/// Nothing it names is out of the copy: the tests of the person's own folder are not of this fix.
fn stays_in(words: &[String], ws: &Path) -> bool {
    words[1..].iter().all(|word| {
        let path = Path::new(word.rsplit('=').next().unwrap_or(word));
        !path.components().any(|part| part == Component::ParentDir)
            && (!path.is_absolute() || path.starts_with(ws))
    })
}

fn name_of(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// A command that runs tests, or runs the code. A build, a linter or a type check is neither.
fn is_test(words: &[String]) -> bool {
    let mut words: Vec<&str> = words.iter().map(String::as_str).collect();
    // `CI=1 npm test`
    let is_value = |word: &str| {
        let (name, _) = word.split_once('=').unwrap_or_default();
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    while words.first().is_some_and(|w| *w == "env" || is_value(w)) {
        words.remove(0);
    }
    // They only say what there is to run.
    let only_says = [
        "--help",
        "-h",
        "--version",
        "-V",
        "--list",
        "--listTests",
        "--collect-only",
        "--co",
        "--no-run",
        "--dry-run",
        "--if-present",
    ];
    if words.iter().any(|word| only_says.contains(word)) {
        return false;
    }
    let Some((program, args)) = words.split_first() else {
        return false;
    };
    let first = args.first().copied().unwrap_or_default();
    let second = args.get(1).copied().unwrap_or_default();
    let again = |skip: usize| {
        let rest: Vec<String> = args[skip..].iter().map(|w| (*w).to_owned()).collect();
        !rest.is_empty() && is_test(&rest)
    };
    let is_name = |name: &str| {
        let mut parts = name.split(|c: char| !c.is_ascii_alphanumeric());
        parts.any(|p| ["test", "tests", "e2e", "smoke", "spec"].contains(&p))
    };
    let is_script = |name: &str| is_name(name) || name == "start";
    let is_file = |name: &str| !name.is_empty() && !name.starts_with('-');
    match name_of(program) {
        "npx" | "bunx" | "time" => again(0),
        "uv" | "poetry" | "pipenv" | "hatch" | "pdm" if first == "run" => again(1),
        "bundle" if first == "exec" => again(1),
        name @ ("npm" | "pnpm" | "yarn" | "bun") => {
            // `pnpm --filter api test`
            let valued = [
                "--filter",
                "-F",
                "-C",
                "--dir",
                "--cwd",
                "--prefix",
                "--workspace",
            ];
            let mut at = 0;
            while args.get(at).is_some_and(|word| word.starts_with('-')) {
                at += if valued.contains(&args[at]) { 2 } else { 1 };
            }
            match args.get(at..).unwrap_or_default() {
                ["test" | "t" | "start", ..] => true,
                ["run", script, ..] => is_script(script),
                ["exec", ..] => again(at + 1),
                [script, ..] => name != "npm" && is_script(script),
                [] => false,
            }
        }
        "vitest" | "jest" | "mocha" | "ava" | "pytest" | "tox" | "nox" | "rspec" | "phpunit"
        | "ctest" | "bats" => true,
        "playwright" => first == "test",
        "cypress" => first == "run",
        "cargo" => ["test", "t", "nextest", "run", "r"].contains(&first),
        "go" | "dotnet" | "deno" | "swift" | "zig" => ["test", "run"].contains(&first),
        "mix" | "dart" | "flutter" | "rails" | "artisan" => first == "test",
        "mvn" | "mvnw" => args.iter().any(|a| ["test", "verify"].contains(a)),
        "gradle" | "gradlew" => args.iter().any(|a| is_name(a) || *a == "check"),
        "make" | "just" | "task" | "rake" => is_name(first),
        "node" | "tsx" | "ts-node" | "ruby" | "php" => first == "--test" || is_file(first),
        "python" | "python3" => match first {
            "-m" => ["pytest", "unittest", "doctest"].contains(&second),
            _ => is_file(first),
        },
        "sh" | "bash" => is_file(first) && is_name(name_of(first)),
        other => program.contains('/') && is_name(other),
    }
}

// --- what a fix changed ------------------------------------------------------------------------------

/// What a fix changed, as it is told.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Changes {
    pub all: Vec<FixChange>,
    /// The files that `all` has no room for.
    pub more_files: u32,
    pub after_message: Option<AfterMessage>,
    pub taken_out: Vec<FixChange>,
}

/// What the agent said of the changes of this commit: what it said when another one was sent is of that one.
pub(crate) fn told_of(fix: &Fix, commit: &str) -> Vec<ToldChange> {
    let told = [&fix.told_changes, &fix.ready_changes];
    let of_it = told.into_iter().flatten().find(|t| t.commit == commit);
    of_it.map(|t| t.changes.clone()).unwrap_or_default()
}

/// The changes of a fix's commit, as `every_change` has them, as far as there is room. With what was ready `before` the
/// person's message, the ones that are different since come first, and the main one says so when it is not the first.
/// `None` when git does not say.
pub(crate) async fn of(
    ws: &Path,
    fix: &Fix,
    check: &Check,
    theirs: &[String],
    picked: &[Picked],
    before: Option<&BeforeMessage>,
) -> Option<Changes> {
    let told = told_of(fix, &check.commit);
    let mut all = every_change(ws, fix, check, theirs, picked, &told).await?;
    let (mut after_message, mut taken_out) = (None, vec![]);
    if let Some(before) = before {
        after_message = Some(AfterMessage::Same);
        if before.commit != check.commit {
            let was = Check {
                base: before.base.clone(),
                commit: before.commit.clone(),
                run: None,
                ..check.clone()
            };
            let was = every_change(ws, fix, &was, theirs, picked, &before.changes).await;
            let since = names_since(ws, &before.commit, &check.commit).await;
            after_message = Some(AfterMessage::Changed);
            if let (Some(was), Some(since)) = (was, since) {
                if let Some(main) = all.first_mut().filter(|c| c.what.is_some()) {
                    main.main = true;
                }
                let (now, gone, same) = compared(was, all, &since);
                (all, taken_out) = (now, gone);
                if same {
                    after_message = Some(AfterMessage::Same);
                }
                let first = all
                    .iter()
                    .take_while(|c| c.after_message && c.what.is_some());
                let first = first.count();
                main_first(&mut all[..first], &fix.evidence, files);
                if let Some(first) = all.first_mut() {
                    first.main = false;
                }
            }
        }
    }
    let more_files = cut(&mut all);
    cut(&mut taken_out);
    Some(Changes {
        all,
        more_files,
        after_message,
        taken_out,
    })
}

fn files(change: &FixChange) -> Vec<&str> {
    change.files.iter().map(|f| f.file.as_str()).collect()
}

/// Leaves the files there is room for, and says how many are out.
fn cut(all: &mut Vec<FixChange>) -> u32 {
    let (mut room, mut more) = (FILES_MAX, 0);
    for change in &mut *all {
        more += change.files.len().saturating_sub(room);
        change.files.truncate(room);
        room -= change.files.len();
    }
    all.retain(|change| !change.files.is_empty());
    more as u32
}

/// The files that differ between two commits.
async fn names_since(ws: &Path, from: &str, to: &str) -> Option<BTreeSet<String>> {
    let args = ["diff", "-z", "--name-only", "--no-renames", from, to];
    let since = git(ws, &args).await.ok()?;
    let since = since.split('\0').filter(|name| !name.is_empty());
    Some(since.map(str::to_owned).collect())
}

/// What is ready now beside what `was`, by the files that differ `since`: the changes, with the ones that are different
/// first; the ones that are not there any more; and whether nothing is different. The person's own files say nothing
/// of what the agent did.
fn compared(
    was: Vec<FixChange>,
    now: Vec<FixChange>,
    since: &BTreeSet<String>,
) -> (Vec<FixChange>, Vec<FixChange>, bool) {
    let has = |all: &[FixChange], file: &str| {
        let mut files = all.iter().flat_map(|c| &c.files);
        files.any(|f| f.file == file)
    };
    let same = !since.iter().any(|f| has(&was, f) || has(&now, f));
    let (mut taken_out, mut lost_a_file) = (vec![], BTreeSet::new());
    for change in was.into_iter().filter(|c| !c.yours) {
        let (stay, gone): (Vec<_>, Vec<_>) =
            change.files.into_iter().partition(|f| has(&now, &f.file));
        // One that is as it was is live by now: nobody took it out.
        let gone = gone.into_iter().filter(|f| since.contains(&f.file));
        let gone: Vec<FixFile> = gone
            .map(|f| FixFile {
                file: f.file,
                added: None,
                removed: None,
                is: None,
            })
            .collect();
        if gone.is_empty() {
            continue;
        }
        let elsewhere = || now.iter().any(|c| c.what == change.what);
        if change.what.is_some() && (!stay.is_empty() || elsewhere()) {
            lost_a_file.extend(stay.into_iter().map(|f| f.file));
            continue;
        }
        taken_out.push(FixChange {
            what: change.what,
            files: gone,
            ..FixChange::default()
        });
    }
    let differs = |f: &FixFile| since.contains(&f.file);
    let mut all = vec![];
    for mut change in now {
        if !change.yours && change.what.is_none() && change.tested.is_none() {
            // Of files with no words between them, only the ones that are different are said to be.
            let (new, old): (Vec<_>, Vec<_>) = change.files.into_iter().partition(differs);
            for (files, after_message) in [(new, true), (old, false)] {
                all.push(FixChange {
                    files,
                    after_message,
                    ..FixChange::default()
                });
            }
            continue;
        }
        let mut its = change.files.iter();
        change.after_message =
            !change.yours && its.any(|f| differs(f) || lost_a_file.contains(&f.file));
        all.push(change);
    }
    all.retain(|c| !c.files.is_empty());
    all.sort_by_key(|c| !c.after_message);
    (all, taken_out, same)
}

/// Every change of a fix's commit: what the agent `told` of each, the main one first, then the files it said nothing of,
/// then the ones only the person changed, in `theirs`, their commits that it has, and in `picked`, theirs by another
/// identifier. `None` when git does not say.
async fn every_change(
    ws: &Path,
    fix: &Fix,
    check: &Check,
    theirs: &[String],
    picked: &[Picked],
    told: &[ToldChange],
) -> Option<Vec<FixChange>> {
    if check.base.is_empty() {
        return None;
    }
    let mut own = files_of(ws, &check.base, &check.commit).await.ok()?;
    if let Some(over) = &fix.over {
        // Over a ready fix, its own are the ones that came after that. Once that one is live, the
        // environment has it too: of the two numbers, the smaller leaves the other's lines out.
        let after = files_of(ws, over, &check.commit).await.ok()?;
        own.retain(|name, _| after.contains_key(name));
        for (name, file) in &mut own {
            let lines = |f: &FixFile| f.added.unwrap_or(0) + f.removed.unwrap_or(0);
            if let Some(theirs) = after.get(name).filter(|theirs| lines(theirs) < lines(file)) {
                *file = theirs.clone();
            }
        }
    }
    let ran = check.run.as_ref();
    let ran = ran.filter(|r| r.status == RunStatus::Passed && r.commit == check.commit);
    let ran = ran.and_then(|r| {
        let at = chrono::DateTime::parse_from_rfc3339(r.finished_at.as_deref()?);
        Some(at.ok()?.timestamp_millis())
    });
    let same = match theirs.is_empty() {
        true => None,
        false => Some(as_the_person_left(ws, check, theirs).await),
    };
    let its = match picked.is_empty() {
        true => None,
        false => {
            let not: Vec<&str> = theirs.iter().map(String::as_str).collect();
            let not = [&not[..], &[&*check.base]].concat();
            let its = crate::push::files_but_picked(ws, &check.commit, &not, picked).await;
            its.ok()
        }
    };
    let only_theirs = |file: &str| {
        same.as_ref().is_some_and(|same| same(file))
            || its
                .as_ref()
                .is_some_and(|its| !its.iter().any(|f| f == file))
    };
    let mut left: BTreeSet<&String> = own.keys().collect();
    let mut all = vec![];
    for change in told {
        let files: Vec<FixFile> = change
            .files
            .iter()
            .filter_map(|f| own.get(f))
            .cloned()
            .collect();
        // Its words for what only the person did are not of a change of its own (D-236).
        if files.iter().all(|f| only_theirs(&f.file)) {
            continue;
        }
        files.iter().for_each(|f| {
            left.remove(&f.file);
        });
        let (tested, with, at) = match change.tested.as_deref() {
            None => (None, None, None),
            Some(NO) => (Some(Tested::No), None, None),
            Some(YES) => (Some(Tested::Said), None, None),
            Some(with) => {
                let at = match with {
                    RUN => ran,
                    _ => change.seen.map(|run| run.ended),
                };
                let how = if at.is_some() {
                    Tested::Seen
                } else {
                    Tested::Said
                };
                (Some(how), Some(with.to_owned()), at)
            }
        };
        all.push(FixChange {
            what: change.what.clone(),
            files,
            tested,
            with,
            at,
            ..FixChange::default()
        });
    }
    main_first(&mut all, &fix.evidence, files);
    let (yours, quiet): (BTreeSet<_>, _) = left.into_iter().partition(|name| only_theirs(name));
    // The agent's first: what there is no room for is the person's, who knows of it.
    for (names, yours) in [(quiet, false), (yours, true)] {
        all.push(FixChange {
            files: names.into_iter().map(|name| own[name].clone()).collect(),
            yours,
            ..FixChange::default()
        });
    }
    all.retain(|change| !change.files.is_empty());
    Some(all)
}

/// Whether a file of the commit is as the person's newest commit there has it. One the agent changed too is not,
/// and none is when it can't be told which commit is theirs.
async fn as_the_person_left(ws: &Path, check: &Check, theirs: &[String]) -> impl Fn(&str) -> bool {
    let mut newest = vec!["merge-base", "--independent"];
    newest.extend(theirs.iter().map(String::as_str));
    let newest = git(ws, &newest).await.unwrap_or_default();
    let mut touched = vec![];
    for commit in newest.lines() {
        // What the environment has already is no commit of theirs that goes.
        let live = crate::project::is_ancestor(ws, commit, &check.base).await;
        if live.unwrap_or(true) {
            continue;
        }
        let since = [
            "diff",
            "-z",
            "--name-only",
            "--no-renames",
            commit,
            &check.commit,
        ];
        if let Ok(since) = git(ws, &since).await {
            touched.push(
                since
                    .split('\0')
                    .map(str::to_owned)
                    .collect::<BTreeSet<_>>(),
            );
        }
    }
    move |file| touched.iter().any(|since| !since.contains(file))
}

/// The files that differ from where `from` and `to` part to `to`, each with its lines.
async fn files_of(ws: &Path, from: &str, to: &str) -> Res<BTreeMap<String, FixFile>> {
    let range = format!("{from}...{to}");
    let args = [
        "diff",
        "--raw",
        "--numstat",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
        &range,
    ];
    let out = git(ws, &args).await?;
    let mut all: BTreeMap<String, FixFile> = BTreeMap::new();
    let mut parts = out.split('\0');
    while let Some(part) = parts.next() {
        if part.starts_with(':') {
            let file = parts.next().unwrap_or_default().to_owned();
            let is = match part.chars().last() {
                Some('A') => Some(FileIs::New),
                Some('D') => Some(FileIs::Deleted),
                _ => None,
            };
            let (added, removed) = (None, None);
            all.insert(
                file.clone(),
                FixFile {
                    file,
                    added,
                    removed,
                    is,
                },
            );
        } else if let [added, removed, file] = part.splitn(3, '\t').collect::<Vec<_>>()[..]
            && let Some(of) = all.get_mut(file)
        {
            // Of a file that is not text git gives a dash.
            (of.added, of.removed) = (added.parse().ok(), removed.parse().ok());
        }
    }
    Ok(all)
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
