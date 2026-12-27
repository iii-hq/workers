//! `memory::save/get/list/update/delete/pin` — memory CRUD. Every mutation
//! goes through the bank's commit choke point and emits an item event.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::MemoryError;
use crate::events::ItemEvent;
use crate::journal::{By, Cause, Kind};
use crate::store::{Bank, Change};
use crate::types::{
    Confidence, Memory, Provenance, TRANSIENT_TAG, fingerprint, now_ms, stated_now_ms,
};

/// Normalized labels: trimmed, lowercased, empty dropped, capped at eight
/// plus `extra`, which the cap neither counts nor drops.
fn normalize(labels: Vec<String>, extra: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for label in labels.into_iter().map(|l| l.trim().to_lowercase()) {
        if !label.is_empty() && has_room(&out, &label, extra) {
            out.push(label);
        }
    }
    out
}

/// Whether `label` fits beside `labels`, under [`normalize`]'s cap.
fn has_room(labels: &[String], label: &str, extra: &str) -> bool {
    if label == extra {
        !labels.iter().any(|l| l == extra)
    } else {
        labels.iter().filter(|l| *l != extra).count() < 8
    }
}

/// Entity handles: `user` is the extra one (extraction writes eight handles
/// and then `user`, and an edit sends them all back).
fn normalize_entities(entities: Vec<String>) -> Vec<String> {
    normalize(entities, crate::scope::LAYER_ENTITY)
}

/// Tags: `transient` is the extra one, as it says when a memory ends and not
/// what it is about.
fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    normalize(tags, TRANSIENT_TAG)
}

/// The text bound, after redaction; a note saved or revised from a turn is short.
fn check_text(text: &str, in_turn: bool) -> Result<(), MemoryError> {
    // A note counts characters, so a non-English one is not cut short; the
    // bound outside a turn keeps counting bytes, as it always has.
    let (len, max) = if in_turn {
        (text.chars().count(), 500)
    } else {
        (text.len(), 2_000)
    };
    if len < 3 || len > max {
        return Err(MemoryError::InvalidInput(format!(
            "text must be 3..{max} characters"
        )));
    }
    Ok(())
}

/// From a turn, `label` may not be added: the `user` entity puts a memory in
/// every repository's layer, the `demoted-rule` tag changes what promotion
/// may pick. None can be removed: a turn edits only notes that hold neither
/// ([`a_turns_note`]).
fn refuse_label(labels: &[String], label: &str, kind: &str) -> Result<(), MemoryError> {
    if labels.iter().any(|l| l.trim().to_lowercase() == label) {
        return Err(crate::scope::not_from_a_turn(format_args!(
            "adding the `{label}` {kind}"
        )));
    }
    Ok(())
}

/// A memory a turn may revise or bring back: a note saved from a turn, read
/// only in its bank (not pinned, not about the user, not a demoted rule line).
fn a_turns_note(memory: &Memory) -> bool {
    let no = |labels: &[String], label: &str| !labels.iter().any(|l| l == label);
    memory.is_agent_note()
        && !memory.pinned
        && no(&memory.entities, crate::scope::LAYER_ENTITY)
        && no(&memory.tags, crate::learned::DEMOTED_TAG)
}

/// Starts the error of a write on a retired record.
const MEMORY_RETIRED: &str = "memory_retired";

/// What a caller refused on a retired record does with the live one instead.
fn act_on_live(in_turn: bool) -> &'static str {
    if in_turn {
        "delete that memory or save a new note instead"
    } else {
        "update or delete that memory instead"
    }
}

/// The refusal of a turn writing a pinned memory.
fn pinned_from_a_turn(id: &str) -> MemoryError {
    crate::scope::not_from_a_turn(format_args!(
        "changing or deleting the pinned memory `{id}`"
    ))
}

/// Inputs for one save transition (grouped: clippy arity cap, and the
/// call sites read better named).
#[derive(Clone)]
struct SaveInput {
    id: String,
    text: String,
    entities: Vec<String>,
    tags: Vec<String>,
    pinned: bool,
    source: Option<Provenance>,
    now: u64,
    /// A re-observation adds `entities` too, not only tags.
    merge_entities: bool,
    /// The user's own restatement (a save from outside a turn): only that
    /// adds corroboration.
    corroborates: bool,
}

/// The save state transition, pure so its invariants are testable:
/// - same fingerprint + live: reinforce (corroboration + 1 when the input
///   corroborates, revision + 1);
/// - same fingerprint + retired: RESURRECT — clear the tombstone and
///   CONTINUE the revision counter (a fresh revision-0 record would lose
///   to the tombstone under last-wins replay on the next boot);
/// - unknown fingerprint: a fresh record.
fn save_transition(existing: Option<Memory>, input: SaveInput) -> (Memory, ItemEvent, bool) {
    let SaveInput {
        id,
        text,
        entities,
        tags,
        pinned,
        source,
        now,
        merge_entities,
        corroborates,
    } = input;
    match existing {
        Some(existing) => {
            let live = existing.is_live();
            let mut f = existing;
            if !live {
                f.invalid_at = None;
                f.superseded_by = None;
            }
            // A re-observation can add labels; it never removes others.
            for tag in normalize_tags(tags) {
                if !f.tags.contains(&tag) && has_room(&f.tags, &tag, TRANSIENT_TAG) {
                    f.tags.push(tag);
                }
            }
            if merge_entities {
                for entity in normalize_entities(entities) {
                    if !f.entities.contains(&entity) && f.entities.len() < 8 {
                        f.entities.push(entity);
                    }
                }
            }
            if corroborates {
                f.corroboration = f.corroboration.saturating_add(1);
                // Not when the worker moves a rule back: nobody said that.
                if !merge_entities {
                    f.make_theirs();
                }
            }
            f.pinned = f.pinned || pinned;
            f.updated_at = now;
            f.stated_at = Some(now);
            f.revision += 1;
            if live {
                (f, ItemEvent::Updated, false)
            } else {
                (f, ItemEvent::Created, true)
            }
        }
        None => (
            Memory {
                id,
                text,
                entities: normalize_entities(entities),
                tags: normalize_tags(tags),
                confidence: Confidence::Stated,
                corroboration: 0,
                pinned,
                source,
                created_at: now,
                updated_at: now,
                invalid_at: None,
                superseded_by: None,
                revision: 0,
                stated_at: Some(now),
            },
            ItemEvent::Created,
            true,
        ),
    }
}

/// A save into the default bank that names no entities is the user's own
/// (the memory page's add field, the CLI): about the user, so it is read
/// under every directory bank too. A save from a turn is the agent's note,
/// never tagged as the user's.
fn about_the_user(entities: &[String], bank: &str, default_bank: &str, in_turn: bool) -> bool {
    !in_turn && entities.iter().all(|e| e.trim().is_empty()) && bank == default_bank
}

