//! What counts as added since the fork, or since its last merge.
use super::*;

// Prevents: the same part of a fork merged twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_merge_takes_only_what_is_new() {
    let stack = forked().await;
    assert_eq!(refusal(&stack).await.0, "nothing_to_merge");
    add(&stack, "fork", &[reply("f3", "First finding.")]);
    merge(&stack).await.unwrap();
    assert_eq!(refusal(&stack).await.0, "nothing_new");
    add(&stack, "fork", &[reply("f4", "Second finding.")]);

    assert_eq!(merge(&stack).await.unwrap().messages, 1);

    let text = merged(&stack)["text"].as_str().unwrap().to_string();
    assert!(text.contains("since it was last merged"), "{text}");
    assert!(
        text.contains("Second finding.") && !text.contains("First"),
        "{text}"
    );
}

// Prevents: what a fork of the fork found stuck in the fork.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_with_only_a_merge_of_its_own_can_be_merged() {
    let stack = forked().await;
    add(
        &stack,
        "fork",
        &[
            json!({ "entry_id": "f3", "custom": { "custom_type": MODEL_NOTICE,
            "data": { "kind": KIND, "text": "Deeper finding." } } }),
        ],
    );
    assert_eq!(merge(&stack).await.unwrap().messages, 0);
    let text = merged(&stack)["text"].as_str().unwrap().to_string();
    assert!(text.contains("Deeper finding."), "{text}");
}

// Prevents: a merge that finds nothing, or repeats the whole chat, once the
// fork left the entry the last merge ended at.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_position_falls_back_to_the_older_one() {
    let stack = forked().await;
    add(&stack, "fork", &[reply("f3", "Dropped later.")]);
    merge(&stack).await.unwrap();
    {
        let mut data = stack.data.lock().unwrap();
        let fork = data.messages.get_mut("fork").unwrap();
        fork.pop();
        fork.push(reply("f5", "Another way."));
    }
    merge(&stack).await.unwrap();
    let text = merged(&stack)["text"].as_str().unwrap().to_string();
    assert!(
        text.contains("Another way.") && !text.contains("On it."),
        "{text}"
    );
}

// Prevents: a new message left out, or the copied chat sent as new, because of
// the times its senders put on the messages.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_whose_beginning_is_not_known_is_refused() {
    for made_at in [1, 1_000] {
        let stack = forked().await;
        set(&stack, "fork", "fork_point", Value::Null);
        let mut own = reply("f3", "Made here.");
        own["message"]["timestamp"] = json!(made_at);
        add(&stack, "fork", &[own]);
        let (reason, message) = refusal(&stack).await;
        assert_eq!(reason, "start_unknown");
        assert!(message.contains("Fix login"), "{message}");
    }
}

// Prevents: the part the source has sent again after the fork went back into
// the middle of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn going_back_into_a_merged_part_sends_only_what_came_after() {
    let stack = forked().await;
    add(
        &stack,
        "fork",
        &[
            reply("f3", "Third."),
            reply("f4", "Fourth."),
            reply("f5", "Fifth."),
        ],
    );
    merge(&stack).await.unwrap();
    {
        let mut data = stack.data.lock().unwrap();
        let left = data.messages["fork"].clone();
        data.left_paths.insert("f5".into(), left);
        data.messages.get_mut("fork").unwrap().pop();
    }
    assert_eq!(refusal(&stack).await.0, "nothing_new");
    add(&stack, "fork", &[reply("f6", "Another fifth.")]);

    assert_eq!(merge(&stack).await.unwrap().messages, 1);

    let text = merged(&stack)["text"].as_str().unwrap().to_string();
    assert!(text.contains("Another fifth."), "{text}");
    assert!(
        !text.contains("Third.") && !text.contains("Fourth."),
        "{text}"
    );
}

fn fork_merged(id: &str, text: &str, timestamp: i64) -> Value {
    json!({ "entry_id": id, "custom": { "custom_type": MODEL_NOTICE,
        "data": { "kind": KIND, "text": text, "timestamp": timestamp } } })
}

// Prevents: a point the read leaves out, a compaction record, being taken
// for one the fork no longer has.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fork_cut_at_a_compaction_record_keeps_its_point() {
    let stack = forked().await;
    set(
        &stack,
        "fork",
        "fork_point",
        json!({ "source_entry_id": "m3", "entry_id": "f3" }),
    );
    add(
        &stack,
        "fork",
        &[
            json!({ "entry_id": "f3", "custom": { "custom_type": "compaction",
                "data": { "summary": "s", "tail_start_entry_id": null } } }),
            fork_merged("f4", "Deeper finding.", 1),
        ],
    );

    merge(&stack).await.unwrap();

    let text = merged(&stack)["text"].as_str().unwrap().to_string();
    assert!(
        text.contains("Deeper finding.") && !text.contains("On it."),
        "{text}"
    );
}
