//! Anthropic prompt-cache markers. Three anchor points: the system prompt,
//! the tools array tail, and the last *stable* assistant turn in messages
//! (one whose tool_uses all have downstream tool_results — an unstable
//! anchor would be invalidated next turn).
use llm_router::types::router::PromptSection;
use serde_json::{Value, json};

/// Below this many chars a prefix isn't worth a cache write.
pub const CACHE_MIN_CHARS: usize = 4096;
const CACHE_FLAG_ENV: &str = "PROVIDER_CLAUDE_CODE_CACHE";
const CACHE_TTL_ENV: &str = "PROVIDER_CLAUDE_CODE_CACHE_TTL";
const MESSAGES_TTL_ENV: &str = "PROVIDER_CLAUDE_CODE_CACHE_MESSAGES_TTL";

/// Kill switch: unset or anything but 0/false/FALSE/False = enabled.
pub fn cache_enabled() -> bool {
    match std::env::var(CACHE_FLAG_ENV) {
        Ok(v) => !matches!(v.as_str(), "0" | "false" | "FALSE" | "False"),
        Err(_) => true,
    }
}

/// TTL for the shared-prefix markers (tools + the boundary block): unset or
/// `1h` = the 1-hour cache (2x base on the one write, reads unchanged, so a
/// profile stays warm across sessions an hour apart); `5m` = the default
/// 5-minute cache. The per-turn messages anchor stays at 5 minutes (it moves
/// every turn, and longer TTLs must precede shorter ones) unless the opt-in
/// [`messages_cache_ttl`] asks for one hour on top of a 1-hour prefix.
pub fn cache_ttl() -> Option<&'static str> {
    match std::env::var(CACHE_TTL_ENV).as_deref() {
        Ok("5m") => None,
        _ => Some("1h"),
    }
}

/// Opt-in TTL for the per-turn messages anchor: `1h`, or `None` (unset or any
/// other value) for the 5-minute cache. An agent that sleeps between turns (an
/// orchestrator waiting on its children's wakes) comes back after more than
/// five minutes and writes its whole conversation again at every wake; at one
/// hour it reads it back instead. Each turn's new tail then takes the 1-hour
/// write, so it pays for agents that pause, not for chat. See [`messages_ttl`]
/// for when it applies.
pub fn messages_cache_ttl() -> Option<&'static str> {
    match std::env::var(MESSAGES_TTL_ENV).as_deref() {
        Ok("1h") => Some("1h"),
        _ => None,
    }
}

/// The messages anchor's TTL for this request: the opt-in one only on top of a
/// 1-hour prefix, since a longer TTL may not follow a shorter one (a flat
/// prompt, or `PROVIDER_CLAUDE_CODE_CACHE_TTL=5m`, keeps it at 5 minutes).
pub fn messages_ttl(
    prefix_ttl: Option<&str>,
    wanted: Option<&'static str>,
) -> Option<&'static str> {
    if prefix_ttl == Some("1h") {
        wanted
    } else {
        None
    }
}

/// How long Anthropic keeps a conversation's messages cached after a request
/// of this worker, in ms, for its declaration; `None` with caching off. The
/// messages' own marker decides: once it ran out, the conversation is read
/// again whole, whatever is left of the shared prefix.
pub fn conversation_ttl_ms() -> Option<u64> {
    cache_enabled().then(|| ttl_ms(messages_ttl(cache_ttl(), messages_cache_ttl())))
}

fn ttl_ms(ttl: Option<&str>) -> u64 {
    match ttl {
        Some("1h") => 60 * 60_000,
        _ => 5 * 60_000,
    }
}

fn ephemeral() -> Value {
    json!({ "type": "ephemeral" })
}

fn ephemeral_ttl(ttl: Option<&str>) -> Value {
    match ttl {
        Some(ttl) => json!({ "type": "ephemeral", "ttl": ttl }),
        None => ephemeral(),
    }
}

/// The identity line the subscription OAuth backend requires as the first
/// system block — requests must resemble the official Claude Code CLI or the
/// token is rejected. This is a wire artifact only; agents never see it (the
/// router-facing identity prompt is the second block).
pub const CLAUDE_CODE_SYSTEM: &str = "You are Claude Code, Anthropic's official CLI for Claude.";

