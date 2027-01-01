//! What Codex asks before it acts, as ACP's permission request, and the
//! person's choice as the answer Codex waits for. No answer never counts as
//! yes: a request that is taken back or can't be shown is refused.

use std::collections::HashSet;
use std::path::{Component, Path};

use serde_json::{Map, Value, json};

use crate::allow;

/// More choices than a card shows would lose one of them.
const MAX_CHOICES: usize = 4;
/// What fits on a card, in one phrase and in the whole reason: a yes to
/// something that doesn't fit would allow what the person never saw.
const MAX_SHOWN: usize = 200;
const MAX_REASON: usize = 280;

/// One question of Codex's.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    /// The ACP v2 request, all but its session.
    pub request: Value,
    /// Codex's answer for each choice, by its id.
    answers: Vec<(String, Value)>,
    /// For anything else than one of the choices.
    refusal: Value,
}

impl Ask {
    /// `method` with its `params`; `call` is the tool call it is about, as far
    /// as it was shown, and `folder` the chat's. `None` for a question this
    /// worker can't show, or not whole.
    pub fn new(method: &str, params: &Value, call: Option<Value>, folder: &str) -> Option<Ask> {
        match method {
            "item/commandExecution/requestApproval" => command(params, folder),
            "item/fileChange/requestApproval" => file_change(params, call, folder),
            "item/permissions/requestApproval" => permissions(params),
            _ => None,
        }
    }

    /// What Codex is told, from the answer to the ACP request.
    pub fn answer(&self, answer: Option<&Value>) -> Value {
        let outcome = answer.map(|answer| &answer["outcome"]);
        let picked = outcome
            .filter(|outcome| outcome["outcome"] == "selected")
            .and_then(|outcome| outcome["optionId"].as_str());
        let known = picked.and_then(|id| self.answers.iter().find(|(known, _)| known == id));
        known.map_or(&self.refusal, |(_, answer)| answer).clone()
    }
}

struct Choice {
    id: String,
    name: String,
    kind: &'static str,
    answer: Value,
}

fn choice(id: &str, name: &str, kind: &'static str, answer: Value) -> Choice {
    Choice {
        id: id.into(),
        name: name.into(),
        kind,
        answer,
    }
}

fn ask(
    title: &str,
    why: Option<String>,
    call: Value,
    mut choices: Vec<Choice>,
    refusal: Value,
) -> Ask {
    // Yes first, then yes for longer, then no.
    choices.sort_by_key(|choice| match choice.kind {
        "allow_once" => 0,
        "allow_always" => 1,
        _ => 2,
    });
    // Stop does the same as this one, so it goes first when they are too many.
    let declines = choices.iter().any(|choice| choice.id == "decline");
    if choices.len() > MAX_CHOICES && declines {
        choices.retain(|choice| choice.id != "cancel");
    }
    let options: Vec<Value> = (choices.iter())
        .map(|c| json!({"optionId": c.id, "name": c.name, "kind": c.kind}))
        .collect();
    let mut request = json!({
        "title": title,
        "subject": {"type": "tool_call", "toolCall": call},
        "options": options,
    });
    if let Some(why) = why {
        request["description"] = json!(why);
    }
    Ask {
        request,
        answers: (choices.into_iter()).map(|c| (c.id, c.answer)).collect(),
        refusal,
    }
}

fn decision(decision: Value) -> Value {
    json!({ "decision": decision })
}

fn command(params: &Value, folder: &str) -> Option<Ask> {
    // Input for a running terminal, say, is no command to run.
    if !params["kind"].is_null() && params["kind"] != "command" {
        return None;
    }
    let network = &params["networkApprovalContext"];
    let extra = &params["additionalPermissions"];
    // What Codex itself wrote: it puts its shell around every command.
    let command = params["command"].as_str().map(script_of);
    // What a yes gives comes first: Codex's own reason can be long, and is cut.
    let mut why: Vec<String> = Vec::new();
    let more = match extra.is_null() {
        true => Vec::new(),
        false => access(extra)?,
    };
    if !more.is_empty() {
        why.push(shown_whole(format!(
            "It also asks for {}.",
            more.join(", ")
        ))?);
    }
    let cwd = params["cwd"].as_str().filter(|cwd| *cwd != folder);
    why.extend(cwd.map(|cwd| format!("It runs in {cwd}.")));
    let mut context: Vec<String> = Vec::new();
    let (title, about) = match network["host"].as_str() {
        Some(host) => {
            context.extend(command.clone().map(|command| format!("For: {command}")));
            let protocol = network["protocol"].as_str().unwrap_or("network");
            (
                "Allow network access?",
                format!("{protocol} access to {host}"),
            )
        }
        None => ("Run command?", command.clone()?),
    };
    if about.chars().count() > MAX_SHOWN {
        why.insert(
            0,
            "It's longer than fits here; the chat shows all of it.".into(),
        );
    }
    // A card puts it on one line, where a comment would seem to take in the rest.
    if about.trim().contains(['\n', '\r']) {
        why.insert(0, "It has several lines.".into());
    }
    if misleads(&about) {
        return None;
    }
    context.extend(params["reason"].as_str().map(str::to_string));
    let why = reason(why, context)?;
    let mut call = json!({
        "toolCallId": params["itemId"],
        "title": about,
        "kind": "execute",
        "rawInput": {"command": command, "cwd": params["cwd"]},
    });
    if !extra.is_null() {
        call["rawInput"]["additionalPermissions"] = extra.clone();
    }
    let mut choices: Vec<Choice> = decisions(params)
        .iter()
        .enumerate()
        .filter_map(|(at, decided)| command_choice(at, decided, params))
        .collect();
    // One that leaves out every yes this worker can show: nothing to pick.
    if !choices.iter().any(|c| c.kind.starts_with("allow")) {
        return None;
    }
    if !choices.iter().any(|c| c.kind.starts_with("reject")) {
        choices.push(decline());
    }
    Some(ask(title, why, call, choices, decision(json!("cancel"))))
}

