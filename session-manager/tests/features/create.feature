@pure
Feature: session::create — create a session at status idle

  Contract (session-manager.md § session::create): a new session starts
  at status "idle" with message_count 0, title/description defaulting to
  "", optional app-defined metadata persisted onto SessionMeta, and
  created_at == updated_at. Every create calls session::on-created
  exactly once.

  Deterministic test stack: ids are sequential (s_001, e_001, ...) and
  the clock starts at 1000000 ms, so scenarios assert exact values.

  # Prevents: sessions born in a non-idle state, or with phantom
  # messages, which would break consumers that key spinners off status.
  Scenario: defaults of a bare create
    When I call "session::create" with "{}"
    Then the call succeeds
    And the response field "session_id" is "s_001"
    And the response field "meta.session_id" is "s_001"
    And the response field "meta.status" is "idle"
    And the response field "meta.title" is ""
    And the response field "meta.description" is ""
    And the response field "meta.message_count" is 0
    And the response field "meta.created_at" is 1000000
    And the response field "meta.updated_at" is 1000000
    And the response field "meta.kind" is "user"
    And the response has no field "meta.metadata"
    And the response has no field "meta.forked_from"
    And the response has no field "meta.status_reason"

  # Prevents: machine-made sessions being indistinguishable from human
  # chats — a caller that asks for a kind and gets "user" back would file
  # an e2e run in the console's human inbox.
  Scenario: an explicit kind is persisted on the session
    When I call "session::create" with:
      """
      { "kind": "e2e" }
      """
    Then the call succeeds
    And the response field "meta.kind" is "e2e"
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.kind" is "e2e"

  # Prevents: a typo'd kind being coerced to the default instead of
  # failing — the session would silently land in the wrong bucket.
  Scenario: an unknown kind is rejected
    When I call "session::create" with:
      """
      { "kind": "robot" }
      """
    Then the call fails with code "invalid request"

  # Prevents: dropping caller-supplied title/description/metadata on the
  # floor — metadata is the tenancy hook every filter relies on.
  Scenario: title, description and metadata are persisted
    When I call "session::create" with:
      """
      {
        "title": "Weather question",
        "description": "User asks about today's forecast.",
        "metadata": { "owner": "u_1", "channel": "web" }
      }
      """
    Then the call succeeds
    And the response field "meta.title" is "Weather question"
    And the response field "meta.description" is "User asks about today's forecast."
    And the response field "meta.metadata.owner" is "u_1"
    And the response field "meta.metadata.channel" is "web"

  # Prevents: id collisions between sessions created back to back.
  Scenario: consecutive creates produce distinct session ids
    When I call "session::create" with "{}"
    And I call "session::create" with "{}"
    Then the response field "session_id" is "s_002"

  # Prevents: silent creates — consumers observe session::on-created to
  # render new conversations live; a create that does not emit is invisible.
  Scenario: create calls session::on-created once with the full payload
    Given an observer "b1" of "session::on-created" delivering to "obs::created"
    When I call "session::create" with:
      """
      { "title": "T", "description": "D", "metadata": { "owner": "u_1" } }
      """
    Then function "obs::created" received 1 "session::on-created" delivery
    And delivery 0 to "obs::created" has "session_id" = "s_001"
    And delivery 0 to "obs::created" has "title" = "T"
    And delivery 0 to "obs::created" has "description" = "D"
    And delivery 0 to "obs::created" has "status" = "idle"
    And delivery 0 to "obs::created" has "created_at" = 1000000
    And delivery 0 to "obs::created" has no field "forked_from"

  # Prevents: leaking other tenants' session creations to a
  # metadata-filtered observer.
  Scenario: created events respect the metadata filter
    Given an observer "b1" of "session::on-created" delivering to "obs::u1" with filters:
      """
      { "input.session_metadata.owner": { "$eq": "u_1" } }
      """
    When I call "session::create" with:
      """
      { "metadata": { "owner": "u_1" } }
      """
    And I call "session::create" with:
      """
      { "metadata": { "owner": "u_2" } }
      """
    And I call "session::create" with "{}"
    Then function "obs::u1" received 1 delivery
    And delivery 0 to "obs::u1" has "session_id" = "s_001"

  # Prevents: create dropping the harness — a conversation the Chat starts
  # must say which loop runs it, and keep saying it after a reload.
  Scenario: an explicit harness is persisted on the session
    When I call "session::create" with:
      """
      { "harness": "iii" }
      """
    Then the call succeeds
    And the response field "meta.harness" is "iii"
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.harness" is "iii"

  # Prevents: a display name ("Claude Code") stored where a worker name
  # belongs, which no harness catalogue entry would match.
  Scenario: a harness that is not a worker name is rejected
    When I call "session::create" with:
      """
      { "harness": "Claude Code" }
      """
    Then the call fails with code "session/invalid_request"
