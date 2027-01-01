//! The context read against an in-memory session-manager that serves
//! `start_at` (or, as an older one, ignores it): every case reads what the
//! step would on the whole path.

use std::sync::Mutex;

use serde_json::{Value, json};

use super::{ContextPath, PathSource, StepView, read};
use crate::clients::session::LoadedEntry;
use crate::error::HarnessError;

/// The active path (`path`), entries on other branches (`off_path`), and
/// what it served.
#[derive(Default)]
struct Fake {
    path: Vec<Value>,
    off_path: Vec<String>,
    /// An older session-manager: `start_at` is an unknown field.
    old: bool,
    /// Appended to `path` once the probe for the latest record is served:
    /// a write that lands while the read runs.
    late: Vec<Value>,
    /// When not empty, the active path once the probe is served: a branch
    /// switch while the read runs.
    switched: Vec<Value>,
    /// The `runtime_context` lookup fails, or is answered by a
    /// session-manager that ignores `start_at` (swapped in since the probe).
    aid_lookup_fails: bool,
    aid_lookup_ignores_start_at: bool,
    served: Mutex<Served>,
}

#[derive(Default, Debug)]
struct Served {
    calls: Vec<(String, Value)>,
    entries: usize,
    /// The probe was served, so `late` is on the path.
    probed: bool,
    bytes: usize,
}

impl PathSource for Fake {
    fn call(
        &self,
        function_id: &str,
        payload: Value,
    ) -> impl std::future::Future<Output = Result<Value, HarnessError>> + Send {
        let answer = self.answer(function_id, &payload);
        async move { answer }
    }
}

impl Fake {
    fn new(path: Vec<Value>) -> Self {
        Self {
            path,
            ..Self::default()
        }
    }

    fn answer(&self, function_id: &str, payload: &Value) -> Result<Value, HarnessError> {
        let mut served = self.served.lock().unwrap();
        served
            .calls
            .push((function_id.to_string(), payload.clone()));
        let path = match payload["from_entry_id"].as_str() {
            // The path that ends there, on whichever branch holds it.
            Some(from) => {
                let branches = [
                    self.path_now(false),
                    self.path_now(true),
                    self.switched.clone(),
                ];
                let Some(mut branch) = branches
                    .into_iter()
                    .find(|b| b.iter().any(|e| e["entry_id"] == from))
                else {
                    return Err(HarnessError::Dependency(format!(
                        "session::messages: session/entry_not_found: {from}"
                    )));
                };
                let end = branch.iter().position(|e| e["entry_id"] == from).unwrap();
                branch.truncate(end + 1);
                branch
            }
            None => self.path_now(served.probed),
        };
        let path = &path;
        if function_id == "session::get-message" {
            let id = &payload["entry_id"];
            let found =
                path.iter().any(|e| e["entry_id"] == *id) || self.off_path.iter().any(|e| e == id);
            return Ok(json!({ "entry": found.then(|| json!({ "id": id })) }));
        }
        assert_eq!(function_id, "session::messages");
        if self.aid_lookup_fails && !payload["start_at"]["first_custom_type"].is_null() {
            return Err(HarnessError::Dependency(
                "session::messages: timed out".into(),
            ));
        }
        let include_custom = payload["include_custom"].as_bool().unwrap_or(false);
        let types = payload["custom_types"].as_array();
        let filtered: Vec<(usize, &Value)> = path
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.get("custom").is_none()
                    || (include_custom
                        && types.is_none_or(|t| t.contains(&e["custom"]["custom_type"])))
            })
            .collect();
        let start_at = payload.get("start_at").filter(|s| {
            !self.old
                && !(self.aid_lookup_ignores_start_at && !s["first_custom_type"].is_null())
                && !s.is_null()
                && payload["cursor"].is_null()
        });
        let of_type = |e: &Value, t: &Value| e["custom"]["custom_type"] == *t;
        let offset = start_at.map(|s| {
            if let Some(t) = s.get("latest_custom_type") {
                path.iter().rposition(|e| of_type(e, t)).unwrap_or(0)
            } else if let Some(t) = s.get("first_custom_type") {
                path.iter().position(|e| of_type(e, t)).unwrap_or(0)
            } else {
                // Off the path: the root, as session-manager answers it.
                path.iter()
                    .position(|e| e["entry_id"] == s["entry_id"])
                    .unwrap_or(0)
            }
        });
        let start =
            match payload["cursor"].as_str() {
                Some(cursor) => filtered
                    .iter()
                    .position(|(_, e)| e["entry_id"] == cursor)
                    .ok_or_else(|| {
                        HarnessError::Dependency(format!(
                            "session::messages: session/invalid_cursor: {cursor} is not on the path"
                        ))
                    })?
                    + 1,
                None => offset.map_or(0, |o| filtered.partition_point(|(i, _)| *i < o)),
            };
        let limit = payload["limit"].as_u64().unwrap_or(50) as usize;
        let end = (start + limit).min(filtered.len());
        let page: Vec<Value> = filtered[start..end]
            .iter()
            .map(|(_, e)| (*e).clone())
            .collect();
        served.entries += page.len();
        served.bytes += page.iter().map(|e| e.to_string().len()).sum::<usize>();
        let mut response = json!({ "messages": page });
        if end < filtered.len() {
            response["next_cursor"] = page.last().unwrap()["entry_id"].clone();
        }
        if let Some(offset) = offset {
            response["start_offset"] = json!(offset);
        }
        if !payload["start_at"]["latest_custom_type"].is_null() {
            served.probed = true;
        }
        Ok(response)
    }

    fn path_now(&self, probed: bool) -> Vec<Value> {
        if probed && !self.switched.is_empty() {
            return self.switched.clone();
        }
        let late = if probed { &self.late[..] } else { &[] };
        self.path.iter().chain(late).cloned().collect()
    }

    /// The whole path as a read after the late writes sees it.
    fn whole(&self) -> Vec<LoadedEntry> {
        self.path_now(true)
            .iter()
            .map(|e| serde_json::from_value(e.clone()).unwrap())
            .collect()
    }
}

