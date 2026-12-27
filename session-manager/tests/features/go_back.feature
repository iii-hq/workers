@pure
Feature: session::go-back — going back in a session, and forward again

  Contract (architecture/integration.md § session::go-back): the active path ends
  before a message of a person, what came after stays, and a `went_back`
  entry on each side leads to the other.

  Background:
    Given a bare session
    And a user message "one" appended to "s_001"
    And a final assistant message "first" appended to "s_001"
    And a user message "two" appended to "s_001"
    And a final assistant message "second" appended to "s_001"

  # Prevents: an edited message answered with what came after it in view, and a
  # client that never learns that the path changed.
  Scenario: the path ends before the message, and clients hear of it
    Given an observer "b1" of "session::on-message-added" delivering to "ui::recv"
    When I call "session::go-back" with:
      """
      { "session_id": "s_001", "before_entry_id": "e_003" }
      """
    Then the call succeeds
    And the response field "entry_id" is "e_005"
    And the response field "messages" is 2
    And function "ui::recv" received 1 "session::on-message-added" delivery
    And delivery 0 to "ui::recv" has "custom.custom_type" = "went_back"
    And delivery 0 to "ui::recv" has "custom.data.leaf" = "e_004"
    And delivery 0 to "ui::recv" has "parent_id" = "e_002"
    When I append a user message "two, better" to "s_001"
    And I call "session::messages" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "messages" has length 3
    And the response field "messages.1.entry_id" is "e_002"
    And the response field "messages.2.message.content.0.text" is "two, better"

  # Prevents: a first message with a typo that can't be taken back.
  Scenario: going back before the first message leaves an empty path
    When I call "session::go-back" with:
      """
      { "session_id": "s_001", "before_entry_id": "e_001" }
      """
    Then the response field "messages" is 4
    When I call "session::messages" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "messages" has length 0
    When I append a user message "one, better" to "s_001"
    And I call "session::messages" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "messages" has length 1

  # Prevents: either way out of reach, whichever one goes on.
  Scenario: both ways can be brought back
    Given I call "session::go-back" with:
      """
      { "session_id": "s_001", "before_entry_id": "e_003" }
      """
    And a user message "two, better" appended to "s_001"
    When I call "session::go-back" with:
      """
      { "session_id": "s_001", "marker_id": "e_005" }
      """
    Then the response field "entry_id" is "e_007"
    And the response field "messages" is 1
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "include_custom": true }
      """
    Then the response field "messages" has length 5
    And the response field "messages.3.entry_id" is "e_004"
    And the response field "messages.4.custom.data.brought_back" is true
    And the response field "messages.4.custom.data.leaf" is "e_006"
    When I call "session::go-back" with:
      """
      { "session_id": "s_001", "marker_id": "e_007" }
      """
    And I call "session::messages" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "messages" has length 3
    And the response field "messages.2.message.content.0.text" is "two, better"

  # Prevents: a retried call that goes back twice.
  Scenario: the same entry_id goes back once
    Given I call "session::go-back" with:
      """
      { "session_id": "s_001", "before_entry_id": "e_003", "entry_id": "e_back" }
      """
    When I call "session::go-back" with:
      """
      { "session_id": "s_001", "before_entry_id": "e_003", "entry_id": "e_back" }
      """
    Then the response field "entry_id" is "e_back"
    And the response field "messages" is 2
    When I call "session::messages" with:
      """
      { "session_id": "s_001", "include_custom": true }
      """
    Then the response field "messages" has length 3

  # Prevents: a path cut inside a reply, or somewhere the person doesn't see.
  Scenario: only before a person's message of this path, or to what an entry left
    When I call "session::go-back" with:
      """
      { "session_id": "s_001", "before_entry_id": "e_002" }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::go-back" with:
      """
      { "session_id": "s_001", "marker_id": "e_003" }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::go-back" with:
      """
      { "session_id": "s_001" }
      """
    Then the call fails with code "session/invalid_request"
    Given I call "session::go-back" with:
      """
      { "session_id": "s_001", "before_entry_id": "e_003" }
      """
    When I call "session::go-back" with:
      """
      { "session_id": "s_001", "before_entry_id": "e_003" }
      """
    Then the call fails with code "session/entry_not_found"

  # Prevents: a fork whose line leads to entries that only the original has.
  Scenario: a fork leads nowhere
    Given I call "session::go-back" with:
      """
      { "session_id": "s_001", "before_entry_id": "e_003" }
      """
    And a user message "two, better" appended to "s_001"
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_006" }
      """
    And I call "session::messages" with:
      """
      { "session_id": "s_002", "include_custom": true }
      """
    Then the response field "messages" has length 4
    And the response field "messages.2.custom.custom_type" is "went_back"
    And the response field "messages.2.custom.data.leaf" is null