/// The decisions Codex offers, else the ones it takes.
fn decisions(params: &Value) -> Vec<Value> {
    if let Some(offered) = params["availableDecisions"].as_array() {
        return offered.clone();
    }
    let mut all = vec![json!("accept")];
    // Extra access is given for one command only.
    if params["additionalPermissions"].is_null() {
        all.push(json!("acceptForSession"));
        if let Some(prefix) = params
            .get("proposedExecpolicyAmendment")
            .filter(|p| p.is_array())
        {
            all.push(json!({"acceptWithExecpolicyAmendment": {"execpolicy_amendment": prefix}}));
        }
        let rules = params["proposedNetworkPolicyAmendments"].as_array();
        for rule in rules.into_iter().flatten() {
            all.push(json!({"applyNetworkPolicyAmendment": {"network_policy_amendment": rule}}));
        }
    }
    all.extend([json!("decline"), json!("cancel")]);
    all
}

fn decline() -> Choice {
    let answer = decision(json!("decline"));
    choice("decline", "No, continue without it", "reject_once", answer)
}

/// The choice for one decision; `None` for one this worker doesn't know, or
/// that isn't what Codex proposed with this question.
fn command_choice(at: usize, decided: &Value, params: &Value) -> Option<Choice> {
    let network = &params["networkApprovalContext"];
    let answer = decision(decided.clone());
    if let Some(known) = decided.as_str() {
        return match known {
            "accept" => Some(choice(
                "allow_once",
                "Yes, just this once",
                "allow_once",
                answer,
            )),
            "acceptForSession" => {
                let name = match network.is_null() {
                    true => "Yes, and don't ask again for this command in this session",
                    false => "Yes, and allow this host for this conversation",
                };
                Some(choice("allow_for_session", name, "allow_always", answer))
            }
            "decline" => Some(decline()),
            "cancel" => Some(choice(
                "cancel",
                "No, and tell Codex what to do differently",
                "reject_once",
                answer,
            )),
            _ => None,
        };
    }
    let prefix = &decided["acceptWithExecpolicyAmendment"]["execpolicy_amendment"];
    if prefix.is_array() && *prefix == params["proposedExecpolicyAmendment"] {
        let words: Option<Vec<&str>> = prefix.as_array()?.iter().map(Value::as_str).collect();
        // What the person can't read whole on one line, they can't allow.
        let shown = line_of(&words?).and_then(shown_whole)?;
        if shown.contains(char::is_control) || misleads(&shown) {
            return None;
        }
        let name = format!("Yes, and don't ask again for commands that start with `{shown}`");
        let id = "accept_execpolicy_amendment";
        return Some(choice(id, &name, "allow_always", answer));
    }
    let rule = &decided["applyNetworkPolicyAmendment"]["network_policy_amendment"];
    if rule["host"].is_string() && rule["host"] == network["host"] {
        let (name, kind) = match rule["action"].as_str()? {
            "allow" => ("Yes, and allow this host in the future", "allow_always"),
            "deny" => ("No, and block this host in the future", "reject_always"),
            _ => return None,
        };
        let id = format!("apply_network_policy_amendment:{at}");
        return Some(choice(&id, name, kind, answer));
    }
    None
}

fn file_change(params: &Value, call: Option<Value>, folder: &str) -> Option<Ask> {
    // Codex tells the files before it asks; without them a yes would be blind.
    let mut call = call?;
    let paths = call["locations"].as_array().into_iter().flatten();
    let paths: Vec<&str> = paths.filter_map(|at| at["path"].as_str()).collect();
    let title = call["title"].as_str().unwrap_or_default();
    if paths.is_empty() || misleads(title) || paths.iter().any(|path| misleads(path)) {
        return None;
    }
    let grant = match params["grantRoot"].as_str() {
        Some(root) => shown_whole(format!(
            "It also asks to write anywhere in {root} from now on."
        ))?,
        None => String::new(),
    };
    let mut why = Vec::new();
    // The title has a file's name at most, not where it is.
    let is_outside = |path: &&str| !allow::is_ordinary(Path::new(folder), Path::new(path));
    let outside: Vec<&str> = paths.into_iter().filter(is_outside).collect();
    if !outside.is_empty() {
        let named = format!(
            "Outside the chat's folder, or protected in it: {}.",
            outside.join(", ")
        );
        let fits = |named: &String| named.chars().count() + grant.chars().count() < MAX_REASON;
        let unnamed =
            "Some are outside the chat's folder or protected in it; the chat shows which.";
        why.push(
            shown_whole(named)
                .filter(fits)
                .unwrap_or_else(|| unnamed.into()),
        );
    }
    why.push(grant);
    call["toolCallId"] = params["itemId"].clone();
    call["kind"] = json!("edit");
    if let Some(root) = params["grantRoot"].as_str() {
        // Counts as one of the files it touches, for whoever decides by them.
        let mut locations = call["locations"].as_array().cloned().unwrap_or_default();
        locations.push(json!({ "path": root }));
        call["locations"] = json!(locations);
    }
    let said = params["reason"].as_str().map(str::to_string);
    let why = reason(why, said.into_iter().collect())?;
    let choices = vec![
        choice(
            "allow_once",
            "Yes, just this once",
            "allow_once",
            decision(json!("accept")),
        ),
        choice(
            "allow_for_session",
            "Yes, and don't ask again for these files",
            "allow_always",
            decision(json!("acceptForSession")),
        ),
        decline(),
        choice(
            "cancel",
            "No, and tell Codex what to do differently",
            "reject_once",
            decision(json!("cancel")),
        ),
    ];
    Some(ask(
        "Make edits?",
        why,
        call,
        choices,
        decision(json!("cancel")),
    ))
}

