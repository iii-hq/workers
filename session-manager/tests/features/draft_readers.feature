@pure
Feature: a draft stays a draft until it is sent

  Contract: what a person has typed or attached and not sent yet is theirs.
  A call that an agent makes reads a session without `draft` and
  `draft_attachments`, and the files parked with the draft are not there for
  it, by their session or by their id. Everybody else reads them, so the
  console restores the composer. Once a message holds the file, it is part of
  the history like any other.

  Background:
    Given a bare session
    And I call "session::put-attachment" with:
      """
      { "session_id": "s_001", "name": "sent.txt", "mime": "text/plain", "data": "eHl6" }
      """
    And I call "session::append" with:
      """
      { "session_id": "s_001", "message": { "role": "user", "timestamp": 1, "content": [
        { "type": "file", "attachment_id": "a_001", "name": "sent.txt", "mime": "text/plain", "size": 3 }
      ] } }
      """
    And I call "session::put-attachment" with:
      """
      { "session_id": "s_001", "name": "unsent.txt", "mime": "text/plain", "data": "aGVsbG8=" }
      """
    And I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "half-typed thought", "attachment_ids": ["a_001", "a_002"] }
      """

  Scenario: session::get tells an agent nothing of the draft
    When an agent calls "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.session_id" is "s_001"
    And the response has no field "meta.draft"
    And the response has no field "meta.draft_attachments"
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.draft" is "half-typed thought"
    And the response field "meta.draft_attachments" has length 2

  Scenario: session::list tells an agent nothing of the draft
    When an agent calls "session::list" with:
      """
      {}
      """
    Then the response field "sessions.0.session_id" is "s_001"
    And the response has no field "sessions.0.draft"
    And the response has no field "sessions.0.draft_attachments"
    When I call "session::list" with:
      """
      {}
      """
    Then the response field "sessions.0.draft" is "half-typed thought"

  # A policy can allow an agent the writes, which answer with the record too.
  Scenario Outline: a write that answers with the record leaves the draft out
    When an agent calls "<function>" with:
      """
      <payload>
      """
    Then the call succeeds
    And the response field "meta.session_id" is "s_001"
    And the response has no field "meta.draft"
    And the response has no field "meta.draft_attachments"

    Examples:
      | function             | payload                                          |
      | session::ensure      | { "session_id": "s_001" }                        |
      | session::set-meta    | { "session_id": "s_001", "title": "renamed" }    |
      | session::patch-meta  | { "session_id": "s_001", "title": "renamed" }    |
      | session::set-harness | { "session_id": "s_001", "harness": "codex" }    |
      | session::archive     | { "session_id": "s_001" }                        |
      | session::unarchive   | { "session_id": "s_001" }                        |

  Scenario: session::list-attachments lists an agent the sent files
    When an agent calls "session::list-attachments" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "attachments" has length 1
    And the response field "attachments.0.attachment_id" is "a_001"
    When I call "session::list-attachments" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "attachments" has length 2

  Scenario: session::get-attachment gives an agent no unsent file
    When an agent calls "session::get-attachment" with:
      """
      { "session_id": "s_001", "attachment_id": "a_002" }
      """
    Then the response is null
    When an agent calls "session::get-attachment" with:
      """
      { "session_id": "s_001", "attachment_id": "a_002", "include_data": false }
      """
    Then the response is null
    When an agent calls "session::get-attachment" with:
      """
      { "session_id": "s_001", "attachment_id": "a_001" }
      """
    Then the response field "data" is "eHl6"
    When I call "session::get-attachment" with:
      """
      { "session_id": "s_001", "attachment_id": "a_002" }
      """
    Then the response field "data" is "aGVsbG8="

  Scenario: an agent gets no piece of an unsent file either, also of one sent in parts
    When I call "session::upload-start" with:
      """
      { "session_id": "s_001", "name": "parts.txt", "mime": "text/plain", "size": 5 }
      """
    And I call "session::upload-chunk" with:
      """
      { "session_id": "s_001", "upload_id": "u_001", "offset": 0, "data": "aGVsbG8=" }
      """
    And I call "session::upload-finish" with:
      """
      { "session_id": "s_001", "upload_id": "u_001" }
      """
    Then the response field "attachment.attachment_id" is "a_003"
    When I call "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "half-typed thought", "attachment_ids": ["a_002", "a_003"] }
      """
    And an agent calls "session::get-attachment" with:
      """
      { "session_id": "s_001", "attachment_id": "a_002", "offset": 0, "length": 2 }
      """
    Then the response is null
    When an agent calls "session::get-attachment" with:
      """
      { "session_id": "s_001", "attachment_id": "a_003", "offset": 3 }
      """
    Then the response is null
    When an agent calls "session::read-attachment" with:
      """
      { "attachment_id": "a_003", "offset": 1 }
      """
    Then the response is null
    When I call "session::get-attachment" with:
      """
      { "session_id": "s_001", "attachment_id": "a_003", "offset": 3 }
      """
    Then the response field "data" is "bG8="

  Scenario: session::read-attachment gives an agent no unsent file, by its id alone either
    When an agent calls "session::read-attachment" with:
      """
      { "attachment_id": "a_002" }
      """
    Then the response is null
    When an agent calls "session::read-attachment" with:
      """
      { "session_id": "s_001", "attachment_id": "a_002" }
      """
    Then the response is null
    When an agent calls "session::read-attachment" with:
      """
      { "attachment_id": "a_001" }
      """
    Then the response field "text" is "xyz"
    When I call "session::read-attachment" with:
      """
      { "attachment_id": "a_002" }
      """
    Then the response field "text" is "hello"

  Scenario: the @attachment mentions name an agent no unsent file
    When an agent calls "session::attachments::mention::search" with:
      """
      { "query": "", "context": { "session_id": "s_001" } }
      """
    Then the response field "items" has length 1
    And the response field "items.0.id" is "a_001"
    When an agent calls "session::attachments::mention::get" with:
      """
      { "id": "a_002" }
      """
    Then the response is null
    When I call "session::attachments::mention::search" with:
      """
      { "query": "", "context": { "session_id": "s_001" } }
      """
    Then the response field "items" has length 2
    When I call "session::attachments::mention::get" with:
      """
      { "id": "a_002" }
      """
    Then the response field "label" is "unsent.txt"

  Scenario: an agent can neither replace the draft nor let go of its files
    When an agent calls "session::set-draft" with:
      """
      { "session_id": "s_001", "draft": "something else", "attachment_ids": [] }
      """
    Then the call fails with code "session/invalid_request"
    When an agent calls "session::delete-attachment" with:
      """
      { "session_id": "s_001", "attachment_id": "a_002" }
      """
    Then the response field "deleted" is false
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.draft" is "half-typed thought"
    And the response field "meta.draft_attachments" has length 2

  # The message holds the file before the composer has let go of it.
  Scenario: once sent, the file is an agent's to read
    Given I call "session::append" with:
      """
      { "session_id": "s_001", "message": { "role": "user", "timestamp": 2, "content": [
        { "type": "file", "attachment_id": "a_002", "name": "unsent.txt", "mime": "text/plain", "size": 5 }
      ] } }
      """
    When an agent calls "session::read-attachment" with:
      """
      { "attachment_id": "a_002" }
      """
    Then the response field "text" is "hello"
    When an agent calls "session::list-attachments" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "attachments" has length 2
