//! The promote tier (opt-in): a decision, a pitfall or a how-to written with
//! a ticket key is rewritten without the key, and the key moves to the
//! line's entities. Memory hides a line that names a work item from turns
//! after 7 days, as it does a status; moved off the key, a durable line stays
//! in turns and stays linked to its ticket ("move down, leave links").
//!
//! One judge call per batch of candidate lines sorts each into `status`
//! (left alone) or `durable`, with the line rewritten minus its keys.
//! [`check`] refuses any rewrite that does more than drop the keys and the
//! connector words next to them, so the judge never changes a fact. The
//! write is the verify tier's seam, `memory::correct`, after a guarded
//! `memory::update` that puts the keys on the line's entities: the
//! replacement inherits them, and a correct that fails or is refused leaves
//! the line as it was, already linked. A live twin that takes the line
//! instead gets the keys the same way.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::consolidate::{BankReport, ConsolidationTransport, MemoryRow, call, normalize};
use crate::semantic::{Cursor, Outcome, classify, json_object, pending};

/// Static system prompt (identical for every batch, so providers can cache
/// it).
pub const PROMOTE_SYSTEM: &str = "You sort lines from a user's long-term memory. Every line \
names a ticket key (like KAN-156). Reply ONLY with a JSON object (no prose, no code fences):\n\
{\"lines\": [{\"line\": \"l1\", \"kind\": \"status\"}, {\"line\": \"l2\", \"kind\": \"durable\", \
\"text\": \"<the line without its ticket keys>\"}]}\n\
\n\
Kinds:\n\
- status: the progress or state of a work item (opened, merged, in review, blocked, a round's \
verdict, what is left to do). It stops being true when the work ends.\n\
- durable: a decision, a pitfall, a way of doing something, or a fact that stays true after the \
ticket closes.\n\
\n\
Rules:\n\
1. Answer every line once, with its alias exactly as shown (l1, l2, ...).\n\
2. When unsure, answer status.\n\
3. For a durable line, text is the line with each ticket key removed, together with only the \
words that attach the key to the sentence (a preposition, an article, \"ticket\", \"card\", \
\"premissa\") and the brackets or punctuation around it. Keep every other word, number and \
symbol as written, in the same order and language: do not rephrase, translate, fix or shorten \
anything else. Example: \"ficou decidido (premissa no KAN-156) que X\" -> \"ficou decidido que \
X\".\n\
4. A line whose subject is the ticket itself (what the ticket implements, covers, adds, decides, is \
or was: \"o KAN-180 adiciona um botão\", \"KAN-190 was implemented in commit X\") is status: \
without the key it says nothing. Only a line that still makes sense with the key gone is durable.";

/// Candidate lines per judge call.
const BATCH: usize = 10;
const MAX_OUTPUT_TOKENS: u32 = 2_048;

/// Words a rewrite may drop next to a ticket key ("premissa no KAN-156",
/// "decided in MOT-12"), pt and en. Only before a key in a run of dropped
/// words: elsewhere "no" is a negation and "de" carries meaning.
const CONNECTORS: [&str; 33] = [
    "a", "and", "ao", "as", "by", "conforme", "da", "das", "de", "do", "dos", "e", "em", "for",
    "from", "in", "na", "nas", "no", "nos", "o", "of", "on", "os", "para", "pela", "pelo", "per",
    "premissa", "see", "the", "ver", "via",
];

/// The [`CONNECTORS`] that attach a key to a sentence as a reference ("no
/// KAN-156", "decided in MOT-12"). A run with none, only an article ("o
/// KAN-180 adiciona um botão"), drops the sentence's subject: what is left
/// ("adiciona um botão") says nothing on its own, and it never expires.
const PREPOSITIONS: [&str; 26] = [
    "ao", "by", "conforme", "da", "das", "de", "do", "dos", "em", "for", "from", "in", "na", "nas",
    "no", "nos", "of", "on", "para", "pela", "pelo", "per", "premissa", "see", "ver", "via",
];

