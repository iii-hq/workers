@pure
Feature: session::archive, session::unarchive and session::sizes

  Contract (chat-archive §1, §3, §4): a conversation is archived when its
  root session has metadata.archived_at (epoch ms). Only session::archive
  and session::unarchive write it, under the session's write lock and
  without bumping updated_at; each calls session::on-meta-updated only when
  it changed something. Sub-agents and side chats are never marked: they
  count as archived through their root, in session::list and
  session::search alike. session::sizes reports each conversation's tree
  (itself, its sub-agents and side chats) as stored.

  Background:
    Given a session created with:
      """
      { "title": "Retry policy", "metadata": { "project_id": "prj_1" } }
      """
    And a session created with:
      """
      { "title": "Lint pass", "metadata": { "parent_session_id": "s_001", "root_session_id": "s_001", "spawned_by": "agent", "depth": 1 } }
      """
    And a session created with:
      """
      { "title": "Quick question", "metadata": { "side_chat_of": "s_001" } }
      """
    And a session created with title "Landing page copy"

  # Prevents: archiving re-ordering the list or dropping the conversation's
  # project (D2), and a client missing the change (the inbox binds the event).
  Scenario: archive marks the root, keeps updated_at and emits once
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    And the clock advances by 500 ms
    When I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is true
    And the response field "meta.metadata.archived_at" is 1000500
    And the response field "meta.updated_at" is 1000000
    And the response field "meta.metadata.project_id" is "prj_1"
    And function "ui::meta" received 1 "session::on-meta-updated" delivery
    And delivery 0 to "ui::meta" has "metadata.archived_at" = 1000500

  # Prevents: a second archive (another device, a retried tap) moving the
  # date the Archive groups by, or waking every client for nothing.
  Scenario: archiving again keeps the first date and emits nothing
    Given I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    And an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    And the clock advances by 60000 ms
    When I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is false
    And the response field "meta.metadata.archived_at" is 1000000
    And function "ui::meta" received no deliveries

  # Prevents: an unarchived conversation coming back at the top of the
  # list instead of its old place, or a no-op unarchive emitting.
  Scenario: unarchive removes the mark, keeps updated_at and emits only when it changed
    Given I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    And an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    And the clock advances by 500 ms
    When I call "session::unarchive" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is true
    And the response has no field "meta.metadata.archived_at"
    And the response field "meta.updated_at" is 1000000
    And the response field "meta.metadata.project_id" is "prj_1"
    And function "ui::meta" received 1 "session::on-meta-updated" delivery
    And delivery 0 to "ui::meta" has no field "metadata.archived_at"
    When I call "session::unarchive" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is false
    And function "ui::meta" received 1 "session::on-meta-updated" delivery

  # Prevents: half-archived trees — a child is archived only through its root (D3).
  Scenario Outline: a sub-agent or a side chat is refused
    When I call "<function>" with:
      """
      { "session_id": "<child>" }
      """
    Then the call fails with code "session/invalid_request"

    Examples:
      | function           | child |
      | session::archive   | s_002 |
      | session::archive   | s_003 |
      | session::unarchive | s_002 |
      | session::unarchive | s_003 |

  Scenario: an unknown session is not found
    When I call "session::archive" with:
      """
      { "session_id": "s_404" }
      """
    Then the call fails with code "session/not_found"
    When I call "session::unarchive" with:
      """
      { "session_id": "s_404" }
      """
    Then the call fails with code "session/not_found"

  # Prevents: an archived conversation's sub-agents and side chats staying in
  # the list, and other callers (the cascade delete) losing children (D4).
  Scenario: the archived filter of session::list follows the tree
    Given I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::list" with:
      """
      { "archived": "exclude" }
      """
    Then the response field "sessions" has length 1
    And the response field "sessions.0.session_id" is "s_004"
    When I call "session::list" with:
      """
      { "archived": "only", "order": "created_asc" }
      """
    Then the response field "sessions" has length 3
    And the response field "sessions.0.session_id" is "s_001"
    And the response field "sessions.1.session_id" is "s_002"
    And the response field "sessions.2.session_id" is "s_003"
    When I call "session::list" with:
      """
      { "metadata": { "parent_session_id": "s_001" } }
      """
    Then the response field "sessions" has length 1
    When I call "session::list" with "{}"
    Then the response field "sessions" has length 4

  # Prevents: a hit inside an archived conversation's sub-agent showing in
  # the active search (§4).
  Scenario: session::search counts a hit's tree as the list does
    Given a user message "the walrus retry plan" appended to "s_001"
    And a user message "walrus lint findings" appended to "s_002"
    And a user message "walrus copy" appended to "s_004"
    And I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::search" with:
      """
      { "query": "walrus", "archived": "exclude" }
      """
    Then the response field "results" has length 1
    And the response field "results.0.session_id" is "s_004"
    When I call "session::search" with:
      """
      { "query": "walrus", "archived": "only" }
      """
    Then the response field "results" has length 2
    When I call "session::search" with:
      """
      { "query": "walrus" }
      """
    Then the response field "results" has length 3

  # Prevents: "Frees 126 MB" leaving out what a sub-agent or side chat
  # stored (D5).
  Scenario: session::sizes covers the tree and leaves unknown ids out
    Given I call "session::put-attachment" with:
      """
      { "session_id": "s_001", "name": "a.bin", "mime": "application/octet-stream", "data": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" }
      """
    And I call "session::put-attachment" with:
      """
      { "session_id": "s_002", "name": "b.bin", "mime": "application/octet-stream", "data": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA" }
      """
    When I call "session::sizes" with:
      """
      { "session_ids": ["s_001", "s_002", "s_004", "s_404"] }
      """
    Then the response field "sizes.s_001.sessions" is 3
    And the response field "sizes.s_002.sessions" is 1
    And the response field "sizes.s_004.sessions" is 1
    And the response field "sizes.s_004.attachment_bytes" is 0
    And the response has no field "sizes.s_404"

  # Prevents: a client holding an old metadata copy silently unarchiving a
  # conversation through a whole-map write (P1).
  Scenario: session::set-meta keeps the stored archive mark
    Given I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::set-meta" with:
      """
      { "session_id": "s_001", "metadata": { "project_id": "prj_2" } }
      """
    Then the response field "meta.metadata.archived_at" is 1000000
    And the response field "meta.metadata.project_id" is "prj_2"