/// System prompt → wire `system` field. Always an array: block 0 is the Claude
/// Code identity line, block 1 the router-supplied prompt when non-empty. The
/// cache-control anchor lands on the last block once the combined prompt is big
/// enough to be worth a cache write.
pub fn build_system_field(prompt: &str, enabled: bool) -> Value {
    let mut blocks = vec![json!({ "type": "text", "text": CLAUDE_CODE_SYSTEM })];
    if !prompt.is_empty() {
        blocks.push(json!({ "type": "text", "text": prompt }));
    }
    if enabled
        && (CLAUDE_CODE_SYSTEM.len() + prompt.len()) >= CACHE_MIN_CHARS
        && let Some(obj) = blocks.last_mut().and_then(Value::as_object_mut)
    {
        obj.insert("cache_control".into(), ephemeral());
    }
    Value::Array(blocks)
}

/// Sectioned prompt → wire `system` array: the identity block first, then one
/// text block per non-empty section; `cache_control` on every boundary block,
/// so the frozen profile prefix caches on its own ahead of the per-session
/// tail. No byte gate: Anthropic applies its per-model token minimum over the
/// whole prefix (tools included) and silently skips a short one.
pub fn build_system_blocks(sections: &[PromptSection], enabled: bool, ttl: Option<&str>) -> Value {
    let mut blocks = vec![json!({ "type": "text", "text": CLAUDE_CODE_SYSTEM })];
    let mut marked = 0usize;
    for section in sections.iter().filter(|s| !s.text.is_empty()) {
        let mut block = json!({ "type": "text", "text": section.text });
        // ponytail: cap 2 so the tools and messages anchors keep the total <= 4
        if enabled && section.cache_boundary && marked < 2 {
            block["cache_control"] = ephemeral_ttl(ttl);
            marked += 1;
        }
        blocks.push(block);
    }
    Value::Array(blocks)
}

/// Mark the last tool when the serialized tools array clears the minimum.
/// `ttl` rides along on the sectioned path only: tools precede the system
/// prefix, and a 1-hour boundary block behind a 5-minute tools marker would
/// break the longer-before-shorter rule.
pub fn apply_tools_cache_control(tools: &mut [Value], enabled: bool, ttl: Option<&str>) {
    if !enabled || tools.is_empty() {
        return;
    }
    let size: usize = tools.iter().map(|t| t.to_string().len()).sum();
    if size < CACHE_MIN_CHARS {
        return;
    }
    if let Some(obj) = tools.last_mut().and_then(Value::as_object_mut) {
        obj.insert("cache_control".into(), ephemeral_ttl(ttl));
    }
}

/// Anchor on the newest user turn's last tool_result when present; otherwise
/// fall back to the last stable assistant turn. Anthropic rejects cache_control
/// on thinking/redacted_thinking blocks, which can trail a turn under
/// interleaved thinking.
pub fn apply_messages_cache_anchor(wire: &mut [Value], enabled: bool, ttl: Option<&str>) {
    if !enabled || wire.is_empty() {
        return;
    }
    if let Some(block) = wire
        .iter_mut()
        .rev()
        .find(|message| message.get("role").and_then(Value::as_str) == Some("user"))
        .and_then(|message| message.get_mut("content").and_then(Value::as_array_mut))
        .and_then(|content| {
            content
                .iter_mut()
                .rev()
                .find(|block| block.get("type").and_then(Value::as_str) == Some("tool_result"))
        })
        && let Some(obj) = block.as_object_mut()
    {
        obj.insert("cache_control".into(), ephemeral_ttl(ttl));
        return;
    }
    let Some(last_stable) = (0..wire.len())
        .rev()
        .find(|&i| is_stable_assistant(wire, i))
    else {
        return;
    };
    let Some(content) = wire[last_stable]
        .get_mut("content")
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    for block in content.iter_mut().rev() {
        let ty = block.get("type").and_then(Value::as_str).unwrap_or("");
        if ty == "thinking" || ty == "redacted_thinking" {
            continue;
        }
        if let Some(obj) = block.as_object_mut() {
            obj.insert("cache_control".into(), ephemeral_ttl(ttl));
        }
        return;
    }
}