fn user(id: &str) -> Value {
    json!({ "entry_id": id, "message": { "role": "user", "timestamp": 1,
        "content": [{ "type": "text", "text": format!("text of {id}") }] } })
}

fn reply(id: &str) -> Value {
    json!({ "entry_id": id, "message": { "role": "assistant", "stop_reason": "end",
        "model": "fake", "provider": "fake", "timestamp": 2,
        "content": [{ "type": "text", "text": format!("reply {id}") }] } })
}

fn custom(id: &str, custom_type: &str, data: Value) -> Value {
    json!({ "entry_id": id, "custom": { "custom_type": custom_type, "data": data } })
}

fn compaction(id: &str, tail: Value) -> Value {
    custom(
        id,
        "compaction",
        json!({ "summary": format!("summary {id}"), "tail_start_entry_id": tail, "tokens_before": 9 }),
    )
}

fn runtime_context() -> Value {
    custom(
        "rc",
        crate::window::RUNTIME_CONTEXT,
        json!({ "aid": "frozen aid" }),
    )
}

/// `turns` user/reply pairs named `u<n>` / `a<n>`, from `from`.
fn turns(from: usize, to: usize) -> Vec<Value> {
    (from..=to)
        .flat_map(|n| [user(&format!("u{n}")), reply(&format!("a{n}"))])
        .collect()
}

const OWN_REPLY: &str = "e_t_0_assistant";

fn step(prev_watermark: Option<&str>) -> StepView<'_> {
    StepView {
        prev_watermark,
        own_entries: &[OWN_REPLY, "e_t_0_notice_0"],
    }
}

/// Everything the step derives from the path that a cut could change.
fn view(entries: &[LoadedEntry], prev_watermark: Option<&str>) -> Value {
    let anchor = crate::turn_loop::compaction_anchor("s", entries);
    let mut window = crate::window::build(
        "s",
        entries,
        anchor.window_start,
        &anchor.files,
        prev_watermark,
        Some(OWN_REPLY),
    );
    crate::window::strip_thinking_logged_before(&mut window, &entries[..anchor.record_index]);
    json!({
        "window": window.candidate.iter()
            .map(|(id, m)| json!([id, serde_json::to_value(m).unwrap()]))
            .collect::<Vec<_>>(),
        "new_order": window.new_order.map(|o| o.to_data()),
        "summary": anchor.summary,
        "head_tokens": anchor.summarized_head_tokens,
        "record": anchor.summary.as_ref().map(|_| entries[anchor.record_index].entry_id.clone()),
        "frozen": crate::window::frozen_runtime_context(entries),
        "own_reply_logged": entries.iter().any(|e| e.entry_id == OWN_REPLY),
    })
}

async fn read_and_compare(fake: &Fake, prev_watermark: Option<&str>) -> ContextPath {
    let context = read(fake, "s", &step(prev_watermark)).await.unwrap();
    assert_eq!(
        view(&context.entries, prev_watermark),
        view(&fake.whole(), prev_watermark),
        "the read changed what the step sees"
    );
    context
}

