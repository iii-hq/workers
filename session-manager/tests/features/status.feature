@pure
Feature: session::set-status — the coarse lifecycle status

  Contract (session-manager.md § Session status / session::set-status):
  idle -> working -> done/error is driven by the harness; consumers
  render it directly (spinner, done badge, list filter). set_status is
  a NO-OP (no event) when both the status AND the stored reason are
  unchanged; a reason change alone re-emits so UIs can render live
  phase updates within one "working" stretch. reason is stored as
  status_reason — kept on "error" (failure cause), "working" (phase
  detail), and "done" (terminal detail), cleared on "idle" — so a
  standalone UI can render progress, stops, and failures without asking the
  harness. `failure` ({ code, resets_at_ms? }) is stored as status_failure on
  "error" only, so a list can tell a used-up plan from any other failure.

  Background:
    Given a bare session

  # Prevents: status changes that don't notify (spinners would hang) or
  # that report the wrong previous_status (transition animations break).
  Scenario: a status change calls session::on-status-changed with the previous status
    Given an observer "b1" of "session::on-status-changed" delivering to "ui::status"
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working" }
      """
    Then the call succeeds
    And the response field "status" is "working"
    And the response field "previous_status" is "idle"
    And function "ui::status" received 1 "session::on-status-changed" delivery
    And delivery 0 to "ui::status" has "status" = "working"
    And delivery 0 to "ui::status" has "previous_status" = "idle"
    And delivery 0 to "ui::status" has "session_id" = "s_001"

  # Prevents: duplicate status events on redundant driver calls — the
  # spec promises consumers a no-op fires nothing.
  Scenario: setting the same status again fires nothing
    Given an observer "b1" of "session::on-status-changed" delivering to "ui::status"
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working" }
      """
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working" }
      """
    Then the call succeeds
    And the response field "status" is "working"
    And the response field "previous_status" is "working"
    And function "ui::status" received 1 "session::on-status-changed" delivery

  # Prevents: invisible in-turn phases — a reason change within one
  # "working" stretch must update the stored reason and re-emit so a
  # UI can walk "preparing context" -> "waiting for <model>" live.
  Scenario: a working-phase reason change updates and re-emits
    Given an observer "b1" of "session::on-status-changed" delivering to "ui::status"
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working", "reason": "preparing context" }
      """
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working", "reason": "waiting for claude" }
      """
    And I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.status_reason" is "waiting for claude"
    And function "ui::status" received 2 "session::on-status-changed" deliveries
    And delivery 1 to "ui::status" has "status" = "working"
    And delivery 1 to "ui::status" has "previous_status" = "working"
    And delivery 1 to "ui::status" has "status_reason" = "waiting for claude"

  # Prevents: duplicate events on redundant stamps — same status AND
  # same reason together stay a strict no-op.
  Scenario: same status with the same reason is still a no-op
    Given an observer "b1" of "session::on-status-changed" delivering to "ui::status"
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working", "reason": "preparing context" }
      """
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working", "reason": "preparing context" }
      """
    Then the call succeeds
    And function "ui::status" received 1 "session::on-status-changed" delivery

  # Prevents: failures without a cause — error status must carry the
  # short reason for standalone UIs.
  Scenario: error stores the reason and the event carries it
    Given an observer "b1" of "session::on-status-changed" delivering to "ui::status"
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "reason": "provider quota exhausted" }
      """
    Then delivery 0 to "ui::status" has "status_reason" = "provider quota exhausted"
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.status" is "error"
    And the response field "meta.status_reason" is "provider quota exhausted"

  # Prevents: stale error reasons surviving recovery — a session back at
  # work must not still advertise last week's failure.
  Scenario: leaving error clears the stored reason
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "reason": "boom" }
      """
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working" }
      """
    And I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.status" is "working"
    And the response has no field "meta.status_reason"

  # Prevents: a list reading a used-up plan as any other failure, or having to
  # open the transcript to tell when the limit resets.
  Scenario: error keeps the failure's code and reset, for get, list and the event
    Given an observer "b1" of "session::on-status-changed" delivering to "ui::status"
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "reason": "limit reached", "failure": { "code": "llm.usage_limit", "resets_at_ms": 1700000000000 } }
      """
    Then the call succeeds
    And delivery 0 to "ui::status" has "status_reason" = "limit reached"
    And delivery 0 to "ui::status" has "status_failure" = { "code": "llm.usage_limit", "resets_at_ms": 1700000000000 }
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.status_failure" is { "code": "llm.usage_limit", "resets_at_ms": 1700000000000 }
    When I call "session::list" with "{}"
    Then the response field "sessions.0.status_failure.code" is "llm.usage_limit"

  # Prevents: a reset that moved never reaching the list, and a repeated write
  # announcing a change that did not happen.
  Scenario: a failure change alone re-emits, the same one again does not
    Given an observer "b1" of "session::on-status-changed" delivering to "ui::status"
    And I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "reason": "limit reached", "failure": { "code": "llm.usage_limit" } }
      """
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "reason": "limit reached", "failure": { "code": "llm.usage_limit", "resets_at_ms": 7 } }
      """
    And I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "reason": "limit reached", "failure": { "code": "llm.usage_limit", "resets_at_ms": 7 } }
      """
    Then function "ui::status" received 2 "session::on-status-changed" deliveries
    And delivery 1 to "ui::status" has "status_failure.resets_at_ms" = 7

  # Prevents: a chat that failed long ago jumping to the top of the list when
  # it is opened, because its status is written again, now with the code.
  Scenario: a code for a failure that is there already keeps updated_at
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "reason": "limit reached" }
      """
    And the clock advances by 60000 ms
    And an observer "b1" of "session::on-status-changed" delivering to "ui::status"
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "reason": "limit reached", "failure": { "code": "llm.usage_limit" } }
      """
    And I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.status_failure.code" is "llm.usage_limit"
    And the response field "meta.updated_at" is 1000000
    And the response field "meta.status_since" is 1000000
    And function "ui::status" received 1 "session::on-status-changed" deliveries
    And delivery 0 to "ui::status" has "timestamp" = 1000000

  # Prevents: "Working 12m" starting again with every phase of the turn, and a
  # list that can't tell a new failure from a renamed chat.
  Scenario: status_since moves with the status alone
    Given an observer "b1" of "session::on-status-changed" delivering to "ui::status"
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response has no field "meta.status_since"
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working", "reason": "thinking" }
      """
    And the clock advances by 60000 ms
    And I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working", "reason": "running tools" }
      """
    And I call "session::set-meta" with:
      """
      { "session_id": "s_001", "title": "Another name" }
      """
    And I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.status_since" is 1000000
    And the response field "meta.updated_at" is 1060000
    And delivery 1 to "ui::status" has "status_since" = 1000000
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "done" }
      """
    And I call "session::list" with "{}"
    Then the response field "sessions.0.status_since" is 1060000
    And delivery 2 to "ui::status" has "status_since" = 1060000

  # Prevents: a chat that works again, or failed for another reason, still
  # reading as limited.
  Scenario Outline: the next status clears the failure
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "failure": { "code": "llm.usage_limit" } }
      """
    When I call "session::set-status" with:
      """
      <next>
      """
    And I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response has no field "meta.status_failure"

    Examples:
      | next                                                                                        |
      | { "session_id": "s_001", "status": "working" }                                              |
      | { "session_id": "s_001", "status": "done", "failure": { "code": "llm.usage_limit" } }       |
      | { "session_id": "s_001", "status": "error", "reason": "boom" }                              |

  # Prevents: a session left working because its failure had no usable code.
  Scenario Outline: a failure without a code is left out, not refused
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "reason": "boom", "failure": <failure> }
      """
    Then the call succeeds
    And the response field "failure_problem" is <problem>
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.status" is "error"
    And the response has no field "meta.status_failure"

    Examples:
      | failure               | problem                                                                              |
      | { "code": " " }       | "`failure` was left out: its `code` has to be a string of 1 to 128 characters, not only spaces" |
      | { "code": 7 }         | "`failure` was left out: its `code` has to be a string of 1 to 128 characters, not only spaces" |
      | { "resets_at_ms": 7 } | "`failure` was left out: its `code` has to be a string of 1 to 128 characters, not only spaces" |
      | "llm.usage_limit"     | "`failure` was left out: its `code` has to be a string of 1 to 128 characters, not only spaces" |

  # Prevents: a session left working, or its limit read as any other failure,
  # because only the reset was unusable.
  Scenario Outline: an unusable reset is left out, the code stays
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "failure": { "code": "llm.usage_limit", "resets_at_ms": <reset> } }
      """
    Then the call succeeds
    And the response field "failure_problem" is "`failure.resets_at_ms` was left out: it has to be a whole number of milliseconds since 1970"
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.status_failure" is { "code": "llm.usage_limit" }

    Examples:
      | reset  |
      | -5     |
      | 7.5    |
      | "soon" |

  # Prevents: a writer that says "no reset" or "no failure" being told off.
  Scenario Outline: what is said to be absent is no problem
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "error", "failure": <failure> }
      """
    Then the call succeeds
    And the response has no field "failure_problem"

    Examples:
      | failure                                             |
      | null                                                |
      | { "code": "llm.usage_limit" }                       |
      | { "code": "llm.usage_limit", "resets_at_ms": null } |

  # Prevents: the full driver lifecycle (idle -> working -> done)
  # emitting anything other than exactly one event per real transition.
  Scenario: a full turn lifecycle emits one event per transition
    Given an observer "b1" of "session::on-status-changed" delivering to "ui::status"
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working" }
      """
    And I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "done" }
      """
    Then function "ui::status" received 2 "session::on-status-changed" deliveries
    And delivery 0 to "ui::status" has "previous_status" = "idle"
    And delivery 1 to "ui::status" has "previous_status" = "working"
    And delivery 1 to "ui::status" has "status" = "done"

  # Prevents: a user-stopped turn looking identical to a normally completed
  # turn after reconnect, when the transcript event may have been missed.
  Scenario: done retains a terminal reason
    Given an observer "b1" of "session::on-status-changed" delivering to "ui::status"
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "done", "reason": "stopped" }
      """
    Then delivery 0 to "ui::status" has "status" = "done"
    And delivery 0 to "ui::status" has "status_reason" = "stopped"
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.status_reason" is "stopped"

  # Prevents: setting status on sessions that don't exist.
  Scenario: set_status on an unknown session is rejected
    When I call "session::set-status" with:
      """
      { "session_id": "s_404", "status": "working" }
      """
    Then the call fails with code "session/not_found"
