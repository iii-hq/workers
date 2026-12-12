@pure
Feature: session::set-harness — move a session to another harness

  Contract (harness-switch design §3): stores `harness` (a worker name),
  removes the metadata keys named in `unset` as session::patch-meta does,
  bumps updated_at and calls session::on-meta-updated once, carrying the new
  harness. A call that changes nothing writes nothing. Internal: its caller
  is harness::switch.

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
