@pure
Feature: session::mark-read and session::mark-unread

  A root conversation is unread when its last turn came to its end (done, not
  stopped) after metadata.read_at. Only these two functions and the end of the
  first turn write the key, without bumping updated_at.

  Background:
    Given a session created with:
      """
      { "title": "Retry policy", "metadata": { "project_id": "prj_1" } }
      """
    And a session created with:
      """
      { "title": "Lint pass", "metadata": { "parent_session_id": "s_001", "spawned_by": "agent" } }
      """

  # Prevents: a first result nobody was told of, and a second result hidden by
  # the mark of the first.
  Scenario: a result is unread until it is seen, and the next one again
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working" }
      """
    And the clock advances by 1000 ms
    And I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "done" }
      """
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.status_since" is 1001000
    And the response field "meta.metadata.read_at" is 1000999
    And the response field "meta.metadata.project_id" is "prj_1"
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    And the clock advances by 1000 ms
    When I call "session::mark-read" with:
      """
      { "session_id": "s_001", "at": 1001000 }
      """
    Then the response field "changed" is true
    And the response field "meta.metadata.read_at" is 1001000
    And the response field "meta.updated_at" is 1001000
    And function "ui::meta" received 1 "session::on-meta-updated" delivery
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working" }
      """
    And I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "done" }
      """
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.status_since" is 1002000
    And the response field "meta.metadata.read_at" is 1001000

  # Prevents: a slow device taking back what another has seen, and a wrong
  # clock marking results read that don't exist yet.
  Scenario: the mark only moves forward, and never past now
    When I call "session::mark-read" with:
      """
      { "session_id": "s_001", "at": 9000000 }
      """
    Then the response field "meta.metadata.read_at" is 1000000
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    When I call "session::mark-read" with:
      """
      { "session_id": "s_001", "at": 999000 }
      """
    Then the response field "changed" is false
    And the response field "meta.metadata.read_at" is 1000000
    And function "ui::meta" received 0 "session::on-meta-updated" deliveries

  Scenario: a result is kept for later
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "done" }
      """
    And I call "session::mark-read" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::mark-unread" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is true
    And the response field "meta.metadata.read_at" is 999999
    When I call "session::mark-unread" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is false

  # Prevents: a sub-agent's result, or a conversation without one, among what
  # the person hasn't read yet.
  Scenario: the list keeps what is unread, or leaves it out
    Given a session created with:
      """
      { "title": "Nothing yet" }
      """
    And I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "done" }
      """
    And I call "session::set-status" with:
      """
      { "session_id": "s_002", "status": "done" }
      """
    When I call "session::list" with:
      """
      { "unread": "only" }
      """
    Then the response field "sessions" has length 1
    And the response field "sessions.0.session_id" is "s_001"
    When I call "session::list" with:
      """
      { "unread": "exclude" }
      """
    Then the response field "sessions" has length 2
    When I call "session::list" with "{}"
    Then the response field "sessions" has length 3
    Given I call "session::mark-read" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::list" with:
      """
      { "unread": "only" }
      """
    Then the response field "sessions" has length 0

  # Prevents: a mark for something that isn't there to be read.
  Scenario Outline: without a result there is nothing to mark unread
    Given I call "session::set-status" with:
      """
      <status>
      """
    When I call "session::mark-unread" with:
      """
      { "session_id": "s_001" }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response has no field "meta.metadata.read_at"

    Examples:
      | status                                                               |
      | { "session_id": "s_001", "status": "working" }                       |
      | { "session_id": "s_001", "status": "error", "reason": "no key" }     |
      | { "session_id": "s_001", "status": "done", "reason": "stopped" }     |

  Scenario: a sub-agent has no mark of its own
    Given I call "session::set-status" with:
      """
      { "session_id": "s_002", "status": "done" }
      """
    When I call "session::get" with:
      """
      { "session_id": "s_002" }
      """
    Then the response has no field "meta.metadata.read_at"
    When I call "session::mark-read" with:
      """
      { "session_id": "s_002" }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::mark-unread" with:
      """
      { "session_id": "s_002" }
      """
    Then the call fails with code "session/invalid_request"

  # Prevents: a client that writes back an old copy of the metadata, and a
  # fork that starts with its source's mark.
  Scenario: nothing else writes the mark
    Given I call "session::mark-read" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::patch-meta" with:
      """
      { "session_id": "s_001", "set": { "read_at": 5 } }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::set-meta" with:
      """
      { "session_id": "s_001", "metadata": { "read_at": 5 } }
      """
    Then the response field "meta.metadata.read_at" is 1000000
    Given a user message "first" appended to "s_001"
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_001" }
      """
    Then the response has no field "meta.metadata.read_at"
