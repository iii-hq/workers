@pure
Feature: what the model is told beside a question stays with the question

  The harness and its hooks tell the model things beside a question: the day,
  a memory, a changed file. Such a notice stands right after the question, in
  the user role. A compaction keeps the question with it, word for word.

  Background:
    Given the router knows model "big" with context window 200000 and max output 8000
    And inline model "small" with context window 5000 and max output 500
    And the summariser returns "a summary"

  # `/compact`: the harness asks for one exchange and no token budget.
  Scenario: a forced compaction keeps the last question
    Given a user message of ~9000 tokens
    And an assistant message "r1"
    And a user message "the last question"
    And an assistant message "r2"
    When I compact the history with model "big" and options:
      """
      { "tail_turns": 1, "preserve_recent_tokens": 0 }
      """
    Then the response field "status" is "ok"
    And the response field "tail_start_index" is 2

  # Prevents: the notice kept and the question before it summarised.
  Scenario: a forced compaction keeps the last question with a notice beside it
    Given a user message of ~9000 tokens
    And an assistant message "r1"
    And a user message "the last question"
    And a user message "a notice"
    And an assistant message "r2"
    When I compact the history with model "big" and options:
      """
      { "tail_turns": 1, "preserve_recent_tokens": 0 }
      """
    Then the response field "status" is "ok"
    And the response field "tail_start_index" is 2
    And the summariser user prompt does not contain "the last question"

  Scenario: a compaction by itself keeps two exchanges
    Given a user message of ~6000 tokens
    And an assistant message "r1"
    And a user message "the question before"
    And an assistant message "r2"
    And a user message "the last question"
    And an assistant message "r3"
    When I assemble the history with model "small"
    Then the response field "applied.compacted" is true
    And the response field "applied.tail_start_index" is 2

  # Prevents: the notice counted as one of the two.
  Scenario: a compaction by itself keeps two exchanges with a notice beside the last
    Given a user message of ~6000 tokens
    And an assistant message "r1"
    And a user message "the question before"
    And an assistant message "r2"
    And a user message "the last question"
    And a user message "a notice"
    And an assistant message "r3"
    When I assemble the history with model "small"
    Then the response field "applied.compacted" is true
    And the response field "applied.tail_start_index" is 2

  # Prevents: two notices taking both places, so that even the last question
  # is summarised.
  Scenario: a compaction by itself keeps the last question with two notices beside it
    Given a user message of ~6000 tokens
    And an assistant message "r1"
    And a user message "the question before"
    And an assistant message "r2"
    And a user message "the last question"
    And a user message "a notice"
    And a user message "another notice"
    And an assistant message "r3"
    When I assemble the history with model "small"
    Then the response field "applied.compacted" is true
    And the response field "applied.tail_start_index" is 2
    And the summariser user prompt does not contain "the last question"