/// Where a save came from: the turn it was called from (invocation
/// baggage: its session and turn id), else the session the request names.
fn save_source(named: Option<String>, caller: crate::scope::Caller) -> Option<Provenance> {
    let (session_id, turn_id) = match caller.session_id {
        Some(session_id) => (session_id, caller.turn_id),
        None => (named?, None),
    };
    Some(Provenance {
        session_id: Some(session_id),
        turn_id,
        ..Provenance::default()
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SaveRequest {
    /// Target bank; omitted: the calling session's bank, else the configured
    /// default. From a turn only the turn's own bank.
    #[serde(default)]
    pub bank: Option<String>,
    /// The memory, one self-contained sentence.
    pub text: String,
    /// Entity handles (people/projects/tools) used as a retrieval signal.
    /// None into the default bank from outside a turn (the memory page, the
    /// CLI): `user`, read under every repository's bank. From a turn `user`
    /// is refused.
    #[serde(default)]
    pub entities: Vec<String>,
    /// Topical labels for filtering within the bank (organization, not
    /// ranking).
    #[serde(default)]
    pub tags: Vec<String>,
    /// Refused from a turn.
    #[serde(default)]
    pub pinned: bool,
    /// Provenance session for a save made outside a turn on behalf of a
    /// conversation. A save from a turn records that turn's session and turn
    /// id instead.
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SaveResponse {
    pub memory: Memory,
    /// False when the text fingerprint matched an existing memory (it was
    /// reinforced instead, or, from a turn, left as it was).
    pub created: bool,
}

pub async fn save(deps: &Deps, req: SaveRequest) -> Result<SaveResponse, MemoryError> {
    save_in(deps, req, false).await
}

/// [`save`]; `demoting`: a `learned` line moving back to memories. A bank
/// trashed since is not brought back (`BankNotFound`), and a memory that
/// already holds the line gains the request's entities, so it is read
/// wherever the line was.
pub(crate) async fn save_in(
    deps: &Deps,
    req: SaveRequest,
    demoting: bool,
) -> Result<SaveResponse, MemoryError> {
    // A demotion is the worker's own write, whatever baggage its job carries.
    let caller = if demoting {
        crate::scope::Caller::default()
    } else {
        crate::scope::Caller::from_baggage()
    };
    let in_turn = caller.in_turn();
    let text = req.text.trim();
    crate::redact::reject_injection("text", text)?;
    // Redact before the fingerprint: dedup and the stored text agree, and
    // the caller sees what was kept in the returned record. Bounded after:
    // stripping invisible characters can shorten the text or empty it.
    let redaction = crate::redact::redact(text);
    let text = redaction.text.trim().to_string();
    check_text(&text, in_turn)?;
    // Short fields too, before normalization lowercases them (a lowercased
    // key still leaks its material, and the key shapes are case-sensitive).
    let (mut entities, mut tags) = (req.entities, req.tags);
    let mut labels = redaction.labels;
    labels.extend(crate::redact::drop_secrets(&mut entities));
    labels.extend(crate::redact::drop_secrets(&mut tags));
    // From a turn: a note, read only where the turn's own memories are.
    let turn = if in_turn {
        let Some(turn_id) = caller.turn_id.clone() else {
            return Err(MemoryError::Forbidden(
                "a save from inside a turn needs its turn id (`iii.message.id`)".into(),
            ));
        };
        if req.pinned {
            return Err(crate::scope::not_from_a_turn("saving a pinned memory"));
        }
        refuse_label(&entities, crate::scope::LAYER_ENTITY, "entity")?;
        refuse_label(&tags, crate::learned::DEMOTED_TAG, "tag")?;
        Some((turn_id, deps.config().await.max_memories_per_turn))
    } else {
        None
    };
    let (bank_name, _) = crate::scope::write_bank(deps, &caller, req.bank.clone(), false).await?;
    let default_bank = deps.config().await.default_bank.clone();
    if about_the_user(&entities, &bank_name, &default_bank, in_turn) {
        crate::scope::into_layer(&mut entities);
    }
    let store = deps.store().await;
    // A save from a turn never brings back a bank trashed since `write_bank`.
    let (bank, bank_created) = if demoting || in_turn {
        store
            .ensure_extraction_bank(&bank_name, &default_bank)
            .await?
    } else {
        store.ensure_bank(&bank_name, None).await?
    };
    if bank_created {
        deps.emitter.bank("created", &bank_name).await;
    }

    let input = SaveInput {
        id: fingerprint(&text),
        text,
        entities,
        tags,
        pinned: req.pinned,
        source: save_source(req.session_id, caller),
        now: stated_now_ms(),
        merge_entities: demoting,
        corroborates: !in_turn,
    };
    // The same text saved twice at once: the commit that lands second
    // re-reads and corroborates the first instead of failing.
    let mut tries = 0;
    let (memory, event, created) = loop {
        let existing = bank.get(&input.id).await;
        // A text a newer memory replaced stays retired: never both lines live.
        if let Some(old) = existing.as_ref().filter(|m| !m.is_live())
            && let Some(live) = bank.live_successor(&old.id).await
        {
            return Err(MemoryError::InvalidInput(format!(
                "{MEMORY_RETIRED}: this text was superseded by memory `{}`; {}",
                live.id,
                act_on_live(in_turn)
            )));
        }
        if let Some((turn_id, cap)) = &turn {
            turn_may_save(&bank, existing.as_ref(), turn_id, *cap).await?;
            // A turn's echo of a line it may not revise is not the user saying it again.
            if let Some(live) = existing
                .as_ref()
                .filter(|m| m.is_live() && !a_turns_note(m))
            {
                return Ok(SaveResponse {
                    memory: live.clone(),
                    created: false,
                });
            }
        }
        let mut next = save_transition(existing.clone(), input.clone());
        if turn.is_some() && next.2 {
            // Brought back from a turn: this turn's note now, under its cap.
            next.0.source = input.source.clone();
        }
        if bank
            .commit_expected(next.0.clone(), existing.as_ref())
            .await?
            .is_some()
        {
            break next;
        }
        tries += 1;
        if tries == COMMIT_TRIES {
            return Err(still_changing(&input.id));
        }
    };
    let reason = crate::redact::reason(&labels);
    let by = if demoting {
        By::Nightly
    } else {
        by(in_turn, None)
    };
    let cause = Cause::by(by).why(reason.as_deref());
    let cause = if event == ItemEvent::Updated {
        cause.kind(Kind::Said)
    } else {
        cause
    };
    deps.emitter.item(event, &bank, &memory, cause).await;
    crate::embed_client::spawn_backfill(deps, &bank_name);
    Ok(SaveResponse { memory, created })
}

/// Whether a save from `turn_id` may write over `existing`: a live memory is
/// only restated (no corroboration; its tags may grow when it is a turn's
/// note, `user` and `demoted-rule` were refused on the request), a new line
/// counts against the turn's `cap`, and a retired one comes back only when
/// it is a note a turn may revise.
async fn turn_may_save(
    bank: &Bank,
    existing: Option<&Memory>,
    turn_id: &str,
    cap: usize,
) -> Result<(), MemoryError> {
    if existing.is_some_and(Memory::is_live) {
        return Ok(());
    }
    if let Some(old) = existing.filter(|old| !a_turns_note(old)) {
        return Err(crate::scope::not_from_a_turn(format_args!(
            "bringing back the retired memory `{}`",
            old.id
        )));
    }
    // shortcut: two saves racing at the cap can both land; count under the bank lock if a turn ever saves in parallel.
    if bank.saved_in_turn(turn_id).await >= cap {
        return Err(MemoryError::Forbidden(format!(
            "this turn already saved {cap} memories, the `max_memories_per_turn` cap"
        )));
    }
    Ok(())
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct GetRequest {
    /// Bank; omitted: the calling session's bank, else the configured default.
    #[serde(default)]
    pub bank: Option<String>,
    pub id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct GetResponse {
    pub memory: Memory,
}

pub async fn get(deps: &Deps, req: GetRequest) -> Result<GetResponse, MemoryError> {
    let bank_name = crate::scope::request_bank(deps, req.bank.clone()).await?;
    let store = deps.store().await;
    let bank = store.bank(&bank_name).await?;
    let memory = bank
        .get(&req.id)
        .await
        .ok_or_else(|| MemoryError::MemoryNotFound(req.id.clone()))?;
    Ok(GetResponse { memory })
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// Bank; omitted: the calling session's bank, else the configured default.
    #[serde(default)]
    pub bank: Option<String>,
    /// Page size, default 50, max 500.
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: Option<usize>,
    /// Include superseded/tombstoned records (the history view).
    #[serde(default)]
    pub include_superseded: Option<bool>,
    /// Only memories carrying this tag.
    #[serde(default)]
    pub tag: Option<String>,
    /// Also the titles of the conversations this page's memories came from
    /// (`titles`). Ignored from inside a turn.
    #[serde(default)]
    pub titles: bool,
    /// Also when this page's memories stop being told (`until`).
    #[serde(default)]
    pub until: bool,
    /// Only these memories, 500 at most, all in one page (`limit` and
    /// `offset` are ignored): what changed, read again.
    #[serde(default)]
    pub ids: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResponse {
    pub memories: Vec<Memory>,
    /// How many match the request, on every page.
    pub total: usize,
    /// Live memories the bank holds, whatever the request asks for.
    pub live: usize,
    /// With `titles`: conversation titles by `source.session_id`. One that
    /// was deleted or has no title is left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub titles: Option<BTreeMap<String, String>>,
    /// With `until`: by memory id, the instant (epoch ms) from which no turn
    /// is told the memory unless it is said again; past, it is told no more,
    /// and 0 when every ticket it names is closed. Only those that stop:
    /// unpinned, naming a ticket, a pull request or a commit, or tagged
    /// `transient`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<BTreeMap<String, u64>>,
}

pub async fn list(deps: &Deps, req: ListRequest) -> Result<ListResponse, MemoryError> {
    let bank_name = crate::scope::request_bank(deps, req.bank.clone()).await?;
    let store = deps.store().await;
    let bank = store.bank(&bank_name).await?;
    if req.ids.as_ref().is_some_and(|ids| ids.len() > 500) {
        return Err(MemoryError::InvalidInput(
            "`ids` takes 500 memories at most".into(),
        ));
    }
    let (limit, offset) = match req.ids {
        Some(_) => (500, 0),
        None => (req.limit.unwrap_or(50).min(500), req.offset.unwrap_or(0)),
    };
    let ids = req.ids.map(HashSet::from_iter);
    let (memories, total) = bank
        .list_of(
            ids.as_ref(),
            limit,
            offset,
            req.include_superseded.unwrap_or(false),
            req.tag.as_deref(),
        )
        .await;
    let titles = if req.titles && !crate::scope::Caller::from_baggage().in_turn() {
        let sessions = memories
            .iter()
            .filter_map(|m| m.source.as_ref()?.session_id.as_deref());
        Some(crate::titles::titles(&deps.iii, sessions).await)
    } else {
        None
    };
    let until = req.until.then(|| {
        memories
            .iter()
            .filter_map(|m| Some((m.id.clone(), until(deps, m)?)))
            .collect()
    });
    Ok(ListResponse {
        memories,
        total,
        live: bank.counts().await.0,
        titles,
        until,
    })
}

/// When `memory` stops being told, by the rules the injection hook applies
/// (`hooks::untold`): 0 for one whose tickets are all closed, whatever their
/// key looks like, else [`Memory::told_until`].
fn until(deps: &Deps, memory: &Memory) -> Option<u64> {
    let live = memory.is_live() && !memory.pinned;
    if live && deps.closed_tickets.hides(&memory.text) {
        return Some(0);
    }
    memory.told_until()
}

/// Shared response for update/delete/pin.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MemoryResponse {
    pub memory: Memory,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct UpdateRequest {
    /// Bank; omitted: the calling session's bank, else the configured default.
    #[serde(default)]
    pub bank: Option<String>,
    pub id: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub entities: Option<Vec<String>>,
    /// Replace the tag set (empty list clears).
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub pinned: Option<bool>,
    /// A person says it again: it counts as said once more, now, and a
    /// forgotten one is told again. Refused from inside a turn.
    #[serde(default)]
    pub again: bool,
    /// True: told for a week from now, then no more (the `transient` tag,
    /// stated now). False: told until a person says otherwise, unless its
    /// text names a ticket, a pull request or a commit, which ends with it.
    #[serde(default)]
    pub week: Option<bool>,
    /// Optional snapshot of the memory as the caller read it (a full record
    /// or a revision-bound projection): the write is refused when the memory
    /// changed since.
    #[serde(default)]
    pub expected_memory: Option<serde_json::Value>,
    /// Why, carried on the `memory::on-item-changed` event this call emits
    /// (not persisted on the record). Secrets redacted, trimmed, capped at
    /// 500 chars.
    #[serde(default)]
    pub reason: Option<String>,
}

pub async fn update(deps: &Deps, req: UpdateRequest) -> Result<MemoryResponse, MemoryError> {
    // A write that lands between the read and the commit re-reads.
    for _ in 0..COMMIT_TRIES {
        if let Some(updated) = update_once(deps, req.clone()).await? {
            return Ok(updated);
        }
    }
    Err(still_changing(&req.id))
}

async fn update_once(
    deps: &Deps,
    req: UpdateRequest,
) -> Result<Option<MemoryResponse>, MemoryError> {
    let caller = crate::scope::Caller::from_baggage();
    let in_turn = caller.in_turn();
    if in_turn && req.pinned.is_some() {
        return Err(crate::scope::not_from_a_turn(
            "pinning or unpinning a memory",
        ));
    }
    if in_turn && req.again {
        return Err(crate::scope::not_from_a_turn("saying a memory again"));
    }
    let (bank_name, _) = crate::scope::write_bank(deps, &caller, req.bank.clone(), false).await?;
    let store = deps.store().await;
    let bank = store.bank(&bank_name).await?;
    let mut memory = bank
        .get(&req.id)
        .await
        .ok_or_else(|| MemoryError::MemoryNotFound(req.id.clone()))?;
    // An edit of a retired record is never shown (its words only route recall
    // to the live memory); a record retired after this read fails the commit,
    // and the retry lands here.
    let forgotten = !memory.is_live();
    if forgotten && !(req.again && bank.live_successor(&memory.id).await.is_none()) {
        return Err(MemoryError::InvalidInput(
            match bank.live_successor(&memory.id).await {
                Some(live) => format!(
                    "{MEMORY_RETIRED}: memory `{}` was superseded by `{}`; {}",
                    memory.id,
                    live.id,
                    act_on_live(in_turn)
                ),
                None => format!(
                    "{MEMORY_RETIRED}: memory `{}` is retired and no live memory replaced it; \
                     save its text again to bring it back",
                    memory.id
                ),
            },
        ));
    }
    if in_turn && memory.pinned {
        return Err(pinned_from_a_turn(&memory.id));
    }
    if in_turn && !a_turns_note(&memory) {
        return Err(MemoryError::Forbidden(format!(
            "memory `{}` is not a note saved from a turn, or it is read beyond this bank; \
             from inside a turn, delete it and save the corrected text instead",
            memory.id
        )));
    }
    if let Some(snapshot) = &req.expected_memory
        && !crate::store::snapshot_matches(&memory, snapshot)?
    {
        return Err(MemoryError::InvalidInput(format!(
            "memory `{}` changed since expected snapshot",
            memory.id
        )));
    }
    let asked = clamp_reason(req.reason);
    let by = by(in_turn, asked.as_deref());
    let expected = memory.clone();
    let mut text_changed = false;
    let mut labels: Vec<&'static str> = Vec::new();
    if let Some(text) = req.text {
        crate::redact::reject_injection("text", &text)?;
        // Bounded after redaction, as in `save`.
        let redaction = crate::redact::redact(text.trim());
        let text = redaction.text.trim().to_string();
        check_text(&text, in_turn)?;
        labels.extend(redaction.labels);
        // A text edit restates the fact; pin/tag/entity edits do not.
        text_changed = memory.text != text;
        if text_changed {
            memory.stated_at = Some(stated_now_ms());
        }
        memory.text = text;
    }
    // Redacted before normalization lowercases them (see `save`).
    if let Some(mut entities) = req.entities {
        labels.extend(crate::redact::drop_secrets(&mut entities));
        let entities = normalize_entities(entities);
        if in_turn {
            refuse_label(&entities, crate::scope::LAYER_ENTITY, "entity")?;
        }
        memory.entities = entities;
    }
    if let Some(mut tags) = req.tags {
        labels.extend(crate::redact::drop_secrets(&mut tags));
        let tags = normalize_tags(tags);
        if in_turn {
            refuse_label(&tags, crate::learned::DEMOTED_TAG, "tag")?;
        }
        memory.tags = tags;
    }
    if let Some(week) = req.week {
        memory.tags.retain(|t| t != TRANSIENT_TAG);
        if week {
            memory.tags.insert(0, TRANSIENT_TAG.into());
            memory.stated_at = Some(stated_now_ms());
        }
    }
    if let Some(pinned) = req.pinned {
        memory.pinned = pinned;
    }
    if req.again {
        memory.invalid_at = None;
        memory.superseded_by = None;
        memory.corroboration = memory.corroboration.saturating_add(1);
        memory.stated_at = Some(stated_now_ms());
    }
    if by == By::You && (req.again || text_changed) {
        memory.make_theirs();
    }
    // A legacy record goes by `updated_at`, which moves below: pin it first.
    memory.stated_at = Some(memory.last_stated());
    memory.updated_at = now_ms();
    memory.revision += 1;
    if bank
        .commit_expected(memory.clone(), Some(&expected))
        .await?
        .is_none()
    {
        return Ok(None);
    }
    let reason = update_reason(asked, &labels);
    let mut cause = Cause::by(by).why(reason.as_deref());
    if req.again && !forgotten {
        cause = cause.kind(Kind::Said);
    }
    let event = if forgotten {
        ItemEvent::Created
    } else {
        ItemEvent::Updated
    };
    deps.emitter.item(event, &bank, &memory, cause).await;
    // The commit dropped the vector of the old text; embed the new one.
    if text_changed || forgotten {
        crate::embed_client::spawn_backfill(deps, &bank_name);
    }
    Ok(Some(MemoryResponse { memory }))
}

/// An update event's reason: the caller's, then what redaction dropped.
fn update_reason(asked: Option<String>, labels: &[&'static str]) -> Option<String> {
    match (asked, crate::redact::reason(labels)) {
        (Some(asked), Some(redacted)) => Some(format!("{asked}; {redacted}")),
        (asked, redacted) => asked.or(redacted),
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct DeleteRequest {
    /// Bank; omitted: the calling session's bank, else the configured default.
    #[serde(default)]
    pub bank: Option<String>,
    pub id: String,
    /// The memory as the caller saw it, as in `memory::update`: refused when
    /// it changed since, one deleted meanwhile included. Omitted: deletes
    /// what is there, and one deleted before is answered as it is.
    #[serde(default)]
    pub expected_memory: Option<serde_json::Value>,
}

pub async fn delete(deps: &Deps, req: DeleteRequest) -> Result<MemoryResponse, MemoryError> {
    // A write that lands between the read and the commit re-reads.
    for _ in 0..COMMIT_TRIES {
        if let Some(deleted) = delete_once(deps, &req).await? {
            return Ok(deleted);
        }
    }
    Err(still_changing(&req.id))
}

async fn delete_once(
    deps: &Deps,
    req: &DeleteRequest,
) -> Result<Option<MemoryResponse>, MemoryError> {
    let caller = crate::scope::Caller::from_baggage();
    let (bank_name, layer) =
        crate::scope::write_bank(deps, &caller, req.bank.clone(), true).await?;
    let store = deps.store().await;
    let bank = store.bank(&bank_name).await?;
    let mut memory = bank
        .get(&req.id)
        .await
        .ok_or_else(|| MemoryError::MemoryNotFound(req.id.clone()))?;
    // From a turn: an unpinned memory the turn reads ("forget X"); the
    // tombstone is recoverable.
    if caller.in_turn() && memory.pinned {
        return Err(pinned_from_a_turn(&memory.id));
    }
    if layer && !crate::scope::layer_keeps(&bank_name, &deps.config().await.default_bank, &memory) {
        return Err(crate::scope::not_from_a_turn(format_args!(
            "deleting memory `{}` of bank `{bank_name}`, which this turn does not read",
            memory.id
        )));
    }
    if let Some(snapshot) = &req.expected_memory
        && !crate::store::snapshot_matches(&memory, snapshot)?
    {
        return Err(MemoryError::InvalidInput(format!(
            "memory `{}` changed since expected snapshot",
            memory.id
        )));
    }
    if memory.invalid_at.is_none() {
        let cause = Cause::by(by(caller.in_turn(), None));
        match tombstone(deps, &bank, memory, cause).await? {
            Some(deleted) => memory = deleted,
            None => return Ok(None),
        }
    }
    Ok(Some(MemoryResponse { memory }))
}

/// Who a write comes from: the turn it was called in, else the consolidation
/// worker, which says why of each change it makes, else a person, whose pages
/// send no reason.
fn by(in_turn: bool, reason: Option<&str>) -> By {
    match (in_turn, reason) {
        (true, _) => By::Agent,
        (false, Some(_)) => By::Nightly,
        (false, None) => By::You,
    }
}

/// Tombstones `memory` as read (sets `invalid_at`) and emits `deleted` with
/// the `cause`'s reason. `Ok(None)`: it changed since the read, and nothing
/// was written.
pub(crate) async fn tombstone(
    deps: &Deps,
    bank: &Bank,
    mut memory: Memory,
    cause: Cause<'_>,
) -> Result<Option<Memory>, MemoryError> {
    let expected = memory.clone();
    memory.invalid_at = Some(now_ms());
    memory.updated_at = now_ms();
    memory.revision += 1;
    if bank
        .commit_expected(memory.clone(), Some(&expected))
        .await?
        .is_none()
    {
        return Ok(None);
    }
    deps.emitter
        .item(ItemEvent::Deleted, bank, &memory, cause)
        .await;
    Ok(Some(memory))
}

/// Tries of a read/modify/write before a still-changing record fails the call.
const COMMIT_TRIES: usize = 3;

fn still_changing(id: &str) -> MemoryError {
    MemoryError::InvalidInput(format!(
        "memory `{id}` kept changing during the write; retry"
    ))
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct PinRequest {
    /// Bank; omitted: the calling session's bank, else the configured default.
    #[serde(default)]
    pub bank: Option<String>,
    pub id: String,
    pub pinned: bool,
}

pub async fn pin(deps: &Deps, req: PinRequest) -> Result<MemoryResponse, MemoryError> {
    update(
        deps,
        UpdateRequest {
            bank: req.bank,
            id: req.id,
            text: None,
            entities: None,
            tags: None,
            pinned: Some(req.pinned),
            again: false,
            week: None,
            expected_memory: None,
            reason: None,
        },
    )
    .await
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct SupersedeRequest {
    /// Bank; omitted: the calling session's bank, else the configured default.
    #[serde(default)]
    pub bank: Option<String>,
    /// Memory to retire.
    pub id: String,
    /// Live memory that replaces it.
    pub superseded_by: String,
    /// Optional proof-bound snapshot of the loser; compared under the same
    /// storage lock as the winner snapshot and both writes.
    #[serde(default)]
    pub expected_memory: Option<serde_json::Value>,
    /// Optional proof-bound snapshot of the winner. Legacy callers may omit both.
    #[serde(default)]
    pub expected_superseded_by: Option<serde_json::Value>,
    /// Merge semantics: the survivor absorbs the retired record's
    /// observations (corroboration += retired + 1) in the same call. A
    /// pinned survivor is never written. Default false (a state change:
    /// the new record replaces the old, nothing to absorb).
    #[serde(default)]
    pub reinforce: bool,
    /// Why — carried on the `memory::on-item-changed` events this call emits
    /// (not persisted on the record). Trimmed, capped at 500 chars.
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SupersedeResponse {
    /// The retired record.
    pub memory: Memory,
    /// True when the survivor was reinforced (`reinforce` asked and the
    /// survivor is not pinned).
    pub reinforced: bool,
    /// Post-commit survivor snapshot for a subsequent proof-bound absorption.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub survivor: Option<Memory>,
}

const MAX_REASON_CHARS: usize = 500;

/// A caller's reason as an event carries it: secrets redacted, trimmed, capped.
pub(crate) fn clamp_reason(reason: Option<String>) -> Option<String> {
    let reason: String = crate::redact::redact(reason?.trim())
        .text
        .trim()
        .chars()
        .take(MAX_REASON_CHARS)
        .collect();
    (!reason.is_empty()).then_some(reason)
}

/// The two records a supersede writes: the retired loser and, when
/// reinforcing a non-pinned survivor, the survivor absorbing the loser's
/// observations — `(s+1) + (r+1)` total, so corroboration `s + r + 1`,
/// stamped with the LATEST of the two `updated_at` (a merge is not a fresh
/// restatement).
pub(crate) fn supersede_transition(
    mut loser: Memory,
    mut winner: Memory,
    reinforce: bool,
    now: u64,
) -> (Memory, Option<Memory>) {
    let loser_updated_at = loser.updated_at;
    let loser_corroboration = loser.corroboration;
    let loser_stated_at = loser.stated_at;
    loser.invalid_at = Some(now);
    loser.superseded_by = Some(winner.id.clone());
    loser.updated_at = now;
    loser.revision += 1;
    if !reinforce || winner.pinned {
        return (loser, None);
    }
    winner.corroboration = winner
        .corroboration
        .saturating_add(loser_corroboration)
        .saturating_add(1);
    winner.updated_at = winner.updated_at.max(loser_updated_at);
    winner.stated_at = winner.stated_at.max(loser_stated_at);
    winner.revision += 1;
    (loser, Some(winner))
}

/// Retire one memory in favor of another: tombstone with a pointer, never a
/// plain delete. The consolidation seam — siblings merge duplicates through
/// this instead of touching files. Pinned memories cannot be superseded.
pub async fn supersede(
    deps: &Deps,
    req: SupersedeRequest,
) -> Result<SupersedeResponse, MemoryError> {
    crate::scope::human_only(super::SUPERSEDE_ID)?;
    if req.id == req.superseded_by {
        return Err(MemoryError::InvalidInput(
            "a memory cannot supersede itself".into(),
        ));
    }
    let bank_name = crate::scope::request_bank(deps, req.bank.clone()).await?;
    let store = deps.store().await;
    let bank = store.bank(&bank_name).await?;
    let reason = clamp_reason(req.reason);
    let (retired, survivor) = bank
        .supersede(
            &req.id,
            &req.superseded_by,
            req.reinforce,
            (
                req.expected_memory.as_ref(),
                req.expected_superseded_by.as_ref(),
            ),
        )
        .await?;
    let cause = Cause::by(by(false, reason.as_deref())).why(reason.as_deref());
    deps.emitter
        .item(ItemEvent::Superseded, &bank, &retired, cause)
        .await;
    let reinforced = survivor.is_some();
    if let Some(survivor) = &survivor {
        // Both records are already durably committed by Bank::supersede.
        deps.emitter
            .item(ItemEvent::Updated, &bank, survivor, cause.kind(Kind::Said))
            .await;
    }
    Ok(SupersedeResponse {
        memory: retired,
        reinforced,
        survivor,
    })
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct RestoreItem {
    /// Bank; omitted: the calling session's bank, else the configured default.
    #[serde(default)]
    pub bank: Option<String>,
    pub id: String,
    /// Its revision now, as the change being taken back wrote it: refused
    /// when the memory changed since.
    pub revision: u64,
    /// The earlier revision to put back. Omitted: the change made the
    /// memory, and taking it back forgets it.
    #[serde(default)]
    pub to: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RestoreRequest {
    /// The memories one change wrote, all of them or none (1 to 16).
    pub memories: Vec<RestoreItem>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct RestoreResponse {
    pub restored: bool,
    /// The memories as they are now, in the request's order.
    pub memories: Vec<Memory>,
    /// Why nothing was written: `changed` (one of them changed since) or
    /// `gone` (the log does not hold the earlier revision).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// Takes a change back: each memory as it was at an earlier revision, count,
/// pin, date and all, written as a new one. A person's undo.
pub async fn restore(deps: &Deps, req: RestoreRequest) -> Result<RestoreResponse, MemoryError> {
    crate::scope::human_only(super::RESTORE_ID)?;
    if req.memories.is_empty() || req.memories.len() > 16 {
        return Err(MemoryError::InvalidInput(
            "restore takes 1 to 16 memories".into(),
        ));
    }
    let skipped = |why: &str| RestoreResponse {
        restored: false,
        memories: Vec::new(),
        skipped: Some(why.into()),
    };
    let store = deps.store().await;
    let now = now_ms();
    // Read and checked whole before anything is written.
    let mut banks: Vec<(Arc<Bank>, Vec<Change>)> = Vec::new();
    let mut memories = Vec::new();
    for item in &req.memories {
        let name = crate::scope::request_bank(deps, item.bank.clone()).await?;
        let bank = store.bank(&name).await?;
        let Some(current) = bank.get(&item.id).await else {
            return Ok(skipped("changed"));
        };
        // This same undo, that wrote this one and failed at the next, asked
        // for again.
        let again = current.revision == item.revision + 1;
        if !again && current.revision != item.revision {
            return Ok(skipped("changed"));
        }
        let mut memory = match item.to {
            Some(to) if to < item.revision => match bank.at_revision(&item.id, to).await? {
                Some(memory) => memory,
                None => return Ok(skipped("gone")),
            },
            Some(_) => {
                return Err(MemoryError::InvalidInput(
                    "`to` must be an earlier revision".into(),
                ));
            }
            None => Memory {
                invalid_at: current.invalid_at.filter(|_| again).or(Some(now)),
                superseded_by: None,
                ..current.clone()
            },
        };
        // As `updated_at` moves: a legacy record goes by it.
        memory.stated_at = Some(memory.last_stated());
        if again {
            memory.revision = current.revision;
            memory.updated_at = current.updated_at;
            if memory != current {
                return Ok(skipped("changed"));
            }
            memories.push(memory);
            continue;
        }
        memory.revision = current.revision + 1;
        memory.updated_at = now;
        memories.push(memory.clone());
        let change = (memory, Some(current));
        match banks.iter_mut().find(|(b, _)| b.name == bank.name) {
            Some((_, changes)) => changes.push(change),
            None => banks.push((bank, vec![change])),
        }
    }
    // One append per bank. A change across two (a move) is put back where it
    // was first, so a crash between the two leaves it told twice, never lost,
    // and the same undo asked for again does the rest.
    banks.sort_by_key(|(_, changes)| changes.iter().all(|(m, _)| !m.is_live()));
    for (i, (bank, changes)) in banks.into_iter().enumerate() {
        if !bank.commit_all(changes.clone()).await? {
            if i == 0 {
                return Ok(skipped("changed"));
            }
            return Err(still_changing(&changes[0].0.id));
        }
        for (memory, old) in changes {
            let was_live = old.is_some_and(|m| m.is_live());
            let event = match (was_live, memory.is_live()) {
                (false, true) => ItemEvent::Created,
                (_, true) => ItemEvent::Updated,
                (_, false) if memory.superseded_by.is_some() => ItemEvent::Superseded,
                (_, false) => ItemEvent::Deleted,
            };
            let cause = Cause::by(By::You).kind(Kind::Undone);
            deps.emitter.item(event, &bank, &memory, cause).await;
        }
        crate::embed_client::spawn_backfill(deps, &bank.name);
    }
    Ok(RestoreResponse {
        restored: true,
        memories,
        skipped: None,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveRequest {
    pub id: String,
    /// The bank it is in.
    pub from: String,
    /// The bank it goes to; created when there never was one, and an error
    /// (`bank_not_found`) when it was deleted.
    pub to: String,
    /// Snapshot of the memory as the caller read it (a full record or a
    /// revision-bound projection): refused when the memory changed since.
    pub expected_memory: serde_json::Value,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct MoveResponse {
    pub moved: bool,
    /// The memory where it is told now, its count, pin, dates and source kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<Memory>,
    /// The bank it is in now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bank: Option<String>,
    /// The record it left behind in `from`, retired. Undo is
    /// `memory::restore` of both.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<Memory>,
    /// Why nothing was written: `changed` or `text_exists` (`to` already
    /// tells it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// Two records of one memory, as one: it goes on from the last of them, and
/// loses nothing that was set on the other. It runs out only when both do.
fn joined(a: &Memory, b: &Memory) -> Memory {
    let (last, other) = if b.updated_at > a.updated_at {
        (b, a)
    } else {
        (a, b)
    };
    let mut one = last.clone();
    one.pinned |= other.pinned;
    one.corroboration = one.corroboration.max(other.corroboration);
    one.stated_at = Some(last.last_stated().max(other.last_stated()));
    // The person's, when one of the two is: an agent's note of it, changed
    // later, does not make it a note again.
    let whose = match (a.is_agent_note(), b.is_agent_note()) {
        (true, false) => b,
        (false, true) => a,
        _ if b.last_stated() > a.last_stated() => b,
        _ => a,
    };
    one.confidence = whose.confidence;
    one.source = whose.source.clone();
    if !other.tags.iter().any(|t| t == TRANSIENT_TAG) {
        one.tags.retain(|t| t != TRANSIENT_TAG);
    }
    for tag in other.tags.iter().filter(|t| *t != TRANSIENT_TAG) {
        if !one.tags.contains(tag) && has_room(&one.tags, tag, TRANSIENT_TAG) {
            one.tags.push(tag.clone());
        }
    }
    let layer = crate::scope::LAYER_ENTITY;
    for entity in &other.entities {
        if !one.entities.contains(entity) && has_room(&one.entities, entity, layer) {
            one.entities.push(entity.clone());
        }
    }
    one
}

/// Takes a memory to another bank: who is told it changes, the memory does
/// not. Told there too, the two become one. Into the default bank it is about the user, read under every
/// repository's bank; out of it, no longer.
pub async fn move_to(deps: &Deps, req: MoveRequest) -> Result<MoveResponse, MemoryError> {
    crate::scope::human_only(super::MOVE_ID)?;
    if req.from == req.to {
        return Err(MemoryError::InvalidInput(
            "`from` and `to` are the same bank".into(),
        ));
    }
    let skipped = |why: &str| MoveResponse {
        moved: false,
        memory: None,
        bank: None,
        left: None,
        skipped: Some(why.into()),
    };
    let store = deps.store().await;
    let from = store.bank(&req.from).await?;
    let Some(old) = from.get(&req.id).await.filter(Memory::is_live) else {
        return Ok(skipped("changed"));
    };
    if !crate::store::snapshot_matches(&old, &req.expected_memory)? {
        return Ok(skipped("changed"));
    }
    let default_bank = deps.config().await.default_bank.clone();
    let (to, created) = store.ensure_extraction_bank(&req.to, &default_bank).await?;
    if created {
        deps.emitter.bank("created", &req.to).await;
    }
    let before = to.get(&req.id).await;
    // Told there too: another memory of the same words, or, learnt at the
    // same instant, this very one, left in both by a move that stopped
    // between its two writes or typed again where it was. The two are one.
    let twin = before.as_ref().filter(|m| m.is_live());
    if twin.is_some_and(|m| m.created_at != old.created_at) {
        return Ok(skipped("text_exists"));
    }
    let one = twin.map_or_else(|| old.clone(), |twin| joined(&old, twin));
    let now = now_ms();
    let mut memory = Memory {
        updated_at: now,
        // As `updated_at` moves: a legacy record goes by it.
        stated_at: Some(one.last_stated()),
        revision: before.as_ref().map_or(0, |m| m.revision + 1),
        ..one
    };
    if req.to == default_bank {
        crate::scope::into_layer(&mut memory.entities);
    } else {
        memory
            .entities
            .retain(|entity| entity != crate::scope::LAYER_ENTITY);
    }
    let left = Memory {
        invalid_at: Some(now),
        updated_at: now,
        revision: old.revision + 1,
        ..old.clone()
    };
    // Where it goes first: a crash between the two leaves it told in both
    // places, never lost, and the same move asked for again finishes it.
    if !to
        .commit_all(vec![(memory.clone(), before.clone())])
        .await?
    {
        return Ok(skipped("changed"));
    }
    let gone = from.commit_all(vec![(left.clone(), Some(old))]).await;
    if !matches!(gone, Ok(true)) {
        // It changed here meanwhile, or could not be written: it stays, and
        // there it is as it was before.
        let there = twin.is_some();
        let undone = match before {
            Some(m) => Memory {
                updated_at: if there { m.updated_at } else { now },
                revision: memory.revision + 1,
                ..m
            },
            None => Memory {
                invalid_at: Some(now),
                updated_at: now,
                revision: memory.revision + 1,
                ..memory.clone()
            },
        };
        let change = vec![(undone.clone(), Some(memory.clone()))];
        if to.commit_all(change).await.unwrap_or(false) {
            let cause = Cause::by(By::You);
            let event = if there {
                ItemEvent::Updated
            } else {
                ItemEvent::Deleted
            };
            let cause = cause.kind(Kind::Undone);
            deps.emitter.item(event, &to, &undone, cause).await;
        }
        gone?;
        return Ok(skipped("changed"));
    }
    let cause = Cause::by(By::You).kind(Kind::Moved);
    deps.emitter
        .item(ItemEvent::Created, &to, &memory, cause)
        .await;
    deps.emitter
        .item(ItemEvent::Deleted, &from, &left, cause)
        .await;
    crate::embed_client::spawn_backfill(deps, &req.to);
    Ok(MoveResponse {
        moved: true,
        memory: Some(memory),
        bank: Some(req.to),
        left: Some(left),
        skipped: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_entityless_save_into_the_default_bank_is_about_the_user() {
        assert!(about_the_user(&[], "main", "main", false));
        assert!(
            about_the_user(&[" ".into()], "main", "main", false),
            "blank entities name nothing"
        );
        assert!(!about_the_user(
            &["ledger-sync".into()],
            "main",
            "main",
            false
        ));
        assert!(!about_the_user(&[], "w-abc123", "main", false));
        assert!(
            !about_the_user(&[], "main", "main", true),
            "a save from a turn is the agent's note"
        );
    }

    async fn save_to(deps: &Deps, bank: &str, text: &str, entity: &str) -> Memory {
        let req = json!({ "bank": bank, "text": text, "entities": [entity], "pinned": true });
        save(deps, serde_json::from_value(req).unwrap())
            .await
            .unwrap()
            .memory
    }

    async fn go(deps: &Deps, memory: &Memory, from: &str, to: &str) -> MoveResponse {
        let req = json!({
            "id": memory.id, "from": from, "to": to,
            "expected_memory": { "revision": memory.revision },
        });
        move_to(deps, serde_json::from_value(req).unwrap())
            .await
            .unwrap()
    }

    async fn put_back(deps: &Deps, memories: serde_json::Value) -> RestoreResponse {
        restore(
            deps,
            serde_json::from_value(json!({ "memories": memories })).unwrap(),
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn a_move_takes_the_memory_whole_and_undo_brings_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        save_to(&deps, "shop", "The freeze starts at 17:00.", "releases").await;
        let old = save_to(&deps, "shop", "The freeze starts at 17:00.", "releases").await;
        assert_eq!(old.corroboration, 1);

        let moved = go(&deps, &old, "shop", "main").await;
        assert!(moved.moved, "{:?}", moved.skipped);
        assert_eq!(moved.bank.as_deref(), Some("main"));
        let (new, left) = (moved.memory.unwrap(), moved.left.unwrap());
        assert_eq!(
            (new.corroboration, new.pinned, new.created_at),
            (1, true, old.created_at)
        );
        assert_eq!(new.last_stated(), old.last_stated(), "a move says nothing");
        // In the default bank it is about the user, so every repository reads it.
        assert_eq!(new.entities, ["releases", "user"]);
        let store = deps.store().await;
        let shop = store.bank("shop").await.unwrap();
        let main = store.bank("main").await.unwrap();
        assert_eq!(shop.counts().await.0, 0);
        assert_eq!(main.get(&old.id).await, Some(new.clone()));

        let back = put_back(
            &deps,
            json!([
                { "bank": "main", "id": new.id, "revision": new.revision },
                { "bank": "shop", "id": left.id, "revision": left.revision, "to": old.revision },
            ]),
        )
        .await;
        assert!(back.restored, "{:?}", back.skipped);
        assert_eq!(main.counts().await.0, 0);
        let there = shop.get(&old.id).await.unwrap();
        assert_eq!(
            there,
            Memory {
                revision: there.revision,
                updated_at: there.updated_at,
                ..old.clone()
            }
        );

        // Out of the default bank it is one repository's again; a second
        // copy is never made.
        let main_only = save_to(&deps, "main", "Mira answers for billing.", "user").await;
        let out = go(&deps, &main_only, "main", "shop").await.memory.unwrap();
        assert_eq!(out.entities, Vec::<String>::new());
        save_to(&deps, "site", "The freeze starts at 17:00.", "releases").await;
        let twin = go(&deps, &there, "shop", "site").await;
        assert_eq!(twin.skipped.as_deref(), Some("text_exists"));
        let stale = go(&deps, &old, "shop", "site").await;
        assert_eq!(stale.skipped.as_deref(), Some("changed"));
    }

    #[tokio::test]
    async fn a_person_says_a_memory_again_by_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let old = save_to(&deps, "shop", "The dock closes at noon.", "x").await;
        // Edited in place: a save of these words would make a second memory.
        let reworded = json!({ "bank": "shop", "id": old.id, "text": "The dock closes at one." });
        let edited = update(&deps, serde_json::from_value(reworded).unwrap())
            .await
            .unwrap()
            .memory;
        let again = |expected: u64| {
            serde_json::from_value::<UpdateRequest>(json!({
                "bank": "shop", "id": old.id, "again": true,
                "expected_memory": { "revision": expected },
            }))
            .unwrap()
        };
        let said = update(&deps, again(edited.revision)).await.unwrap().memory;
        assert_eq!((said.corroboration, said.id.as_str()), (1, &*old.id));
        assert!(said.last_stated() > edited.last_stated());
        assert!(
            update(&deps, again(edited.revision)).await.is_err(),
            "stale"
        );
        let refused = crate::scope::in_turn("s", "t", update(&deps, again(said.revision))).await;
        assert!(
            matches!(refused, Err(MemoryError::Forbidden(_))),
            "{refused:?}"
        );

        // Forgotten, it is told again, with its count.
        let gone = delete(
            &deps,
            serde_json::from_value(json!({ "bank": "shop", "id": old.id })).unwrap(),
        )
        .await
        .unwrap()
        .memory;
        let back = update(&deps, again(gone.revision)).await.unwrap().memory;
        assert!(back.is_live() && back.corroboration == 2, "{back:?}");
        let bank = deps.store().await.bank("shop").await.unwrap();
        assert_eq!(bank.counts().await.0, 1);
        let kinds: Vec<_> = crate::journal::read(bank.dir(), 0)
            .into_iter()
            .map(|line| line.kind)
            .collect();
        assert_eq!(
            kinds,
            [
                Kind::Learnt,
                Kind::Changed,
                Kind::Said,
                Kind::Forgotten,
                Kind::Back
            ]
        );
    }

    fn req<T: serde::de::DeserializeOwned>(request: serde_json::Value) -> T {
        serde_json::from_value(request).unwrap()
    }

    #[tokio::test]
    async fn taking_a_change_of_an_old_record_back_does_not_say_it_just_now() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        // From before `stated_at`: it goes by `updated_at`, forty days ago.
        let said = now_ms() - 40 * 86_400_000;
        let old = Memory {
            tags: vec![TRANSIENT_TAG.into()],
            updated_at: said,
            ..record(&fingerprint("some text"), 0, true, false)
        };
        let (bank, _) = deps.store().await.ensure_bank("shop", None).await.unwrap();
        bank.commit(old.clone()).await.unwrap();
        let gone = delete(&deps, req(json!({ "bank": "shop", "id": old.id })))
            .await
            .unwrap()
            .memory;
        let undo = json!([{ "bank": "shop", "id": old.id, "revision": gone.revision, "to": old.revision }]);
        let back = put_back(&deps, undo).await.memories.remove(0);
        assert!(back.is_live());
        assert_eq!(back.last_stated(), said);
        assert!(back.expired(now_ms()), "it ran out long ago, and still did");
    }

    /// A bank whose log can't be written, until `mend`: a folder is where its
    /// file was, which stops every user, `root` too.
    fn break_log(bank: &Bank) {
        let log = bank.dir().join("memories.jsonl");
        std::fs::rename(&log, log.with_extension("kept")).unwrap();
        std::fs::create_dir(&log).unwrap();
    }

    fn mend_log(bank: &Bank) {
        let log = bank.dir().join("memories.jsonl");
        std::fs::remove_dir(&log).unwrap();
        std::fs::rename(log.with_extension("kept"), &log).unwrap();
    }

    #[tokio::test]
    async fn a_move_that_failed_half_way_is_finished_by_trying_again() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let old = save_to(&deps, "shop", "The freeze starts at 17:00.", "releases").await;
        let store = deps.store().await;
        let shop = store.bank("shop").await.unwrap();
        let (main, _) = store.ensure_bank("main", None).await.unwrap();
        let ask = || {
            req::<MoveRequest>(json!({
                "id": old.id, "from": "shop", "to": "main",
                "expected_memory": { "revision": old.revision },
            }))
        };
        break_log(&shop);
        assert!(move_to(&deps, ask()).await.is_err());
        assert_eq!(
            (shop.counts().await.0, main.counts().await.0),
            (1, 0),
            "told in one place, the one it was in"
        );
        // Of the copy that went, nothing: it was never learnt there.
        let journal =
            crate::functions::journal::journal(&deps, req(json!({ "bank": "main", "since": 0 })))
                .await
                .unwrap();
        assert_eq!(journal.entries, []);
        mend_log(&shop);
        let moved = move_to(&deps, ask()).await.unwrap();
        assert!(moved.moved, "{:?}", moved.skipped);
        assert_eq!((shop.counts().await.0, main.counts().await.0), (0, 1));

        // The worker died between the two writes: it is told in both.
        let one = save_to(&deps, "shop", "Leo owns billing.", "x").await;
        main.commit(Memory {
            updated_at: now_ms(),
            ..one.clone()
        })
        .await
        .unwrap();
        let moved = go(&deps, &one, "shop", "main").await;
        assert!(moved.moved, "{:?}", moved.skipped);
        assert_eq!(shop.counts().await.0, 0);
        assert_eq!(main.get(&one.id).await.unwrap().corroboration, 0);
        // The same words learnt there by themselves are another memory.
        save_to(&deps, "main", "Mira is at the fair.", "x").await;
        let twin = save_to(&deps, "shop", "Mira is at the fair.", "x").await;
        let twin = go(&deps, &twin, "shop", "main").await;
        assert_eq!(twin.skipped.as_deref(), Some("text_exists"));
    }

    /// "The freeze starts at 17:00." as it is told in `main`, moved there from
    /// `shop` and then pinned and labelled, and as it is told in `shop`,
    /// where the person typed it again since.
    async fn told_in_both(deps: &Deps) -> (Memory, Memory) {
        let old = save_to(deps, "shop", "The freeze starts at 17:00.", "releases").await;
        let update_req = json!({ "bank": "shop", "id": old.id, "pinned": false });
        let old = update(deps, req(update_req)).await.unwrap().memory;
        assert!(go(deps, &old, "shop", "main").await.moved);
        let change = json!({
            "bank": "main", "id": old.id, "pinned": true, "tags": ["freezes"],
        });
        let there = update(deps, req(change)).await.unwrap().memory;
        let again = json!({
            "bank": "shop", "text": "The freeze starts at 17:00.", "tags": ["transient", "friday"],
        });
        let here = save(deps, req(again)).await.unwrap().memory;
        assert!(here.is_live() && here.created_at == there.created_at);
        (there, here)
    }

    #[tokio::test]
    async fn a_move_loses_nothing_that_was_set_in_the_other_place() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let (there, here) = told_in_both(&deps).await;
        let moved = go(&deps, &here, "shop", "main").await;
        assert!(moved.moved, "{:?}", moved.skipped);
        let memory = moved.memory.unwrap();
        assert!(memory.pinned, "still in every chat");
        assert_eq!(
            memory.tags,
            ["friday", "freezes"],
            "told for good there, it does not run out"
        );
        assert_eq!(memory.entities, ["releases", "user"]);
        assert_eq!(memory.corroboration, here.corroboration);
        assert_eq!(memory.last_stated(), here.last_stated());
        // And its undo is the two of them as they were.
        let left = moved.left.unwrap();
        let back = put_back(
            &deps,
            json!([
                { "bank": "main", "id": memory.id, "revision": memory.revision, "to": there.revision },
                { "bank": "shop", "id": left.id, "revision": left.revision, "to": here.revision },
            ]),
        )
        .await;
        assert!(back.restored, "{:?}", back.skipped);
        assert!(back.memories.iter().all(Memory::is_live));
        assert_eq!(back.memories[0].tags, there.tags);
    }

    #[test]
    fn two_records_of_one_memory_are_the_persons_when_one_of_them_is() {
        let of = |turn_id: Option<&str>, confidence, changed, said| Memory {
            confidence,
            source: turn_id.map(|t| Provenance {
                turn_id: Some(t.into()),
                ..Provenance::default()
            }),
            updated_at: changed,
            stated_at: Some(said),
            ..record("fp1", 0, true, false)
        };
        let note = of(Some("t_2"), Confidence::Stated, 90, 90);
        let theirs = of(Some("t_1"), Confidence::Extracted, 20, 20);
        let typed = of(None, Confidence::Stated, 30, 10);
        for (a, b, whose) in [
            (&note, &theirs, &theirs),
            (&theirs, &note, &theirs),
            (&typed, &note, &typed),
            // Two the person confirmed: the one said last, not changed last.
            (&typed, &theirs, &theirs),
            (&theirs, &typed, &theirs),
        ] {
            let one = joined(a, b);
            assert!(!one.is_agent_note());
            assert_eq!(
                (one.confidence, &one.source),
                (whose.confidence, &whose.source)
            );
        }
        assert!(joined(&note, &note).is_agent_note());
    }

    #[tokio::test]
    async fn a_move_that_failed_leaves_the_one_that_was_there_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let (there, here) = told_in_both(&deps).await;
        let store = deps.store().await;
        let shop = store.bank("shop").await.unwrap();
        let main = store.bank("main").await.unwrap();
        let entries = async || {
            crate::functions::journal::journal(&deps, req(json!({ "bank": "main", "since": 0 })))
                .await
                .unwrap()
                .entries
        };
        let before = entries().await;
        break_log(&shop);
        let ask = json!({
            "id": here.id, "from": "shop", "to": "main",
            "expected_memory": { "revision": here.revision },
        });
        assert!(move_to(&deps, req(ask)).await.is_err());
        mend_log(&shop);
        let now = main.get(&there.id).await.unwrap();
        assert_eq!(
            now,
            Memory {
                revision: now.revision,
                ..there
            }
        );
        assert_eq!(entries().await, before, "and nothing happened to it");
    }

    #[tokio::test]
    async fn an_undo_that_failed_half_way_is_finished_by_trying_again() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let old = save_to(&deps, "shop", "The freeze starts at 17:00.", "releases").await;
        let moved = go(&deps, &old, "shop", "main").await;
        let (new, left) = (moved.memory.unwrap(), moved.left.unwrap());
        let store = deps.store().await;
        let shop = store.bank("shop").await.unwrap();
        let main = store.bank("main").await.unwrap();
        let undo = json!([
            { "bank": "main", "id": new.id, "revision": new.revision },
            { "bank": "shop", "id": left.id, "revision": left.revision, "to": old.revision },
        ]);
        break_log(&main);
        let failed = restore(&deps, req(json!({ "memories": undo }))).await;
        assert!(failed.is_err());
        mend_log(&main);
        let back = put_back(&deps, undo.clone()).await;
        assert!(back.restored, "{:?}", back.skipped);
        assert_eq!((shop.counts().await.0, main.counts().await.0), (1, 0));
        assert_eq!(back.memories.len(), 2);
        // Done, asking for it once more writes nothing.
        let at = shop.get(&old.id).await;
        assert!(put_back(&deps, undo.clone()).await.restored);
        assert_eq!(shop.get(&old.id).await, at);
        // Said again since, it is not what the undo left.
        save_to(&deps, "shop", "The freeze starts at 17:00.", "releases").await;
        let late = put_back(&deps, undo).await;
        assert_eq!(late.skipped.as_deref(), Some("changed"));
    }

    #[tokio::test]
    async fn a_note_a_person_confirms_or_rewords_is_theirs_and_no_turn_rewrites_it() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("theirs", "user", named("shop"));
        let noted = async |text: &str| {
            let m = turn("theirs", save(&deps, note(None, text)))
                .await
                .unwrap()
                .memory;
            assert!(m.is_agent_note());
            m
        };
        let again =
            |m: &Memory| req::<UpdateRequest>(json!({ "bank": "shop", "id": m.id, "again": true }));
        let confirmed = noted("The build needs Node 24.").await;
        let confirmed = update(&deps, again(&confirmed)).await.unwrap().memory;
        let edited = noted("The dock closes at noon.").await;
        let words = json!({ "bank": "shop", "id": edited.id, "text": "The dock closes at one." });
        let edited = update(&deps, req(words)).await.unwrap().memory;
        let reworded = noted("warehouse-api is slow at noon.").await;
        let reworded = crate::functions::correct::correct(
            &deps,
            req(json!({
                "bank": "shop", "id": reworded.id, "text": "warehouse-api is slow around noon.",
                "reason": "reworded by the person", "keep_count": true,
                "expected_memory": { "revision": reworded.revision },
            })),
        )
        .await
        .unwrap()
        .memory
        .unwrap();
        noted("Leo is on call in December.").await;
        let saved = save(&deps, note(Some("shop"), "Leo is on call in December."))
            .await
            .unwrap()
            .memory;
        for mine in [&confirmed, &edited, &reworded, &saved] {
            assert!(!mine.is_agent_note(), "{}", mine.text);
            assert!(!stored(&deps, "shop", &mine.id).await.is_agent_note());
            let turn_id = mine.source.as_ref().and_then(|s| s.turn_id.as_deref());
            assert_eq!(
                turn_id,
                Some("t-theirs"),
                "it still says where it came from"
            );
            let theirs = json!({ "id": mine.id, "text": "Something else altogether." });
            let refused = turn("theirs", update(&deps, req(theirs))).await;
            assert!(
                matches!(refused, Err(MemoryError::Forbidden(_))),
                "{refused:?}"
            );
        }
        // What a person does not say is not said: a label, a pin, the
        // nightly tidying's own edit, and the change taken back.
        let kept = noted("The staging host is blue.").await;
        for change in [
            json!({ "tags": ["hosts"] }),
            json!({ "pinned": true }),
            json!({ "pinned": false }),
            json!({ "text": "The staging host is green.", "reason": "same fact, plainer" }),
        ] {
            let mut change = change;
            change["bank"] = json!("shop");
            change["id"] = json!(kept.id);
            let after = update(&deps, req(change)).await.unwrap().memory;
            assert!(after.is_agent_note(), "{}", after.text);
        }
        let undo = json!([{
            "bank": "shop", "id": confirmed.id, "revision": confirmed.revision, "to": 0,
        }]);
        assert!(put_back(&deps, undo).await.memories[0].is_agent_note());
    }

    #[tokio::test]
    async fn a_list_says_when_a_closed_ticket_ended_a_memory_whatever_its_key() {
        let dir = tempfile::tempdir().unwrap();
        let mut deps = deps(dir.path(), 8);
        let one = save(&deps, note(Some("shop"), "K-1 waits for the portal."))
            .await
            .unwrap()
            .memory;
        let pinned = save_to(&deps, "shop", "K-1 is the one Leo opened.", "x").await;
        deps.closed_tickets = crate::resolved::ClosedTickets::of(&["K-1"]);
        let listed = list(&deps, req(json!({ "bank": "shop", "until": true })))
            .await
            .unwrap();
        let until = listed.until.unwrap();
        assert_eq!(until.get(&one.id), Some(&0));
        assert_eq!(until.get(&pinned.id), None, "every chat is told it still");
    }

    #[tokio::test]
    async fn a_move_never_brings_a_deleted_bank_back() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let old = save_to(&deps, "shop", "Leo owns billing.", "x").await;
        let store = deps.store().await;
        store.ensure_bank("site", None).await.unwrap();
        store.trash_bank("site", "main").await.unwrap();
        let refused = move_to(
            &deps,
            req(json!({
                "id": old.id, "from": "shop", "to": "site",
                "expected_memory": { "revision": old.revision },
            })),
        )
        .await;
        assert!(
            matches!(refused, Err(MemoryError::BankNotFound(_))),
            "{refused:?}"
        );
        assert!(store.is_deleted("site"));
        assert_eq!(stored(&deps, "shop", &old.id).await, old);
    }

    #[tokio::test]
    async fn a_week_costs_a_memory_none_of_its_eight_tags() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let tags: Vec<String> = (0..8).map(|i| format!("t{i}")).collect();
        let ask = json!({ "bank": "shop", "text": "Mira is at the fair.", "tags": tags });
        let old = save(&deps, req(ask.clone())).await.unwrap().memory;
        let week = |on: bool| req(json!({ "bank": "shop", "id": old.id, "week": on }));
        let on = update(&deps, week(true)).await.unwrap().memory;
        assert!(on.told_until().is_some());
        assert_eq!(update(&deps, week(false)).await.unwrap().memory.tags, tags);
        // Nor does saving it for a week, or sending back the nine it has.
        let mut again = ask;
        again["tags"] = json!(["transient"]);
        let on = save(&deps, req(again)).await.unwrap().memory;
        assert!(on.told_until().is_some());
        let sent = json!({ "bank": "shop", "id": old.id, "tags": on.tags });
        assert_eq!(update(&deps, req(sent)).await.unwrap().memory.tags, on.tags);
    }

    #[tokio::test]
    async fn a_list_reads_only_the_memories_it_is_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let mut ids = Vec::new();
        for i in 0..6 {
            let text = format!("Release {i} waits for #48{i}.");
            ids.push(
                save(&deps, note(Some("shop"), &text))
                    .await
                    .unwrap()
                    .memory
                    .id,
            );
        }
        delete(&deps, req(json!({ "bank": "shop", "id": ids[1] })))
            .await
            .unwrap();
        let ask = |all: bool| {
            json!({
                "bank": "shop", "ids": [ids[4], ids[1], "fp-nowhere"], "limit": 1, "until": true,
                "include_superseded": all,
            })
        };
        let live = list(&deps, req(ask(false))).await.unwrap();
        let got = |r: &ListResponse| r.memories.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        assert_eq!((got(&live), live.total), (vec![ids[4].clone()], 1));
        assert!(live.until.unwrap().contains_key(&ids[4]));
        let mut all = got(&list(&deps, req(ask(true))).await.unwrap());
        all.sort();
        let mut both = [ids[1].clone(), ids[4].clone()];
        both.sort();
        assert_eq!(all, both);
        let many: Vec<String> = (0..501).map(|i| format!("fp{i}")).collect();
        let refused = list(&deps, req(json!({ "bank": "shop", "ids": many }))).await;
        assert!(matches!(refused, Err(MemoryError::InvalidInput(_))));
    }

    #[tokio::test]
    async fn an_undo_never_writes_over_a_later_change() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let first = save_to(&deps, "shop", "Releases leave on Fridays.", "x").await;
        let again = save_to(&deps, "shop", "Releases leave on Fridays.", "x").await;
        let other = save_to(&deps, "shop", "Leo owns billing.", "x").await;
        // Somebody else says it too.
        let theirs = save_to(&deps, "shop", "Releases leave on Fridays.", "x").await;
        let undo = json!([
            { "bank": "shop", "id": other.id, "revision": other.revision },
            { "bank": "shop", "id": again.id, "revision": again.revision, "to": first.revision },
        ]);
        let refused = put_back(&deps, undo).await;
        assert_eq!(refused.skipped.as_deref(), Some("changed"));
        let bank = deps.store().await.bank("shop").await.unwrap();
        assert_eq!(bank.get(&theirs.id).await, Some(theirs.clone()));
        assert_eq!(bank.get(&other.id).await, Some(other), "all or none");
        let gone =
            json!([{ "bank": "shop", "id": theirs.id, "revision": theirs.revision, "to": 0 }]);
        std::fs::write(bank.dir().join("memories.jsonl"), "").unwrap();
        assert_eq!(
            put_back(&deps, gone).await.skipped.as_deref(),
            Some("gone"),
            "the log was cleared by hand"
        );
    }

    #[tokio::test]
    async fn a_list_says_when_a_memory_runs_out_only_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let list_of = async |more: serde_json::Value| {
            let mut req = json!({ "bank": "shop" });
            req.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            list(&deps, serde_json::from_value(req).unwrap())
                .await
                .unwrap()
        };
        let mut ids = Vec::new();
        for (text, tags, pinned) in [
            ("Release 2.4 waits for #482.", vec![], false),
            ("Leo is on call this week.", vec!["transient"], false),
            ("Releases leave on Fridays.", vec![], false),
            ("#471 needs a review.", vec![], true),
        ] {
            let req = json!({ "bank": "shop", "text": text, "tags": tags, "pinned": pinned });
            let saved = save(&deps, serde_json::from_value(req).unwrap())
                .await
                .unwrap()
                .memory;
            ids.push((saved.id, saved.stated_at.unwrap()));
        }
        let plain = list_of(json!({})).await;
        assert!(plain.until.is_none() && plain.titles.is_none());
        let until = list_of(json!({ "until": true })).await.until.unwrap();
        let week = crate::types::TRANSIENT_MAX_AGE_DAYS * 86_400_000;
        let expected: BTreeMap<_, _> = ids[..2]
            .iter()
            .map(|(id, at)| (id.clone(), at + week))
            .collect();
        assert_eq!(until, expected);
        // Set by a person, the week starts then, and ends when they say so.
        let old = save_to(&deps, "shop", "Mira is at the fair.", "x").await;
        let set = async |week: bool| {
            let req = json!({ "bank": "shop", "id": old.id, "week": week, "pinned": false });
            update(&deps, serde_json::from_value(req).unwrap())
                .await
                .unwrap()
                .memory
        };
        let on = set(true).await;
        assert_eq!(on.corroboration, 0, "not said again");
        assert!(on.last_stated() > old.last_stated());
        assert_eq!(on.told_until(), Some(on.last_stated() + week));
        let off = set(false).await;
        assert_eq!((off.told_until(), off.tags.len()), (None, 0));
        // A turn never gets the titles of other conversations.
        let from_a_turn = crate::scope::in_turn("s", "t", list_of(json!({ "titles": true }))).await;
        assert!(from_a_turn.titles.is_none());
        assert_eq!(
            list_of(json!({ "titles": true })).await.titles,
            Some(BTreeMap::new()),
            "saved by hand: no conversation"
        );
    }

    #[test]
    fn a_save_from_a_turn_records_its_session_and_turn() {
        let in_turn = || crate::scope::Caller {
            session_id: Some("s".into()),
            turn_id: Some("t".into()),
        };
        let recorded = |source: Option<Provenance>| {
            source.map(|p| (p.session_id, p.turn_id, p.entry_id, p.agent))
        };
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            recorded(save_source(None, in_turn())),
            Some((some("s"), some("t"), None, None))
        );
        assert_eq!(
            recorded(save_source(some("other"), in_turn())),
            Some((some("s"), some("t"), None, None)),
            "inside a turn the turn wins"
        );
        let no_turn = crate::scope::Caller {
            session_id: Some("s".into()),
            turn_id: None,
        };
        assert_eq!(
            recorded(save_source(None, no_turn)),
            Some((some("s"), None, None, None))
        );
        assert_eq!(
            recorded(save_source(some("named"), crate::scope::Caller::default())),
            Some((some("named"), None, None, None))
        );
        assert_eq!(save_source(None, crate::scope::Caller::default()), None);
    }

    fn record(id: &str, revision: u64, live: bool, pinned: bool) -> Memory {
        Memory {
            id: id.into(),
            text: "some text".into(),
            entities: vec![],
            tags: vec![],
            confidence: Confidence::Stated,
            corroboration: 2,
            pinned,
            source: None,
            created_at: 10,
            updated_at: 10,
            invalid_at: if live { None } else { Some(20) },
            superseded_by: if live { None } else { Some("fpw".into()) },
            revision,
            stated_at: None,
        }
    }

    #[test]
    fn fresh_save_starts_at_revision_zero_with_normalized_entities() {
        let (m, event, created) = save_transition(
            None,
            SaveInput {
                id: "fp1".into(),
                text: "text".into(),
                entities: vec![" Mike ".into(), "".into(), "BLOG".into()],
                tags: vec![" Intro ".into()],
                pinned: true,
                source: Some(Provenance {
                    session_id: Some("s_1".into()),
                    turn_id: Some("t_1".into()),
                    ..Provenance::default()
                }),
                now: 99,
                merge_entities: false,
                corroborates: true,
            },
        );
        assert!(created);
        assert!(matches!(event, ItemEvent::Created));
        assert_eq!(m.revision, 0);
        assert_eq!(m.stated_at, Some(99), "a new record is stated now");
        assert_eq!(m.entities, vec!["mike", "blog"]);
        assert_eq!(m.tags, vec!["intro"]);
        assert!(m.pinned);
        let source = m.source.unwrap();
        assert_eq!(source.session_id.as_deref(), Some("s_1"));
        assert_eq!(source.turn_id.as_deref(), Some("t_1"));
    }

    #[test]
    fn entity_cap_holds_at_eight() {
        let many: Vec<String> = (0..12).map(|i| format!("e{i}")).collect();
        let (m, _, _) = save_transition(
            None,
            SaveInput {
                id: "fp".into(),
                text: "t".into(),
                entities: many,
                tags: vec![],
                pinned: false,
                source: None,
                now: 1,
                merge_entities: false,
                corroborates: true,
            },
        );
        assert_eq!(m.entities.len(), 8);
    }

    #[test]
    fn live_resave_reinforces_and_never_unpins() {
        let input = SaveInput {
            id: "fp1".into(),
            text: "some text".into(),
            entities: vec!["User".into()],
            tags: vec!["fresh-tag".into()],
            pinned: false,
            source: None,
            now: 99,
            merge_entities: false,
            corroborates: true,
        };
        let (m, event, created) =
            save_transition(Some(record("fp1", 4, true, true)), input.clone());
        assert!(!created);
        assert!(matches!(event, ItemEvent::Updated));
        assert_eq!(m.revision, 5);
        assert_eq!(m.corroboration, 3);
        assert!(m.pinned, "a resave without pinned must not unpin");
        assert_eq!(m.tags, vec!["fresh-tag"], "re-observation adds labels");
        assert_eq!(m.updated_at, 99);
        assert!(m.entities.is_empty(), "a plain re-save keeps its entities");
        let merged = SaveInput {
            merge_entities: true,
            ..input.clone()
        };
        let (m, ..) = save_transition(Some(record("fp1", 4, true, true)), merged);
        assert_eq!(m.entities, ["user"], "a demotion's re-save adds them");
        let echo = SaveInput {
            corroborates: false,
            ..input
        };
        let (m, ..) = save_transition(Some(record("fp1", 4, true, true)), echo);
        assert_eq!(
            m.corroboration, 2,
            "only the user's restatement corroborates"
        );
        assert_eq!(m.stated_at, Some(99));
    }

    #[test]
    fn retired_resave_resurrects_and_continues_the_revision_counter() {
        let (m, event, created) = save_transition(
            Some(record("fp1", 7, false, false)),
            SaveInput {
                id: "fp1".into(),
                text: "some text".into(),
                entities: vec![],
                tags: vec![],
                pinned: false,
                source: None,
                now: 99,
                merge_entities: false,
                corroborates: true,
            },
        );
        assert!(created, "a resurrection re-enters live sets");
        assert_eq!(m.stated_at, Some(99), "re-saving restates the fact");
        assert!(matches!(event, ItemEvent::Created));
        assert_eq!(
            m.revision, 8,
            "revision continues — rollback would lose to the tombstone on replay"
        );
        assert!(m.invalid_at.is_none());
        assert!(m.superseded_by.is_none());
    }

    #[test]
    fn supersede_retires_and_reinforce_carries_the_retired_count() {
        let mut loser = record("fpl", 3, true, false);
        loser.corroboration = 6;
        loser.updated_at = 50;
        loser.stated_at = Some(45);
        let mut winner = record("fpw", 1, true, false);
        winner.corroboration = 0;
        winner.updated_at = 40;
        winner.stated_at = Some(30);
        let (retired, survivor) = supersede_transition(loser, winner.clone(), true, 99);
        assert_eq!(retired.invalid_at, Some(99));
        assert_eq!(retired.superseded_by.as_deref(), Some("fpw"));
        assert_eq!(retired.revision, 4);
        let survivor = survivor.expect("reinforced");
        // (0+1) + (6+1) observations = corroboration 7: the survivor never
        // ends below the record it absorbed.
        assert_eq!(survivor.corroboration, 7);
        // Latest of the two, NOT now: a merge is not a fresh restatement.
        assert_eq!(survivor.updated_at, 50);
        assert_eq!(survivor.stated_at, Some(45), "latest statement of the two");
        assert_eq!(survivor.revision, 2);

        let (_, none) = supersede_transition(record("fpl", 0, true, false), winner, false, 99);
        assert!(none.is_none(), "reinforce off leaves the survivor alone");
    }

    #[test]
    fn supersede_never_writes_a_pinned_survivor() {
        let pinned = record("fpw", 1, true, true);
        let (retired, survivor) =
            supersede_transition(record("fpl", 0, true, false), pinned, true, 99);
        assert!(retired.invalid_at.is_some(), "the loser still retires");
        assert!(
            survivor.is_none(),
            "pinned is untouchable by automatic paths"
        );
    }

    #[test]
    fn reason_is_trimmed_capped_in_chars_and_empty_is_none() {
        assert_eq!(
            clamp_reason(Some("  same fact  ".into())).as_deref(),
            Some("same fact")
        );
        assert_eq!(clamp_reason(Some("   ".into())), None);
        assert_eq!(clamp_reason(None), None);
        let long = "ção".repeat(300); // 900 chars, multibyte
        let clamped = clamp_reason(Some(long)).unwrap();
        assert_eq!(clamped.chars().count(), 500);
    }

    fn deps(dir: &std::path::Path, max_memories_per_turn: usize) -> Deps {
        crate::deps::offline_deps(
            dir,
            crate::config::WorkerConfig {
                embeddings_enabled: false,
                max_memories_per_turn,
                ..crate::config::WorkerConfig::default()
            },
        )
    }

    /// A turn `t-<id>` of a `kind` session `s-<id>` injected with `bank`, as
    /// the hook records both.
    fn a_turn(id: &str, kind: &str, bank: crate::scope::Resolved) {
        let meta = serde_json::json!({ "kind": kind });
        crate::hooks::remember_session(&format!("s-{id}"), &meta);
        crate::scope::remember_turn(&format!("t-{id}"), Some(bank));
    }

    fn named(bank: &str) -> crate::scope::Resolved {
        crate::scope::Resolved::named(bank)
    }

    /// `call` made from inside the turn [`a_turn`] recorded as `id`.
    async fn turn<T>(id: &str, call: impl Future<Output = T>) -> T {
        crate::scope::in_turn(&format!("s-{id}"), &format!("t-{id}"), call).await
    }

    fn note(bank: Option<&str>, text: &str) -> SaveRequest {
        SaveRequest {
            bank: bank.map(str::to_string),
            text: text.into(),
            entities: vec![],
            tags: vec![],
            pinned: false,
            session_id: None,
        }
    }

    fn edit(bank: Option<&str>, id: &str) -> UpdateRequest {
        UpdateRequest {
            bank: bank.map(str::to_string),
            id: id.into(),
            text: None,
            entities: None,
            tags: None,
            pinned: None,
            again: false,
            week: None,
            expected_memory: None,
            reason: None,
        }
    }

    fn forget(bank: Option<&str>, id: &str) -> DeleteRequest {
        DeleteRequest {
            bank: bank.map(str::to_string),
            id: id.into(),
            expected_memory: None,
        }
    }

    /// The message of a `forbidden` refusal.
    fn forbidden<T: std::fmt::Debug>(result: Result<T, MemoryError>) -> String {
        match result {
            Err(MemoryError::Forbidden(message)) => message,
            other => panic!("expected forbidden, got {other:?}"),
        }
    }

    /// An extracted memory of `text`, committed into `bank`.
    async fn extracted(deps: &Deps, bank: &str, text: &str) -> Memory {
        let memory = Memory {
            text: text.into(),
            confidence: Confidence::Extracted,
            ..record(&fingerprint(text), 0, true, false)
        };
        let (bank, _) = deps.store().await.ensure_bank(bank, None).await.unwrap();
        bank.commit(memory.clone()).await.unwrap();
        memory
    }

    async fn stored(deps: &Deps, bank: &str, id: &str) -> Memory {
        let bank = deps.store().await.bank(bank).await.unwrap();
        bank.get(id).await.unwrap()
    }

    #[tokio::test]
    async fn a_save_from_a_turn_lands_only_in_the_turns_own_bank() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        // A repository's bank with an agent: `main` and `agent-x` are read under it.
        let own = crate::scope::Resolved {
            bank: "w-abc123".into(),
            derived: true,
            agent: Some("x".into()),
        };
        a_turn("own", "user", own);
        for other in ["main", "agent-x", "blog"] {
            let refused =
                forbidden(turn("own", save(&deps, note(Some(other), "Ops owns it."))).await);
            assert!(refused.contains(&format!("bank `{other}`")), "{refused}");
        }
        for bank in [None, Some("w-abc123")] {
            let text = format!("The deploy script lives in ops/ ({bank:?}).");
            let saved = turn("own", save(&deps, note(bank, &text)))
                .await
                .unwrap()
                .memory;
            assert!(saved.is_agent_note());
            assert_eq!(stored(&deps, "w-abc123", &saved.id).await, saved);
        }
        assert!(
            save(&deps, note(Some("main"), "Ops owns it."))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn a_turn_updates_only_in_its_own_bank_and_deletes_only_what_it_reads() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        // A repository's bank: `main`'s memories about the user, and all of
        // `agent-x`, are read under it.
        let derived = crate::scope::Resolved {
            bank: "w-def456".into(),
            derived: true,
            agent: Some("x".into()),
        };
        a_turn("layer", "user", derived);
        let about = save(&deps, note(Some("main"), "The user prefers tea."))
            .await
            .unwrap()
            .memory;
        let project = SaveRequest {
            entities: vec!["ledger".into()],
            ..note(Some("main"), "The ledger repository indents with tabs.")
        };
        let project = save(&deps, project).await.unwrap().memory;
        let text = |id: &str| UpdateRequest {
            text: Some("The user prefers green tea.".into()),
            ..edit(Some("main"), id)
        };
        let refused = forbidden(turn("layer", update(&deps, text(&about.id))).await);
        assert!(refused.contains("bank `main`"), "{refused}");
        let refused =
            forbidden(turn("layer", delete(&deps, forget(Some("main"), &project.id))).await);
        assert!(refused.contains("does not read"), "{refused}");
        forbidden(turn("layer", delete(&deps, forget(Some("blog"), &about.id))).await);
        assert!(stored(&deps, "main", &project.id).await.is_live());

        // "Forget that I prefer tea" from a repository: the layer's memory.
        let forgotten = turn("layer", delete(&deps, forget(Some("main"), &about.id)))
            .await
            .unwrap()
            .memory;
        assert!(!forgotten.is_live());
        let habit = save(&deps, note(Some("agent-x"), "Review the diff first."))
            .await
            .unwrap()
            .memory;
        let reword = UpdateRequest {
            text: Some("Review the tests first.".into()),
            ..edit(Some("agent-x"), &habit.id)
        };
        let refused = forbidden(turn("layer", update(&deps, reword)).await);
        assert!(refused.contains("bank `agent-x`"), "{refused}");
        let forgotten = turn("layer", delete(&deps, forget(Some("agent-x"), &habit.id)))
            .await
            .unwrap()
            .memory;
        assert!(!forgotten.is_live());
        assert!(update(&deps, text(&project.id)).await.is_ok());
        let deleted = delete(&deps, forget(Some("main"), &project.id))
            .await
            .unwrap();
        assert!(!deleted.memory.is_live());
    }

    #[tokio::test]
    async fn a_save_from_a_turn_never_brings_a_deleted_bank_back() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let store = deps.store().await;
        store.ensure_bank("gone-abc123", None).await.unwrap();
        store.trash_bank("gone-abc123", "main").await.unwrap();
        a_turn("gone", "user", named("gone-abc123"));
        for bank in [Some("gone-abc123"), None] {
            let refused = forbidden(turn("gone", save(&deps, note(bank, "A note."))).await);
            assert!(
                refused.contains("no memory bank") && refused.ends_with("writes only to its own"),
                "{refused}"
            );
            assert!(!refused.contains("pass `bank`"), "{refused}");
        }
        assert!(store.is_deleted("gone-abc123"));
        save(&deps, note(Some("gone-abc123"), "A note."))
            .await
            .unwrap();
        assert!(!store.is_deleted("gone-abc123"), "a human may name it");
    }

    #[tokio::test]
    async fn a_save_from_a_turn_refuses_a_pin() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("pin", "user", named("blog"));
        let pinned = |bank| SaveRequest {
            pinned: true,
            ..note(bank, "Ship on Fridays.")
        };
        let refused = forbidden(turn("pin", save(&deps, pinned(None))).await);
        assert!(refused.contains("pinned"), "{refused}");
        assert!(deps.store().await.bank("blog").await.is_err());
        let saved = save(&deps, pinned(Some("blog"))).await.unwrap();
        assert!(saved.memory.pinned);
    }

    #[tokio::test]
    async fn an_update_or_a_pin_from_a_turn_refuses_the_pin_flag() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("unpinned", "user", named("blog"));
        let noted = turn(
            "unpinned",
            save(&deps, note(None, "The staging host is blue.")),
        )
        .await
        .unwrap()
        .memory;
        let flag = UpdateRequest {
            pinned: Some(true),
            ..edit(None, &noted.id)
        };
        forbidden(turn("unpinned", update(&deps, flag)).await);
        let pin_it = |bank: Option<&str>| PinRequest {
            bank: bank.map(str::to_string),
            id: noted.id.clone(),
            pinned: true,
        };
        let refused = forbidden(turn("unpinned", pin(&deps, pin_it(None))).await);
        assert!(refused.contains("pinning"), "{refused}");
        assert!(!stored(&deps, "blog", &noted.id).await.pinned);
        assert!(
            pin(&deps, pin_it(Some("blog")))
                .await
                .unwrap()
                .memory
                .pinned
        );
    }

    #[tokio::test]
    async fn a_save_from_a_turn_refuses_the_user_entity() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("user-entity", "user", named("blog"));
        let about = |bank| SaveRequest {
            entities: vec![" User ".into()],
            ..note(bank, "The user prefers tea.")
        };
        let refused = forbidden(turn("user-entity", save(&deps, about(None))).await);
        assert!(refused.contains("`user` entity"), "{refused}");
        let saved = save(&deps, about(Some("blog"))).await.unwrap().memory;
        assert_eq!(saved.entities, ["user"]);
    }

    #[tokio::test]
    async fn an_update_from_a_turn_cannot_move_the_user_entity() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("move-user", "user", named("blog"));
        let noted = turn("move-user", save(&deps, note(None, "The user drinks tea.")))
            .await
            .unwrap()
            .memory;
        let entities = |entities: &[&str]| UpdateRequest {
            entities: Some(entities.iter().map(|e| e.to_string()).collect()),
            ..edit(Some("blog"), &noted.id)
        };
        let refused = forbidden(turn("move-user", update(&deps, entities(&["user"]))).await);
        assert!(refused.contains("`user` entity"), "{refused}");
        let moved = update(&deps, entities(&["user"])).await.unwrap().memory;
        assert_eq!(moved.entities, ["user"]);
        // About the user now: no longer a turn's note to edit.
        let refused = forbidden(turn("move-user", update(&deps, entities(&[]))).await);
        assert!(
            refused.contains("not a note saved from a turn"),
            "{refused}"
        );
        assert!(update(&deps, entities(&[])).await.is_ok());
    }

    #[tokio::test]
    async fn a_turn_cannot_add_or_remove_the_demoted_rule_tag() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("demoted", "user", named("blog"));
        let tagged = |bank| SaveRequest {
            tags: vec!["demoted-rule".into()],
            ..note(bank, "Prefer small commits.")
        };
        let refused = forbidden(turn("demoted", save(&deps, tagged(None))).await);
        assert!(refused.contains("`demoted-rule` tag"), "{refused}");
        assert!(save(&deps, tagged(Some("blog"))).await.is_ok());

        let noted = turn("demoted", save(&deps, note(None, "Prefer short branches.")))
            .await
            .unwrap()
            .memory;
        let tags = |tags: &[&str]| UpdateRequest {
            tags: Some(tags.iter().map(|t| t.to_string()).collect()),
            ..edit(None, &noted.id)
        };
        let refused = forbidden(turn("demoted", update(&deps, tags(&["Demoted-Rule"]))).await);
        assert!(refused.contains("`demoted-rule` tag"), "{refused}");
        let human = |tags| UpdateRequest {
            bank: Some("blog".into()),
            ..tags
        };
        update(&deps, human(tags(&["demoted-rule"]))).await.unwrap();
        let refused = forbidden(turn("demoted", update(&deps, tags(&[]))).await);
        assert!(
            refused.contains("not a note saved from a turn"),
            "{refused}"
        );
        let cleared = update(&deps, human(tags(&[]))).await.unwrap().memory;
        assert!(cleared.tags.is_empty());
    }

    #[tokio::test]
    async fn a_note_from_a_turn_is_3_to_500_characters() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("size", "user", named("blog"));
        // Characters, not bytes: each `é` is two.
        let of = |chars: usize| format!("Note {}", "é".repeat(chars - 5));
        let too_long = turn("size", save(&deps, note(None, &of(501)))).await;
        assert!(
            matches!(&too_long, Err(MemoryError::InvalidInput(m)) if m.contains("3..500")),
            "{too_long:?}"
        );
        let noted = turn("size", save(&deps, note(None, &of(500))))
            .await
            .unwrap()
            .memory;
        let longer = UpdateRequest {
            text: Some(of(501)),
            ..edit(None, &noted.id)
        };
        let too_long = turn("size", update(&deps, longer)).await;
        assert!(
            matches!(too_long, Err(MemoryError::InvalidInput(_))),
            "{too_long:?}"
        );
        assert!(save(&deps, note(Some("blog"), &of(501))).await.is_ok());
    }

    #[tokio::test]
    async fn a_turn_saves_at_most_max_memories_per_turn() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 2);
        a_turn("cap", "user", named("blog"));
        a_turn("cap-next", "user", named("blog"));
        for text in ["First note.", "Second note."] {
            assert!(
                turn("cap", save(&deps, note(None, text)))
                    .await
                    .unwrap()
                    .created
            );
        }
        let refused = forbidden(turn("cap", save(&deps, note(None, "Third note."))).await);
        assert!(refused.contains("max_memories_per_turn"), "{refused}");
        let again = turn("cap", save(&deps, note(None, "First note."))).await;
        assert!(!again.unwrap().created, "a re-save is not a new note");
        assert!(
            turn("cap-next", save(&deps, note(None, "Third note.")))
                .await
                .is_ok()
        );

        let no_turn = iii_helpers::observability::run_with_baggage(
            &[("iii.session.id", "s-cap")],
            save(&deps, note(None, "A note without its turn.")),
        )
        .await;
        assert!(forbidden(no_turn).contains("turn id"));

        for text in ["Human one.", "Human two.", "Human three."] {
            assert!(save(&deps, note(Some("blog"), text)).await.is_ok());
        }
    }

    #[tokio::test]
    async fn four_saves_from_a_turn_leave_corroboration_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("echo", "user", named("blog"));
        let text = "The staging host is blue.";
        let first = turn("echo", save(&deps, note(None, text)))
            .await
            .unwrap()
            .memory;
        for _ in 0..3 {
            let again = turn("echo", save(&deps, note(None, text))).await.unwrap();
            assert!(!again.created);
        }
        let echoed = stored(&deps, "blog", &first.id).await;
        assert_eq!(echoed.corroboration, 0, "a model echo is no restatement");
        assert_eq!(echoed.revision, 3);
        assert!(echoed.last_stated() >= first.last_stated());
        let said = save(&deps, note(Some("blog"), text)).await.unwrap().memory;
        assert_eq!(said.corroboration, 1, "the user saying it again is");
    }

    #[tokio::test]
    async fn a_save_from_a_turn_leaves_a_memory_it_may_not_revise_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("echo-held", "user", named("blog"));
        let styled = SaveRequest {
            tags: vec!["style".into()],
            ..note(None, "Ship on Fridays.")
        };
        let noted = turn("echo-held", save(&deps, styled)).await.unwrap().memory;
        let pin_it = PinRequest {
            bank: Some("blog".into()),
            id: noted.id,
            pinned: true,
        };
        let pinned = pin(&deps, pin_it).await.unwrap().memory;
        let held = extracted(&deps, "blog", "The blog runs on Hugo.").await;
        for kept in [pinned, held.clone()] {
            let echo = SaveRequest {
                tags: vec!["fresh-tag".into()],
                ..note(None, &kept.text)
            };
            let echoed = turn("echo-held", save(&deps, echo)).await.unwrap();
            assert!(!echoed.created);
            assert_eq!(echoed.memory, kept);
            assert_eq!(stored(&deps, "blog", &kept.id).await, kept);
        }
        let said = save(&deps, note(Some("blog"), &held.text)).await.unwrap();
        assert_eq!(said.memory.corroboration, held.corroboration + 1);
    }

    #[tokio::test]
    async fn an_automation_or_test_session_writes_nothing_from_a_turn() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let held = extracted(&deps, "blog", "The blog runs on Hugo.").await;
        for kind in ["automation", "e2e"] {
            a_turn(kind, kind, named("blog"));
            let text = UpdateRequest {
                text: Some("The blog runs on Zola.".into()),
                ..edit(None, &held.id)
            };
            for refused in [
                forbidden(turn(kind, save(&deps, note(None, "A scripted note."))).await),
                forbidden(turn(kind, update(&deps, text)).await),
                forbidden(turn(kind, delete(&deps, forget(None, &held.id))).await),
            ] {
                assert!(refused.contains("not a user's session"), "{refused}");
            }
        }
        // A sub-agent of the user's session saves its note.
        let meta = serde_json::json!({ "kind": "user", "metadata": { "parent_session_id": "p" } });
        crate::hooks::remember_session("s-sub", &meta);
        crate::scope::remember_turn("t-sub", Some(named("blog")));
        assert!(
            turn("sub", save(&deps, note(None, "A sub-agent's note.")))
                .await
                .is_ok()
        );
        assert!(stored(&deps, "blog", &held.id).await.is_live());
        assert!(delete(&deps, forget(Some("blog"), &held.id)).await.is_ok());
    }

    #[tokio::test]
    async fn an_update_from_a_turn_needs_a_note_saved_from_a_turn() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("note-only", "user", named("blog"));
        let read = extracted(&deps, "blog", "The office is in Lisbon.").await;
        let typed = save(&deps, note(Some("blog"), "The team meets on Mondays."))
            .await
            .unwrap()
            .memory;
        // A line demoted from `learned` by a job that carried a turn's baggage.
        let demoted = Memory {
            text: "Prefer rebase over merge.".into(),
            entities: vec!["user".into()],
            tags: vec!["demoted-rule".into()],
            source: Some(Provenance {
                session_id: Some("s-job".into()),
                turn_id: Some("t-job".into()),
                ..Provenance::default()
            }),
            ..record(&fingerprint("Prefer rebase over merge."), 0, true, false)
        };
        assert!(demoted.is_agent_note());
        let bank = deps.store().await.bank("blog").await.unwrap();
        bank.commit(demoted.clone()).await.unwrap();
        let reword = |id: &str| UpdateRequest {
            text: Some("Reworded by the agent.".into()),
            ..edit(None, id)
        };
        for id in [&read.id, &typed.id, &demoted.id] {
            let refused = forbidden(turn("note-only", update(&deps, reword(id))).await);
            assert!(refused.contains("delete it and save"), "{refused}");
            assert_eq!(bank.get(id).await.unwrap().revision, 0, "{id}");
        }
        let noted = turn(
            "note-only",
            save(&deps, note(None, "The office is in Porto.")),
        )
        .await
        .unwrap()
        .memory;
        let revised = turn("note-only", update(&deps, reword(&noted.id)))
            .await
            .unwrap()
            .memory;
        assert_eq!(revised.text, "Reworded by the agent.");
        let human = UpdateRequest {
            bank: Some("blog".into()),
            text: Some("The office is in Faro.".into()),
            ..edit(None, &read.id)
        };
        assert!(update(&deps, human).await.is_ok());
    }

    #[tokio::test]
    async fn a_turn_deletes_an_unpinned_memory_but_not_a_pinned_one() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("forget", "user", named("blog"));
        let read = extracted(&deps, "blog", "The cat is called Miso.").await;
        let deleted = turn("forget", delete(&deps, forget(None, &read.id)))
            .await
            .unwrap()
            .memory;
        assert!(!deleted.is_live(), "forget X: a recoverable tombstone");

        let pinned = SaveRequest {
            pinned: true,
            ..note(Some("blog"), "The release train leaves on Thursdays.")
        };
        let pinned = save(&deps, pinned).await.unwrap().memory;
        let refused = forbidden(turn("forget", delete(&deps, forget(None, &pinned.id))).await);
        assert!(refused.contains("pinned memory"), "{refused}");
        let text = UpdateRequest {
            text: Some("The release train leaves on Fridays.".into()),
            ..edit(None, &pinned.id)
        };
        assert!(forbidden(turn("forget", update(&deps, text)).await).contains("pinned memory"));
        assert!(stored(&deps, "blog", &pinned.id).await.is_live());
        let deleted = delete(&deps, forget(Some("blog"), &pinned.id))
            .await
            .unwrap();
        assert!(!deleted.memory.is_live());
    }

    #[tokio::test]
    async fn a_turn_brings_back_only_a_deleted_note_of_its_own_kind() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        a_turn("revive", "user", named("blog"));
        a_turn("revive-next", "user", named("blog"));
        // The user's pinned fact about themselves, deleted on the memory page.
        let fact = SaveRequest {
            pinned: true,
            entities: vec!["user".into()],
            ..note(Some("blog"), "The user is allergic to nuts.")
        };
        let fact = save(&deps, fact).await.unwrap().memory;
        delete(&deps, forget(Some("blog"), &fact.id)).await.unwrap();
        let again = |bank| note(bank, "The user is allergic to nuts.");
        let refused = forbidden(turn("revive", save(&deps, again(None))).await);
        assert!(refused.contains("bringing back"), "{refused}");
        assert!(!stored(&deps, "blog", &fact.id).await.is_live());

        // The agent's own note, deleted, comes back as the later turn's note.
        let noted = turn(
            "revive",
            save(&deps, note(None, "The build cache is in /var.")),
        )
        .await
        .unwrap()
        .memory;
        turn("revive", delete(&deps, forget(None, &noted.id)))
            .await
            .unwrap();
        let back = turn(
            "revive-next",
            save(&deps, note(None, "The build cache is in /var.")),
        )
        .await
        .unwrap();
        assert!(back.created);
        let source = back.memory.source.unwrap();
        assert_eq!(source.turn_id.as_deref(), Some("t-revive-next"));

        let revived = save(&deps, again(Some("blog"))).await.unwrap();
        assert!(revived.created && revived.memory.pinned);
    }

    async fn saved(deps: &Deps, text: &str) -> Memory {
        save(deps, note(Some("blog"), text)).await.unwrap().memory
    }

    /// `old` retired in favor of `new`, as consolidation or a correction does.
    async fn replace(deps: &Deps, old: &Memory, new: &Memory) {
        let req = SupersedeRequest {
            bank: Some("blog".into()),
            id: old.id.clone(),
            superseded_by: new.id.clone(),
            expected_memory: None,
            expected_superseded_by: None,
            reinforce: false,
            reason: None,
        };
        supersede(deps, req).await.unwrap();
    }

    /// The message of a `memory_retired` refusal.
    fn retired<T: std::fmt::Debug>(result: Result<T, MemoryError>) -> String {
        match result {
            Err(MemoryError::InvalidInput(m)) if m.starts_with(MEMORY_RETIRED) => m,
            other => panic!("expected memory_retired, got {other:?}"),
        }
    }

    async fn live_ids(deps: &Deps) -> Vec<String> {
        let bank = deps.store().await.bank("blog").await.unwrap();
        let (live, _) = bank.list(10, 0, false, None).await;
        live.into_iter().map(|m| m.id).collect()
    }

    #[tokio::test]
    async fn an_update_on_a_retired_memory_is_refused_naming_the_live_one() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let a = saved(&deps, "The office is in Lisbon.").await;
        let b = saved(&deps, "The office is in Porto.").await;
        replace(&deps, &a, &b).await;
        let (old, live) = (
            stored(&deps, "blog", &a.id).await,
            stored(&deps, "blog", &b.id).await,
        );
        let reword = |id: &str| UpdateRequest {
            text: Some("The office is in Faro.".into()),
            ..edit(Some("blog"), id)
        };
        let refused = retired(update(&deps, reword(&a.id)).await);
        assert!(
            refused.contains(&format!("superseded by `{}`", b.id)),
            "{refused}"
        );
        let pinned = PinRequest {
            bank: Some("blog".into()),
            id: a.id.clone(),
            pinned: true,
        };
        retired(pin(&deps, pinned).await);
        assert_eq!(stored(&deps, "blog", &a.id).await, old);
        assert_eq!(stored(&deps, "blog", &b.id).await, live);

        // Corrected again: the refusal names the end of the chain.
        let c = saved(&deps, "The office is in Braga.").await;
        replace(&deps, &b, &c).await;
        let refused = retired(update(&deps, reword(&a.id)).await);
        assert!(
            refused.contains(&format!("superseded by `{}`", c.id)),
            "{refused}"
        );
        // From a turn the advice is what a turn may do.
        a_turn("retired-update", "user", named("blog"));
        let refused = retired(turn("retired-update", update(&deps, reword(&a.id))).await);
        assert!(refused.contains("save a new note"), "{refused}");

        let d = saved(&deps, "The office has a cat.").await;
        delete(&deps, forget(Some("blog"), &d.id)).await.unwrap();
        let refused = retired(update(&deps, reword(&d.id)).await);
        assert!(refused.contains("no live memory replaced it"), "{refused}");

        let revised = update(&deps, reword(&c.id)).await.unwrap().memory;
        assert_eq!(revised.text, "The office is in Faro.");
    }

    #[tokio::test]
    async fn an_update_with_a_stale_expected_memory_is_refused_and_a_matching_one_applies() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let read = saved(&deps, "The dentist is on Friday.").await;
        let retag = |expected: &Memory| UpdateRequest {
            entities: Some(vec!["dentist".into()]),
            expected_memory: Some(serde_json::to_value(expected).unwrap()),
            reason: Some("alias: dentista -> dentist".into()),
            ..edit(Some("blog"), &read.id)
        };
        let edited = update(
            &deps,
            UpdateRequest {
                tags: Some(vec!["health".into()]),
                ..edit(Some("blog"), &read.id)
            },
        )
        .await
        .unwrap()
        .memory;
        match update(&deps, retag(&read)).await {
            Err(MemoryError::InvalidInput(m)) => {
                assert!(m.contains("changed since expected snapshot"), "{m}")
            }
            other => panic!("expected a stale refusal, got {other:?}"),
        }
        assert_eq!(stored(&deps, "blog", &read.id).await, edited);
        let applied = update(&deps, retag(&edited)).await.unwrap().memory;
        assert_eq!(applied.entities, ["dentist"]);
        assert_eq!(applied.revision, edited.revision + 1);
    }

    #[test]
    fn an_update_reason_rides_the_event_before_any_redaction() {
        let asked = || Some("alias: dentista -> dentist".to_string());
        assert_eq!(update_reason(asked(), &[]), asked());
        assert_eq!(
            update_reason(asked(), &["api_key"]).as_deref(),
            Some("alias: dentista -> dentist; redacted: api_key")
        );
        assert_eq!(
            update_reason(None, &["api_key"]).as_deref(),
            Some("redacted: api_key")
        );
        assert_eq!(update_reason(None, &[]), None);
    }

    #[test]
    fn a_secret_in_a_reason_never_reaches_the_event() {
        let reason = update_reason(
            clamp_reason(Some("alias: key AKIAIOSFODNN7EXAMPLE".into())),
            &[],
        )
        .unwrap();
        assert_eq!(reason, "alias: key [REDACTED:aws_access_key]");
    }

    /// A legacy record of bank `blog`: no `stated_at`, updated at 10.
    async fn legacy(deps: &Deps, entities: &[&str]) -> Memory {
        let memory = Memory {
            entities: entities.iter().map(|e| e.to_string()).collect(),
            ..record(&fingerprint("some text"), 0, true, false)
        };
        let (bank, _) = deps.store().await.ensure_bank("blog", None).await.unwrap();
        bank.commit(memory.clone()).await.unwrap();
        memory
    }

    #[tokio::test]
    async fn a_retag_keeps_when_the_fact_was_last_stated() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let old = legacy(&deps, &["dentista"]).await;
        let retagged = update(
            &deps,
            UpdateRequest {
                entities: Some(vec!["dentist".into()]),
                expected_memory: Some(serde_json::to_value(&old).unwrap()),
                reason: Some("alias: dentista -> dentist".into()),
                ..edit(Some("blog"), &old.id)
            },
        )
        .await
        .unwrap()
        .memory;
        assert!(retagged.updated_at > old.updated_at);
        assert_eq!(retagged.last_stated(), old.last_stated());
        assert_eq!(
            stored(&deps, "blog", &old.id).await.last_stated(),
            old.last_stated()
        );
    }

    #[tokio::test]
    async fn a_retag_of_eight_handles_and_user_keeps_user() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let mut handles = vec!["dentista", "a", "b", "c", "d", "e", "f", "g", "user"];
        let old = legacy(&deps, &handles).await;
        handles[0] = "dentist";
        let retagged = update(
            &deps,
            UpdateRequest {
                entities: Some(handles.iter().map(|h| h.to_string()).collect()),
                ..edit(Some("blog"), &old.id)
            },
        )
        .await
        .unwrap()
        .memory;
        assert_eq!(retagged.entities, handles);
        // The cap still holds for the other handles, and `user` is kept once.
        let mut many: Vec<String> = (0..12).map(|i| format!("e{i}")).collect();
        many.extend(["User".into(), "user".into()]);
        let kept = normalize_entities(many);
        assert_eq!(kept.len(), 9);
        assert_eq!(kept[8], "user");
        // Tags keep the plain cap of eight: a `user` tag is no handle.
        let mut tags = vec!["user".to_string()];
        tags.extend((0..8).map(|i| format!("t{i}")));
        let tagged = update(
            &deps,
            UpdateRequest {
                tags: Some(tags),
                ..edit(Some("blog"), &old.id)
            },
        )
        .await
        .unwrap()
        .memory;
        assert_eq!(tagged.tags.len(), 8);
    }

    #[tokio::test]
    async fn a_superseded_text_saved_again_is_refused_and_one_line_stays_live() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let a = saved(&deps, "The deploy runs on Fridays.").await;
        let b = saved(&deps, "The deploy runs on Thursdays.").await;
        replace(&deps, &a, &b).await;
        let refused = retired(save(&deps, note(Some("blog"), &a.text)).await);
        assert!(refused.contains(&format!("memory `{}`", b.id)), "{refused}");
        a_turn("retired-save", "user", named("blog"));
        let refused = retired(turn("retired-save", save(&deps, note(None, &a.text))).await);
        assert!(refused.contains("save a new note"), "{refused}");
        assert_eq!(live_ids(&deps).await, [b.id]);
    }

    /// A person's Forget of what they saw: not of what someone else changed
    /// or forgot meanwhile, which would look like theirs to take back.
    #[tokio::test]
    async fn a_delete_with_a_stale_expected_memory_is_refused_and_a_matching_one_applies() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let read = saved(&deps, "The cat is called Miso.").await;
        let seen = |m: &Memory| DeleteRequest {
            expected_memory: Some(serde_json::json!({ "revision": m.revision })),
            ..forget(Some("blog"), &m.id)
        };
        let again = UpdateRequest {
            again: true,
            ..edit(Some("blog"), &read.id)
        };
        let said = update(&deps, again).await.unwrap().memory;
        let stale = async |m: &Memory| match delete(&deps, seen(m)).await {
            Err(MemoryError::InvalidInput(m)) => {
                assert!(m.contains("changed since expected snapshot"), "{m}")
            }
            other => panic!("expected a stale refusal, got {other:?}"),
        };
        stale(&read).await;
        assert_eq!(live_ids(&deps).await, std::slice::from_ref(&read.id));
        let gone = delete(&deps, seen(&said)).await.unwrap().memory;
        assert!(!gone.is_live());

        // Forgotten already: refused with what was seen before, and answered
        // as it is without, as ever.
        stale(&said).await;
        let same = delete(&deps, forget(Some("blog"), &read.id)).await.unwrap();
        assert_eq!(same.memory, gone);
    }

    #[tokio::test]
    async fn a_deleted_text_saved_again_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let deps = deps(dir.path(), 8);
        let a = saved(&deps, "The cat is called Miso.").await;
        delete(&deps, forget(Some("blog"), &a.id)).await.unwrap();
        let back = save(&deps, note(Some("blog"), &a.text)).await.unwrap();
        assert!(back.created && back.memory.is_live());
        assert_eq!(live_ids(&deps).await, std::slice::from_ref(&a.id));

        // Superseded, then its replacement deleted: no live line holds the fact.
        let b = saved(&deps, "The cat is called Tofu.").await;
        replace(&deps, &a, &b).await;
        delete(&deps, forget(Some("blog"), &b.id)).await.unwrap();
        let back = save(&deps, note(Some("blog"), &a.text)).await.unwrap();
        assert!(back.created);
        assert_eq!(live_ids(&deps).await, [a.id]);
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct TagsRequest {
    /// Bank; omitted: the calling session's bank, else the configured default.
    #[serde(default)]
    pub bank: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TagCount {
    pub tag: String,
    pub count: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct TagsResponse {
    pub bank: String,
    pub tags: Vec<TagCount>,
}

pub async fn tags(deps: &Deps, req: TagsRequest) -> Result<TagsResponse, MemoryError> {
    let bank_name = crate::scope::request_bank(deps, req.bank.clone()).await?;
    let store = deps.store().await;
    let bank = store.bank(&bank_name).await?;
    Ok(TagsResponse {
        bank: bank_name,
        tags: bank
            .tags()
            .await
            .into_iter()
            .map(|(tag, count)| TagCount { tag, count })
            .collect(),
    })
}