/// The keys `text` writes in brackets ("No repositório claude-code (KAN-177),
/// …"): an aside, droppable with no preposition.
fn bracketed(text: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for (i, _) in text.char_indices().filter(|(_, c)| *c == '(' || *c == '[') {
        let rest = text[i + 1..].trim_start();
        let first = rest
            .split(|c: char| !(c.is_alphanumeric() || c == '-'))
            .next()
            .unwrap_or("");
        keys.extend(ticket_keys(first));
    }
    keys
}

/// Memory's standards and zones that look like ticket keys
/// (`memory/src/types.rs`, `names_work_item`): keep both lists alike.
const STANDARDS: [&str; 34] = [
    "ADR", "AES", "BR", "COVID", "CRC", "CVE", "CWE", "ECMA", "EIP", "ERC", "ES", "FIPS", "GHSA",
    "GLM", "GMT", "GPT", "HTTP", "IE", "IEEE", "IPV", "ISO", "MD", "PEP", "PG", "RFC", "RSA",
    "RUSTSEC", "SHA", "SQL", "SSL", "TLS", "UTC", "UTF", "WCAG",
];

/// The ticket keys a text names, lowercased as memory stores entities. It is
/// the ticket arm of memory's `names_work_item` (`\b([A-Z]{2,10})-\d+\b`
/// less [`STANDARDS`], `memory/src/types.rs`), kept here by hand because
/// this worker has no `regex`: keep both alike.
pub fn ticket_keys(text: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for token in text.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-')) {
        let parts: Vec<&str> = token.split('-').collect();
        for pair in parts.windows(2) {
            let (prefix, number) = (pair[0], pair[1]);
            if (2..=10).contains(&prefix.len())
                && prefix.bytes().all(|b| b.is_ascii_uppercase())
                && !number.is_empty()
                && number.bytes().all(|b| b.is_ascii_digit())
                && !STANDARDS.contains(&prefix)
            {
                keys.insert(format!("{prefix}-{number}").to_lowercase());
            }
        }
    }
    keys
}

const CHANGED: &str = "changes more than the ticket keys and the connector words next to them";

/// Connector words that may follow a key in a dropped run.
const AFTER_KEY: [&str; 3] = ["card", "issue", "ticket"];

/// A character [`normalize`] always reads as a space although a fact may
/// hang on it (`≤`, `≠`, `$`, `°`, `?`): anything but a letter, a digit, a
/// space, normalize's own operators and joiners, and the punctuation a key
/// sits in ("(premissa no KAN-156)", "KAN-1:").
fn symbol(c: char) -> bool {
    !(c.is_alphanumeric() || c.is_whitespace() || "<>=+*%#^~&|!/()[]{}.,;:'\"-–—‘’“”".contains(c))
}

/// [`normalize`]'s words, each [`symbol`] a word of its own, so a rewrite
/// can no more drop, add or move one than a word. Cutting the text at a
/// symbol changes no word: normalize never joins across one.
fn words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    for piece in text.split_inclusive(symbol) {
        let mut chars = piece.chars();
        let last = chars.next_back().filter(|c| symbol(*c));
        let head = if last.is_some() {
            chars.as_str()
        } else {
            piece
        };
        words.extend(normalize(head).split_whitespace().map(str::to_string));
        words.extend(last.map(String::from));
    }
    words
}

