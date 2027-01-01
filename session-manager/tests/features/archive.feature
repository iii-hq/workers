@pure
Feature: session::archive, session::unarchive, session::archived and session::sizes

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

  # Prevents: a worker that asks about a sub-agent or a side chat hearing that
  # it is active, or having to know the rule itself.
  Scenario: session::archived answers for the root a session counts with
    Given I call "session::archive" with:
      """
      { "session_id": "s_001", "at": 5 }
      """
    When I call "session::archived" with:
      """
      { "session_ids": ["s_001", "s_002", "s_003", "s_004", "s_404"] }
      """
    Then the response field "sessions.s_001.session_id" is "s_001"
    And the response field "sessions.s_001.archived_at" is 5
    And the response field "sessions.s_002.session_id" is "s_001"
    And the response field "sessions.s_003.session_id" is "s_001"
    And the response field "sessions.s_004" is null
    And the response field "sessions.s_404" is null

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

  # Prevents: a second writer of the archive mark (D16) — a stale client or a
  # merge moving a conversation in or out of the Archive behind
  # session::archive's back, with no lock-ordered date and no refusal of
  # children.
  Scenario: only session::archive and session::unarchive write archived_at
    When I call "session::patch-meta" with:
      """
      { "session_id": "s_004", "set": { "archived_at": 5 } }
      """
    Then the call fails with code "session/invalid_request"
    And the call fails with code "archived_at is written by session::archive and session::unarchive"
    When I call "session::patch-meta" with:
      """
      { "session_id": "s_004", "unset": ["archived_at"] }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::create" with:
      """
      { "title": "Imported", "metadata": { "archived_at": 5 } }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::ensure" with:
      """
      { "session_id": "imported", "metadata": { "archived_at": 5 } }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::set-harness" with:
      """
      { "session_id": "s_004", "harness": "pi", "unset": ["archived_at"] }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::list" with:
      """
      { "archived": "only", "limit": 0, "include_totals": true }
      """
    Then the response field "totals.count" is 0

  # Prevents: a send that repeats the stored metadata into session::ensure
  # failing once its conversation is archived (an existing session ignores
  # ensure's metadata, so nothing is written).
  Scenario: ensure of an existing archived conversation passes its stored map
    Given I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::ensure" with:
      """
      { "session_id": "s_001", "metadata": { "project_id": "prj_1", "archived_at": 5 } }
      """
    Then the response field "created" is false
    And the response field "meta.metadata.archived_at" is 1000000

  # Prevents: an import or the demo seed needing a second writer to date its
  # archive, and a date in the future sorting above every real archive.
  Scenario: archive records the date an import gives, never a future one
    Given the clock advances by 500 ms
    When I call "session::archive" with:
      """
      { "session_id": "s_001", "at": 1000200 }
      """
    Then the response field "changed" is true
    And the response field "meta.metadata.archived_at" is 1000200
    And the response field "meta.updated_at" is 1000000
    When I call "session::archive" with:
      """
      { "session_id": "s_004", "at": 1000501 }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::archive" with:
      """
      { "session_id": "s_004", "at": -1 }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::archive" with:
      """
      { "session_id": "s_004", "at": 1000500 }
      """
    Then the response field "meta.metadata.archived_at" is 1000500

  # Prevents: a session with an empty parent link being refused as a child by
  # session::archive while every list treats it as a root (it would be
  # listed, and never archivable).
  Scenario: an empty parent link is a root everywhere
    Given a session created with:
      """
      { "title": "Imported", "metadata": { "parent_session_id": "", "side_chat_of": "" } }
      """
    When I call "session::archive" with:
      """
      { "session_id": "s_005" }
      """
    Then the response field "changed" is true
    When I call "session::list" with:
      """
      { "archived": "only", "roots": true, "side_chats": false, "limit": 0, "include_totals": true }
      """
    Then the response field "totals.count" is 1

  # Prevents: an archived conversation turning up in the apps' and the ADE's
  # @session menus, which cannot filter it themselves (D18, contract §9.8).
  Scenario: the @session mention search leaves archived conversations out
    Given I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::mention::search" with:
      """
      { "query": "", "limit": 50 }
      """
    Then the response field "items" has length 1
    And the response field "items.0.id" is "s_004"
    When I call "session::mention::search" with:
      """
      { "query": "s_00", "limit": 50 }
      """
    Then the response field "items" has length 1
    When I call "session::unarchive" with:
      """
      { "session_id": "s_001" }
      """
    And I call "session::mention::search" with:
      """
      { "query": "", "limit": 50 }
      """
    Then the response field "items" has length 4

  # Prevents: the files of an archived conversation offered in an
  # @attachment menu (D18).
  Scenario: the @attachment mention search offers nothing from an archived conversation
    Given I call "session::put-attachment" with:
      """
      { "session_id": "s_003", "name": "notes.txt", "mime": "text/plain", "data": "aGVsbG8=" }
      """
    When I call "session::attachments::mention::search" with:
      """
      { "query": "", "context": { "session_id": "s_003" } }
      """
    Then the response field "items" has length 1
    When I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    And I call "session::attachments::mention::search" with:
      """
      { "query": "", "context": { "session_id": "s_003" } }
      """
    Then the response field "items" has length 0