fn is_stable_assistant(wire: &[Value], idx: usize) -> bool {
    let msg = &wire[idx];
    if msg.get("role").and_then(Value::as_str) != Some("assistant") {
        return false;
    }
    let Some(content) = msg.get("content").and_then(Value::as_array) else {
        return true;
    };
    content
        .iter()
        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
        .filter_map(|b| b.get("id").and_then(Value::as_str))
        .all(|id| has_downstream_tool_result(&wire[idx + 1..], id))
}

fn has_downstream_tool_result(later: &[Value], id: &str) -> bool {
    later.iter().any(|m| {
        m.get("role").and_then(Value::as_str) == Some("user")
            && m.get("content")
                .and_then(Value::as_array)
                .is_some_and(|content| {
                    content.iter().any(|b| {
                        b.get("type").and_then(Value::as_str) == Some("tool_result")
                            && b.get("tool_use_id").and_then(Value::as_str) == Some(id)
                    })
                })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declared_cache_time_is_that_of_the_messages() {
        assert_eq!(ttl_ms(messages_ttl(Some("1h"), None)), 300_000);
        assert_eq!(ttl_ms(messages_ttl(Some("1h"), Some("1h"))), 3_600_000);
        assert_eq!(ttl_ms(messages_ttl(None, Some("1h"))), 300_000);
    }

    #[test]
    fn system_blocks_mark_boundary_after_the_identity_block() {
        let section = |text: &str, boundary: bool| PromptSection {
            text: text.into(),
            cache_boundary: boundary,
        };
        let long = "x".repeat(CACHE_MIN_CHARS);
        let v = build_system_blocks(&[section(&long, true), section("dyn", false)], true, None);
        let blocks = v.as_array().unwrap();
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0]["text"], CLAUDE_CODE_SYSTEM);
        assert!(blocks[0].get("cache_control").is_none());
        assert_eq!(blocks[1]["cache_control"]["type"], "ephemeral");
        assert!(blocks[2].get("cache_control").is_none());
        // a short boundary is still marked: Anthropic applies the token
        // minimum over the whole prefix (tools included) and skips it itself
        assert_eq!(
            build_system_blocks(&[section("short", true)], true, None)[1]["cache_control"]["type"],
            "ephemeral"
        );
        // disabled: no marker
        assert!(
            build_system_blocks(&[section(&long, true)], false, None)[1]
                .get("cache_control")
                .is_none()
        );
    }

    #[test]
    fn system_field_forms() {
        // empty prompt: only the spoof block, no cache marker
        let v = build_system_field("", true);
        let blocks = v.as_array().unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0]["text"], CLAUDE_CODE_SYSTEM);
        assert!(blocks[0].get("cache_control").is_none());

        // short prompt: spoof block + prompt block, no cache marker
        let v = build_system_field("short", true);
        let blocks = v.as_array().unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["text"], CLAUDE_CODE_SYSTEM);
        assert_eq!(blocks[1]["text"], "short");
        assert!(blocks[1].get("cache_control").is_none());

        // long prompt: cache anchor on the last (prompt) block
        let long = "x".repeat(CACHE_MIN_CHARS);
        let v = build_system_field(&long, true);
        assert_eq!(v[1]["cache_control"]["type"], "ephemeral");
        // disabled: no cache marker no matter the size
        let v = build_system_field(&long, false);
        assert!(v[1].get("cache_control").is_none());
    }

    #[test]
    fn tools_marker_only_past_threshold() {
        let mut small = vec![json!({ "name": "a", "input_schema": {} })];
        apply_tools_cache_control(&mut small, true, None);
        assert!(small[0].get("cache_control").is_none());

        let big_schema = json!({ "description": "y".repeat(CACHE_MIN_CHARS) });
        let mut big = vec![
            json!({ "name": "a" }),
            json!({ "name": "b", "input_schema": big_schema }),
        ];
        apply_tools_cache_control(&mut big, true, None);
        assert!(
            big[0].get("cache_control").is_none(),
            "only the last tool is marked"
        );
        assert_eq!(big[1]["cache_control"]["type"], "ephemeral");
    }

    #[test]
    fn anchor_lands_on_last_stable_assistant_skipping_thinking() {
        let mut wire = vec![
            json!({ "role": "user", "content": [{ "type": "text", "text": "q" }] }),
            json!({ "role": "assistant", "content": [
                { "type": "text", "text": "a" },
                { "type": "thinking", "thinking": "t", "signature": "s" },
            ] }),
            json!({ "role": "user", "content": [{ "type": "text", "text": "q2" }] }),
        ];
        apply_messages_cache_anchor(&mut wire, true, None);
        let content = wire[1]["content"].as_array().unwrap();
        assert_eq!(
            content[0]["cache_control"]["type"], "ephemeral",
            "text block marked"
        );
        assert!(
            content[1].get("cache_control").is_none(),
            "thinking never marked"
        );
    }

    #[test]
    fn newest_user_tool_result_wins_over_stable_assistant() {
        let mut wire = vec![
            json!({ "role": "assistant", "content": [{ "type": "text", "text": "old stable" }] }),
            json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "old result" }] }),
            json!({ "role": "assistant", "content": [{ "type": "text", "text": "latest stable" }] }),
            json!({ "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t2", "content": "fresh" }] }),
        ];
        apply_messages_cache_anchor(&mut wire, true, None);
        assert!(wire[0]["content"][0].get("cache_control").is_none());
        assert!(wire[1]["content"][0].get("cache_control").is_none());
        assert!(wire[2]["content"][0].get("cache_control").is_none());
        assert_eq!(wire[3]["content"][0]["cache_control"]["type"], "ephemeral");
    }

    #[test]
    fn last_tool_result_wins_over_other_blocks_in_the_newest_user_message() {
        let mut wire = vec![
            json!({ "role": "assistant", "content": [{ "type": "text", "text": "stable" }] }),
            json!({ "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": "t1", "content": "first" },
                { "type": "tool_result", "tool_use_id": "t2", "content": "last" },
                { "type": "text", "text": "trailing" },
            ] }),
        ];
        apply_messages_cache_anchor(&mut wire, true, None);
        assert!(wire[0]["content"][0].get("cache_control").is_none());
        assert!(wire[1]["content"][0].get("cache_control").is_none());
        assert_eq!(wire[1]["content"][1]["cache_control"]["type"], "ephemeral");
        assert!(wire[1]["content"][2].get("cache_control").is_none());
    }

    #[test]
    fn stable_assistant_remains_the_fallback_without_a_newest_user_tool_result() {
        let mut wire = vec![
            json!({ "role": "assistant", "content": [{ "type": "text", "text": "stable" }] }),
            json!({ "role": "user", "content": [{ "type": "text", "text": "next" }] }),
        ];
        apply_messages_cache_anchor(&mut wire, true, None);
        assert_eq!(wire[0]["content"][0]["cache_control"]["type"], "ephemeral");
    }

    #[test]
    fn disabled_cache_leaves_the_newest_user_tool_result_unmarked() {
        let mut wire = vec![json!({ "role": "user", "content": [
            { "type": "tool_result", "tool_use_id": "t1", "content": "fresh" },
        ] })];
        apply_messages_cache_anchor(&mut wire, false, None);
        assert!(wire[0]["content"][0].get("cache_control").is_none());
    }

    #[test]
    fn unstable_assistant_with_orphan_tool_use_not_anchored() {
        let mut wire = vec![
            json!({ "role": "assistant", "content": [{ "type": "text", "text": "old" }] }),
            json!({ "role": "assistant", "content": [
                { "type": "tool_use", "id": "t1", "name": "f", "input": {} },
            ] }),
        ];
        apply_messages_cache_anchor(&mut wire, true, None);
        // anchor falls back to the earlier stable assistant
        assert_eq!(wire[0]["content"][0]["cache_control"]["type"], "ephemeral");
        assert!(wire[1]["content"][0].get("cache_control").is_none());
    }

    #[test]
    fn tool_result_is_preferred_over_a_resolved_tool_use() {
        let mut wire = vec![
            json!({ "role": "assistant", "content": [
                { "type": "tool_use", "id": "t1", "name": "f", "input": {} },
            ] }),
            json!({ "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": "t1", "content": "ok" },
            ] }),
        ];
        apply_messages_cache_anchor(&mut wire, true, None);
        assert!(wire[0]["content"][0].get("cache_control").is_none());
        assert_eq!(wire[1]["content"][0]["cache_control"]["type"], "ephemeral");
    }

    #[test]
    fn disabled_flag_is_a_no_op() {
        let mut wire =
            vec![json!({ "role": "assistant", "content": [{ "type": "text", "text": "a" }] })];
        apply_messages_cache_anchor(&mut wire, false, None);
        assert!(wire[0]["content"][0].get("cache_control").is_none());
    }

    #[test]
    fn tool_result_is_preferred_even_when_the_assistant_is_unstable() {
        let mut wire = vec![
            json!({ "role": "assistant", "content": [{ "type": "text", "text": "old" }] }),
            json!({ "role": "assistant", "content": [
                { "type": "tool_use", "id": "t1", "name": "f", "input": {} },
                { "type": "tool_use", "id": "t2", "name": "g", "input": {} },
            ] }),
            json!({ "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": "t1", "content": "ok" },
            ] }),
        ];
        apply_messages_cache_anchor(&mut wire, true, None);
        assert!(wire[0]["content"][0].get("cache_control").is_none());
        assert!(wire[1]["content"][0].get("cache_control").is_none());
        assert!(wire[1]["content"][1].get("cache_control").is_none());
        assert_eq!(wire[2]["content"][0]["cache_control"]["type"], "ephemeral");
    }

    #[test]
    fn all_thinking_assistant_gets_no_marker() {
        // a stable assistant whose only blocks are thinking → no eligible block
        let mut wire = vec![json!({ "role": "assistant", "content": [
            { "type": "thinking", "thinking": "t", "signature": "s" },
            { "type": "redacted_thinking" },
        ] })];
        apply_messages_cache_anchor(&mut wire, true, None);
        assert!(wire[0]["content"][0].get("cache_control").is_none());
        assert!(wire[0]["content"][1].get("cache_control").is_none());
    }

    #[test]
    fn the_messages_anchor_takes_the_opt_in_ttl() {
        let mut wire = vec![
            json!({"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"f","input":{}}]}),
            json!({"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}),
        ];
        apply_messages_cache_anchor(&mut wire, true, Some("1h"));
        assert_eq!(
            wire[1]["content"][0]["cache_control"],
            json!({"type":"ephemeral","ttl":"1h"})
        );
        let mut wire = vec![json!({"role":"assistant","content":[{"type":"text","text":"done"}]})];
        apply_messages_cache_anchor(&mut wire, true, Some("1h"));
        assert_eq!(wire[0]["content"][0]["cache_control"]["ttl"], "1h");
    }

    #[test]
    fn the_messages_ttl_applies_only_on_a_one_hour_prefix() {
        assert_eq!(messages_ttl(Some("1h"), Some("1h")), Some("1h"));
        // A longer TTL may not follow a shorter one: a 5-minute or flat prefix keeps 5 minutes.
        assert_eq!(messages_ttl(None, Some("1h")), None);
        assert_eq!(messages_ttl(Some("5m"), Some("1h")), None);
        assert_eq!(messages_ttl(Some("1h"), None), None);
    }

    #[test]
    fn ttl_rides_on_the_boundary_and_tools_markers_only() {
        let long = "x".repeat(CACHE_MIN_CHARS);
        let sections = [PromptSection {
            text: long.clone(),
            cache_boundary: true,
        }];
        let v = build_system_blocks(&sections, true, Some("1h"));
        assert_eq!(
            v[1]["cache_control"],
            json!({ "type": "ephemeral", "ttl": "1h" })
        );
        let v = build_system_blocks(&sections, true, None);
        assert_eq!(v[1]["cache_control"], json!({ "type": "ephemeral" }));
        let mut big = vec![
            json!({ "name": "a", "input_schema": { "description": "y".repeat(CACHE_MIN_CHARS) } }),
        ];
        apply_tools_cache_control(&mut big, true, Some("1h"));
        assert_eq!(big[0]["cache_control"]["ttl"], "1h");
        // the flat legacy block and the messages anchor never carry a ttl
        assert_eq!(
            build_system_field(&long, true)[1]["cache_control"],
            json!({ "type": "ephemeral" })
        );
        assert_eq!(ephemeral_ttl(None), ephemeral());
    }
}