/// The rewrite, trimmed, when it only drops `old`'s ticket keys and the
/// connector words next to them. Words are [`words`], so case and
/// punctuation aside the rewrite is `old` with runs of words taken out, each
/// ending on a key or an [`AFTER_KEY`] word after one, every connector in it
/// before a key: no word or symbol added, changed or moved, no number lost.
pub fn check(old: &str, new: &str) -> Result<String, &'static str> {
    let new = new.trim();
    let (old_words, new_words) = (words(old), words(new));
    if new_words.is_empty() {
        return Err("empty text");
    }
    let keys = ticket_keys(old);
    // A key inside a longer word ("KAN-2/KAN-3") is no whole word: ask
    // memory's rule too, or the line would still expire.
    if new_words.iter().any(|w| keys.contains(w)) || !ticket_keys(new).is_empty() {
        return Err("still names a ticket key");
    }
    // The alignment below implies it; checked first for a plainer reason.
    if old_words.iter().any(|w| {
        w.bytes().any(|b| b.is_ascii_digit()) && !keys.contains(w) && !new_words.contains(w)
    }) {
        return Err("a number of the line is gone");
    }
    // Every alignment of the old words with the new ones at once, not the
    // first match: in "Decidido no KAN-1 no deploy" -> "Decidido no deploy"
    // the first "no" goes with the key and the second stays.
    // `reach[j]`: the states possible with `j` new words matched: no dropped
    // run open (`NONE`); an open run that still needs a key, with or without
    // a preposition so far (`BARE_P`, `BARE`); or one that ends on a key, with
    // a preposition (`KEYED_P`), with none (`KEYED`), or alone in brackets
    // (`KEYED_B`). Only `NONE`, `KEYED_P` and `KEYED_B` may close.
    const NONE: u8 = 1;
    const BARE: u8 = 2;
    const BARE_P: u8 = 4;
    const KEYED: u8 = 8;
    const KEYED_P: u8 = 16;
    const KEYED_B: u8 = 32;
    const CLOSES: u8 = NONE | KEYED_P | KEYED_B;
    let asides = bracketed(old);
    let mut reach = vec![0u8; new_words.len() + 1];
    reach[0] = NONE;
    for w in &old_words {
        let mut next = vec![0u8; reach.len()];
        for (j, &states) in reach.iter().enumerate().filter(|(_, s)| **s != 0) {
            // A kept word closes a run only when the run may close.
            if new_words.get(j) == Some(w) && states & CLOSES != 0 {
                next[j + 1] |= NONE;
            }
            if keys.contains(w) {
                if states & (BARE_P | KEYED_P) != 0 {
                    next[j] |= KEYED_P;
                }
                if states & (BARE | KEYED | KEYED_B) != 0 {
                    next[j] |= KEYED;
                }
                if states & NONE != 0 {
                    next[j] |= if asides.contains(w) { KEYED_B } else { KEYED };
                }
            } else if CONNECTORS.contains(&w.as_str()) {
                // A connector leads to a key ("premissa no KAN-156"), so
                // "KAN-1: no retries" keeps its "no"; only a noun for the key
                // may follow it ("the KAN-1 ticket").
                let prep = PREPOSITIONS.contains(&w.as_str());
                if prep || states & (BARE_P | KEYED_P) != 0 {
                    next[j] |= BARE_P;
                } else {
                    next[j] |= BARE;
                }
            } else if AFTER_KEY.contains(&w.as_str()) {
                // Only right after its key: "cada ticket do KAN-162" keeps it.
                next[j] |= states & (KEYED | KEYED_P | KEYED_B);
            }
        }
        reach = next;
    }
    if reach[new_words.len()] & CLOSES == 0 {
        return Err(CHANGED);
    }
    Ok(new.to_string())
}

/// One judge answer.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Item {
    Status { line: String },
    Durable { line: String, text: String },
}

/// Strict: garbage, an unknown kind or a durable line without its text is
/// an error, never "status".
pub fn parse_reply(text: &str) -> Result<Vec<Item>, String> {
    #[derive(Deserialize)]
    struct Reply {
        lines: Vec<Item>,
    }
    serde_json::from_str::<Reply>(json_object(text)?)
        .map(|r| r.lines)
        .map_err(|e| format!("unparseable promote reply: {e}"))
}

/// The batch as the judge reads it: `lN: text`, one line per candidate.
pub fn prompt(batch: &[MemoryRow]) -> String {
    batch
        .iter()
        .enumerate()
        .map(|(i, r)| format!("l{}: {}\n", i + 1, r.text))
        .collect()
}

/// A line the tier judges (the caller fetched live rows only).
pub fn candidate(row: &MemoryRow) -> bool {
    !row.pinned && !ticket_keys(&row.text).is_empty()
}

pub struct PromoteOptions {
    pub model: String,
    /// Model calls this bank may still make: the run's cap less what
    /// earlier banks used.
    pub max_llm_calls: usize,
}