fn ids(context: &ContextPath) -> Vec<&str> {
    context
        .entries
        .iter()
        .map(|e| e.entry_id.as_str())
        .collect()
}

#[tokio::test]
async fn a_chat_never_compacted_is_read_whole() {
    let mut path = vec![runtime_context()];
    path.extend(turns(1, 3));
    let fake = Fake::new(path);
    let context = read_and_compare(&fake, None).await;
    assert!(!context.partial);
    assert_eq!(context.entries.len(), 7);
    // One call, as a plain read of a one-page chat.
    assert_eq!(fake.served.lock().unwrap().calls.len(), 1);
}

// Prevents: a model that reads a message of another chat before the person
// lets it through, on the whole path or on a slice of it.
#[tokio::test]
async fn what_only_the_person_sees_reaches_no_model() {
    let card = |id: &str| {
        let mut entry = reply(id);
        entry["origin"] = json!({ "person_only": true });
        entry
    };
    let mut path = vec![runtime_context(), card("k0")];
    path.extend(turns(1, 3));
    path.push(card("k1"));
    let whole = read(&Fake::new(path.clone()), "s", &step(None)).await;
    let ids_read = whole.unwrap();
    assert_eq!(ids(&ids_read), ["rc", "u1", "a1", "u2", "a2", "u3", "a3"]);

    path.push(compaction("c1", json!("u3")));
    path.extend([card("k2"), user("u4")]);
    let slice = read(&Fake::new(path), "s", &step(Some("a3"))).await;
    let slice = slice.unwrap();
    assert!(slice.partial);
    assert_eq!(ids(&slice), ["rc", "u3", "a3", "c1", "u4"]);
}

#[tokio::test]
async fn a_kept_tail_before_the_record_opens_the_read_there() {
    let mut path = vec![user("u0"), runtime_context()];
    path.extend(turns(1, 10));
    path.push(compaction("c1", json!("u4")));
    path.extend(turns(11, 20));
    // The latest record keeps two turns before it.
    path.push(compaction("c2", json!("u19")));
    path.extend(turns(21, 22));
    let fake = Fake::new(path);
    let context = read_and_compare(&fake, Some("a21")).await;
    assert!(context.partial);
    assert_eq!(
        ids(&context),
        [
            "rc", "u19", "a19", "u20", "a20", "c2", "u21", "a21", "u22", "a22"
        ]
    );
}

#[tokio::test]
async fn a_null_boundary_opens_the_read_at_the_record() {
    let mut path = vec![runtime_context()];
    path.extend(turns(1, 10));
    path.push(compaction("c1", Value::Null));
    path.extend(turns(11, 12));
    let fake = Fake::new(path);
    let context = read_and_compare(&fake, Some("u12")).await;
    assert!(context.partial);
    assert_eq!(ids(&context), ["rc", "c1", "u11", "a11", "u12", "a12"]);
    // A watermark before the record (the previous step compacted): the
    // window moves what arrived after it, so the step reads it all.
    let context = read_and_compare(&fake, Some("a10")).await;
    assert!(!context.partial);
}

#[tokio::test]
async fn a_missing_unusable_or_off_path_boundary_reads_the_whole_path() {
    for data in [
        json!({ "summary": "s" }),
        json!({ "summary": "s", "tail_start_entry_id": 7 }),
        json!({ "summary": "s", "tail_start_entry_id": "gone" }),
        json!({ "tail_start_entry_id": null }),
    ] {
        let mut path = vec![runtime_context()];
        path.extend(turns(1, 4));
        path.push(custom("c1", "compaction", data.clone()));
        path.extend(turns(5, 6));
        let fake = Fake::new(path);
        let context = read_and_compare(&fake, None).await;
        assert!(!context.partial, "{data}");
        assert_eq!(context.entries.len(), 14, "{data}");
        // The off-path boundary's read succeeds from the root (no error
        // span on the turn's trace) and joins the probe's page into the
        // whole path: never a third read.
        let served = fake.served.lock().unwrap();
        if data["tail_start_entry_id"] == "gone" {
            assert_eq!(served.calls.len(), 2, "{data}: {:?}", served.calls);
        }
    }
}

