@pure
Feature: session::settle and session::reopen

  A conversation is settled while its root session has metadata.settled: it is
  done, and still there. What goes on outranks the mark: while anything in the
  conversation works it counts as open, and a message, a new turn or a failed
  one takes the mark off, under the session's write lock.

  Background:
    Given a session created with:
      """
      { "title": "Retry policy", "metadata": { "project_id": "prj_1" } }
      """
    And a session created with:
      """
      { "title": "Lint pass", "metadata": { "parent_session_id": "s_001", "spawned_by": "agent" } }
      """
    And a session created with title "Landing page copy"
    And a session created with title "Release notes"

  # Prevents: a settled conversation moving in the list or losing its project,
  # and a second device or a rule missing it.
  Scenario: settling marks the root, keeps updated_at and tells of it once
    Given an observer "b1" of "session::on-settled-changed" delivering to "ui::settled"
    And an observer "b2" of "session::on-meta-updated" delivering to "ui::meta"
    And the clock advances by 500 ms
    When I call "session::settle" with:
      """
      { "session_id": "s_001", "by": "agent" }
      """
    Then the response field "changed" is true
    And the response field "meta.metadata.settled.at" is 1000500
    And the response field "meta.metadata.settled.by" is "agent"
    And the response field "meta.metadata.project_id" is "prj_1"
    And the response field "meta.updated_at" is 1000000
    When the clock advances by 500 ms
    And I call "session::settle" with:
      """
      { "session_id": "s_001", "by": "person" }
      """
    Then the response field "changed" is false
    And the response field "meta.metadata.settled.at" is 1000500
    And the response field "meta.metadata.settled.by" is "agent"
    And function "ui::settled" received 1 "session::on-settled-changed" delivery
    And function "ui::meta" received 1 "session::on-meta-updated" delivery
    When I call "session::reopen" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is true
    And the response has no field "meta.metadata.settled"
    And the response field "meta.updated_at" is 1000000
    When I call "session::reopen" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is false
    And function "ui::settled" received 2 "session::on-settled-changed" deliveries

  Scenario: it leaves the open list with its tree
    Given I call "session::settle" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::list" with:
      """
      { "settled": "exclude", "order": "created_asc" }
      """
    Then the response field "sessions" has length 2
    And the response field "sessions.0.session_id" is "s_003"
    When I call "session::list" with:
      """
      { "settled": "only" }
      """
    Then the response field "sessions" has length 2
    When I call "session::list" with "{}"
    Then the response field "sessions" has length 4

  # Prevents: an agent that settles its conversation in the middle of its turn
  # hiding it while it, or a sub-agent, still works.
  Scenario Outline: what still works counts as open, and is settled once it is through
    Given I call "session::set-status" with:
      """
      { "session_id": "<working>", "status": "working" }
      """
    And an observer "b1" of "session::on-settled-changed" delivering to "ui::settled"
    And I call "session::settle" with:
      """
      { "session_id": "s_001", "by": "agent" }
      """
    When I call "session::list" with:
      """
      { "settled": "only" }
      """
    Then the response field "sessions" has length 0
    And function "ui::settled" received no deliveries
    When I call "session::set-status" with:
      """
      { "session_id": "<working>", "status": "working", "reason": "waiting for a model" }
      """
    And I call "session::set-status" with:
      """
      { "session_id": "<working>", "status": "done" }
      """
    And I call "session::list" with:
      """
      { "settled": "only" }
      """
    Then the response field "sessions" has length 2
    And function "ui::settled" received 1 delivery
    And delivery 0 to "ui::settled" has "session_id" = "s_001"
    And delivery 0 to "ui::settled" has "settled" = true
    And delivery 0 to "ui::settled" has "by" = "agent"

    Examples:
      | working |
      | s_001   |
      | s_002   |

  # Prevents: a rule that waits for "settled" taking a conversation for done
  # while a sub-agent of it is at work again.
  Scenario Outline: a sub-agent that begins again opens it until it is through
    Given I call "session::settle" with:
      """
      { "session_id": "s_001" }
      """
    And an observer "b1" of "session::on-settled-changed" delivering to "ui::settled"
    When I call "session::set-status" with:
      """
      { "session_id": "s_002", "status": "working" }
      """
    Then function "ui::settled" received 1 delivery
    And delivery 0 to "ui::settled" has "session_id" = "s_001"
    And delivery 0 to "ui::settled" has "settled" = false
    And delivery 0 to "ui::settled" has no field "by"
    When I call "<function>" with:
      """
      <request>
      """
    Then function "ui::settled" received 2 deliveries
    And delivery 1 to "ui::settled" has "settled" = true

    Examples:
      | function            | request                                     |
      | session::set-status | { "session_id": "s_002", "status": "done" }  |
      | session::set-status | { "session_id": "s_002", "status": "error" } |
      | session::delete     | { "session_id": "s_002" }                    |
      | session::set-meta   | { "session_id": "s_002", "metadata": {} }    |
      | session::patch-meta | { "session_id": "s_002", "unset": ["parent_session_id"] } |

  # Prevents: "opened" being told of a conversation that nobody saw as settled.
  Scenario: one that is opened while it works tells of nothing
    Given I call "session::set-status" with:
      """
      { "session_id": "s_002", "status": "working" }
      """
    And an observer "b1" of "session::on-settled-changed" delivering to "ui::settled"
    When I call "session::settle" with:
      """
      { "session_id": "s_001" }
      """
    And I call "session::reopen" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is true
    And function "ui::settled" received no deliveries

  # Prevents: a conversation that goes on, or failed, staying out of sight.
  Scenario Outline: a new turn or a failed one opens it
    Given I call "session::settle" with:
      """
      { "session_id": "s_001" }
      """
    And an observer "b1" of "session::on-settled-changed" delivering to "ui::settled"
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "<status>" }
      """
    Then function "ui::settled" received <told> "session::on-settled-changed" deliveries
    When I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "done" }
      """
    And I call "session::list" with:
      """
      { "settled": "only", "roots": true }
      """
    Then the response field "sessions" has length <settled>

    Examples:
      | status  | told | settled |
      | working | 1    | 0       |
      | error   | 1    | 0       |
      | done    | 0    | 1       |

  # Prevents: a person's message disappearing with the conversation, also one
  # that is taken into a turn that runs already.
  Scenario Outline: a message somebody wrote opens it, news and replies do not
    Given I call "session::set-status" with:
      """
      { "session_id": "s_001", "status": "working" }
      """
    And I call "session::settle" with:
      """
      { "session_id": "s_001" }
      """
    When I call "<function>" with:
      """
      <request>
      """
    And I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response <mark>
    And the response field "meta.message_count" is <messages>

    Examples:
      | function             | request                                                                                                                                      | mark                                  | messages |
      | session::append      | { "session_id": "s_001", "message": { "role": "user", "content": [{ "type": "text", "text": "wait" }], "timestamp": 1 } }                       | has no field "meta.metadata.settled"  | 1        |
      | session::append-many | { "session_id": "s_001", "messages": [{ "role": "user", "content": [{ "type": "text", "text": "wait" }], "timestamp": 1 }] }                    | has no field "meta.metadata.settled"  | 1        |
      | session::append      | { "session_id": "s_001", "origin": { "binding": "b_1" }, "message": { "role": "user", "content": [{ "type": "text", "text": "news" }], "timestamp": 1 } } | field "meta.metadata.settled.at" is 1000000 | 1        |
      | session::append      | { "session_id": "s_001", "custom": { "custom_type": "notice", "data": {} } }                                                                  | field "meta.metadata.settled.at" is 1000000 | 0        |

  Scenario: the last settled is listed first
    Given I call "session::settle" with:
      """
      { "session_id": "s_003" }
      """
    And the clock advances by 500 ms
    And I call "session::settle" with:
      """
      { "session_id": "s_001" }
      """
    And the clock advances by 500 ms
    And I call "session::settle" with:
      """
      { "session_id": "s_004" }
      """
    When I call "session::list" with:
      """
      { "settled": "only", "roots": true, "order": "settled_desc", "limit": 2 }
      """
    Then the response field "sessions.0.session_id" is "s_004"
    And the response field "sessions.1.session_id" is "s_001"
    And I alias the response field "next_cursor" as "cursor"
    When I call "session::list" with:
      """
      { "settled": "only", "roots": true, "order": "settled_desc", "limit": 2, "cursor": "${cursor}" }
      """
    Then the response field "sessions" has length 1
    And the response field "sessions.0.session_id" is "s_003"

  Scenario Outline: what can't be settled is refused
    Given I call "session::archive" with:
      """
      { "session_id": "s_003" }
      """
    When I call "session::settle" with:
      """
      { "session_id": "<id>" }
      """
    Then the call fails with code "<code>"

    Examples:
      | id    | code                    |
      | s_002 | session/invalid_request |
      | s_003 | session/invalid_request |
      | s_404 | session/not_found       |

  # Prevents: one conversation in two places, "done" and "later".
  Scenario: settling ends a snooze, and a snooze opens it
    Given I call "session::snooze" with:
      """
      { "session_id": "s_001", "until": 1060000 }
      """
    When I call "session::settle" with:
      """
      { "session_id": "s_001" }
      """
    Then the response has no field "meta.metadata.snoozed"
    Given an observer "b1" of "session::on-settled-changed" delivering to "ui::settled"
    When I call "session::snooze" with:
      """
      { "session_id": "s_001", "until": 1060000 }
      """
    Then the response has no field "meta.metadata.settled"
    And function "ui::settled" received 1 "session::on-settled-changed" delivery

  # Prevents: one that was taken out of the archive being put back at once,
  # because it was settled long ago.
  Scenario: one that comes back from the archive is open
    Given I call "session::settle" with:
      """
      { "session_id": "s_001" }
      """
    And I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::unarchive" with:
      """
      { "session_id": "s_001" }
      """
    Then the response has no field "meta.metadata.settled"

  # Prevents: a second writer of the mark, and a stale client taking it off by
  # writing its old copy back.
  Scenario: no other function writes the mark
    Given I call "session::settle" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::patch-meta" with:
      """
      { "session_id": "s_001", "unset": ["settled"] }
      """
    Then the call fails with code "settled is written by session::settle and session::reopen"
    When I call "session::create" with:
      """
      { "title": "Copy", "metadata": { "settled": { "at": 1 } } }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::set-meta" with:
      """
      { "session_id": "s_001", "metadata": { "project_id": "prj_2" } }
      """
    Then the response field "meta.metadata.settled.at" is 1000000
    And the response field "meta.metadata.project_id" is "prj_2"
