@pure
Feature: session::snooze and session::unsnooze

  A conversation is asleep while its root session has metadata.snoozed and
  its `until` lies ahead. No function but session::snooze and
  session::unsnooze writes it, under the session's write lock and without
  bumping updated_at. Reading compares it with now; the worker notes the end
  as `woke_at` and tells whoever observes session::on-meta-updated.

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

  # Prevents: a snooze moving the conversation in the list or dropping its
  # project, and a second device missing it.
  Scenario: snooze marks the root, keeps updated_at and calls once
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    And the clock advances by 500 ms
    When I call "session::snooze" with:
      """
      { "session_id": "s_001", "until": 1060000 }
      """
    Then the response field "meta.metadata.snoozed.at" is 1000500
    And the response field "meta.metadata.snoozed.until" is 1060000
    And the response field "meta.metadata.project_id" is "prj_1"
    And the response field "meta.updated_at" is 1000000
    And function "ui::meta" received 1 "session::on-meta-updated" delivery

  # Prevents: a conversation that stays gone because the worker was down when
  # its time came, and its sub-agents showing without it.
  Scenario: it sleeps with its tree until the time has come
    Given I call "session::snooze" with:
      """
      { "session_id": "s_001", "until": 1060000 }
      """
    When I call "session::list" with:
      """
      { "snoozed": "exclude", "order": "created_asc" }
      """
    Then the response field "sessions" has length 2
    And the response field "sessions.0.session_id" is "s_003"
    When I call "session::list" with:
      """
      { "snoozed": "only" }
      """
    Then the response field "sessions" has length 2
    When I call "session::list" with "{}"
    Then the response field "sessions" has length 4
    When the clock advances by 60000 ms
    And I call "session::list" with:
      """
      { "snoozed": "only" }
      """
    Then the response field "sessions" has length 0
    When I call "session::list" with:
      """
      { "snoozed": "exclude" }
      """
    Then the response field "sessions" has length 4

  # Prevents: an observer that never learns of a wake, one told of it twice,
  # and the list being sorted anew by it.
  Scenario: the end of a snooze is told of once
    Given I call "session::snooze" with:
      """
      { "session_id": "s_001", "until": 1060000 }
      """
    And I call "session::snooze" with:
      """
      { "session_id": "s_003" }
      """
    And an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    When the worker looks for snoozes that are over
    Then function "ui::meta" received 0 "session::on-meta-updated" deliveries
    When the clock advances by 60000 ms
    And the worker looks for snoozes that are over
    And the worker looks for snoozes that are over
    Then function "ui::meta" received 1 "session::on-meta-updated" delivery
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.metadata.snoozed.until" is 1060000
    And the response field "meta.metadata.snoozed.woke_at" is 1060000
    And the response field "meta.updated_at" is 1000000

  Scenario: the first to wake is listed first, one without a time last
    Given I call "session::snooze" with:
      """
      { "session_id": "s_003" }
      """
    And I call "session::snooze" with:
      """
      { "session_id": "s_004", "until": 1090000 }
      """
    And I call "session::snooze" with:
      """
      { "session_id": "s_001", "until": 1060000 }
      """
    When I call "session::list" with:
      """
      { "snoozed": "only", "roots": true, "order": "snoozed_asc", "limit": 2 }
      """
    Then the response field "sessions.0.session_id" is "s_001"
    And the response field "sessions.1.session_id" is "s_004"
    And I alias the response field "next_cursor" as "cursor"
    When I call "session::list" with:
      """
      { "snoozed": "only", "roots": true, "order": "snoozed_asc", "limit": 2, "cursor": "${cursor}" }
      """
    Then the response field "sessions" has length 1
    And the response field "sessions.0.session_id" is "s_003"

  # Prevents: "ask me later" being undone by the question it is about.
  Scenario: what happened before the snooze does not end it
    Given the clock advances by 500 ms
    And I call "session::snooze" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::unsnooze" with:
      """
      { "session_id": "s_001", "since": 1000499 }
      """
    Then the response field "changed" is false
    And the response field "meta.metadata.snoozed.at" is 1000500
    When I call "session::unsnooze" with:
      """
      { "session_id": "s_001", "since": 1000500 }
      """
    Then the response field "changed" is true
    And the response has no field "meta.metadata.snoozed"
    And the response field "meta.updated_at" is 1000000
    When I call "session::unsnooze" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is false

  Scenario: snoozing again counts from now
    Given I call "session::snooze" with:
      """
      { "session_id": "s_001", "until": 1060000 }
      """
    And the clock advances by 500 ms
    When I call "session::snooze" with:
      """
      { "session_id": "s_001", "until": 1030000 }
      """
    Then the response field "meta.metadata.snoozed.at" is 1000500
    And the response field "meta.metadata.snoozed.until" is 1030000

  Scenario Outline: what can't sleep is refused
    Given I call "session::archive" with:
      """
      { "session_id": "s_003" }
      """
    When I call "session::snooze" with:
      """
      <request>
      """
    Then the call fails with code "<code>"

    Examples:
      | request                                    | code                    |
      | { "session_id": "s_002" }                  | session/invalid_request |
      | { "session_id": "s_003" }                  | session/invalid_request |
      | { "session_id": "s_001", "until": 1000000 } | session/invalid_request |
      | { "session_id": "s_404" }                  | session/not_found       |

  # Prevents: undoing an archive losing the snooze under it.
  Scenario: a snoozed conversation can be archived and sleeps on afterwards
    Given I call "session::snooze" with:
      """
      { "session_id": "s_001", "until": 1060000 }
      """
    And I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::unarchive" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.metadata.snoozed.until" is 1060000

  # Prevents: a second writer of the mark, and a stale client waking a
  # conversation by writing its old copy back.
  Scenario: no other function writes the mark
    Given I call "session::snooze" with:
      """
      { "session_id": "s_001", "until": 1060000 }
      """
    When I call "session::patch-meta" with:
      """
      { "session_id": "s_001", "unset": ["snoozed"] }
      """
    Then the call fails with code "snoozed is written by session::snooze and session::unsnooze"
    When I call "session::create" with:
      """
      { "title": "Copy", "metadata": { "snoozed": { "at": 1 } } }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::set-meta" with:
      """
      { "session_id": "s_001", "metadata": { "project_id": "prj_2" } }
      """
    Then the response field "meta.metadata.snoozed.until" is 1060000
    And the response field "meta.metadata.project_id" is "prj_2"