#[tokio::test]
async fn a_record_appended_during_the_read_is_checked_like_the_probed_one() {
    for (late, partial) in [
        // Opens inside the slice: the slice still serves the step.
        (compaction("c2", Value::Null), true),
        (compaction("c2", json!("u5")), true),
        // No summary, a boundary before the slice, or none on the path:
        // the whole path.
        (
            custom("c2", "compaction", json!({ "tail_start_entry_id": null })),
            false,
        ),
        (compaction("c2", json!("u2")), false),
        (compaction("c2", json!("gone")), false),
        (custom("c2", "compaction", json!({ "summary": "s" })), false),
    ] {
        // More than a page after the record, so the late write lands
        // between the read's pages.
        let mut path = vec![runtime_context()];
        path.extend(turns(1, 4));
        path.push(compaction("c1", Value::Null));
        path.extend(turns(5, 300));
        let fake = Fake {
            late: vec![late.clone(), user("u7")],
            ..Fake::new(path)
        };
        let context = read_and_compare(&fake, None).await;
        assert_eq!(context.partial, partial, "{late}");
    }
}

/// A slice read from the path `original`, while the chat switches to
/// `switched` right after the probe.
fn switching(original: Vec<Value>, switched: Vec<Value>) -> Fake {
    Fake {
        switched,
        ..Fake::new(original)
    }
}

#[tokio::test]
async fn a_branch_switch_keeps_the_frozen_aid_of_the_slices_branch() {
    let mut original = vec![runtime_context()];
    original.extend(turns(1, 4));
    original.push(compaction("c1", Value::Null));
    original.extend(turns(5, 6));
    let other_aid = custom(
        "rc_other",
        crate::window::RUNTIME_CONTEXT,
        json!({ "aid": "other branch" }),
    );
    let fake = switching(original.clone(), vec![other_aid, user("x1")]);
    let context = read(&fake, "s", &step(Some("u6"))).await.unwrap();
    assert!(context.partial);
    let original: Vec<LoadedEntry> = original
        .into_iter()
        .map(|e| serde_json::from_value(e).unwrap())
        .collect();
    assert_eq!(
        view(&context.entries, Some("u6")),
        view(&original, Some("u6"))
    );
    assert_eq!(context.entries[0].entry_id, "rc");
}

