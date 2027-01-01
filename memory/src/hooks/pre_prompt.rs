//! Memory for a chat another harness runs (Claude Code, Codex, any ACP
//! agent): the target of `harness::hook::on-pre-prompt`.
//!
//! Those agents have their own system prompt and history, so all of it goes
//! beside the person's message, as a note the harness keeps in the chat: the
//! rules once and again when they change, the pinned and recalled memories as
//! in iii's own chats. What an agent was told is read from the chat, not
//! remembered here: a note that never reached it is not in there, and a
//! compaction or a move to another harness drops what came before.

use std::time::{Duration, Instant};

use super::*;

pub const PRE_PROMPT_FN: &str = "memory::hook::pre-prompt";
pub const PRE_PROMPT_DESC: &str = "Internal: target of the harness::hook::on-pre-prompt observer — gives a chat another \
     harness runs the session bank's rules and its pinned and recalled memories, beside the \
     person's message. Never denies.";

/// What fits beside one message for all hooks together is about 9,000
/// characters (harness/src/hooks/prompt_note.rs), and a rule cut there would
/// be told again with every message. Below the usual limits.
const RULE_CHARS: usize = 3_500;
const PINNED_CHARS: usize = 1_000;
const RECALL_TOKENS: u64 = 750;

/// The harness waits 3 s for this hook before it hands the message over.
/// Reading the chat gets the first part, and what recalling leaves is for the
/// rules and the pinned memories, which need no other worker.
const READ_FOR: Duration = Duration::from_millis(1_200);
const ANSWER_IN: Duration = Duration::from_millis(2_600);
const PAGE: usize = 500;

const TOLD_OPEN: &str = "\nMemory of iii, the workspace this conversation runs in. This block \
     replaces any earlier one:";

/// Where a long set of rules is, which [`rules_reminder`] names.
const IN_SYSTEM_PROMPT: &str = "of your system prompt";
const IN_NOTE: &str = "you were given with an earlier message";

/// How the harness ends a text it had to cut.
const CUT: &str = " …(truncated)";

