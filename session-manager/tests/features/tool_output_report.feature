@pure
Feature: session::tool-output::report reports what cutting old tool output would free

  Contract: it reads every chat's file, applies the rules of src/cleanup.rs and
  reports; it writes nothing and calls no event function. The nightly pass that
  deletes the output, while it is switched on, is pinned by
  tests/tool_output_deletion.rs, and the rules themselves by the unit tests
  beside them.

  Background:
    Given a session created with title "Old chat"
    And a message "list it" sent by an app appended to "s_001"
    And a "shell::exec" result of 5000 characters appended to "s_001"
    And an answer of turn "t1" appended to "s_001"
    And a message "thanks" sent by an app appended to "s_001"
    And an answer of turn "t2" appended to "s_001"
    And a message "bye" sent by an app appended to "s_001"

  # Prevents: a report that counts a chat people still use.
  Scenario: a chat used lately loses nothing
    When I call "session::tool-output::report" with "{}"
    Then the call succeeds
    And the response field "checked" is 1
    And the response field "output.results" is 0
    And the response field "large_enough" is false
    And the response field "deletion_on" is false
    And the response has no field "last_deletion"

  Scenario: the output of a chat idle for over 30 days is reported and stays
    Given the clock advances by 2678400000 ms
    And an observer "b1" of "session::on-message-updated" delivering to "ui::messages"
    When I call "session::tool-output::report" with "{}"
    Then the call succeeds
    And the response field "output.results" is 1
    And the response field "to_enable.chats" is 1
    And the response field "to_enable.results" is 1
    And the response field "to_enable.megabytes" is 1
    And the response field "to_enable.unused_days" is 30
    And the response field "by_rule.idle.results" is 1
    And the response field "by_rule.compacted.results" is 0
    And the response field "by_function.shell::exec.results" is 1
    And the response field "largest" has length 1
    And the response field "largest.0.session_id" is "s_001"
    And the response field "largest.0.output.results" is 1
    And the response has no field "largest.0.skipped"
    And function "ui::messages" received no deliveries
    When I call "session::messages" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "messages" has length 6
    And the response field "messages.1.message.function_id" is "shell::exec"

  # Prevents: the list of functions that only read being extended by guess.
  Scenario: output of a function that is not listed stays, and is counted
    Given a session created with title "Tickets"
    And a message "file it" sent by an app appended to "s_002"
    And a "mcp::linear::save_issue" result of 5000 characters appended to "s_002"
    And an answer of turn "t1" appended to "s_002"
    And a message "thanks" sent by an app appended to "s_002"
    And an answer of turn "t2" appended to "s_002"
    And a message "bye" sent by an app appended to "s_002"
    And the clock advances by 2678400000 ms
    When I call "session::tool-output::report" with "{}"
    Then the response field "output.results" is 1
    And the response field "unlisted.results" is 1
    And the response field "unlisted_by_function.mcp::linear::save_issue.results" is 1

  Scenario: a chat that works, and its sub-agent, are left out
    Given a session created with:
      """
      { "title": "Sub-agent", "metadata": { "parent_session_id": "s_001" } }
      """
    And I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working", "reason": "waiting for approval" }
      """
    And the clock advances by 2678400000 ms
    When I call "session::tool-output::report" with "{}"
    Then the response field "checked" is 0
    And the response field "skipped.working" is 1
    And the response field "skipped.parent_busy" is 1
    And the response field "output.results" is 0

  Scenario: a chat that waits for an answer is left out
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "done", "reason": "awaiting answer" }
      """
    And the clock advances by 2678400000 ms
    When I call "session::tool-output::report" with "{}"
    Then the response field "skipped.awaiting_answer" is 1
    And the response field "largest.0.skipped" is "awaiting_answer"
    And the response field "output.results" is 0