fn cursor_key(bank: &str) -> String {
    format!("promote_cursor:{bank}")
}

enum Step {
    /// Every durable line of the batch was written, refused or skipped.
    Done,
    /// The per-run write budget ran out before a durable line was written.
    Capped,
    /// The reply was cut short or did not parse.
    Unusable(String),
    /// Stop the tier; the cursor stays before the batch.
    Stop(String),
}

/// The tier for one bank, on its own fresh fetch (after the semantic tier,
/// so it never judges a line that tier retired). A per-bank cursor keyed by
/// `(updated_at, id)` keeps a status line from being judged every pass.
pub async fn run_promote_tier<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    opts: &PromoteOptions,
    budget: &mut usize,
    report: &mut BankReport,
) {
    let rows = match crate::consolidate::fetch_live(iii, bank, &mut report.errors).await {
        Ok(rows) => rows,
        Err(e) => {
            report.errors.push(e);
            return;
        }
    };
    // A failed read must never pass for "no cursor": that would re-judge
    // every line of the bank.
    let mut cursor: Cursor = match crate::functions::state_try_get(iii, &cursor_key(bank)).await {
        Ok(None) => Cursor::default(),
        Ok(Some(v)) => match serde_json::from_value(v) {
            Ok(c) => c,
            Err(e) => {
                report
                    .notes
                    .push(format!("promote tier skipped: cursor undecodable: {e}"));
                return;
            }
        },
        Err(e) => {
            report
                .notes
                .push(format!("promote tier skipped: cursor unreadable: {e}"));
            return;
        }
    };
    let candidates: Vec<MemoryRow> = rows.into_iter().filter(candidate).collect();
    let todo: Vec<MemoryRow> = pending(&candidates, &cursor, usize::MAX)
        .into_iter()
        .cloned()
        .collect();
    let mut refused: BTreeMap<String, usize> = BTreeMap::new();
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    // The semantic tier's rule: an unusable reply splits the batch down to
    // one line, so one long or odd line never holds the bank's tier for
    // good. A lone line whose reply is unusable is poison once another reply
    // has parsed, and passed; until then the judge itself may be failing,
    // so a second one, or the batch's end, stops the tier, cursor held.
    let mut parsed = false;
    'tier: for batch in todo.chunks(BATCH) {
        let mut unusable = 0;
        let mut queue = VecDeque::from([batch]);
        while let Some(group) = queue.pop_front() {
            if *budget == 0 {
                report
                    .notes
                    .push("promote tier deferred: per-run supersede cap reached".into());
                break 'tier;
            }
            if report.llm_calls >= opts.max_llm_calls {
                report
                    .notes
                    .push("promote tier deferred: per-run LLM call cap reached".into());
                break 'tier;
            }
            match promote_batch(
                iii,
                bank,
                opts,
                group,
                budget,
                report,
                &mut refused,
                &mut skipped,
            )
            .await
            {
                Step::Done => parsed = true,
                Step::Capped => {
                    report
                        .notes
                        .push("promote tier deferred: per-run supersede cap reached".into());
                    break 'tier;
                }
                Step::Unusable(_) if group.len() > 1 => {
                    let (head, tail) = group.split_at(group.len() / 2);
                    queue.push_front(tail);
                    queue.push_front(head);
                }
                Step::Unusable(e) => {
                    unusable += 1;
                    if !parsed && (unusable > 1 || queue.is_empty()) {
                        report.notes.push(format!(
                            "promote tier stopped: {e}; cursor held before `{}`",
                            batch[0].id
                        ));
                        break 'tier;
                    }
                }
                // Refused by memory (a run started inside an agent turn): an
                // error, so the pass stays due for the scheduled run.
                Step::Stop(note) if note.contains(crate::verify::FORBIDDEN) => {
                    report.errors.push(note);
                    break 'tier;
                }
                Step::Stop(note) => {
                    report.notes.push(note);
                    break 'tier;
                }
            }
        }
        if unusable > 0 {
            *skipped.entry("no usable reply".into()).or_default() += unusable;
        }
        cursor = Cursor::of(&batch[batch.len() - 1]);
        // Saved per batch: a crash must not re-spend its call.
        if let Err(e) = crate::functions::state_set(iii, &cursor_key(bank), json!(cursor)).await {
            report.notes.push(format!("promote cursor not saved: {e}"));
            break;
        }
    }
    for (what, counts) in [("refused", &refused), ("skipped", &skipped)] {
        let total: usize = counts.values().sum();
        if total > 0 {
            let why: Vec<String> = counts.iter().map(|(k, n)| format!("{k} {n}")).collect();
            report
                .notes
                .push(format!("promote: {what} {total} ({})", why.join(", ")));
        }
    }
}

