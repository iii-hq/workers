@engine
Feature: engine reactivity — real observers receive filtered events

  The full reactive loop over a LIVE engine: a consumer registers a
  function and observes a session::on-* event function with it, with
  filters on the event; a mutation then calls the event function
  (CallAction::Void, fire-and-forget), and iii delivers the event to every
  observer whose filters match it.

  This is the spec's sequence diagram (session-manager.md § Reactivity
  model) running for real — observe once, render live, no polling.

  # Prevents: the wire-level observe -> mutate -> deliver loop breaking
  # anywhere along engine routing, filtering, or delivery.
  Scenario: a streamed turn reaches filtered observers live
    Given the iii engine is reachable
    And a fresh unique marker as "M1"
    And an engine observer "R_DELTAS" of "session::on-message-updated" with filters:
      """
      {
        "input.message.role": { "$in": ["assistant"] },
        "input.session_metadata.test_run": { "$eq": "${M1}" }
      }
      """
    And an engine observer "R_STATUS" of "session::on-status-changed" with filters:
      """
      { "input.session_metadata.test_run": { "$eq": "${M1}" } }
      """
    And an engine observer "R_USER_ONLY" of "session::on-message-added" with filters:
      """
      {
        "input.message.role": { "$in": ["user"] },
        "input.session_metadata.test_run": { "$eq": "${M1}" }
      }
      """

    # -- the driver flow --
    When over the engine I call "session::create" with:
      """
      { "title": "live turn", "metadata": { "test_run": "${M1}" } }
      """
    And over the engine I alias the response field "session_id" as "S1"
    And over the engine I call "session::set-status" with:
      """
      { "session_id": "${S1}", "status": "working" }
      """
    And over the engine I call "session::append" with:
      """
      { "session_id": "${S1}",
        "message": { "role": "user", "content": [{ "type": "text", "text": "go" }], "timestamp": 1 } }
      """
    And over the engine I call "session::append" with:
      """
      { "session_id": "${S1}", "entry_id": "reply-1",
        "message": { "role": "assistant", "content": [], "stop_reason": "end",
                     "model": "m", "provider": "p", "timestamp": 2 } }
      """
    And over the engine I call "session::update-message" with:
      """
      { "session_id": "${S1}", "entry_id": "reply-1",
        "content": [{ "type": "text", "text": "It" }] }
      """
    And over the engine I call "session::update-message" with:
      """
      { "session_id": "${S1}", "entry_id": "reply-1",
        "content": [{ "type": "text", "text": "It works." }] }
      """
    And over the engine I call "session::set-status" with:
      """
      { "session_id": "${S1}", "status": "done" }
      """

    # -- assistant deltas: both updates, monotonic revisions --
    Then within 10 seconds the engine observer "R_DELTAS" receives at least 2 deliveries
    And every engine delivery to "R_DELTAS" has "session_id" = "${S1}"
    And every engine delivery to "R_DELTAS" has "entry_id" = "reply-1"
    And some engine delivery to "R_DELTAS" has "revision" = 1
    And some engine delivery to "R_DELTAS" has "revision" = 2
    And some engine delivery to "R_DELTAS" has "message.content.0.text" = "It works."

    # -- status frames: working then done --
    And within 10 seconds the engine observer "R_STATUS" receives at least 2 deliveries
    And some engine delivery to "R_STATUS" has "status" = "working"
    And some engine delivery to "R_STATUS" has "status" = "done"
    And some engine delivery to "R_STATUS" has "previous_status" = "working"

    # -- the input.message.role filter held: the assistant append never
    #    reached the user-only observer --
    And within 10 seconds the engine observer "R_USER_ONLY" receives at least 1 delivery
    And after 1 second the engine observer "R_USER_ONLY" has received exactly 1 delivery
    And every engine delivery to "R_USER_ONLY" has "message.role" = "user"

  # Prevents: a chat window that takes only the new text missing a piece or
  # the end, or still being sent the whole reply with every write.
  Scenario: a streaming reply reaches an observer as pieces, and its end whole
    Given the iii engine is reachable
    And a fresh unique marker as "M1"
    And an engine observer "R_PIECES" of "session::on-message-streamed" with filters:
      """
      { "input.session_metadata.test_run": { "$eq": "${M1}" } }
      """
    And an engine observer "R_ENDS" of "session::on-message-updated" with filters:
      """
      {
        "input.session_metadata.test_run": { "$eq": "${M1}" },
        "input.message.streaming": { "$ne": true }
      }
      """
    When over the engine I call "session::create" with:
      """
      { "metadata": { "test_run": "${M1}" } }
      """
    And over the engine I alias the response field "session_id" as "S1"
    And over the engine I call "session::append" with:
      """
      { "session_id": "${S1}", "entry_id": "reply-1",
        "message": { "role": "assistant", "content": [], "stop_reason": "end", "streaming": true,
                     "model": "m", "provider": "p", "timestamp": 1 } }
      """
    And over the engine I call "session::update-message" with:
      """
      { "session_id": "${S1}", "entry_id": "reply-1", "streaming": true,
        "content": [{ "type": "text", "text": "It " }] }
      """
    And over the engine I call "session::update-message" with:
      """
      { "session_id": "${S1}", "entry_id": "reply-1", "streaming": true,
        "content": [{ "type": "text", "text": "It works" }] }
      """
    And over the engine I call "session::update-message" with:
      """
      { "session_id": "${S1}", "entry_id": "reply-1", "stop_reason": "end",
        "content": [{ "type": "text", "text": "It works." }] }
      """
    Then within 10 seconds the engine observer "R_ENDS" receives at least 1 delivery
    And within 10 seconds the engine observer "R_PIECES" receives at least 2 deliveries
    And after 1 second the engine observer "R_PIECES" has received exactly 2 deliveries
    And some engine delivery to "R_PIECES" has "changes.0.block.text" = "It "
    And some engine delivery to "R_PIECES" has "changes.0.append" = "works"
    And after 1 second the engine observer "R_ENDS" has received exactly 1 delivery
    And every engine delivery to "R_ENDS" has "message.content.0.text" = "It works."

  # Prevents: a long result reaching a window whole as well as in brief, or
  # one of the results and messages beside it not at all.
  Scenario: a window takes the long results of one function in brief
    Given the iii engine is reachable
    And a fresh unique marker as "M1"
    And a text of 5000 characters as "LONG"
    And an engine observer "R_BRIEFS" of "session::on-result-brief" with filters:
      """
      {
        "input.session_metadata.test_run": { "$eq": "${M1}" },
        "input.message.function_id": { "$in": ["shell::exec"] }
      }
      """
    And an engine observer "R_REST" of "session::on-message-added" with filters:
      """
      {
        "input.session_metadata.test_run": { "$eq": "${M1}" },
        "input.message.function_id": { "$nin": ["shell::exec"] }
      }
      """
    When over the engine I call "session::create" with:
      """
      { "metadata": { "test_run": "${M1}" } }
      """
    And over the engine I alias the response field "session_id" as "S1"
    And over the engine I call "session::append" with:
      """
      { "session_id": "${S1}", "entry_id": "ask-1",
        "message": { "role": "user", "content": [{ "type": "text", "text": "Run it" }], "timestamp": 1 } }
      """
    And over the engine I call "session::append" with:
      """
      { "session_id": "${S1}", "entry_id": "result-1",
        "message": { "role": "function_result", "function_call_id": "c1", "function_id": "shell::exec",
                     "content": [{ "type": "text", "text": "${LONG}" }], "details": { "exit_code": 0 },
                     "is_error": false, "timestamp": 1 } }
      """
    And over the engine I call "session::append" with:
      """
      { "session_id": "${S1}", "entry_id": "result-2",
        "message": { "role": "function_result", "function_call_id": "c2", "function_id": "web::fetch",
                     "content": [{ "type": "text", "text": "${LONG}" }], "details": null,
                     "is_error": false, "timestamp": 1 } }
      """
    Then within 10 seconds the engine observer "R_BRIEFS" receives at least 1 delivery
    And within 10 seconds the engine observer "R_REST" receives at least 2 deliveries
    And after 1 second the engine observer "R_BRIEFS" has received exactly 1 delivery
    And every engine delivery to "R_BRIEFS" has "entry_id" = "result-1"
    And every engine delivery to "R_BRIEFS" has "elided" = true
    And every engine delivery to "R_BRIEFS" has "message.content" = []
    And every engine delivery to "R_BRIEFS" has "brief.details.exit_code" = 0
    And after 1 second the engine observer "R_REST" has received exactly 2 deliveries
    And some engine delivery to "R_REST" has "message.role" = "user"
    And some engine delivery to "R_REST" has "message.content.0.text" = "${LONG}"

  # Prevents: session_id-scoped observers receiving another session's
  # events when both sessions mutate concurrently.
  Scenario: a session_id-scoped observer only sees its session
    Given the iii engine is reachable
    And a fresh unique marker as "M1"
    Given over the engine I call "session::create" with:
      """
      { "metadata": { "test_run": "${M1}" } }
      """
    And over the engine I alias the response field "session_id" as "S1"
    And over the engine I call "session::create" with:
      """
      { "metadata": { "test_run": "${M1}" } }
      """
    And over the engine I alias the response field "session_id" as "S2"
    And an engine observer "R_S1" of "session::on-message-added" with filters:
      """
      { "input.session_id": { "$eq": "${S1}" } }
      """
    When over the engine I call "session::append" with:
      """
      { "session_id": "${S2}",
        "message": { "role": "user", "content": [{ "type": "text", "text": "noise" }], "timestamp": 1 } }
      """
    And over the engine I call "session::append" with:
      """
      { "session_id": "${S1}",
        "message": { "role": "user", "content": [{ "type": "text", "text": "signal" }], "timestamp": 2 } }
      """
    Then within 10 seconds the engine observer "R_S1" receives at least 1 delivery
    And after 1 second the engine observer "R_S1" has received exactly 1 delivery
    And every engine delivery to "R_S1" has "session_id" = "${S1}"
    And some engine delivery to "R_S1" has "message.content.0.text" = "signal"

  # Prevents: deletions going dark for tenancy-filtered dashboards (the
  # meta row is already gone when the event must still match).
  Scenario: a deleted session still notifies its metadata-filtered observer
    Given the iii engine is reachable
    And a fresh unique marker as "M1"
    Given over the engine I call "session::create" with:
      """
      { "metadata": { "test_run": "${M1}" } }
      """
    And over the engine I alias the response field "session_id" as "S1"
    And an engine observer "R_DEL" of "session::on-deleted" with filters:
      """
      { "input.session_metadata.test_run": { "$eq": "${M1}" } }
      """
    When over the engine I call "session::delete" with:
      """
      { "session_id": "${S1}" }
      """
    Then the engine response field "deleted" is true
    And within 10 seconds the engine observer "R_DEL" receives at least 1 delivery
    And every engine delivery to "R_DEL" has "session_id" = "${S1}"
