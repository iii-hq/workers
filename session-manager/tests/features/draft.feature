@pure
Feature: session::set-draft — park the unsent composer input

  Contract: `session::set-draft` stores the text a user has typed but not
  sent, so a client reload can restore it. It is event-silent and never
  bumps `updated_at` — drafts are written at keystroke cadence, and a save
  must neither re-order `session::list` nor spam `session::on-meta-updated`
  observers. The draft reads back as `meta.draft` on `session::get` /
  `session::list`; `session::set-meta` never touches it. Empty or
  whitespace-only text clears the stored draft.

  Background:
    Given a session created with:
      """
      { "title": "untitled", "metadata": { "owner": "u_1" } }
      """

  # Prevents: losing the user's typed-but-unsent input on reload — THE
  # reason this function exists.
  Scenario: a stored draft reads back on session::get
    When I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "half-typed thought" }
      """
    Then the call succeeds
    And the response field "draft" is "half-typed thought"
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.draft" is "half-typed thought"

  # Prevents: keystroke-cadence saves re-ordering session::list (updated_at)
  # or notifying session::on-meta-updated observers on every keypress.
  Scenario: saving a draft fires no event and keeps updated_at
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    Given the clock advances by 250 ms
    When I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "typing…" }
      """
    Then the call succeeds
    And function "ui::meta" received no deliveries
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.updated_at" is 1000000

  # Prevents: an emptied composer leaving a stale draft to reappear on the
  # next reload.
  Scenario: empty or whitespace-only text clears the draft
    Given I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "will be discarded" }
      """
    When I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "   " }
      """
    Then the call succeeds
    And the response field "draft" is null
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response has no field "meta.draft"

  # Prevents: set-meta's wholesale metadata replace bleeding into the draft
  # (they are separate write paths on the same record).
  Scenario: set-meta leaves the stored draft alone
    Given I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "keep me" }
      """
    When I call "session::set-meta" with:
      """
      { "session_id": "s_001", "title": "renamed", "metadata": { "owner": "u_2" } }
      """
    Then the call succeeds
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.draft" is "keep me"
    And the response field "meta.title" is "renamed"

  # Prevents: parking drafts on sessions that don't exist.
  Scenario: set-draft on an unknown session is rejected
    When I call "session::set-draft" with:
      """
      { "session_id": "s_404", "draft": "x" }
      """
    Then the call fails with code "session/not_found"

  # Prevents: two devices on one unsent message, where the one that saves
  # last erases what the other one wrote without ever having seen it.
  Scenario: a save built on an older draft writes nothing and returns the newer one
    Given I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "from the laptop", "expected_revision": 0 }
      """
    Then the response field "updated" is true
    And the response field "revision" is 1
    And the response has no field "unchecked_revision"
    When I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "from the phone", "expected_revision": 0 }
      """
    Then the call succeeds
    And the response field "updated" is false
    And the response field "revision" is 1
    And the response field "draft" is "from the laptop"
    When I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "from the laptop, from the phone", "expected_revision": 1 }
      """
    Then the response field "updated" is true
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.draft" is "from the laptop, from the phone"
    And the response field "meta.draft_revision" is 2

  # Prevents: a restarted worker counting from 0 again, where an old
  # revision would fit by accident.
  Scenario: the draft's revision survives a restart
    Given I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "first" }
      """
    And I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "second", "expected_revision": 1 }
      """
    When the worker restarts with the same data directory
    And I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "from before", "expected_revision": 0 }
      """
    Then the response field "updated" is false
    And the response field "revision" is 2
    And the response field "unchecked_revision" is 1
    And the response field "draft" is "second"

  # Prevents: a sent message's emptied composer taking along what another
  # device wrote in the meantime.
  Scenario: emptying is a save like any other
    Given I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "written on elsewhere" }
      """
    When I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "", "expected_revision": 0 }
      """
    Then the response field "updated" is false
    And the response field "draft" is "written on elsewhere"

  # Prevents: a client whose answer was lost fighting its own save.
  Scenario: the same draft saved again is no conflict
    Given I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "arrived", "expected_revision": 0 }
      """
    When I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "arrived", "expected_revision": 0 }
      """
    Then the response field "updated" is true
    And the response field "revision" is 1

  # Prevents: breaking callers that do not know the field.
  Scenario: a save without expected_revision goes over what is there, and counts
    Given I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "first" }
      """
    When I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "second" }
      """
    Then the response field "updated" is true
    And the response field "revision" is 2
    And the response field "unchecked_revision" is 2
    # A checked save after it leaves that number where it is.
    When I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "third", "expected_revision": 2 }
      """
    And I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.draft_revision" is 3
    And the response field "meta.draft_unchecked_revision" is 2
