@pure
Feature: session::pin and session::unpin

  A conversation is pinned while its root session has metadata.pinned, with
  its place among the pins (the lowest position on top). Only session::pin
  and session::unpin write it, under the session's write lock and without
  bumping updated_at.

  Background:
    Given a session created with:
      """
      { "title": "Retry policy", "metadata": { "project_id": "prj_1" } }
      """
    And a session created with title "Landing page copy"
    And a session created with title "Release notes"
    And a session created with:
      """
      { "title": "Lint pass", "metadata": { "parent_session_id": "s_001", "spawned_by": "agent" } }
      """

  # Prevents: a pin moving the conversation in the list or dropping its
  # project, and a second device missing it.
  Scenario: a pin marks the root, keeps updated_at and calls once
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    And the clock advances by 500 ms
    When I call "session::pin" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is true
    And the response field "meta.metadata.pinned.at" is 1000500
    And the response field "meta.metadata.project_id" is "prj_1"
    And the response field "meta.updated_at" is 1000000
    And function "ui::meta" received 1 "session::on-meta-updated" delivery

  Scenario: pinning again changes nothing and calls nobody
    Given I call "session::pin" with:
      """
      { "session_id": "s_001" }
      """
    And an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    And the clock advances by 500 ms
    When I call "session::pin" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is false
    And the response field "meta.metadata.pinned.at" is 1000000
    And function "ui::meta" received no deliveries

  Scenario: unpinning takes the mark off, once
    Given I call "session::pin" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::unpin" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is true
    And the response field "meta.metadata.project_id" is "prj_1"
    And the response has no field "meta.metadata.pinned"
    When I call "session::unpin" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "changed" is false

  # Prevents: a pinned chat past the newest page being missed by a client.
  Scenario: the list can be asked for the pinned ones alone
    Given I call "session::pin" with:
      """
      { "session_id": "s_002" }
      """
    When I call "session::list" with:
      """
      { "pinned": true }
      """
    Then the response field "sessions" has length 1
    And the response field "sessions.0.session_id" is "s_002"
    When I call "session::list" with "{}"
    Then the response field "sessions" has length 4

  # Prevents: an unarchived conversation that has lost its pin.
  Scenario: the archive leaves the pin
    Given I call "session::pin" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::archive" with:
      """
      { "session_id": "s_001" }
      """
    And I call "session::unarchive" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.metadata.pinned.at" is 1000000

  Scenario: a sub-agent goes with its root
    When I call "session::pin" with:
      """
      { "session_id": "s_004" }
      """
    Then the call fails with code "session/invalid_request"

  Scenario: an unknown conversation is not found
    When I call "session::pin" with:
      """
      { "session_id": "s_404" }
      """
    Then the call fails with code "session/not_found"

  Scenario: one neighbour at a time
    When I call "session::pin" with:
      """
      { "session_id": "s_001", "above": "s_002", "below": "s_003" }
      """
    Then the call fails with code "session/invalid_request"
