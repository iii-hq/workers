@pure
Feature: session::list — pagination, ordering and filters

  Contract (session-manager.md § session::list): lists sessions with an
  opaque cursor, default order updated_desc (most recently active
  first), optional status, kinds and roots filters, and a metadata
  subset-equality filter (the tenancy hook). Ties on the sort key break
  deterministically by session id so pagination never skips or repeats.

  # Prevents: a dashboard's "recent sessions" list ignoring activity —
  # updated_desc must surface the most recently *touched* session first.
  Scenario: default order is updated_desc and reflects activity
    Given a session created with title "first"
    And the clock advances by 10 ms
    And a session created with title "second"
    And the clock advances by 10 ms
    When I append a user message "wake up" to "s_001"
    And I call "session::list" with "{}"
    Then the response field "sessions" has length 2
    And the response field "sessions.0.session_id" is "s_001"
    And the response field "sessions.1.session_id" is "s_002"

  # Prevents: created_asc / created_desc silently both returning the
  # same order.
  Scenario: created_asc and created_desc are mirror orders
    Given a session created with title "a"
    And the clock advances by 10 ms
    And a session created with title "b"
    When I call "session::list" with:
      """
      { "order": "created_asc" }
      """
    Then the response field "sessions.0.session_id" is "s_001"
    When I call "session::list" with:
      """
      { "order": "created_desc" }
      """
    Then the response field "sessions.0.session_id" is "s_002"

  # Prevents: status filters returning foreign statuses (the dashboard
  # "which sessions are working" view).
  Scenario: status filters to exactly that status
    Given a bare session
    And a bare session
    And I call "session::set-status" with:
      """
      { "session_id": "s_002", "status": "working" }
      """
    When I call "session::list" with:
      """
      { "status": "working" }
      """
    Then the response field "sessions" has length 1
    And the response field "sessions.0.session_id" is "s_002"

  # Prevents: the console's human inbox listing automation/e2e runs (and
  # an e2e dashboard listing human chats).
  Scenario: kinds filters to exactly those kinds
    Given a bare session
    And a session created with:
      """
      { "kind": "e2e" }
      """
    And a session created with:
      """
      { "kind": "automation" }
      """
    When I call "session::list" with:
      """
      { "kinds": ["e2e"] }
      """
    Then the response field "sessions" has length 1
    And the response field "sessions.0.session_id" is "s_002"
    When I call "session::list" with:
      """
      { "kinds": ["user", "e2e"] }
      """
    Then the response field "sessions" has length 2
    When I call "session::list" with "{}"
    Then the response field "sessions" has length 3

  # Prevents: an empty kinds list being read as "no filter" and dumping
  # every session on a caller that asked for none.
  Scenario: an empty kinds list matches nothing
    Given a bare session
    And a session created with:
      """
      { "kind": "e2e" }
      """
    When I call "session::list" with:
      """
      { "kinds": [] }
      """
    Then the response field "sessions" has length 0

  # Prevents: the Chat's harness filter missing conversations made before
  # the field existed — an unrecorded harness reads as metadata.agent
  # (claude-code, pi and devin write it), then iii.
  Scenario: harnesses filters on the recorded harness, then metadata.agent, then iii
    Given a bare session
    And a session created with:
      """
      { "harness": "iii" }
      """
    And a session created with:
      """
      { "metadata": { "agent": "claude-code", "parent_session_id": "s_001" } }
      """
    And a session created with:
      """
      { "harness": "codex", "metadata": { "agent": "claude-code" } }
      """
    When I call "session::list" with:
      """
      { "harnesses": ["iii"], "order": "created_asc" }
      """
    Then the response field "sessions" has length 2
    And the response field "sessions.0.session_id" is "s_001"
    And the response field "sessions.1.session_id" is "s_002"
    When I call "session::list" with:
      """
      { "harnesses": ["claude-code"] }
      """
    Then the response field "sessions" has length 1
    And the response field "sessions.0.session_id" is "s_003"
    When I call "session::list" with:
      """
      { "harnesses": ["codex", "claude-code"] }
      """
    Then the response field "sessions" has length 2
    When I call "session::list" with:
      """
      { "harnesses": [] }
      """
    Then the response field "sessions" has length 0
    When I call "session::list" with "{}"
    Then the response field "sessions" has length 4

  # Prevents: tenancy leaks through list — the metadata filter must be
  # subset equality, not best-effort.
  Scenario: metadata filters by subset equality
    Given a session created with:
      """
      { "metadata": { "owner": "u_1", "channel": "web" } }
      """
    And a session created with:
      """
      { "metadata": { "owner": "u_1", "channel": "tg" } }
      """
    And a session created with:
      """
      { "metadata": { "owner": "u_2", "channel": "web" } }
      """
    And a bare session
    When I call "session::list" with:
      """
      { "metadata": { "owner": "u_1" } }
      """
    Then the response field "sessions" has length 2
    When I call "session::list" with:
      """
      { "metadata": { "owner": "u_1", "channel": "tg" } }
      """
    Then the response field "sessions" has length 1
    And the response field "sessions.0.session_id" is "s_002"

  Scenario Outline: roots requires an absent spawned_by key and is opt-in
    Given a bare session
    And a session created with:
      """
      { "metadata": {} }
      """
    And a session created with:
      """
      { "metadata": { "parent_session_id": "parent" } }
      """
    And a session created with:
      """
      { "metadata": { "spawned_by": <marker> } }
      """
    When I call "session::list" with:
      """
      { "roots": true, "order": "created_asc" }
      """
    Then the response field "sessions" has length 3
    And the response field "sessions.0.session_id" is "s_001"
    And the response field "sessions.1.session_id" is "s_002"
    And the response field "sessions.2.session_id" is "s_003"
    And the response has no field "next_cursor"
    When I call "session::list" with:
      """
      { "roots": false }
      """
    Then the response field "sessions" has length 4
    When I call "session::list" with "{}"
    Then the response field "sessions" has length 4
    When I call "session::list" with:
      """
      { "roots": true, "metadata": { "spawned_by": <marker> } }
      """
    Then the response field "sessions" has length 0
    And the response has no field "next_cursor"

    Examples:
      | marker  |
      | "agent" |
      | "other" |
      | null    |
      | false   |

  Scenario Outline: roots combines with all filters before pagination in every order
    Given a session created with:
      """
      { "kind": "automation", "metadata": { "owner": "u_1", "spawned_by": "agent" } }
      """
    And a session created with:
      """
      { "kind": "automation", "metadata": { "owner": "u_1" } }
      """
    And a session created with:
      """
      { "kind": "user", "metadata": { "owner": "u_1" } }
      """
    And a session created with:
      """
      { "kind": "automation", "metadata": { "owner": "u_1" } }
      """
    And a session created with:
      """
      { "kind": "automation", "metadata": { "owner": "u_2" } }
      """
    And a session created with:
      """
      { "kind": "automation", "metadata": { "owner": "u_1" } }
      """
    And I call "session::set-status" with:
      """
      { "session_id": "s_006", "status": "working" }
      """
    And a session created with:
      """
      { "kind": "automation", "metadata": { "owner": "u_1" } }
      """
    And a session created with:
      """
      { "kind": "automation", "metadata": { "owner": "u_1", "spawned_by": "agent" } }
      """
    When I call "session::list" with:
      """
      { "roots": true, "status": "idle", "kinds": ["automation"], "metadata": { "owner": "u_1" }, "order": "<order>", "limit": 2 }
      """
    Then the response field "sessions" has length 2
    And the response field "sessions.0.session_id" is "<first>"
    And the response field "sessions.1.session_id" is "s_004"
    And I alias the response field "next_cursor" as "ROOTS_CURSOR"
    When I call "session::list" with:
      """
      { "roots": true, "status": "idle", "kinds": ["automation"], "metadata": { "owner": "u_1" }, "order": "<order>", "limit": 2, "cursor": "${ROOTS_CURSOR}" }
      """
    Then the response field "sessions" has length 1
    And the response field "sessions.0.session_id" is "<last>"
    And the response has no field "next_cursor"

    Examples:
      | order        | first | last  |
      | created_asc  | s_002 | s_007 |
      | created_desc | s_007 | s_002 |
      | updated_desc | s_007 | s_002 |

  # Prevents: pagination skipping or repeating sessions when walking
  # pages — even with identical timestamps (id tie-break).
  Scenario: cursor pagination is gapless under timestamp ties
    Given a bare session
    And a bare session
    And a bare session
    And a bare session
    And a bare session
    When I call "session::list" with:
      """
      { "limit": 2, "order": "created_asc" }
      """
    Then the response field "sessions" has length 2
    And the response field "sessions.0.session_id" is "s_001"
    And the response field "sessions.1.session_id" is "s_002"
    And I alias the response field "next_cursor" as "C1"
    When I call "session::list" with:
      """
      { "limit": 2, "order": "created_asc", "cursor": "${C1}" }
      """
    Then the response field "sessions.0.session_id" is "s_003"
    And the response field "sessions.1.session_id" is "s_004"
    And I alias the response field "next_cursor" as "C2"
    When I call "session::list" with:
      """
      { "limit": 2, "order": "created_asc", "cursor": "${C2}" }
      """
    Then the response field "sessions" has length 1
    And the response field "sessions.0.session_id" is "s_005"
    And the response has no field "next_cursor"

  # Prevents: cursors silently "working" across a different ordering and
  # returning a garbage page.
  Scenario: a cursor is bound to the order it was issued for
    Given a bare session
    And a bare session
    And a bare session
    Given I call "session::list" with:
      """
      { "limit": 1, "order": "created_asc" }
      """
    And I alias the response field "next_cursor" as "C1"
    When I call "session::list" with:
      """
      { "limit": 1, "order": "created_desc", "cursor": "${C1}" }
      """
    Then the call fails with code "session/invalid_cursor"

  # Prevents: unbounded page sizes blowing up consumers; limits clamp
  # into [1, max_list_limit].
  Scenario: limit zero clamps to one
    Given a bare session
    And a bare session
    When I call "session::list" with:
      """
      { "limit": 0 }
      """
    Then the response field "sessions" has length 1
