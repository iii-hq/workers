@pure
Feature: session::export and session::import — a whole session out and in

  Contract (architecture/integration.md, Branching): export reads every
  branch with ids and times as stored; import makes a new session of the
  lines, on this engine or another. The session exists once its last
  record is in, and session::on-created is called then.

  Background:
    Given a bare session
    And a user message "one" appended to "s_001"
    And a user message "two" appended to "s_001"
    And a user message "a way not taken" appended to "s_001"
    And I call "session::set-active-leaf" with:
      """
      { "session_id": "s_001", "entry_id": "e_001" }
      """
    And a user message "two-alt" appended to "s_001"

  # Prevents: a copy that has other rows, another order or lost branches.
  Scenario: the new session reads like the old one, on every branch
    Given an observer "b1" of "session::on-created" delivering to "obs::all"
    When I call "session::export" with:
      """
      { "session_id": "s_001" }
      """
    Then the call succeeds
    And the response field "lines" has length 6
    And I alias the response field "lines" as "CHAT"
    When I call "session::import" with:
      """
      { "import_id": "copy", "lines": ${CHAT} }
      """
    Then the call succeeds
    And the response field "meta.message_count" is 4
    And I alias the response field "session_id" as "COPY"
    And function "obs::all" received 1 delivery
    When I call "session::messages" with:
      """
      { "session_id": "${COPY}" }
      """
    Then the response field "messages" has length 2
    And the response field "messages.0.entry_id" is "e_001"
    And the response field "messages.1.message.content.0.text" is "two-alt"
    When I call "session::messages" with:
      """
      { "session_id": "${COPY}", "from_entry_id": "e_003" }
      """
    Then the response field "messages" has length 3

  # Prevents: half a session in anybody's list.
  Scenario: nobody sees the session before its last part
    Given an observer "b1" of "session::on-created" delivering to "obs::all"
    When I call "session::import" with:
      """
      { "import_id": "half", "lines": ["{\"record\":\"chat\",\"format\":1,\"session_id\":\"s_1\",\"title\":\"half\",\"created_at\":1}"] }
      """
    Then the response field "next_part" is 1
    And I alias the response field "session_id" as "HALF"
    When I call "session::get" with:
      """
      { "session_id": "${HALF}" }
      """
    Then the response is null
    And function "obs::all" received no deliveries
