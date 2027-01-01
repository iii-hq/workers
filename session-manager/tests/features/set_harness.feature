@pure
Feature: session::set-harness — move a session to another harness

  Contract (harness-switch design §3): stores `harness` (a worker name),
  removes the metadata keys named in `unset` as session::patch-meta does,
  writes those in `set`,
  bumps updated_at and calls session::on-meta-updated once, carrying the new
  harness. The harness it replaces goes into `earlier_harnesses` when it ran:
  messages were added since the last recorded move. A call that changes
  nothing writes nothing. Internal: its caller is harness::switch.

  Background:
    Given a session created with:
      """
      { "title": "chat", "harness": "codex", "metadata": { "owner": "u_1", "model": "gpt-5.5", "thinking_level": "high", "speed": "fast" } }
      """

  # Prevents: the new agent being sent the old agent's model, effort or speed.
  Scenario: set-harness stores the harness and removes the named keys
    Given the clock advances by 250 ms
    When I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "claude-code", "unset": ["model", "thinking_level", "speed"] }
      """
    Then the call succeeds
    And the response field "meta.harness" is "claude-code"
    And the response field "meta.metadata.owner" is "u_1"
    And the response has no field "meta.metadata.model"
    And the response has no field "meta.metadata.thinking_level"
    And the response has no field "meta.metadata.speed"
    And the response field "meta.updated_at" is 1000250
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.harness" is "claude-code"
    And the response has no field "meta.metadata.model"

  # Prevents: a reader that sees the new harness without what was picked for it.
  Scenario: set-harness writes the set keys in the same write, over the unset ones
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    When I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "claude-code", "unset": ["model", "speed"], "set": { "model": "opus" } }
      """
    Then the call succeeds
    And the response field "meta.metadata.model" is "opus"
    And the response field "meta.metadata.thinking_level" is "high"
    And the response has no field "meta.metadata.speed"
    And function "ui::meta" received 1 "session::on-meta-updated" delivery
    And delivery 0 to "ui::meta" has "metadata.model" = "opus"

  # Prevents: a chat archived behind the back of session::archive.
  Scenario: set-harness refuses to write archived_at
    When I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "claude-code", "set": { "archived_at": 5 } }
      """
    Then the call fails with code "session/invalid_request"

  # Prevents: other tabs staying on the old harness after a switch.
  Scenario: set-harness calls session::on-meta-updated once with the new harness
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    When I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "claude-code", "unset": ["model", "thinking_level", "speed"] }
      """
    Then function "ui::meta" received 1 "session::on-meta-updated" delivery
    And delivery 0 to "ui::meta" has "harness" = "claude-code"
    And delivery 0 to "ui::meta" has "metadata.owner" = "u_1"
    And delivery 0 to "ui::meta" has no field "metadata.model"
    And delivery 0 to "ui::meta" has "session_metadata.owner" = "u_1"

  # Prevents: a display name or function id stored as a harness.
  Scenario Outline: set-harness rejects a harness that is not a worker name
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    When I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": <harness> }
      """
    Then the call fails with code "session/invalid_request"
    And function "ui::meta" received no deliveries

    Examples:
      | harness       |
      | ""            |
      | "Claude Code" |
      | "codex::run"  |

  # Prevents: moving a session that does not exist.
  Scenario: set-harness on an unknown session is rejected
    When I call "session::set-harness" with:
      """
      { "session_id": "s_404", "harness": "claude-code" }
      """
    Then the call fails with code "session/not_found"

  # Prevents: a retried call announcing a change that did not happen.
  Scenario: set-harness that changes nothing is a silent no-op
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    Given the clock advances by 250 ms
    When I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "codex", "unset": ["missing"] }
      """
    Then the call succeeds
    And the response field "meta.updated_at" is 1000000
    And the response field "meta.metadata.model" is "gpt-5.5"
    And function "ui::meta" received no deliveries

  # Prevents: a fork of a switched chat going back to the old harness.
  Scenario: set-harness then fork: the fork runs in the new harness
    Given a user message "one" appended to "s_001"
    And I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "claude-code" }
      """
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_001" }
      """
    Then the call succeeds
    And the response field "meta.harness" is "claude-code"

  # Prevents: a chat list needing the transcript to say a chat was handed over.
  Scenario: set-harness records the harness that ran, for get, list and the event
    Given a user message "one" appended to "s_001"
    And an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    When I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "claude-code" }
      """
    Then the call succeeds
    And the response field "meta.earlier_harnesses" is [{ "harness": "codex", "message_count": 1 }]
    And delivery 0 to "ui::meta" has "harness" = "claude-code"
    And delivery 0 to "ui::meta" has "earlier_harnesses" = [{ "harness": "codex", "message_count": 1 }]
    When I call "session::list" with:
      """
      { "harnesses": ["claude-code"] }
      """
    Then the response field "sessions.0.earlier_harnesses" is [{ "harness": "codex", "message_count": 1 }]
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.earlier_harnesses" is [{ "harness": "codex", "message_count": 1 }]
    # Every later meta write carries them too, and none can change them.
    When I call "session::patch-meta" with:
      """
      { "session_id": "s_001", "title": "renamed" }
      """
    Then the response field "meta.earlier_harnesses" is [{ "harness": "codex", "message_count": 1 }]
    And delivery 1 to "ui::meta" has "earlier_harnesses" = [{ "harness": "codex", "message_count": 1 }]

  # Prevents: picking another harness for an empty chat reading as a handoff.
  Scenario: set-harness before any message records no earlier harness
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    When I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "claude-code" }
      """
    Then the response field "meta.harness" is "claude-code"
    And the response has no field "meta.earlier_harnesses"
    And delivery 0 to "ui::meta" has no field "earlier_harnesses"

  # Prevents: a chat that went back and forth listing one harness twice.
  Scenario: set-harness back to an earlier harness keeps each one once, last run last
    Given a user message "one" appended to "s_001"
    And I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "claude-code" }
      """
    And a user message "two" appended to "s_001"
    When I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "codex" }
      """
    Then the response field "meta.earlier_harnesses" is [{ "harness": "codex", "message_count": 1 }, { "harness": "claude-code", "message_count": 2 }]
    Given a user message "three" appended to "s_001"
    When I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "pi" }
      """
    Then the response field "meta.earlier_harnesses" is [{ "harness": "claude-code", "message_count": 2 }, { "harness": "codex", "message_count": 3 }]

  # Prevents: losing who ran an old session once its metadata.agent is unset.
  Scenario: set-harness on a session without a recorded harness records what it read as
    Given a session created with:
      """
      { "title": "old", "metadata": { "agent": "claude-code" } }
      """
    And a user message "one" appended to "s_002"
    When I call "session::set-harness" with:
      """
      { "session_id": "s_002", "harness": "codex", "unset": ["agent"] }
      """
    Then the response field "meta.earlier_harnesses" is [{ "harness": "claude-code", "message_count": 1 }]
    And the response has no field "meta.metadata.agent"

  # Prevents: a fork, or an archived chat, forgetting who wrote its messages.
  Scenario: earlier harnesses survive a fork and an archive
    Given a user message "one" appended to "s_001"
    And a user message "two" appended to "s_001"
    And I call "session::set-harness" with:
      """
      { "session_id": "s_001", "harness": "claude-code" }
      """
    And an observer "b1" of "session::on-created" delivering to "ui::created"
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_001" }
      """
    Then the response field "meta.earlier_harnesses" is [{ "harness": "codex", "message_count": 1 }]
    And delivery 0 to "ui::created" has "earlier_harnesses" = [{ "harness": "codex", "message_count": 1 }]
    When I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.earlier_harnesses" is [{ "harness": "codex", "message_count": 2 }]

  # Prevents: set-harness and patch-meta storing different maps for a session without metadata.
  Scenario: set-harness on a session without metadata stores an empty map, as patch-meta does
    Given a session created with:
      """
      { "title": "bare", "harness": "codex" }
      """
    When I call "session::set-harness" with:
      """
      { "session_id": "s_002", "harness": "claude-code", "unset": ["model"] }
      """
    Then the call succeeds
    And the response field "meta.harness" is "claude-code"
    And the response field "meta.metadata" is {}