/// Judge one batch and write each durable line that passes [`check`].
#[allow(clippy::too_many_arguments)]
async fn promote_batch<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    opts: &PromoteOptions,
    batch: &[MemoryRow],
    budget: &mut usize,
    report: &mut BankReport,
    refused: &mut BTreeMap<String, usize>,
    skipped: &mut BTreeMap<String, usize>,
) -> Step {
    report.llm_calls += 1;
    let result = iii
        .complete(
            &opts.model,
            PROMOTE_SYSTEM,
            prompt(batch),
            MAX_OUTPUT_TOKENS,
        )
        .await;
    if let Ok(reply) = &result {
        crate::consolidate::tally_usage(report, &reply["usage"]);
    }
    let items = match classify(&result) {
        Outcome::Reply(text) => match parse_reply(&text) {
            Ok(items) => items,
            Err(e) => return Step::Unusable(e),
        },
        Outcome::Transport(e) => return Step::Stop(format!("promote tier stopped: {e}")),
        Outcome::InputShaped(e) => return Step::Unusable(e),
    };
    for item in items {
        let Item::Durable { line, text } = item else {
            continue;
        };
        let Some(row) = line
            .strip_prefix('l')
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| batch.get(n.checked_sub(1)?))
        else {
            continue;
        };
        let new = match check(&row.text, &text) {
            Ok(new) => new,
            Err(why) => {
                tracing::debug!(bank, id = %row.id, why, "promote rewrite refused");
                report.decisions_refused += 1;
                *refused.entry(why.into()).or_default() += 1;
                continue;
            }
        };
        if *budget == 0 {
            report.capped += 1;
            return Step::Capped;
        }
        let keys: Vec<String> = ticket_keys(&row.text).into_iter().collect();
        let reason = format!(
            "promoted off the ticket: {} kept as an entity",
            keys.join(", ")
        );
        let expected = match link(iii, bank, row, &keys, &reason).await {
            Ok(Some(expected)) => expected,
            Ok(None) => {
                *skipped
                    .entry(format!("more than {} handles", crate::alias::MAX_HANDLES))
                    .or_default() += 1;
                continue;
            }
            Err(e) => return Step::Stop(format!("promote tier stopped: {e}")),
        };
        let payload = json!({
            "bank": bank,
            "id": row.id,
            "text": new,
            "reason": reason,
            "expected_memory": expected,
        });
        let reply = match call(iii, "memory::correct", payload).await {
            Ok(reply) => reply,
            Err(e) => return Step::Stop(format!("promote tier stopped: {e}")),
        };
        if reply.get("corrected") != Some(&Value::Bool(true)) {
            let why = reply
                .get("skipped")
                .and_then(Value::as_str)
                .unwrap_or("not corrected");
            *skipped.entry(why.into()).or_default() += 1;
            continue;
        }
        report.decisions_promoted += 1;
        *budget = budget.saturating_sub(1);
        // A live twin of the rewrite takes the line as it is (memory's twin
        // path), without the keys: link it too, unless it is pinned.
        let held = serde_json::from_value::<MemoryRow>(reply["memory"].clone())
            .ok()
            .filter(|m| !m.pinned);
        let linked = match held {
            Some(held) => link(iii, bank, &held, &keys, &reason).await,
            None => Ok(None),
        };
        match linked {
            Ok(Some(_)) => {}
            Ok(None) => report.notes.push(format!(
                "promote: the record that took `{}` does not carry {}",
                row.id,
                keys.join(", ")
            )),
            Err(e) => return Step::Stop(format!("promote tier stopped: {e}")),
        }
    }
    Step::Done
}

