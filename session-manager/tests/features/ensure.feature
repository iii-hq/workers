@pure
Feature: session::ensure — idempotently ensure a session exists

  Contract (session-manager.md § session::ensure): ensure creates the
  session with the caller-chosen id when missing (calling
  session::on-created) and is a pure read when it already exists — no
  mutation, no event, `created: false`. title/description/metadata are
  applied ONLY on creation. This is what lets webhook-driven consumers
  (Telegram, Slack) map a platform chat id onto a session without
  racing themselves.

  # Prevents: ensure failing to create, or creating without announcing —
  # a consumer that observes session::on-created must see ensured sessions too.
  Scenario: ensure creates a missing session and fires created
    Given an observer "b1" of "session::on-created" delivering to "obs::created"
    When I call "session::ensure" with:
      """
      { "session_id": "chat-42", "title": "TG chat", "metadata": { "telegram_chat_id": 42 } }
      """
    Then the call succeeds
    And the response field "created" is true
    And the response field "meta.session_id" is "chat-42"
    And the response field "meta.title" is "TG chat"
    And the response field "meta.status" is "idle"
    And function "obs::created" received 1 "session::on-created" delivery
    And delivery 0 to "obs::created" has "session_id" = "chat-42"

  # Prevents: a redelivered webhook overwriting an existing session's
  # title/metadata or double-firing created (duplicate UI entries).
  Scenario: ensure of an existing session mutates nothing and fires nothing
    Given an observer "b1" of "session::on-created" delivering to "obs::created"
    Given I call "session::ensure" with:
      """
      { "session_id": "chat-42", "title": "original", "metadata": { "owner": "u_1" } }
      """
    When I call "session::ensure" with:
      """
      { "session_id": "chat-42", "title": "SHOULD NOT APPLY", "metadata": { "owner": "ATTACKER" } }
      """
    Then the call succeeds
    And the response field "created" is false
    And the response field "meta.title" is "original"
    And the response field "meta.metadata.owner" is "u_1"
    And function "obs::created" received 1 "session::on-created" delivery

  # Prevents: ensure quietly accepting an unusable empty id.
  Scenario: ensure with an empty session_id is rejected
    When I call "session::ensure" with:
      """
      { "session_id": "" }
      """
    Then the call fails with code "session/invalid_request"

  # Prevents: ensure-created sessions drifting from create-created ones
  # (both must start idle with zero messages, kind "user").
  Scenario: an ensured session has the same fresh shape as a created one
    When I call "session::ensure" with:
      """
      { "session_id": "chat-42" }
      """
    Then the response field "meta.message_count" is 0
    And the response field "meta.status" is "idle"
    And the response field "meta.kind" is "user"
    And the response field "meta.created_at" is 1000000
    And the response field "meta.updated_at" is 1000000

  # Prevents: ensure dropping the kind — suites that own their session ids
  # (harness-e2e) only ever create through ensure.
  Scenario: kind is applied when ensure creates the session
    When I call "session::ensure" with:
      """
      { "session_id": "e2e-run-7", "kind": "e2e" }
      """
    Then the call succeeds
    And the response field "created" is true
    And the response field "meta.kind" is "e2e"

  # Prevents: a redelivered (or differently-configured) ensure relabelling
  # a live session — kind is fixed at creation, like title and metadata.
  Scenario: ensure of an existing session keeps the stored kind
    Given I call "session::ensure" with:
      """
      { "session_id": "chat-42", "kind": "e2e" }
      """
    When I call "session::ensure" with:
      """
      { "session_id": "chat-42", "kind": "user" }
      """
    Then the call succeeds
    And the response field "created" is false
    And the response field "meta.kind" is "e2e"

  # Prevents: a chat losing which harness runs it — the Chat marks every
  # conversation with its harness, which only session::set-harness changes later.
  Scenario: harness is applied when ensure creates the session and announced
    Given an observer "b1" of "session::on-created" delivering to "obs::created"
    When I call "session::ensure" with:
      """
      { "session_id": "chat-42", "harness": "iii" }
      """
    Then the call succeeds
    And the response field "created" is true
    And the response field "meta.harness" is "iii"
    And function "obs::created" received 1 "session::on-created" delivery
    And delivery 0 to "obs::created" has "harness" = "iii"

  # Prevents: a later ensure (another client, another harness) moving a
  # live conversation to a different loop.
  Scenario: ensure of an existing session keeps the stored harness
    Given I call "session::ensure" with:
      """
      { "session_id": "chat-42", "harness": "iii" }
      """
    When I call "session::ensure" with:
      """
      { "session_id": "chat-42", "harness": "codex" }
      """
    Then the call succeeds
    And the response field "created" is false
    And the response field "meta.harness" is "iii"

  # Prevents: older callers starting to record a harness they never named;
  # an unrecorded harness reads as metadata.agent, then iii.
  Scenario: ensure without a harness leaves it unrecorded
    When I call "session::ensure" with:
      """
      { "session_id": "chat-42" }
      """
    Then the call succeeds
    And the response has no field "meta.harness"

  # Prevents: display names or function ids stored as a harness id, which
  # no catalogue entry would ever match.
  Scenario Outline: ensure rejects a harness that is not a worker name
    When I call "session::ensure" with:
      """
      { "session_id": "chat-42", "harness": <harness> }
      """
    Then the call fails with code "session/invalid_request"

    Examples:
      | harness       |
      | ""            |
      | "Claude Code" |
      | "codex::run"  |