#[tokio::test]
async fn a_branch_switch_between_pages_reads_the_new_path_whole() {
    let mut original = vec![runtime_context()];
    original.extend(turns(1, 4));
    original.push(compaction("c1", Value::Null));
    original.extend(turns(5, 300));
    let mut switched = vec![runtime_context()];
    switched.extend(turns(1, 4));
    switched.push(user("x1"));
    let fake = switching(original, switched.clone());
    // The second page's cursor left the path: no error, a whole read.
    let context = read(&fake, "s", &step(None)).await.unwrap();
    assert!(!context.partial);
    let switched_ids: Vec<&str> = switched
        .iter()
        .map(|e| e["entry_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids(&context), switched_ids);
}

#[tokio::test]
async fn an_order_before_the_slice_never_reaches_into_it() {
    // o0 names u3, which is logged after it: an order moves only what came
    // before it, so the slice from c1's kept tail u2 sees what the whole
    // path does.
    let path = vec![
        runtime_context(),
        user("u1"),
        custom(
            "o0",
            crate::window::MESSAGE_ORDER,
            json!({ "after": "u1", "moved": ["u3"] }),
        ),
        user("u2"),
        user("u3"),
        compaction("c1", json!("u2")),
    ];
    let fake = Fake::new(path);
    let context = read_and_compare(&fake, Some("u3")).await;
    assert!(context.partial);
    assert_eq!(ids(&context), ["rc", "u2", "u3", "c1"]);
}

#[tokio::test]
async fn a_failed_or_unplaced_aid_lookup_reads_the_whole_path() {
    for (fails, ignores_start_at) in [(true, false), (false, true)] {
        let mut path = vec![runtime_context()];
        path.extend(turns(1, 4));
        path.push(compaction("c1", Value::Null));
        path.extend(turns(5, 6));
        let fake = Fake {
            aid_lookup_fails: fails,
            aid_lookup_ignores_start_at: ignores_start_at,
            ..Fake::new(path)
        };
        let context = read_and_compare(&fake, Some("u6")).await;
        assert!(!context.partial, "fails: {fails}");
        assert_eq!(context.entries[0].entry_id, "rc");
    }
}

#[tokio::test]
async fn a_fork_after_the_compaction_reads_from_the_record_on_its_own_path() {
    // c2 and its turns live on the branch the chat left: the active path's
    // latest record is c1.
    let mut path = vec![runtime_context()];
    path.extend(turns(1, 6));
    path.push(compaction("c1", json!("u5")));
    path.extend(turns(7, 8));
    path.extend(turns(30, 31));
    let fake = Fake {
        off_path: vec!["c2".into(), "u9".into(), "a9".into()],
        ..Fake::new(path)
    };
    let context = read_and_compare(&fake, Some("a31")).await;
    assert!(context.partial);
    assert_eq!(context.entries[2].entry_id, "a5");
    // The previous step's watermark is on the branch the chat left.
    let context = read_and_compare(&fake, Some("a9")).await;
    assert!(!context.partial);
}

#[tokio::test]
async fn an_older_session_manager_serves_the_whole_path() {
    let mut path = vec![runtime_context()];
    path.extend(turns(1, 300));
    path.push(compaction("c1", json!("u299")));
    path.extend(turns(301, 302));
    let fake = Fake {
        old: true,
        ..Fake::new(path)
    };
    let context = read_and_compare(&fake, None).await;
    assert!(!context.partial);
    assert_eq!(context.entries.len(), fake.path.len());
    // Its first page (one entry) is kept, never read again.
    let served = fake.served.lock().unwrap();
    assert_eq!(served.entries, fake.path.len());
    assert_eq!(
        served.calls[0].1["start_at"]["latest_custom_type"],
        "compaction"
    );
}

#[tokio::test]
async fn a_reply_this_step_wrote_before_a_record_reads_the_whole_path() {
    // A /compact landed after an earlier attempt of this step wrote its
    // reply: the step must still find it (superseded usage, sent notices).
    let mut path = vec![runtime_context()];
    path.extend(turns(1, 3));
    path.push(user("u4"));
    path.push(reply(OWN_REPLY));
    path.push(compaction("c1", Value::Null));
    let fake = Fake::new(path);
    let context = read_and_compare(&fake, None).await;
    assert!(!context.partial);
    // With a watermark in the slice, everything this step wrote is after it.
    let mut path = vec![runtime_context()];
    path.extend(turns(1, 3));
    path.push(compaction("c1", Value::Null));
    path.push(user("u4"));
    path.push(reply(OWN_REPLY));
    let context = read_and_compare(&Fake::new(path), Some("u4")).await;
    assert!(context.partial);
}

#[tokio::test]
async fn an_order_across_the_cut_reads_the_whole_path() {
    let mut path = vec![runtime_context()];
    path.extend(turns(1, 3));
    path.push(compaction("c1", json!("u3")));
    path.extend(turns(4, 4));
    // Moves u2 (before the tail) after a4.
    path.push(custom(
        "o1",
        crate::window::MESSAGE_ORDER,
        json!({ "after": "a4", "moved": ["u2"] }),
    ));
    let fake = Fake::new(path);
    let context = read_and_compare(&fake, None).await;
    assert!(!context.partial);
}

#[tokio::test]
async fn the_first_runtime_context_is_kept_when_a_later_one_is_in_the_slice() {
    let mut path = vec![runtime_context()];
    path.extend(turns(1, 3));
    path.push(compaction("c1", Value::Null));
    path.push(custom(
        "rc2",
        crate::window::RUNTIME_CONTEXT,
        json!({ "aid": "later aid" }),
    ));
    path.extend(turns(4, 4));
    let context = read_and_compare(&Fake::new(path), Some("a4")).await;
    assert!(context.partial);
    assert_eq!(ids(&context)[..3], ["rc", "c1", "rc2"]);
}

/// What a turn's context read returns on a long compacted chat, before
/// (every page of the path) and after (from the latest record's kept tail).
#[tokio::test]
async fn a_long_compacted_chat_reads_a_fraction_of_its_history() {
    let mut path = vec![user("u0"), runtime_context()];
    let mut n = 0;
    for round in 1..=10 {
        path.extend(turns(n + 1, n + 100));
        n += 100;
        path.push(compaction(
            &format!("c{round}"),
            json!(format!("u{}", n - 9)),
        ));
    }
    path.extend(turns(n + 1, n + 5));
    let watermark = format!("u{}", n + 5);

    let old = Fake {
        old: true,
        ..Fake::new(path.clone())
    };
    read_and_compare(&old, Some(&watermark)).await;
    let fake = Fake::new(path);
    let context = read_and_compare(&fake, Some(&watermark)).await;
    assert!(context.partial);
    let (before, after) = (old.served.lock().unwrap(), fake.served.lock().unwrap());
    eprintln!(
        "turn context read on a {}-entry compacted chat: before {} entries / {} bytes in {} calls; \
         after {} entries / {} bytes in {} calls",
        fake.path.len(),
        before.entries,
        before.bytes,
        before.calls.len(),
        after.entries,
        after.bytes,
        after.calls.len(),
    );
    assert_eq!(before.entries, fake.path.len());
    // The record, its ten kept turns, the five after it and the runtime
    // context; the record's own page of one entry is read twice.
    assert_eq!(context.entries.len(), 1 + 20 + 10 + 1);
    assert!(after.bytes * 20 < before.bytes);
}