fn permissions(params: &Value) -> Option<Ask> {
    let wanted = &params["permissions"];
    let mut granted = Map::new();
    for key in ["network", "fileSystem"] {
        if let Some(part) = wanted.get(key).filter(|part| !part.is_null()) {
            granted.insert(key.into(), part.clone());
        }
    }
    let wants = access(wanted).filter(|wants| !wants.is_empty())?;
    let wants = shown_whole(wants.join(", ")).filter(|wants| !misleads(wants))?;
    let grant = |scope: &str| json!({"permissions": granted, "scope": scope});
    let call = json!({
        "toolCallId": params["itemId"],
        "title": wants,
        "kind": "other",
        "rawInput": {"cwd": params["cwd"], "permissions": wanted},
    });
    let refusal = json!({"permissions": {}, "scope": "turn"});
    let choices = vec![
        choice(
            "allow_permissions_turn",
            "Yes, for this answer",
            // For more than the one command it asks about.
            "allow_always",
            grant("turn"),
        ),
        choice(
            "allow_permissions_session",
            "Yes, for this conversation",
            "allow_always",
            grant("session"),
        ),
        choice(
            "reject_permissions",
            "No, continue without it",
            "reject_once",
            refusal.clone(),
        ),
    ];
    let why = params["reason"].as_str().map(str::to_string);
    Some(ask("Grant permissions?", why, call, choices, refusal))
}

/// The reason on a card: `gives`, what a yes gives, whole or not at all, then
/// `context`, which may be cut. The outer `None`: this can't be shown.
fn reason(gives: Vec<String>, context: Vec<String>) -> Option<Option<String>> {
    let gives: Vec<String> = gives.into_iter().filter(|part| !part.is_empty()).collect();
    let gives = gives.join(" ");
    if gives.chars().count() > MAX_REASON || misleads(&gives) {
        return None;
    }
    let parts = std::iter::once(gives).chain(context);
    let parts: Vec<String> = parts.filter(|part| !part.is_empty()).collect();
    Some((!parts.is_empty()).then(|| parts.join(" ")))
}

/// Characters that make a text read in another order than it runs in.
pub(super) fn misleads(text: &str) -> bool {
    text.contains(|c: char| {
        matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    })
}

/// `None` for a text a card would cut.
fn shown_whole(text: String) -> Option<String> {
    (text.chars().count() <= MAX_SHOWN).then_some(text)
}

