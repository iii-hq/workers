@pure
Feature: session::changes

  A client that keeps a list of sessions and missed events asks what changed
  since it last looked. The answer holds the sessions as they are now, and
  the ids of those that are gone. When the worker can't be sure it says
  `reset`, and never answers with a part.

  Background:
    Given a session created with title "One"
    And a session created with title "Two"
    And a session created with title "Three"
    And I call "session::changes" with "{}"
    And I alias the response field "cursor" as "cursor"

  # Prevents: a first call that looks like "nothing changed".
  Scenario: the first answer is a cursor and the word to list everything
    When I call "session::changes" with "{}"
    Then the response field "reset" is true
    And the response field "sessions" has length 0
    And the response field "deleted" has length 0

  Scenario: nothing changed
    When I call "session::changes" with:
      """
      { "since": "${cursor}" }
      """
    Then the response field "reset" is false
    And the response field "sessions" has length 0
    And the response field "deleted" has length 0
    And the response field "cursor" is "${cursor}"

  # Prevents: a client that must read the list, or 50 single rows, to learn
  # which chat was renamed, archived or deleted while it was away.
  Scenario: a new title, a message, an archived and a deleted chat
    Given I call "session::set-meta" with:
      """
      { "session_id": "s_001", "title": "Uno" }
      """
    And I call "session::archive" with:
      """
      { "session_id": "s_002" }
      """
    And I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working" }
      """
    And I call "session::delete" with:
      """
      { "session_id": "s_003" }
      """
    When I call "session::changes" with:
      """
      { "since": "${cursor}" }
      """
    Then the response field "reset" is false
    And the response field "sessions" has length 2
    And the response field "sessions.0.session_id" is "s_002"
    And the response field "sessions.0.metadata.archived_at" is 1000000
    And the response field "sessions.1.title" is "Uno"
    And the response field "sessions.1.status" is "working"
    And the response field "deleted" has length 1
    And the response field "deleted.0" is "s_003"
    And I alias the response field "cursor" as "next"
    When I call "session::changes" with:
      """
      { "since": "${next}" }
      """
    Then the response field "sessions" has length 0
    And the response field "deleted" has length 0

  # Prevents: a part of the changes that reads as all of them.
  Scenario: more changes than asked for
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working" }
      """
    And I call "session::set-status" with:
      """
      { "session_id": "s_002", "status": "working" }
      """
    When I call "session::changes" with:
      """
      { "since": "${cursor}", "limit": 1 }
      """
    Then the response field "reset" is true
    And the response field "sessions" has length 0

  # Prevents: a cursor from before a restart being taken for one of now.
  Scenario: a cursor nobody here gave out
    When I call "session::changes" with:
      """
      { "since": "0123456789abcdef.3" }
      """
    Then the response field "reset" is true
    And the response field "sessions" has length 0

  # Prevents: a second call before the first list, or a change that falls
  # between the list and the cursor.
  Scenario: the list hands the cursor along when asked
    When I call "session::list" with "{}"
    Then the response has no field "changes_cursor"
    When I call "session::list" with:
      """
      { "include_changes_cursor": true }
      """
    Then the response field "sessions" has length 3
    And the response field "changes_cursor" is "${cursor}"