/// What the harness posts to `on-pre-prompt` hooks. Only the fields this
/// worker reads are typed.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct PrePromptInput {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    /// The turn's folder (`fs_scope.root`), which can choose the bank.
    #[serde(default)]
    pub metadata: Option<Value>,
    /// How the turn before ended.
    #[serde(default)]
    pub previous_turn: Option<PreviousTurn>,
    /// The message about to go to the agent.
    #[serde(default)]
    pub prompt: Vec<PromptMessage>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct PreviousTurn {
    #[serde(default)]
    pub turn_id: String,
    /// `completed`, or the agent may not have got what went with it.
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct PromptMessage {
    #[serde(default)]
    pub text: String,
    /// Set when no person wrote it: an observer's notification, a bot's, a
    /// parent's task (`spawn`).
    #[serde(default)]
    pub origin: Option<Value>,
}

/// What the agent was told, oldest first.
#[derive(Debug, Default, Clone, PartialEq)]
struct Told {
    notes: Vec<Note>,
    /// The last entry read: the next message reads on from there.
    last: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct Note {
    /// The turn it went with.
    turn: String,
    text: String,
    /// The agent still has it. One it lost to its own summary is kept here
    /// only if it brought rules: the summary may go on naming them.
    has: bool,
    /// The agent worked on its message, so it got both.
    answered: bool,
}

impl Note {
    fn rules(&self) -> bool {
        self.text.starts_with(RULES_UPDATE_OPEN)
    }
}

/// What was read of each chat, so that a long one is read once.
// shortcut: cleared whole at the cap; a live chat past it is read again.
static TOLD: LazyLock<Mutex<HashMap<String, Told>>> = LazyLock::new(Mutex::default);

fn known() -> std::sync::MutexGuard<'static, HashMap<String, Told>> {
    TOLD.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether another harness's agent is given anything: where its model runs,
/// this worker cannot tell, so not in local-only mode.
fn gives(cfg: &WorkerConfig) -> bool {
    cfg.other_agents && !cfg.local_only
}

/// Tell the agent the bank's rules and memories. As [`pre_generate`], every
/// failure path is a plain `continue`. Only an `observed` delivery, the
/// harness's through this worker's observer, is answered with anything: it
/// reads a bank and records the turn's.
pub async fn pre_prompt(
    deps: &Arc<Deps>,
    input: PrePromptInput,
    observed: bool,
) -> Result<HookResponse, Error> {
    let session_id = input.session_id.as_str();
    if !observed || session_id.is_empty() {
        return Ok(HookResponse::pass());
    }
    let started = Instant::now();
    let mut cfg = WorkerConfig::clone(&*deps.capture_config().await);
    cfg.max_rule_chars = cfg.max_rule_chars.min(RULE_CHARS);
    cfg.pinned_max_chars = cfg.pinned_max_chars.min(PINNED_CHARS);
    cfg.recall_budget_tokens = cfg.recall_budget_tokens.min(RECALL_TOKENS);

    // Only where the person said so. One that was told something by this
    // process and has the switch turned off since is told that it is over.
    let on = gives(&cfg);
    if !on && !known().contains_key(session_id) {
        return Ok(HookResponse::pass());
    }

    let scope = match crate::scope::resolve(deps, session_id, input.metadata.as_ref()).await {
        Ok(scope) => scope,
        Err(error) => {
            tracing::warn!(session_id, %error, "bank lookup failed; another harness's agent is told nothing");
            return Ok(HookResponse::pass());
        }
    };
    if let Some(turn_id) = input.turn_id.as_deref().filter(|_| on) {
        crate::scope::remember_turn(turn_id, scope.clone());
    }
    // Its message may never have reached the agent: told twice is better than
    // never.
    let lost = input.previous_turn.as_ref();
    let lost = lost.filter(|turn| turn.status != "completed");
    let read = told(
        session_id,
        lost.map(|turn| turn.turn_id.as_str()),
        |payload| async move {
            let request = CallRequest {
                function_id: "session::messages".into(),
                payload,
                action: None,
                timeout_ms: Some(READ_FOR.as_millis() as u64),
            };
            deps.iii.call(request).await.map_err(|e| e.to_string())
        },
    );
    let told = match tokio::time::timeout(READ_FOR, read).await {
        Ok(Ok(told)) => told,
        failed => {
            let error = failed.map(|read| read.err());
            tracing::warn!(
                session_id,
                ?error,
                "the chat was not read; its agent is told nothing"
            );
            return Ok(HookResponse::pass());
        }
    };
    let injecting = on && (cfg.inject_rules || cfg.inject_memories);
    let injected = match scope.filter(|_| injecting) {
        // Memory off, or no bank: what it was told before is withdrawn.
        None => Injection::none(),
        Some(scope) => {
            let sub_agent = is_sub_agent(None, input.parent_session_id.as_deref());
            let capture = match turn_capture(deps, &cfg, session_id, sub_agent).await {
                Ok(capture) => capture,
                Err(error) => {
                    tracing::warn!(session_id, %error, "session lookup failed; another harness's agent is told nothing");
                    return Ok(HookResponse::pass());
                }
            };
            let query = recall_for(&input.prompt).filter(|_| capture != Capture::Automation);
            let texts = told.texts().map(user_text_message).collect();
            let seen = injected_in_window(Some(&Value::Array(texts)));
            let layers = scope.layers(&cfg.default_bank);
            let inject = |query| {
                injection(
                    deps,
                    &cfg,
                    &scope.bank,
                    &layers,
                    true,
                    capture,
                    query,
                    &seen,
                )
            };
            let left = ANSWER_IN.saturating_sub(started.elapsed());
            match tokio::time::timeout(left, inject(query)).await {
                Ok(injected) => injected,
                Err(_) => {
                    tracing::warn!(session_id, "recall took too long; the rules go without it");
                    inject(None).await
                }
            }
        }
    };
    let texts = texts(&told, injected);
    if texts.is_empty() {
        return Ok(HookResponse::pass());
    }
    Ok(HookResponse {
        decision: "continue".into(),
        mutations: Some(Mutations {
            system_prompt: None,
            append_messages: texts.into_iter().map(user_text_message).collect(),
        }),
        annotations: None,
    })
}

/// The text to recall for: a person's message, or a parent's task.
fn recall_for(prompt: &[PromptMessage]) -> Option<&str> {
    let message = prompt.last()?;
    let asked = message.origin.as_ref().is_none_or(|o| o["spawn"] == true);
    asked.then_some(message.text.as_str())
}

/// What goes beside this message: the rules when the agent does not have
/// them, then the memories. The rules' reminder closes the memories as in
/// iii's own chats, but not on the message that brings the rules.
fn texts(told: &Told, injected: Injection) -> Vec<String> {
    let rules = rules_text(told, &injected.section);
    let mut memories = injected.message;
    if let Some(reminder) = injected.reminder {
        let kept = match &rules {
            Some(_) => String::new(),
            None => format!("{}\n", reminder.replace(IN_SYSTEM_PROMPT, IN_NOTE)),
        };
        // It is the block's last line, and without memories its only one.
        memories = memories
            .and_then(|body| {
                let body = body.strip_suffix(&format!("{reminder}\n</memory>"))?;
                Some(format!("{body}{kept}</memory>"))
            })
            .filter(|_| !(kept.is_empty() && injected.memories.is_empty()));
    }
    rules.into_iter().chain(memories).collect()
}

/// The rules block to tell, unless the agent has it: `section` whole, and
/// that no rule applies any more to an agent that was given some.
fn rules_text(told: &Told, section: &str) -> Option<String> {
    let block =
        |section: &str, end: &str| format!("{RULES_UPDATE_OPEN}{TOLD_OPEN}{section}{end}</memory>");
    let ever = told.notes.iter().rfind(|note| note.rules());
    let ever = ever.map(|note| note.text.as_str());
    if section.is_empty() {
        // An agent that was told nothing has nothing to give back, and once
        // is enough, compacted or not.
        let text = block("\nNo memory section applies now.\n", RULES_WITHDRAWN);
        return ever.filter(|last| *last != text).map(|_| text);
    }
    let has_rules = |text: &str| text.contains(RULES_INTRO);
    let plain = block(section, "");
    let withdrawn = block(section, RULES_WITHDRAWN);
    let mut blocks = told.notes.iter().rev();
    let mut block = || {
        blocks
            .find(|note| note.has && note.rules())
            .map(|note| &note.text)
    };
    let has = block().is_some_and(|last| match last.strip_suffix(CUT) {
        // What was said aloud left no room: once more, and then it is had.
        Some(start) => {
            plain.starts_with(start) && block().is_some_and(|before| before.ends_with(CUT))
        }
        None => [&plain, &withdrawn].contains(&last),
    });
    let takes_back = !has_rules(section) && ever.is_some_and(has_rules);
    (!has).then_some(if takes_back { withdrawn } else { plain })
}

/// What the agent of `session_id` was told, from the notes in its chat:
/// `messages` answers a `session::messages` request. What went with the turn
/// `lost` does not count, unless the agent worked in it.
async fn told<F, R>(session_id: &str, lost: Option<&str>, messages: F) -> Result<Told, String>
where
    F: Fn(Value) -> R,
    R: Future<Output = Result<Value, String>>,
{
    let mut told = known().get(session_id).cloned().unwrap_or_default();
    loop {
        let mut request = json!({
            "session_id": session_id, "limit": PAGE, "content": "usage",
            "include_custom": true, "include_image_data": false,
            "custom_types": ["model_notice", "notice", "harness_switch"],
        });
        if let Some(last) = &told.last {
            request["after_entry_id"] = json!(last);
        }
        let page = match messages(request).await {
            Ok(page) => page,
            // The chat goes on from an earlier message now: from the start.
            Err(_) if told.last.is_some() => {
                known().remove(session_id);
                told = Told::default();
                continue;
            }
            Err(error) => return Err(format!("session::messages: {error}")),
        };
        let entries = page["messages"].as_array().map_or(&[][..], Vec::as_slice);
        let before = told.last.clone();
        told.read(entries);
        told.notes
            .retain(|note| note.answered || Some(note.turn.as_str()) != lost);
        // After each page: what is left when the time is up goes faster next time.
        let mut known = known();
        if known.len() >= TOLD_RULES_CAP {
            known.clear();
        }
        known.insert(session_id.to_string(), told.clone());
        if !page["next_cursor"].is_string() || told.last == before {
            return Ok(told);
        }
    }
}

impl Told {
    fn texts(&self) -> impl Iterator<Item = String> {
        let has = self.notes.iter().filter(|note| note.has);
        has.map(|note| note.text.clone())
    }

    fn read(&mut self, entries: &[Value]) {
        for entry in entries {
            if let Some(id) = entry["entry_id"].as_str() {
                self.last = Some(id.to_string());
            }
            if worked(&entry["message"]) {
                self.notes.iter_mut().for_each(|note| note.answered = true);
            }
            let custom = &entry["custom"];
            let data = &custom["data"];
            match custom["custom_type"].as_str() {
                // Another agent reads on, from a summary.
                Some("harness_switch") => self.notes.clear(),
                // Its own summary, or iii's, took the place of what it was told.
                Some("notice") if starts_over(data) => {
                    self.notes.retain(Note::rules);
                    self.notes.iter_mut().for_each(|note| note.has = false);
                }
                Some("model_notice") => {
                    let Some(text) = data["text"].as_str() else {
                        continue;
                    };
                    self.notes.push(Note {
                        turn: entry["origin"]["turn_id"]
                            .as_str()
                            .unwrap_or_default()
                            .into(),
                        text: text.into(),
                        has: true,
                        answered: false,
                    });
                }
                _ => {}
            }
        }
    }
}

/// Whether `message` is an agent's own: it wrote something, or made a call. A
/// worker's words on why its agent never started are neither.
fn worked(message: &Value) -> bool {
    let called = message["content"].as_array().is_some_and(|c| !c.is_empty());
    let wrote = message["usage"]["output"].as_u64().is_some_and(|n| n > 0);
    message["role"] == "assistant" && (called || wrote)
}

/// The notice Claude Code's worker and acp-client write when their agent has
/// compacted its conversation (`compaction`, with the tone `warn` when it could
/// not), and acp-client's when the agent could not take up its session and
/// started a new one.
fn starts_over(data: &Value) -> bool {
    match data["reason"].as_str() {
        Some("no_resume") => true,
        Some("compaction") => data["tone"] != "warn",
        // From before Claude Code's worker gave it a reason of its own.
        Some("info") => data["message"]
            .as_str()
            .is_some_and(|message| message.starts_with("Claude Code compacted the conversation")),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULE: &str = "Answer in English.";

    fn section(rules: &[&str]) -> String {
        let mut section = ambient_header("main", Capture::Extracted);
        if !rules.is_empty() {
            section.push_str(RULES_INTRO);
            section.push_str(&rules.join("\n"));
        }
        section
    }

    fn note(text: &str) -> Value {
        json!({ "custom": { "custom_type": "model_notice", "data": { "kind": "hook", "text": text } } })
    }

    fn row(kind: &str, data: Value) -> Value {
        json!({ "custom": { "custom_type": kind, "data": data } })
    }

    fn told(entries: &[Value]) -> Told {
        let mut told = Told::default();
        told.read(entries);
        told
    }

    // Prevents: an update that sends memories to another company's model, one
    // that does so in local-only mode, and an agent reading a bank by a call.
    #[tokio::test]
    async fn nothing_is_given_unless_the_person_said_so_and_the_harness_asks() {
        let cfg = |other_agents, local_only| WorkerConfig {
            other_agents,
            local_only,
            ..WorkerConfig::default()
        };
        assert!(!gives(&WorkerConfig::default()));
        assert!(gives(&cfg(true, false)));
        assert!(!gives(&cfg(true, true)));

        for (cfg, observed) in [(cfg(true, false), false), (cfg(false, false), true)] {
            let dir = tempfile::tempdir().unwrap();
            let deps = Arc::new(crate::deps::offline_deps(dir.path(), cfg));
            let input = PrePromptInput {
                session_id: "s_not_given".into(),
                turn_id: Some("t_not_given".into()),
                ..Default::default()
            };
            let asked = Instant::now();
            let answer = pre_prompt(&deps, input, observed).await.unwrap();
            assert_eq!(answer.decision, "continue");
            assert!(answer.mutations.is_none());
            // Nothing was looked up, which would have waited for the engine.
            assert!(asked.elapsed() < Duration::from_millis(500));
            assert!(crate::scope::turn_bank("t_not_given").is_none());
        }
    }

    // Prevents: the rules told with every message, and a changed or withdrawn
    // one still followed.
    #[test]
    fn the_rules_are_told_once_and_when_they_change() {
        let first = rules_text(&Told::default(), &section(&[RULE])).unwrap();
        assert!(first.contains(RULE), "{first}");
        assert!(!first.contains(RULES_WITHDRAWN));
        let had = [note(&first)];
        assert_eq!(rules_text(&told(&had), &section(&[RULE])), None);

        let second = rules_text(&told(&had), &section(&["Answer in German."])).unwrap();
        assert!(second.contains("German") && !second.contains(RULE));

        // The last rule goes: taken back once.
        let none = rules_text(&told(&had), &section(&[])).unwrap();
        assert!(none.contains(RULES_WITHDRAWN));
        let had = [note(&first), note(&none)];
        assert_eq!(rules_text(&told(&had), &section(&[])), None);
        // Told again, as the last one no longer holds.
        assert_eq!(rules_text(&told(&had), &section(&[RULE])), Some(first));
    }

    // Prevents: a chat that never had memory told that memory is off.
    #[test]
    fn memory_turned_off_is_told_only_to_an_agent_that_had_some() {
        assert_eq!(rules_text(&Told::default(), ""), None);
        let first = rules_text(&Told::default(), &section(&[RULE])).unwrap();
        let off = rules_text(&told(&[note(&first)]), "").unwrap();
        assert!(off.contains("No memory section applies now"));
        assert_eq!(rules_text(&told(&[note(&first), note(&off)]), ""), None);
    }

    // Prevents: rules the harness had to cut told again with every message.
    #[test]
    fn a_cut_note_is_told_once_more() {
        let first = rules_text(&Told::default(), &section(&[RULE])).unwrap();
        let cut = format!("{}{CUT}", &first[..first.len() - 20]);
        assert_eq!(
            rules_text(&told(&[note(&cut)]), &section(&[RULE])),
            Some(first)
        );
        let twice = [note(&cut), note("another hook's"), note(&cut)];
        assert_eq!(rules_text(&told(&twice), &section(&[RULE])), None);
        assert!(rules_text(&told(&[note(&cut)]), &section(&["Other."])).is_some());
    }

    // Prevents: an agent that lost what it was told to its own summary, or
    // that took the chat over, without the rules.
    #[test]
    fn a_compaction_and_a_switch_drop_what_was_told() {
        let first = rules_text(&Told::default(), &section(&[RULE])).unwrap();
        let line = "<memory bank=\"main\">\n- the user likes rye (2026-12-01)\n</memory>";
        let lost = [
            row(
                "harness_switch",
                json!({ "from": "claude-code", "to": "codex" }),
            ),
            row(
                "notice",
                json!({ "reason": "compaction", "tone": "info", "message": "In any words." }),
            ),
            row(
                "notice",
                json!({ "reason": "info", "message": "Claude Code compacted the conversation (90k → 9k)." }),
            ),
            row(
                "notice",
                json!({ "reason": "no_resume", "message": "It starts over." }),
            ),
        ];
        for lost in lost {
            let told = told(&[note(&first), note(line), lost.clone()]);
            assert!(told.texts().next().is_none(), "{lost}");
            assert_eq!(rules_text(&told, &section(&[RULE])).as_ref(), Some(&first));
        }
        for kept in [
            json!({ "reason": "compaction", "tone": "warn", "message": "No space." }),
            json!({ "reason": "info", "message": "No agent compacted the conversation." }),
        ] {
            let told = told(&[note(&first), note(line), row("notice", kept)]);
            assert!(told.texts().eq([first.as_str(), line].map(String::from)));
        }
    }

    // Prevents: what an observer or a bot reports recalled as if asked.
    #[test]
    fn only_a_message_somebody_wrote_is_recalled_for() {
        let message = |origin| PromptMessage {
            text: "which bread?".into(),
            origin,
        };
        assert_eq!(recall_for(&[message(None)]), Some("which bread?"));
        assert_eq!(
            recall_for(&[message(Some(json!({ "notification": true })))]),
            None
        );
        let task = message(Some(json!({ "spawn": true })));
        assert_eq!(recall_for(&[task]), Some("which bread?"));
        assert_eq!(recall_for(&[]), None);
    }

    // Prevents: a reminder of rules the same note brings, one that sends the
    // agent to a system prompt that is not iii's, and an empty block.
    #[test]
    fn the_reminder_comes_with_the_later_messages() {
        let rules = |content: &str| {
            vec![crate::types::Rule {
                name: "style".into(),
                content: content.into(),
                updated_at: 0,
            }]
        };
        let injected = |content: &str| {
            let mut out = Injection::none();
            out.section = section(&[content]);
            let reminder = rules_reminder(&rules(content));
            tell(
                &mut out,
                "main",
                Vec::new(),
                Vec::new(),
                &WorkerConfig::default(),
                reminder,
            );
            out
        };
        let long = "Be brief. ".repeat(REMINDER_MAX_CHARS);
        for content in [RULE, &long] {
            let first = texts(&Told::default(), injected(content));
            assert_eq!(first.len(), 1, "the rules alone: {first:?}");
            let later = texts(&told(&[note(&first[0])]), injected(content));
            assert_eq!(later.len(), 1, "the reminder alone: {later:?}");
            assert!(later[0].starts_with("<memory bank=\"main\">"), "{later:?}");
            assert!(later[0].ends_with("\n</memory>") && later[0].contains(REMINDER_OPEN));
            assert!(!later[0].contains(IN_SYSTEM_PROMPT), "{later:?}");
        }
        // The words this file replaces are still those.
        assert!(
            rules_reminder(&rules(&long))
                .unwrap()
                .contains(IN_SYSTEM_PROMPT)
        );
    }

    // Prevents: a long chat read whole with every message, and one that goes
    // on from an earlier message never read again.
    #[tokio::test]
    async fn a_chat_is_read_on_from_where_it_was() {
        let entry = |id: &str, text: &str| {
            let mut entry = note(text);
            entry["entry_id"] = json!(id);
            entry["origin"] = json!({ "turn_id": format!("t_{id}") });
            entry
        };
        let texts = |told: Result<Told, String>| told.unwrap().texts().collect::<Vec<_>>();
        let asked = Mutex::new(Vec::new());
        let gone = AtomicBool::new(false);
        let read = |lost| {
            super::told("s_read_on", lost, |request| {
                let after = request["after_entry_id"].as_str().map(str::to_string);
                asked.lock().unwrap().push(after.clone());
                let page = match after.as_deref() {
                    _ if after.is_some() && gone.swap(false, Ordering::Relaxed) => {
                        Err("session/invalid_cursor".to_string())
                    }
                    None => Ok(json!({ "messages": [entry("e1", "one")], "next_cursor": "c" })),
                    Some("e1") => Ok(json!({ "messages": [entry("e2", "two")] })),
                    _ => Ok(json!({ "messages": [] })),
                };
                async move { page }
            })
        };
        assert_eq!(texts(read(None).await), ["one", "two"]);
        assert_eq!(texts(read(None).await), ["one", "two"]);
        gone.store(true, Ordering::Relaxed);
        assert_eq!(
            texts(read(None).await),
            ["one", "two"],
            "read again, not twice"
        );
        let asked: Vec<_> = asked
            .lock()
            .unwrap()
            .iter()
            .map(|a| a.clone().unwrap_or_default())
            .collect();
        assert_eq!(asked, ["", "e1", "e2", "e2", "", "e1"]);
    }

    // Prevents: rules taken for told that went with a message the agent never
    // got, and the ones it had before taken for lost with them.
    #[tokio::test]
    async fn what_went_with_a_turn_that_did_not_complete_is_told_again() {
        let rules = |rule: &str| rules_text(&Told::default(), &section(&[rule])).unwrap();
        let entry = |turn: &str, text: &str| {
            let mut entry = note(text);
            entry["entry_id"] = json!(format!("e_{turn}"));
            entry["origin"] = json!({ "turn_id": turn });
            entry
        };
        let chat =
            json!({ "messages": [entry("t1", &rules(RULE)), entry("t2", &rules("Other."))] });
        let read = |lost| {
            super::told("s_lost_turn", lost, |request| {
                let page = match request["after_entry_id"].is_null() {
                    true => chat.clone(),
                    false => json!({ "messages": [] }),
                };
                async move { Ok(page) }
            })
        };
        let told = read(None).await.unwrap();
        assert_eq!(rules_text(&told, &section(&["Other."])), None);
        for lost in [Some("t2"), None] {
            // Also with the message after the next one, which names another turn.
            let told = read(lost).await.unwrap();
            assert_eq!(
                rules_text(&told, &section(&["Other."])),
                Some(rules("Other."))
            );
            assert_eq!(rules_text(&told, &section(&[RULE])), None);
        }
    }

    // Prevents: a Stop bringing every rule again to an agent that has them.
    #[test]
    fn a_stopped_turn_the_agent_worked_in_counts() {
        let answer = |content: Value, output: u64| {
            json!({ "message": { "role": "assistant", "content": content,
                "usage": { "input": 9, "output": output } } })
        };
        let call = json!([{ "type": "function_call", "id": "c1" }]);
        for (after, got) in [
            (answer(json!([]), 0), false),
            (
                json!({ "message": { "role": "user", "content": [] } }),
                false,
            ),
            (answer(json!([]), 12), true),
            (answer(call, 0), true),
        ] {
            let told = told(&[note("one"), after.clone()]);
            assert_eq!(told.notes[0].answered, got, "{after}");
        }
    }

    // Prevents: a chat in a repository given the default bank's memories.
    #[test]
    fn the_folder_the_harness_names_is_read() {
        let input: PrePromptInput = serde_json::from_value(json!({
            "session_id": "s1", "prompt": [{ "entry_id": "e1", "text": "hi" }],
            "metadata": { "fs_scope": { "root": "/work/bread" } }
        }))
        .unwrap();
        assert_eq!(input.metadata.unwrap()["fs_scope"]["root"], "/work/bread");
    }
}