/// What a permission profile gives, one phrase each. `None` when any of it is
/// something this worker doesn't know: a yes gives all of it, so nobody may be
/// asked about a part. Empty when it gives nothing.
fn access(profile: &Value) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for (key, part) in parts(profile)? {
        match key.as_str() {
            "network" => {
                for (key, on) in parts(part)? {
                    match (key.as_str(), on.as_bool()?) {
                        ("enabled", true) => out.push("network access".to_string()),
                        ("enabled", false) => {}
                        _ => return None,
                    }
                }
            }
            "fileSystem" => {
                for (key, part) in parts(part)? {
                    match key.as_str() {
                        "read" | "write" => {
                            for path in part.as_array()? {
                                out.push(phrase(key, named(path)?)?);
                            }
                        }
                        "entries" => {
                            for entry in part.as_array()? {
                                out.push(entry_access(entry)?);
                            }
                        }
                        "globScanMaxDepth" => {
                            out.push(format!("patterns up to {} folders deep", part.as_u64()?));
                        }
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
    }
    // Codex can name a file in both of its lists.
    let mut said = HashSet::new();
    out.retain(|phrase| said.insert(phrase.clone()));
    out.sort_by_key(|phrase| phrase != "network access");
    Some(out)
}

/// The fields of an object that hold something.
fn parts(value: &Value) -> Option<impl Iterator<Item = (&String, &Value)>> {
    let fields = value.as_object()?.iter();
    Some(fields.filter(|(_, part)| !part.is_null()))
}

/// `access` to `place`, in words: who may write can read too.
fn phrase(access: &str, place: &str) -> Option<String> {
    let access = match access {
        "write" => "read and write",
        "read" | "deny" => access,
        _ => return None,
    };
    Some(format!("{access} {place}"))
}

/// A path or pattern as it is; `None` for one that would read as more than
/// one phrase.
fn named(path: &Value) -> Option<&str> {
    let odd =
        |path: &str| path.is_empty() || path.contains(", ") || path.contains(char::is_control);
    path.as_str().filter(|path| !odd(path))
}

/// Whether `path` stays in the folder it is joined to.
fn stays_below(path: &str) -> bool {
    let steps = Path::new(path).components();
    let mut steps = steps.map(|step| matches!(step, Component::Normal(_)));
    !path.contains(['\\', ':']) && steps.all(|normal| normal)
}

/// One entry of the newer list of files, in the forms the protocol has.
fn entry_access(entry: &Value) -> Option<String> {
    let access = entry["access"].as_str()?;
    let at = &entry["path"];
    let (path, place): (Value, String) = match at["type"].as_str()? {
        "path" => (
            json!({"type": "path", "path": at["path"]}),
            named(&at["path"])?.into(),
        ),
        "glob_pattern" => (
            json!({"type": "glob_pattern", "pattern": at["pattern"]}),
            format!("files like {}", named(&at["pattern"])?),
        ),
        "special" => {
            let value = &at["value"];
            let kind = value["kind"].as_str()?;
            let below = match &value["subpath"] {
                Value::Null => None,
                below => Some(named(below).filter(|below| stays_below(below))?),
            };
            let (value, place): (Value, String) = match (kind, below) {
                ("root", _) => (json!({"kind": kind}), "every file on this computer".into()),
                ("minimal", _) => (
                    json!({"kind": kind}),
                    "the system files programs need".into(),
                ),
                ("tmpdir", _) => (json!({"kind": kind}), "the temporary folder".into()),
                ("slash_tmp", _) => (json!({"kind": kind}), "/tmp".into()),
                ("project_roots", Some(below)) => (
                    json!({"kind": kind, "subpath": below}),
                    format!("{below} in the project's folders"),
                ),
                ("project_roots", None) => {
                    let mut value = json!({"kind": kind});
                    if at["value"].get("subpath").is_some() {
                        value["subpath"] = Value::Null;
                    }
                    (value, "the project's folders".into())
                }
                _ => return None,
            };
            (json!({"type": "special", "value": value}), place)
        }
        _ => return None,
    };
    // Nothing in it that the words leave out.
    let whole = *entry == json!({"path": path, "access": access});
    phrase(access, &place).filter(|_| whole)
}

/// The script of a command Codex runs through a shell (`/bin/zsh -lc '…'`),
/// else the command as it is: what stands around the script is left out only
/// when it is a shell of the system's and nothing else.
pub(super) fn script_of(command: &str) -> String {
    // What a shell takes for blank, which is less than Unicode does.
    const BLANK: [char; 3] = [' ', '\t', '\n'];
    let script = [" -lc ", " -c "].iter().find_map(|flag| {
        let (shell, script) = command.split_once(flag)?;
        is_shell(shell).then(|| one_word(script.trim_matches(BLANK)))?
    });
    let script = script.as_deref().map(|script| script.trim_matches(BLANK));
    // After a `\` the blank belongs to the script.
    let script = script.filter(|script| !script.trim().is_empty() && !script.ends_with('\\'));
    script.unwrap_or(command).to_string()
}

/// What a shell reads `text` as when it is one word with nothing to fill in:
/// in quotes of either kind, or plain. `None` for anything else.
fn one_word(text: &str) -> Option<String> {
    let mut word = String::new();
    let mut rest = text.chars();
    while let Some(c) = rest.next() {
        match c {
            '\'' => loop {
                match rest.next()? {
                    '\'' => break,
                    c => word.push(c),
                }
            },
            '"' => loop {
                match rest.next()? {
                    '"' => break,
                    '$' | '`' => return None,
                    '\\' => match rest.next()? {
                        c @ ('$' | '`' | '"' | '\\') => word.push(c),
                        '\n' => {}
                        c => word.extend(['\\', c]),
                    },
                    c => word.push(c),
                }
            },
            '\\' => word.push(rest.next().filter(|c| *c != '\n')?),
            c if c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c) => word.push(c),
            _ => return None,
        }
    }
    Some(word)
}

/// A shell by its whole path. One of that name elsewhere, such as in the
/// project, can be anything.
fn is_shell(program: &str) -> bool {
    let folder = [
        "/bin/",
        "/usr/bin/",
        "/usr/local/bin/",
        "/opt/homebrew/bin/",
    ]
    .iter()
    .find_map(|folder| program.strip_prefix(folder));
    folder.is_some_and(|name| matches!(name, "sh" | "bash" | "zsh"))
}

/// `words` as a person would type them; the script alone for a shell's.
fn line_of(words: &[&str]) -> Option<String> {
    if let [shell, "-lc" | "-c", script] = words
        && is_shell(shell)
    {
        return Some(script.to_string());
    }
    let plain = |c: char| c.is_ascii_alphanumeric() || "+-./:@_=,%".contains(c);
    let words = words
        .iter()
        .map(|word| match !word.is_empty() && word.chars().all(plain) {
            true => word.to_string(),
            false => format!("'{}'", word.replace('\'', r"'\''")),
        });
    let line = words.collect::<Vec<_>>().join(" ");
    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::super::items::tests::recorded_requests;
    use super::*;

    const COMMAND: &str = "item/commandExecution/requestApproval";
    const FILES: &str = "item/fileChange/requestApproval";
    const ACCESS: &str = "item/permissions/requestApproval";
    const FOLDER: &str = "/work/project";

    fn names(ask: &Ask) -> Vec<(&str, &str)> {
        let options = ask.request["options"].as_array().unwrap().iter();
        options
            .map(|o| (o["optionId"].as_str().unwrap(), o["kind"].as_str().unwrap()))
            .collect()
    }

    fn pick(ask: &Ask, id: &str) -> Value {
        ask.answer(Some(
            &json!({"outcome": {"outcome": "selected", "optionId": id}}),
        ))
    }

    #[test]
    fn a_recorded_command_shows_its_script_and_each_choice_codex_offers() {
        let params = &recorded_requests(COMMAND)[1];
        let ask = Ask::new(COMMAND, params, None, FOLDER).unwrap();
        assert_eq!(ask.request["title"], "Run command?");
        assert_eq!(ask.request["description"], "May I?");
        let call = &ask.request["subject"]["toolCall"];
        assert_eq!(call["title"], "touch /private/tmp/never");
        assert_eq!(call["kind"], "execute");
        assert_eq!(call["rawInput"]["command"], "touch /private/tmp/never");
        assert_eq!(
            names(&ask),
            [
                ("allow_once", "allow_once"),
                ("accept_execpolicy_amendment", "allow_always"),
                ("cancel", "reject_once"),
            ]
        );
        assert_eq!(
            ask.request["options"][1]["name"],
            "Yes, and don't ask again for commands that start with `touch /private/tmp/never`"
        );
        assert_eq!(pick(&ask, "allow_once"), json!({"decision": "accept"}));
        let prefix = json!(["touch", "/private/tmp/never"]);
        assert_eq!(
            pick(&ask, "accept_execpolicy_amendment"),
            json!({"decision": {"acceptWithExecpolicyAmendment": {"execpolicy_amendment": prefix}}})
        );
    }

    /// Prevents: an unknown or missing answer that counts as a yes.
    #[test]
    fn anything_but_a_choice_of_the_card_is_a_no() {
        let command = &recorded_requests(COMMAND)[0];
        let files = &recorded_requests(FILES)[0];
        let access = json!({"itemId": "i", "permissions": {"network": {"enabled": true}}});
        for (method, params, refusal) in [
            (COMMAND, command, json!({"decision": "cancel"})),
            (FILES, files, json!({"decision": "cancel"})),
            (ACCESS, &access, json!({"permissions": {}, "scope": "turn"})),
        ] {
            let call = json!({"title": "Edit a", "locations": [{"path": "/work/project/a"}]});
            let ask = Ask::new(method, params, Some(call), FOLDER).unwrap();
            for answer in [
                None,
                Some(json!({"outcome": {"outcome": "cancelled"}})),
                Some(json!({"outcome": {"outcome": "selected", "optionId": "made-up"}})),
                Some(json!({"outcome": {"outcome": "made-up", "optionId": "allow_once"}})),
                Some(json!("allow_once")),
            ] {
                assert_eq!(ask.answer(answer.as_ref()), refusal, "{method} {answer:?}");
            }
        }
        assert_eq!(
            Ask::new("item/tool/requestUserInput", &json!({}), None, FOLDER),
            None
        );
    }

    #[test]
    fn with_five_choices_the_card_keeps_the_one_for_commands_that_start_alike() {
        let params = json!({"itemId": "i", "command": "npm test",
            "proposedExecpolicyAmendment": ["npm", "test"]});
        let ask = Ask::new(COMMAND, &params, None, FOLDER).unwrap();
        let ids: Vec<&str> = names(&ask).into_iter().map(|(id, _)| id).collect();
        assert_eq!(
            ids,
            [
                "allow_once",
                "allow_for_session",
                "accept_execpolicy_amendment",
                "decline"
            ]
        );
    }

    #[test]
    fn a_rule_that_is_not_the_proposed_one_or_cannot_be_read_is_not_offered() {
        let rule = |words: Value| json!({"acceptWithExecpolicyAmendment": {"execpolicy_amendment": words}});
        for (proposed, offered) in [
            (json!(["npm"]), json!(["rm"])),
            (json!(["a\nb"]), json!(["a\nb"])),
            (json!([1]), json!([1])),
            (json!([]), json!([])),
        ] {
            let params = json!({"itemId": "i", "command": "x", "proposedExecpolicyAmendment": proposed,
                "availableDecisions": ["accept", rule(offered), "made-up"]});
            let ask = Ask::new(COMMAND, &params, None, FOLDER).unwrap();
            // No "no" was offered: there always is one.
            let expected = [("allow_once", "allow_once"), ("decline", "reject_once")];
            assert_eq!(names(&ask), expected);
        }
        let nothing = json!({"itemId": "i", "command": "ls", "availableDecisions": ["made-up"]});
        assert_eq!(Ask::new(COMMAND, &nothing, None, FOLDER), None);
    }

    #[test]
    fn a_host_is_named_and_can_be_allowed_or_blocked_for_good() {
        let rule = |host: &str, action: &str| {
            json!({"applyNetworkPolicyAmendment":
            {"network_policy_amendment": {"host": host, "action": action}}})
        };
        let params = json!({"itemId": "i", "command": "curl x",
            "networkApprovalContext": {"host": "example.com", "protocol": "https"},
            "availableDecisions": ["accept", rule("example.com", "allow"),
                rule("example.com", "deny"), rule("other.example", "allow"), "cancel"]});
        let ask = Ask::new(COMMAND, &params, None, FOLDER).unwrap();
        let call = &ask.request["subject"]["toolCall"];
        assert_eq!(call["title"], "https access to example.com");
        assert_eq!(ask.request["description"], "For: curl x");
        let kinds: Vec<&str> = names(&ask).into_iter().map(|(_, kind)| kind).collect();
        assert_eq!(
            kinds,
            ["allow_once", "allow_always", "reject_always", "reject_once"]
        );
    }

    #[test]
    fn a_file_change_names_its_files_and_the_folder_it_asks_for() {
        let mut params = recorded_requests(FILES)[0].clone();
        params["grantRoot"] = json!("/elsewhere");
        let inside = json!([{"path": "/work/project/a"}]);
        let call = json!({"title": "Edit a", "locations": inside});
        let ask = Ask::new(FILES, &params, Some(call), FOLDER).unwrap();
        let call = &ask.request["subject"]["toolCall"];
        assert_eq!(call["toolCallId"], params["itemId"]);
        assert_eq!(
            call["locations"],
            json!([{"path": "/work/project/a"}, {"path": "/elsewhere"}])
        );
        let why = ask.request["description"].as_str().unwrap();
        assert!(why.contains("anywhere in /elsewhere"), "{why}");
        assert_eq!(names(&ask).len(), 4);
        assert_eq!(pick(&ask, "decline"), json!({"decision": "decline"}));
    }

    /// Prevents: "Edit config" for a file nobody would think of.
    #[test]
    fn a_file_outside_the_chats_folder_is_named_with_its_path() {
        let params = &recorded_requests(FILES)[0];
        let many: Vec<String> = (0..20).map(|n| format!("/home-of/file-{n}")).collect();
        for (paths, why) in [
            (vec!["/work/project/a/b".to_string()], None),
            (
                vec!["/work/project/a".into(), "/etc/config".into()],
                Some("Outside the chat's folder, or protected in it: /etc/config."),
            ),
            (
                vec!["/work/project/../config".into()],
                Some("Outside the chat's folder, or protected in it: /work/project/../config."),
            ),
            (
                vec!["/work/project/.git/config".into()],
                Some("Outside the chat's folder, or protected in it: /work/project/.git/config."),
            ),
            (
                vec!["/work/project/a/.codex/config.toml".into()],
                Some(
                    "Outside the chat's folder, or protected in it: /work/project/a/.codex/config.toml.",
                ),
            ),
            (
                vec!["/work/project/.aws/config".into()],
                Some("Outside the chat's folder, or protected in it: /work/project/.aws/config."),
            ),
            (
                vec!["/work/project-2/a".into()],
                Some("Outside the chat's folder, or protected in it: /work/project-2/a."),
            ),
            (
                many,
                Some(
                    "Some are outside the chat's folder or protected in it; the chat shows which.",
                ),
            ),
        ] {
            let locations: Vec<Value> = paths.iter().map(|p| json!({ "path": p })).collect();
            let call = json!({"title": "Edit", "locations": locations});
            let ask = Ask::new(FILES, params, Some(call), FOLDER).unwrap();
            assert_eq!(ask.request.get("description").and_then(Value::as_str), why);
        }
    }

    /// Prevents: a harmless-looking name in the folder that leads out of it.
    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_chats_folder_is_outside() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let [chat, other] = ["chat", "other"].map(|name| root.path().join(name));
        for folder in [&chat, &other] {
            std::fs::create_dir(folder).unwrap();
        }
        symlink(&other, chat.join("link")).unwrap();
        std::fs::write(chat.join("file"), "").unwrap();
        let into = other.join("into");
        symlink(chat.join("file"), &into).unwrap();
        let into = into.to_str().unwrap();
        let params = &recorded_requests(FILES)[0];
        // One that agents read, under another name.
        std::fs::create_dir(chat.join("plain")).unwrap();
        symlink("plain", chat.join(".agents")).unwrap();
        for (path, outside) in [
            ("new", false),
            ("plain/new", false),
            ("link/new", true),
            (".agents/new", true),
            (into, true),
        ] {
            let call = json!({"title": "Edit new", "locations": [{"path": chat.join(path)}]});
            let ask = Ask::new(FILES, params, Some(call), chat.to_str().unwrap()).unwrap();
            assert_eq!(ask.request.get("description").is_some(), outside, "{path}");
        }
    }

    /// Prevents: a yes to files nobody could read on the card.
    #[test]
    fn a_file_change_that_cannot_be_shown_is_refused() {
        let params = &recorded_requests(FILES)[0];
        let edit = |title: &str, path: &str| json!({"title": title, "locations": [{"path": path}]});
        for call in [
            None,
            Some(json!({"title": "Edit", "locations": []})),
            Some(edit("Edit a\u{202e}b", "/work/project/a")),
            Some(edit("Edit 2 files", "/work/project/a\u{202e}b")),
        ] {
            assert_eq!(Ask::new(FILES, params, call, FOLDER), None);
        }
        // Long lists make room for the folder it asks for.
        let mut params = params.clone();
        params["grantRoot"] = json!(format!("/{}", "r".repeat(120)));
        let call = edit("Edit a", &format!("/{}", "o".repeat(150)));
        let ask = Ask::new(FILES, &params, Some(call), FOLDER).unwrap();
        let why = ask.request["description"].as_str().unwrap();
        assert!(
            why.starts_with("Some are outside") && why.contains("rrr"),
            "{why}"
        );
    }

    #[test]
    fn extra_access_is_put_in_words_and_given_as_asked() {
        let files = json!({"read": null, "write": ["/data"]});
        let params = json!({"itemId": "i", "cwd": "/w", "reason": "To save it",
            "permissions": {"network": {"enabled": true}, "fileSystem": files}});
        let ask = Ask::new(ACCESS, &params, None, FOLDER).unwrap();
        let call = &ask.request["subject"]["toolCall"];
        assert_eq!(call["title"], "network access, read and write /data");
        // Either yes holds for more than one command.
        let names = names(&ask);
        assert!(names.iter().all(|(_, kind)| *kind != "allow_once"));
        assert_eq!(
            pick(&ask, "allow_permissions_session"),
            json!({"scope": "session",
                "permissions": {"network": {"enabled": true}, "fileSystem": files}})
        );
        let entry = |path: Value| json!({"access": "read", "path": path});
        let special = |value: Value| entry(json!({"type": "special", "value": value}));
        let files = json!({"read": ["/a"], "globScanMaxDepth": 3, "entries": [
            entry(json!({"type": "path", "path": "/a"})),
            entry(json!({"type": "path", "path": "/b"})),
            entry(json!({"type": "glob_pattern", "pattern": "/c/*.md"})),
            special(json!({"kind": "root"})),
            special(json!({"kind": "project_roots", "subpath": null})),
            special(json!({"kind": "project_roots", "subpath": "docs"})),
        ]});
        let phrases = access(&json!({"network": {"enabled": null}, "fileSystem": files})).unwrap();
        let mut phrases: Vec<&str> = phrases.iter().map(String::as_str).collect();
        phrases.sort();
        assert_eq!(
            phrases,
            [
                "patterns up to 3 folders deep",
                "read /a",
                "read /b",
                "read docs in the project's folders",
                "read every file on this computer",
                "read files like /c/*.md",
                "read the project's folders",
            ]
        );
    }

    /// Prevents: a yes that also gives something the card didn't name.
    #[test]
    fn access_with_a_part_this_worker_does_not_know_is_not_asked() {
        let known = json!({"type": "path", "path": "/a"});
        // Codex joins it to each of the project's folders, so it can leave them.
        let below = |path: &str| {
            let value = json!({"kind": "project_roots", "subpath": path});
            let path = json!({"type": "special", "value": value});
            json!({"fileSystem": {"entries": [{"access": "write", "path": path}]}})
        };
        for odd in [
            json!({"madeUp": 1}),
            json!({"network": {"enabled": true}, "madeUp": 1}),
            json!({"network": {"enabled": true, "hosts": ["example.com"]}}),
            json!({"network": {"enabled": true}, "fileSystem": {"execute": ["/a"]}}),
            json!({"network": {"enabled": true}, "fileSystem": ["/a"]}),
            below("/"),
            below("/etc"),
            below("../../.ssh"),
            below("docs/../.."),
            below("C:\\"),
            below(""),
            below("docs, deny /home"),
            json!({"fileSystem": {"read": ["/a", 7]}}),
            // It would read as two phrases, or as none.
            json!({"fileSystem": {"write": ["/", "/x, deny /home"]}}),
            json!({"fileSystem": {"write": ["/x\ndeny /home"]}}),
            json!({"fileSystem": {"write": [""]}}),
            json!({"fileSystem": {"read": ["/a"], "entries": [{"access": "own", "path": known}]}}),
            json!({"fileSystem": {"entries": [{"access": "read", "path": known, "deep": true}]}}),
            json!({"fileSystem": {"entries": [{"access": "read", "path": {"type": "made_up"}}]}}),
            json!({"fileSystem": {"entries": [{"access": "read", "path":
                {"type": "special", "value": {"kind": "unknown", "path": "x", "subpath": null}}}]}}),
            json!({"fileSystem": {"entries": [{"access": "read", "path":
                {"type": "special", "value": {"kind": "root", "but": "more"}}}]}}),
        ] {
            let access = json!({"itemId": "i", "permissions": odd});
            assert_eq!(Ask::new(ACCESS, &access, None, FOLDER), None, "{odd}");
            let command = json!({"itemId": "i", "command": "ls", "additionalPermissions": odd});
            assert_eq!(Ask::new(COMMAND, &command, None, FOLDER), None, "{odd}");
        }
        // One that gives nothing leaves only the command to ask about.
        for nothing in [json!({}), json!({"network": {"enabled": false}})] {
            let access = json!({"itemId": "i", "permissions": nothing});
            assert_eq!(Ask::new(ACCESS, &access, None, FOLDER), None);
            let command = json!({"itemId": "i", "command": "ls", "additionalPermissions": nothing});
            let ask = Ask::new(COMMAND, &command, None, FOLDER).unwrap();
            assert!(ask.request.get("description").is_none(), "{}", ask.request);
        }
    }

    /// Prevents: a yes to something the card cut off, or never said.
    #[test]
    fn what_a_card_cannot_show_whole_is_not_asked() {
        let long = "x".repeat(400);
        let extra = json!({"fileSystem": {"write": ["/"]}});
        let ask = json!({"itemId": "i", "command": "ls", "cwd": "/elsewhere",
            "additionalPermissions": extra, "reason": long});
        let ask = Ask::new(COMMAND, &ask, None, FOLDER).unwrap();
        let why = ask.request["description"].as_str().unwrap();
        let first = "It also asks for read and write /. It runs in /elsewhere. x";
        assert!(why.starts_with(first), "{why}");

        let mut paths: Vec<String> = (0..40).map(|n| format!("/work/some/file-{n}")).collect();
        paths.push("/".into());
        let many = json!({"fileSystem": {"write": paths}});
        let access = json!({"itemId": "i", "permissions": many});
        assert_eq!(Ask::new(ACCESS, &access, None, FOLDER), None);
        let command = json!({"itemId": "i", "command": "ls", "additionalPermissions": many});
        assert_eq!(Ask::new(COMMAND, &command, None, FOLDER), None);

        let deep = format!("/{}", "folder/".repeat(60));
        for odd in [
            json!({"itemId": "i", "command": "ls", "cwd": deep}),
            json!({"itemId": "i", "command": "ls \u{202e}fr- mr"}),
            json!({"itemId": "i", "kind": "writeStdin", "command": "y"}),
            json!({"itemId": "i", "kind": "command", "command": null}),
        ] {
            assert_eq!(Ask::new(COMMAND, &odd, None, FOLDER), None, "{odd}");
        }
    }

    #[test]
    fn several_lines_and_a_long_command_are_said_so() {
        let ask = |command: &str| {
            let params = json!({"itemId": "i", "command": command, "reason": "To tidy up"});
            let ask = Ask::new(COMMAND, &params, None, FOLDER).unwrap();
            ask.request["description"].as_str().unwrap().to_string()
        };
        assert_eq!(ask("ls\n"), "To tidy up");
        assert_eq!(
            ask("# tidy up\nrm -rf x"),
            "It has several lines. To tidy up"
        );
        let long = ask(&"x".repeat(201));
        assert!(long.starts_with("It's longer than fits here"), "{long}");
    }

    /// Prevents: a rule allowed for good whose end the card cut off.
    #[test]
    fn a_long_rule_is_not_offered() {
        for (length, offered) in [(100, true), (230, false)] {
            let words = json!(["run", "x".repeat(length)]);
            let params =
                json!({"itemId": "i", "command": "ls", "proposedExecpolicyAmendment": words});
            let ask = Ask::new(COMMAND, &params, None, FOLDER).unwrap();
            let rule = names(&ask)
                .iter()
                .any(|(id, _)| *id == "accept_execpolicy_amendment");
            assert_eq!(rule, offered, "{length}");
        }
    }

    #[test]
    fn a_shells_script_is_shown_without_the_shell() {
        for (command, shown) in [
            ("/bin/zsh -lc 'echo one; echo two'", "echo one; echo two"),
            ("/usr/bin/bash -c 'it'\"'\"'s'", "it's"),
            (r"/bin/zsh -lc 'echo it'\''s; ls'", "echo it's; ls"),
            // With a `'` in it, Codex writes it in the other quotes.
            (
                r#"/bin/bash -lc "sed -n '1,9p' a.json""#,
                "sed -n '1,9p' a.json",
            ),
            (
                r#"/bin/zsh -lc "echo 'one' && echo \"\$HOME\" \d""#,
                r#"echo 'one' && echo "$HOME" \d"#,
            ),
            // Whatever else stands there is part of what the person allows.
            (
                "/bin/zsh -c 'rm -rf x /bin/bash -lc ls'",
                "rm -rf x /bin/bash -lc ls",
            ),
            ("sudo /bin/sh -c 'ls'", "sudo /bin/sh -c 'ls'"),
            ("/work/project/bash -lc 'ls'", "/work/project/bash -lc 'ls'"),
            ("bash -lc 'ls'", "bash -lc 'ls'"),
            ("/bin/bash -lc ls", "ls"),
            ("/bin/sh -c 'a' 'b'", "/bin/sh -c 'a' 'b'"),
            ("/bin/zsh -lc 'a' && b", "/bin/zsh -lc 'a' && b"),
            ("/bin/zsh -lc 'a' > out", "/bin/zsh -lc 'a' > out"),
            // The outer shell fills these in first.
            (
                r#"/bin/bash -c "echo $HOME""#,
                r#"/bin/bash -c "echo $HOME""#,
            ),
            ("/bin/bash -c $SCRIPT", "/bin/bash -c $SCRIPT"),
            ("/bin/zsh -lc 'unfinished", "/bin/zsh -lc 'unfinished"),
            ("/bin/zsh -lc ''", "/bin/zsh -lc ''"),
            ("/bin/zsh -lc ' ls\n' ", "ls"),
            // Not blank for a shell.
            ("/bin/bash -lc 'ls\u{a0}'", "ls\u{a0}"),
            ("/bin/bash -lc ls\u{a0}", "/bin/bash -lc ls\u{a0}"),
            (r"/bin/zsh -lc 'rm a\ '", r"/bin/zsh -lc 'rm a\ '"),
            ("git commit -c x", "git commit -c x"),
            ("ls -la", "ls -la"),
        ] {
            assert_eq!(script_of(command), shown);
        }
        assert_eq!(line_of(&["a b", "c"]).as_deref(), Some("'a b' c"));
        assert_eq!(
            line_of(&["/bin/bash", "-lc", "x y"]).as_deref(),
            Some("x y")
        );
        assert_eq!(
            line_of(&["./bash", "-lc", "x y"]).as_deref(),
            Some("./bash -lc 'x y'")
        );
    }
}
