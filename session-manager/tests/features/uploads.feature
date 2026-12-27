@pure
Feature: uploads in parts — attachments too large for one message

  Contract: `session::upload-start` opens an upload and reserves the name
  the file will have; `session::upload-chunk` sends its bytes in order, each
  chunk at the `received` last answered; `session::upload-finish` makes it an
  attachment and answers exactly what `session::put-attachment` does. Until
  then nothing shows it as an attachment. The bytes wait on disk, so
  `session::upload-status` says where to go on after a dropped connection or
  a worker restart.

  Background:
    Given a bare session

  # Prevents: a large file being attached any other way than a small one —
  # every client embeds the block it is given and reads by attachment id.
  Scenario: a file sent in parts becomes an attachment like any other
    Given an observer "b1" of "session::on-message-added" delivering to "obs::all"
    And an observer "b2" of "session::on-meta-updated" delivering to "obs::all"
    When I call "session::upload-start" with:
      """
      { "session_id": "s_001", "name": "hello.txt", "mime": "text/plain", "size": 5 }
      """
    Then the call succeeds
    And the response field "upload_id" is "u_001"
    And the response field "name" is "hello.txt"
    And the response field "chunk_bytes" is 8388608
    And the response field "received" is 0
    And the response field "expires_at" is 87400000
    Given the clock advances by 300 ms
    When I call "session::upload-chunk" with:
      """
      { "session_id": "s_001", "upload_id": "u_001", "offset": 0, "data": "aGVs" }
      """
    Then the response field "received" is 3
    And the response field "expires_at" is 87400300
    When I call "session::upload-finish" with:
      """
      { "session_id": "s_001", "upload_id": "u_001" }
      """
    Then the call fails with code "session/upload_incomplete"
    When I call "session::list-attachments" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "attachments" has length 0
    When I call "session::upload-chunk" with:
      """
      { "session_id": "s_001", "upload_id": "u_001", "offset": 3, "data": "bG8=" }
      """
    Then the response field "received" is 5
    When I call "session::upload-finish" with:
      """
      { "session_id": "s_001", "upload_id": "u_001",
        "sha256": "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824" }
      """
    Then the call succeeds
    And the response field "attachment.attachment_id" is "a_001"
    And the response field "attachment.session_id" is "s_001"
    And the response field "attachment.name" is "hello.txt"
    And the response field "attachment.mime" is "text/plain"
    And the response field "attachment.size" is 5
    And the response field "attachment.sha256" is "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
    And the response field "attachment.created_at" is 1000300
    And the response field "block.type" is "file"
    And the response field "block.attachment_id" is "a_001"
    And the response field "block.name" is "hello.txt"
    And the response field "block.size" is 5
    And function "obs::all" received no deliveries
    When I call "session::get-attachment" with:
      """
      { "session_id": "s_001", "attachment_id": "a_001" }
      """
    Then the response field "data" is "aGVsbG8="

  # Prevents: a nightly worker update throwing away the 180 MB already sent.
  Scenario: an upload goes on after a worker restart
    Given I call "session::upload-start" with:
      """
      { "session_id": "s_001", "name": "hello.txt", "mime": "text/plain", "size": 5 }
      """
    And I call "session::upload-chunk" with:
      """
      { "session_id": "s_001", "upload_id": "u_001", "offset": 0, "data": "aGVs" }
      """
    When the worker restarts with the same data directory
    And I call "session::upload-status" with:
      """
      { "session_id": "s_001", "upload_id": "u_001" }
      """
    Then the response field "received" is 3
    When I call "session::upload-chunk" with:
      """
      { "session_id": "s_001", "upload_id": "u_001", "offset": 0, "data": "aGVsbG8=" }
      """
    Then the call fails with code "session/upload_offset_mismatch"
    When I call "session::upload-chunk" with:
      """
      { "session_id": "s_001", "upload_id": "u_001", "offset": 3, "data": "bG8=" }
      """
    And I call "session::upload-finish" with:
      """
      { "session_id": "s_001", "upload_id": "u_001" }
      """
    Then the response field "attachment.sha256" is "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"

  # Prevents: a start whose answer was lost holding `hello.txt` for a day, and
  # the one sent again making `hello-2.txt`.
  Scenario: a start sent again with its client_key answers the same upload
    Given I call "session::upload-start" with:
      """
      { "session_id": "s_001", "name": "hello.txt", "mime": "text/plain", "size": 5,
        "client_key": "pick-1" }
      """
    And I call "session::upload-chunk" with:
      """
      { "session_id": "s_001", "upload_id": "u_001", "offset": 0, "data": "aGVs" }
      """
    When the worker restarts with the same data directory
    And I call "session::upload-start" with:
      """
      { "session_id": "s_001", "name": "hello.txt", "mime": "text/plain", "size": 5,
        "client_key": "pick-1" }
      """
    Then the response field "upload_id" is "u_001"
    And the response field "name" is "hello.txt"
    And the response field "received" is 3
    When I call "session::upload-start" with:
      """
      { "session_id": "s_001", "name": "other.txt", "mime": "text/plain", "size": 5,
        "client_key": "pick-1" }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::upload-chunk" with:
      """
      { "session_id": "s_001", "upload_id": "u_001", "offset": 3, "data": "bG8=" }
      """
    And I call "session::upload-finish" with:
      """
      { "session_id": "s_001", "upload_id": "u_001" }
      """
    Then the call succeeds
    # Its finish may have been lost too: the key still leads to the file.
    When I call "session::upload-start" with:
      """
      { "session_id": "s_001", "name": "hello.txt", "mime": "text/plain", "size": 5,
        "client_key": "pick-1" }
      """
    Then the response field "upload_id" is "u_001"
    And the response field "received" is 5
    When I call "session::list-attachments" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "attachments" has length 1

  # Prevents: a file given up staying on disk, or in the way of its name.
  Scenario: an aborted upload is gone
    Given I call "session::upload-start" with:
      """
      { "session_id": "s_001", "name": "hello.txt", "mime": "text/plain", "size": 5 }
      """
    When I call "session::upload-abort" with:
      """
      { "session_id": "s_001", "upload_id": "u_001" }
      """
    Then the response field "aborted" is true
    When I call "session::upload-abort" with:
      """
      { "session_id": "s_001", "upload_id": "u_001" }
      """
    Then the response field "aborted" is false
    When I call "session::upload-chunk" with:
      """
      { "session_id": "s_001", "upload_id": "u_001", "offset": 0, "data": "aGVs" }
      """
    Then the call fails with code "session/upload_not_found"
    When I call "session::upload-start" with:
      """
      { "session_id": "s_001", "name": "hello.txt", "mime": "text/plain", "size": 5 }
      """
    Then the response field "name" is "hello.txt"

  # Prevents: a file nobody will accept being sent before it is refused.
  Scenario: a file over the configured limit is refused before its bytes
    When I call "session::upload-start" with:
      """
      { "session_id": "s_001", "name": "disk.img", "mime": "", "size": 209715201 }
      """
    Then the call fails with code "session/attachment_too_large"
    When I call "session::upload-start" with:
      """
      { "session_id": "s_001", "name": "disk.img", "mime": "", "size": 209715200 }
      """
    Then the call succeeds