/// Puts the `keys` a record's entities lack on it with a guarded
/// `memory::update`. `Some` is the record to guard the next write with
/// (as read when it already had them), `None` that they do not fit.
async fn link<T: ConsolidationTransport + ?Sized>(
    iii: &T,
    bank: &str,
    row: &MemoryRow,
    keys: &[String],
    reason: &str,
) -> Result<Option<Value>, String> {
    let mut entities = crate::alias::entities(row);
    let missing: Vec<String> = keys
        .iter()
        .filter(|k| !entities.contains(k))
        .cloned()
        .collect();
    if missing.is_empty() {
        return Ok(Some(row.expected_snapshot()));
    }
    entities.extend(missing);
    // An older memory worker keeps the first eight handles of an update.
    if entities.len() > crate::alias::MAX_HANDLES {
        return Ok(None);
    }
    let payload = json!({
        "bank": bank,
        "id": row.id,
        "entities": entities,
        "expected_memory": row.expected_snapshot(),
        "reason": reason,
    });
    Ok(Some(
        call(iii, "memory::update", payload).await?["memory"].clone(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "Ficou decidido (premissa no KAN-156) que X";

    #[test]
    fn the_key_and_its_connector_words_may_go() {
        assert_eq!(
            check(OLD, " ficou decidido que X "),
            Ok("ficou decidido que X".into())
        );
        assert_eq!(
            check(
                "Decided in MOT-12 and KAN-3: use pnpm.",
                "Decided: use pnpm."
            ),
            Ok("Decided: use pnpm.".into())
        );
        assert!(check("Para o KAN-162: o e2e falha.", "o e2e falha.").is_ok());
        // The first "no" goes with the key, the second stays.
        assert!(
            check(
                "Decidido no KAN-1 no deploy: usar X.",
                "Decidido no deploy: usar X."
            )
            .is_ok()
        );
        assert!(check("Per the KAN-1 ticket, use X.", "Use X.").is_ok());
    }

    #[test]
    fn a_ticket_that_is_the_subject_or_a_noun_away_from_its_key_stays() {
        // The ticket is the subject: without it the line says nothing.
        assert_eq!(
            check(
                "No repositório claude-code, o KAN-180 adiciona um botão.",
                "No repositório claude-code, adiciona um botão."
            ),
            Err(CHANGED)
        );
        assert_eq!(
            check("O ticket KAN-167 foi criado.", "Foi criado."),
            Err(CHANGED)
        );
        assert_eq!(
            check(
                "KAN-170 (leitor) junta os achados.",
                "(leitor) junta os achados."
            ),
            Err(CHANGED)
        );
        // "ticket" away from its key is a word of the sentence.
        assert_eq!(
            check(
                "Em cada ticket do KAN-162, um apontamento fica aberto.",
                "Em cada um apontamento fica aberto."
            ),
            Err(CHANGED)
        );
        // A key in brackets, or after a preposition, is a reference.
        assert!(
            check(
                "No repositório claude-code (KAN-177), a travessia lê uma vez.",
                "No repositório claude-code, a travessia lê uma vez."
            )
            .is_ok()
        );
        assert!(check("No KAN-174, um pai é encontrado.", "Um pai é encontrado.").is_ok());
    }

    #[test]
    fn any_other_dropped_word_is_refused() {
        assert_eq!(check(OLD, "ficou que X"), Err(CHANGED));
        // A connector away from the key, or after it, is a word of the fact
        // ("no" is a negation in English), in the middle or at the end.
        assert_eq!(
            check("Use no retries (premissa no KAN-1).", "Use retries."),
            Err(CHANGED)
        );
        assert_eq!(
            check("Decided in KAN-1: no retries.", "Decided: retries."),
            Err(CHANGED)
        );
        assert_eq!(
            check("Decidido no KAN-1: usar X no", "Decidido: usar X"),
            Err(CHANGED)
        );
    }

    #[test]
    fn an_added_changed_or_moved_word_is_refused() {
        for new in [
            "ficou decidido que X e Y",
            "ficou decidido que Y",
            "que ficou decidido X",
        ] {
            assert_eq!(check(OLD, new), Err(CHANGED), "{new}");
        }
    }

    #[test]
    fn a_changed_number_is_refused() {
        assert_eq!(
            check(
                "Decided in MOT-12: retry 3 times.",
                "Decided: retry 4 times."
            ),
            Err("a number of the line is gone")
        );
        // The key's own number goes with it.
        assert!(
            check(
                "Decided in MOT-12: retry 3 times.",
                "Decided: retry 3 times."
            )
            .is_ok()
        );
    }

    #[test]
    fn a_kept_key_or_an_empty_text_is_refused() {
        let kept = Err("still names a ticket key");
        assert_eq!(check(OLD, "ficou decidido no KAN-156 que X"), kept);
        assert_eq!(check(OLD, "ficou decidido no kan-156 que X"), kept);
        assert_eq!(check(OLD, OLD), kept);
        // A key inside a longer word still names a work item.
        assert_eq!(
            check(
                "Decided in KAN-1: follow the KAN-2/KAN-3 split.",
                "Decided: follow the KAN-2/KAN-3 split."
            ),
            kept
        );
        let glued = "Decided in KAN-1,KAN-2: use X.";
        assert_eq!(check(glued, glued), kept);
        assert_eq!(check("premissa no KAN-156", "  ()  "), Err("empty text"));
    }

    #[test]
    fn a_dropped_added_or_moved_symbol_is_refused() {
        for (old, new) in [
            (
                "Decidido no KAN-1: timeout ≤ 30s.",
                "Decidido: timeout 30s.",
            ),
            ("Decided in KAN-1: x ≠ 5.", "Decided: x 5."),
            ("Decided in KAN-1: costs $5.", "Decided: costs 5."),
            (
                "Decided in KAN-1: x 5 and y ≤ 3.",
                "Decided: x ≤ 5 and y 3.",
            ),
        ] {
            assert_eq!(check(old, new), Err(CHANGED), "{new}");
        }
        assert!(
            check(
                "Decidido no KAN-1: timeout ≤ 30s.",
                "Decidido: timeout ≤ 30s."
            )
            .is_ok()
        );
    }

    #[test]
    fn ticket_keys_follow_memorys_rule() {
        assert_eq!(
            ticket_keys("A rodada 14 do KAN-158 e o MOT-5934 (PRE-ABC-12)."),
            BTreeSet::from(["abc-12".into(), "kan-158".into(), "mot-5934".into()])
        );
        for durable in [
            "Files are UTF-8 and hashed with SHA-256 (ISO-8601 dates).",
            "HTTP-2 and CVE-2024-1234 are not work items.",
            "O usuário mora em São Paulo (UTC-3), fuso GMT-3.",
            "Keys are RSA-4096, IEEE-754, PEP-8.",
            "The user prefers GLM-4.6, DeepSeek-R1-0528 and Kimi-K2-0905.",
            "Lowercase kan-158, KAN-158x and ABCDEFGHIJK-1 are no keys.",
        ] {
            assert!(ticket_keys(durable).is_empty(), "{durable}");
        }
    }

    #[test]
    fn garbage_unknown_kinds_and_a_durable_without_text_fail_to_parse() {
        assert!(parse_reply("All status.").is_err());
        assert!(parse_reply(r#"{"lines":[{"line":"l1","kind":"maybe"}]}"#).is_err());
        assert!(parse_reply(r#"{"lines":[{"line":"l1","kind":"durable"}]}"#).is_err());
        assert_eq!(
            parse_reply(
                "```json\n{\"lines\":[{\"line\":\"l1\",\"kind\":\"status\"},\
                 {\"line\":\"l2\",\"kind\":\"durable\",\"text\":\"t\"}]}\n```"
            ),
            Ok(vec![
                Item::Status { line: "l1".into() },
                Item::Durable {
                    line: "l2".into(),
                    text: "t".into()
                },
            ])
        );
    }
}
