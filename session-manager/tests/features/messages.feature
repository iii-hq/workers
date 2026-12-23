@pure
Feature: session::messages — load the active path, oldest first

  Contract (session-manager.md § session::messages): returns the active
  path as messages paired with entry ids, oldest first (the parent
  chain IS the order). By default only kind:"message" entries are
  returned; include_custom interleaves kind:"custom" entries at their
  path position (how the harness finds its compaction record).
  Supports role filtering, from_entry_id branch views, and cursor
  pagination.

  Background:
    Given a bare session

  # Prevents: a fresh session erroring instead of returning empty.
  Scenario: an empty session returns an empty page
    When I call "session::messages" with:
      """
      { "session_id": "s_001" }
      """
    Then the call succeeds
    And the response field "messages" has length 0
    And the response has no field "next_cursor"

  # Prevents: transcript order regressions — newest-first or insertion
  # order would scramble every consumer's rendering.
  Scenario: messages come back oldest first with their entry ids
    Given a user message "one" appended to "s_001"
    And a user message "two" appended to "s_001"
    And a user message "three" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "messages" has length 3
    And the response field "messages.0.entry_id" is "e_001"
    And the response field "messages.0.message.content.0.text" is "one"
    And the response field "messages.1.entry_id" is "e_002"
    And the response field "messages.2.entry_id" is "e_003"
    And the response field "messages.2.message.content.0.text" is "three"

  # Prevents: role filters leaking other roles (a context builder asking
  # for user turns must never receive assistant output).
  Scenario: roles filters to matching message roles only
    Given a user message "q1" appended to "s_001"
    And an empty assistant message appended to "s_001"
    And a user message "q2" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "roles": ["user"] }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_001"
    And the response field "messages.1.entry_id" is "e_003"

  # Prevents: pagination gaps or overlaps — a chat UI walking pages must
  # see every message exactly once.
  Scenario: cursor pagination walks the path without gaps or overlaps
    Given a user message "m1" appended to "s_001"
    And a user message "m2" appended to "s_001"
    And a user message "m3" appended to "s_001"
    And a user message "m4" appended to "s_001"
    And a user message "m5" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "limit": 2 }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_001"
    And the response field "messages.1.entry_id" is "e_002"
    And I alias the response field "next_cursor" as "C1"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "limit": 2, "cursor": "${C1}" }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_003"
    And the response field "messages.1.entry_id" is "e_004"
    And I alias the response field "next_cursor" as "C2"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "limit": 2, "cursor": "${C2}" }
      """
    Then the response field "messages" has length 1
    And the response field "messages.0.entry_id" is "e_005"
    And the response has no field "next_cursor"

  # Prevents: the incremental-fetch watermark drifting from strict-after
  # semantics — a steering check re-seeing the watermark entry itself
  # would loop, and skipping one entry would miss a user interjection.
  Scenario: after_entry_id returns only entries strictly after it
    Given a user message "m1" appended to "s_001"
    And a user message "m2" appended to "s_001"
    And a user message "m3" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "after_entry_id": "e_001" }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_002"
    And the response field "messages.1.entry_id" is "e_003"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "after_entry_id": "e_003" }
      """
    Then the call succeeds
    And the response field "messages" has length 0

  # Prevents: the watermark silently paging from the path start when the
  # entry left the active path (fork/set_active_leaf) — callers need the
  # invalid-cursor signal to fall back to a full reload.
  Scenario: after_entry_id off the requested path is rejected
    Given a user message "m1" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "after_entry_id": "ghost" }
      """
    Then the call fails with code "session/invalid_cursor"

  # Prevents: the watermark landing on a filtered-out custom entry and
  # erroring — the steering check reads with include_custom and its
  # watermark can be a bookkeeping entry.
  Scenario: after_entry_id works with include_custom and paginates
    Given a user message "m1" appended to "s_001"
    And a custom entry of type "compaction" appended to "s_001"
    And a user message "m2" appended to "s_001"
    And a user message "m3" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "after_entry_id": "e_002", "include_custom": true, "limit": 1 }
      """
    Then the response field "messages" has length 1
    And the response field "messages.0.entry_id" is "e_003"
    And I alias the response field "next_cursor" as "C1"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "cursor": "${C1}", "include_custom": true }
      """
    Then the response field "messages" has length 1
    And the response field "messages.0.entry_id" is "e_004"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "after_entry_id": "e_002" }
      """
    Then the call fails with code "session/invalid_cursor"

  # Prevents: the usage projection dropping something harness::metrics
  # counts (usage, function calls, is_error) or keeping the bulk it exists
  # to skip (prose, call arguments, function results, origin).
  Scenario: content "usage" keeps the counters and drops the content
    Given a user message "q" appended to "s_001"
    And I call "session::append" with:
      """
      { "session_id": "s_001", "origin": { "turn_id": "t1" }, "message": {
          "role": "assistant", "stop_reason": "function_call",
          "model": "test-model", "provider": "test-provider", "timestamp": 7,
          "usage": { "input": 10, "output": 2, "cost_usd": 0.5 },
          "content": [
            { "type": "thinking", "text": "let me look" },
            { "type": "text", "text": "looking" },
            { "type": "function_call", "id": "c1", "function_id": "shell::run", "arguments": { "cmd": "ls" } }
          ] } }
      """
    And a function result for "c1" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "content": "usage" }
      """
    Then the response field "messages" has length 3
    And the response field "messages.0.message.role" is "user"
    And the response field "messages.0.message.content" has length 0
    And the response field "messages.1.message.content" has length 1
    And the response field "messages.1.message.content.0.type" is "function_call"
    And the response field "messages.1.message.content.0.function_id" is "shell::run"
    And the response field "messages.1.message.content.0.arguments" is null
    And the response field "messages.1.message.usage.input" is 10
    And the response field "messages.1.message.usage.cost_usd" is 0.5
    And the response field "messages.1.message.stop_reason" is "function_call"
    And the response field "messages.1.message.timestamp" is 7
    And the response has no field "messages.1.origin"
    And the response field "messages.2.message.content" has length 0
    And the response field "messages.2.message.details" is null
    And the response field "messages.2.message.is_error" is false
    And the response field "messages.2.message.function_id" is "shell::run"
    When I call "session::messages" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "messages.1.message.content" has length 3
    And the response field "messages.1.origin.turn_id" is "t1"

  # Prevents: accepting forged/stale cursors and returning garbage pages.
  Scenario: a malformed cursor is rejected
    Given a user message "m1" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "cursor": "!!garbage!!" }
      """
    Then the call fails with code "session/invalid_cursor"

  # Prevents: branch views drifting from the spec — from_entry_id must
  # return the parent chain root -> entry, not the whole session.
  Scenario: from_entry_id returns the chain up to that entry
    Given a user message "one" appended to "s_001"
    And a user message "two" appended to "s_001"
    And a user message "three" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "from_entry_id": "e_002" }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_001"
    And the response field "messages.1.entry_id" is "e_002"

  # Prevents: bookkeeping entries leaking into transcripts by default,
  # or include_custom losing their path position.
  Scenario: custom entries appear only with include_custom, in position
    Given a user message "one" appended to "s_001"
    And a custom entry of type "compaction" appended to "s_001"
    And a user message "two" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_001"
    And the response field "messages.1.entry_id" is "e_003"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "include_custom": true }
      """
    Then the response field "messages" has length 3
    And the response field "messages.1.entry_id" is "e_002"
    And the response field "messages.1.custom.custom_type" is "compaction"
    And the response has no field "messages.1.message"

  # Prevents: a reader that needs one kind of bookkeeping entry (usage
  # readers and the harness's superseded_generation) downloading every
  # compaction summary and notice on the path along with it.
  Scenario: custom_types keeps only the custom entries of those types
    Given a user message "one" appended to "s_001"
    And a custom entry of type "compaction" appended to "s_001"
    And a custom entry of type "superseded_generation" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "include_custom": true, "custom_types": ["superseded_generation"] }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_001"
    And the response field "messages.1.entry_id" is "e_003"
    And the response field "messages.1.custom.custom_type" is "superseded_generation"

  # Prevents: ambiguity when both roles and include_custom are set — a
  # roles filter is an explicit narrowing to message roles.
  Scenario: a roles filter drops custom entries even with include_custom
    Given a user message "one" appended to "s_001"
    And a custom entry of type "compaction" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "roles": ["user"], "include_custom": true }
      """
    Then the response field "messages" has length 1
    And the response field "messages.0.entry_id" is "e_001"

  # Prevents: silent empty responses for unknown sessions/entries.
  Scenario: unknown session and unknown from_entry_id are rejected
    When I call "session::messages" with:
      """
      { "session_id": "s_404" }
      """
    Then the call fails with code "session/not_found"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "from_entry_id": "ghost" }
      """
    Then the call fails with code "session/entry_not_found"

  # Prevents: a context builder paging a long chat's whole history to find
  # its latest compaction record — start_at opens the read at it, and the
  # cursor carries the position from there.
  Scenario: start_at latest_custom_type opens the read at the latest such entry
    Given a user message "one" appended to "s_001"
    And a custom entry of type "compaction" appended to "s_001"
    And a user message "two" appended to "s_001"
    And a custom entry of type "compaction" appended to "s_001"
    And a user message "three" appended to "s_001"
    And a user message "four" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "include_custom": true, "limit": 2,
        "start_at": { "latest_custom_type": "compaction" } }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_004"
    And the response field "messages.1.entry_id" is "e_005"
    And the response field "start_offset" is 3
    And I alias the response field "next_cursor" as "C1"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "include_custom": true, "limit": 2,
        "start_at": { "latest_custom_type": "compaction" }, "cursor": "${C1}" }
      """
    Then the response field "messages" has length 1
    And the response field "messages.0.entry_id" is "e_006"
    And the response has no field "start_offset"

  # Prevents: a session never compacted reading nothing, a kept tail that
  # starts before the record being unreachable, or a boundary that left
  # the path failing the read (and erroring its trace span) instead of
  # giving the whole path its reader falls back to.
  Scenario: start_at falls back to the root, and entry_id opens at that entry
    Given a user message "one" appended to "s_001"
    And a user message "two" appended to "s_001"
    And a custom entry of type "compaction" appended to "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "start_at": { "latest_custom_type": "never_written" } }
      """
    Then the response field "messages" has length 2
    And the response field "start_offset" is 0
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "include_custom": true, "start_at": { "entry_id": "e_002" } }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_002"
    And the response field "messages.1.custom.custom_type" is "compaction"
    And the response field "start_offset" is 1
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "start_at": { "entry_id": "ghost" } }
      """
    Then the call succeeds
    And the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_001"
    And the response field "start_offset" is 0
