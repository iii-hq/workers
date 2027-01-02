@pure
Feature: session::fork — copy history up to an entry into a new session

  Contract (session-manager.md § session::fork): copy-on-fork. Every
  entry on the root -> entry_id path is copied into a new session with
  FRESH entry ids (parent chain preserved structurally); the new
  session's active leaf is the copy of entry_id. After the fork the two
  sessions are fully independent — mutating or deleting one never
  affects the other. Calls session::on-created with forked_from set.

  Background:
    Given a session created with:
      """
      { "title": "main", "metadata": { "owner": "u_1" } }
      """
    And a user message "one" appended to "s_001"
    And an empty assistant message appended to "s_001"
    And a user message "three" appended to "s_001"

  # Prevents: forks sharing entry ids with the source — shared ids would
  # make an update to one transcript visibly corrupt the other.
  Scenario: fork copies the path with fresh ids and preserved structure
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_002", "title": "alt take" }
      """
    Then the call succeeds
    And the response field "session_id" is "s_002"
    And the response field "meta.title" is "alt take"
    And the response field "meta.forked_from" is "s_001"
    And the response field "meta.status" is "idle"
    And the response field "meta.message_count" is 2
    And the response field "meta.metadata.owner" is "u_1"
    When I call "session::messages" with:
      """
      { "session_id": "s_002" }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_004"
    And the response field "messages.0.message.content.0.text" is "one"
    And the response field "messages.1.entry_id" is "e_005"
    When I call "session::get-message" with:
      """
      { "session_id": "s_002", "entry_id": "e_005" }
      """
    Then the response field "entry.parent_id" is "e_004"

  # Prevents: the fork's next append landing under the wrong leaf.
  Scenario: the fork's active leaf is the copy of the fork point
    Given I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_002" }
      """
    When I append a user message "fork continues" to "s_002"
    Then the response field "parent_id" is "e_005"

  # Prevents: forks defaulting to an empty title instead of inheriting
  # the source's.
  Scenario: fork without a title inherits the source title
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_001" }
      """
    Then the response field "meta.title" is "main"

  # Prevents: fork announcing itself without forked_from — dashboards
  # need it to draw the session tree.
  Scenario: fork calls session::on-created carrying forked_from
    Given an observer "b1" of "session::on-created" delivering to "obs::created"
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_002" }
      """
    Then function "obs::created" received 1 "session::on-created" delivery
    And delivery 0 to "obs::created" has "session_id" = "s_002"
    And delivery 0 to "obs::created" has "forked_from" = "s_001"
    And delivery 0 to "obs::created" has "status" = "idle"

  # Prevents: cross-contamination — THE core copy-on-fork guarantee.
  # Writes to the source after the fork must never appear in the fork,
  # and vice versa.
  Scenario: source and fork are fully independent after the fork
    Given I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_002" }
      """
    When I append a user message "only in source" to "s_001"
    And I call "session::update-message" with:
      """
      { "session_id": "s_002", "entry_id": "e_004",
        "content": [{ "type": "text", "text": "edited only in fork" }] }
      """
    And I call "session::messages" with:
      """
      { "session_id": "s_002" }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.message.content.0.text" is "edited only in fork"
    When I call "session::get-message" with:
      """
      { "session_id": "s_001", "entry_id": "e_001" }
      """
    Then the response field "entry.message.content.0.text" is "one"
    And the response field "entry.revision" is 0

  # Prevents: deleting a source session cascading into its forks — the
  # spec explicitly promises forks survive.
  Scenario: deleting the source leaves the fork intact
    Given I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_003" }
      """
    When I call "session::delete" with:
      """
      { "session_id": "s_001" }
      """
    And I call "session::get" with:
      """
      { "session_id": "s_002" }
      """
    Then the response field "meta.forked_from" is "s_001"
    When I call "session::messages" with:
      """
      { "session_id": "s_002" }
      """
    Then the response field "messages" has length 3

  # Prevents: forking from a mid-path entry dragging along entries from
  # sibling branches that are not on the root -> entry path.
  Scenario: only the path to the fork point is copied
    Given I call "session::set-active-leaf" with:
      """
      { "session_id": "s_001", "entry_id": "e_001" }
      """
    And a user message "branch-b" appended to "s_001"
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_004" }
      """
    Then the response field "meta.message_count" is 2
    When I call "session::messages" with:
      """
      { "session_id": "s_002" }
      """
    Then the response field "messages" has length 2
    And the response field "messages.1.message.content.0.text" is "branch-b"

  # Prevents: forks copying live revision counters — fresh copies start
  # a fresh revision space at 0.
  Scenario: copied entries restart their revision at 0
    Given I call "session::update-message" with:
      """
      { "session_id": "s_001", "entry_id": "e_002",
        "content": [{ "type": "text", "text": "rev1" }] }
      """
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_002" }
      """
    And I call "session::get-message" with:
      """
      { "session_id": "s_002", "entry_id": "e_005" }
      """
    Then the response field "entry.revision" is 0
    And the response field "entry.message.content.0.text" is "rev1"

  # Prevents: a fork of a compacted session carrying the SOURCE's
  # tail_start_entry_id, which no entry of the fork has — the next turn
  # would re-send history the summary already replaced.
  Scenario: fork rewrites the compaction anchor to the copied entry's id
    Given I call "session::append" with:
      """
      { "session_id": "s_001", "custom": { "custom_type": "compaction",
        "data": { "summary": "s", "tail_start_entry_id": "e_002", "tokens_before": 7 } } }
      """
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_004" }
      """
    Then the call succeeds
    When I call "session::messages" with:
      """
      { "session_id": "s_002", "include_custom": true }
      """
    Then the response field "messages" has length 4
    And the response field "messages.3.custom.custom_type" is "compaction"
    And the response field "messages.3.custom.data.tail_start_entry_id" is "e_006"
    And the response field "messages.3.custom.data.summary" is "s"

  # Prevents: the line of a chat that moved to another agent naming the
  # SOURCE's entry, so a reader that asks for the text before it gets an error.
  Scenario: fork rewrites the entry a finished handover names
    Given I call "session::append" with:
      """
      { "session_id": "s_001", "message": { "role": "custom", "custom_type": "harness_switch",
        "content": [{ "type": "text", "text": "Handed over from Codex to Two." }], "timestamp": 0,
        "details": { "message": "Handed over from Codex to Two.", "from": "acp-codex", "to": "acp-two",
          "state": "done", "earlier": { "messages": 1, "before_entry_id": "e_002" } } } }
      """
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_004" }
      """
    And I call "session::messages" with:
      """
      { "session_id": "s_002" }
      """
    Then the response field "messages" has length 4
    And the response field "messages.3.message.details.state" is "done"
    And the response field "messages.3.message.details.earlier.messages" is 1
    And the response field "messages.3.message.details.earlier.before_entry_id" is "e_006"

  # Prevents: a copy whose line says "handing over" for ever: only the source
  # hears how that move ends.
  Scenario: fork ends the line of a handover that is still under way
    Given I call "session::append" with:
      """
      { "session_id": "s_001", "message": { "role": "custom", "custom_type": "harness_switch",
        "content": [{ "type": "text", "text": "Handing over from Codex to Two." }], "timestamp": 0,
        "details": { "message": "Handing over from Codex to Two.", "from": "acp-codex", "to": "acp-two",
          "state": "handing_over", "now": "acp-two",
          "old_agent": { "name": "Codex" }, "new_agent": { "name": "Two" } } } }
      """
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_004" }
      """
    And I call "session::messages" with:
      """
      { "session_id": "s_002" }
      """
    Then the response field "messages.3.message.content.0.text" is "The chat went from Codex to Two."
    And the response field "messages.3.message.details.message" is "The chat went from Codex to Two."
    And the response field "messages.3.message.details.to" is "acp-two"
    And the response has no field "messages.3.message.details.state"

  # Prevents: a copy whose line promises the earlier messages with the next
  # message for ever.
  Scenario: fork ends the line of a handover that failed
    Given I call "session::append" with:
      """
      { "session_id": "s_001", "message": { "role": "custom", "custom_type": "harness_switch",
        "content": [{ "type": "text", "text": "Handing over from Codex to Two failed: Two is signed out." }], "timestamp": 0,
        "details": { "message": "Handing over from Codex to Two failed: Two is signed out.", "from": "acp-codex", "to": "acp-two",
          "state": "failed", "reason": "Two is signed out.", "now": "acp-two",
          "old_agent": { "name": "Codex" }, "new_agent": { "name": "Two" } } } }
      """
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_004" }
      """
    And I call "session::messages" with:
      """
      { "session_id": "s_002" }
      """
    Then the response field "messages.3.message.content.0.text" is "The chat went from Codex to Two."
    And the response field "messages.3.message.details.message" is "The chat went from Codex to Two."
    And the response field "messages.3.message.details.to" is "acp-two"
    And the response has no field "messages.3.message.details.state"
    And the response has no field "messages.3.message.details.reason"

  # Prevents: a record that names an entry LATER on the path (ids are
  # caller-supplied) keeping the source id because the map was still being
  # built when the record was copied.
  Scenario: fork rewrites an anchor that names a later entry on the path
    Given I call "session::append" with:
      """
      { "session_id": "s_001", "custom": { "custom_type": "compaction",
        "data": { "summary": "s", "tail_start_entry_id": "e_next" } } }
      """
    And I call "session::append" with:
      """
      { "session_id": "s_001", "entry_id": "e_next",
        "message": { "role": "user", "content": [{ "type": "text", "text": "later" }], "timestamp": 0 } }
      """
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_next" }
      """
    And I call "session::messages" with:
      """
      { "session_id": "s_002", "include_custom": true }
      """
    Then the response field "messages" has length 5
    And the response field "messages.4.entry_id" is "e_009"
    And the response field "messages.3.custom.data.tail_start_entry_id" is "e_009"

  # Prevents: an anchor that is not on the copied path being rewritten to
  # null, which readers take as "everything before this entry was summarised".
  Scenario: an unknown compaction anchor is copied unchanged
    Given I call "session::append" with:
      """
      { "session_id": "s_001", "custom": { "custom_type": "compaction",
        "data": { "summary": "s", "tail_start_entry_id": "e_999" } } }
      """
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_004" }
      """
    And I call "session::messages" with:
      """
      { "session_id": "s_002", "include_custom": true }
      """
    Then the response field "messages.3.custom.data.tail_start_entry_id" is "e_999"

  # Prevents: a fork carrying the SOURCE's ids in a harness message_order
  # record — the order would no longer apply, and the fork's next request
  # would show the moved message where the model never saw it.
  Scenario: fork rewrites a message order's anchor and moved ids
    Given I call "session::append" with:
      """
      { "session_id": "s_001", "custom": { "custom_type": "message_order",
        "data": { "after": "e_002", "moved": ["e_003", "e_999"] } } }
      """
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_004" }
      """
    Then the call succeeds
    When I call "session::messages" with:
      """
      { "session_id": "s_002", "include_custom": true }
      """
    Then the response field "messages.3.custom.custom_type" is "message_order"
    And the response field "messages.3.custom.data.after" is "e_006"
    And the response field "messages.3.custom.data.moved.0" is "e_007"
    And the response field "messages.3.custom.data.moved.1" is "e_999"

  # Prevents: a fork of a machine run reappearing as a human chat — kind
  # travels with the copy, the way tenancy metadata does.
  Scenario: a fork inherits the source session's kind
    Given a session created with:
      """
      { "title": "e2e run", "kind": "e2e" }
      """
    And a user message "one" appended to "s_002"
    When I call "session::fork" with:
      """
      { "session_id": "s_002", "entry_id": "e_004" }
      """
    Then the call succeeds
    And the response field "session_id" is "s_003"
    And the response field "meta.kind" is "e2e"
    And the response field "meta.forked_from" is "s_002"

  # Prevents: forking from entries that don't exist or sessions that
  # don't exist.
  Scenario: fork at an unknown entry or session is rejected
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "ghost" }
      """
    Then the call fails with code "session/entry_not_found"
    When I call "session::fork" with:
      """
      { "session_id": "s_404", "entry_id": "e_001" }
      """
    Then the call fails with code "session/not_found"

  # Prevents: a fork of a conversation continuing in another loop than the
  # transcript it copies.
  Scenario: a fork inherits the source session's harness
    Given a session created with:
      """
      { "title": "chat", "harness": "iii" }
      """
    And a user message "one" appended to "s_002"
    When I call "session::fork" with:
      """
      { "session_id": "s_002", "entry_id": "e_004" }
      """
    Then the call succeeds
    And the response field "meta.harness" is "iii"
