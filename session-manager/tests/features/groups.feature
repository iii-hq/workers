@pure
Feature: session::groups

  A chat group is a label on root conversations, whatever their project.
  Every member carries it whole (metadata.chat_group), so a group ends with
  its last member. Only the session::groups functions write it, without
  bumping updated_at.

  Background:
    Given a session created with:
      """
      { "title": "Retry policy", "metadata": { "project_id": "prj_1" } }
      """
    And a session created with:
      """
      { "title": "Lint pass", "metadata": { "parent_session_id": "s_001", "spawned_by": "agent" } }
      """
    And a session created with title "Landing page copy"
    And a session created with title "Release notes"

  Scenario: a new group is on its conversations and in the list
    Given an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    And the clock advances by 500 ms
    When I call "session::groups::save" with:
      """
      { "name": " This week ", "session_ids": ["s_001", "s_003", "s_404", "s_001"] }
      """
    Then the response field "group.name" is "This week"
    And the response field "group.revision" is 1
    And the response field "missing" is ["s_404"]
    And function "ui::meta" received 2 "session::on-meta-updated" deliveries
    And delivery 0 to "ui::meta" has "metadata.chat_group.name" = "This week"
    When I call "session::groups::list" with "{}"
    Then the response field "groups" has length 1
    And the response field "groups.0.session_ids" has length 2
    When I call "session::get" with:
      """
      { "session_id": "s_001" }
      """
    Then the response field "meta.metadata.project_id" is "prj_1"
    And the response field "meta.updated_at" is 1000000
    When I call "session::list" with:
      """
      { "grouped": true }
      """
    Then the response field "sessions" has length 2

  # Prevents: a rename that reaches only the conversation it was made on.
  Scenario: a change reaches every member, archived ones too
    Given I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    And I call "session::archive" with:
      """
      { "session_id": "s_003" }
      """
    When I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "Next week", "revision": 1 }
      """
    Then the response field "group.revision" is 2
    And the response has no field "group.icon"
    When I call "session::get" with:
      """
      { "session_id": "s_003" }
      """
    Then the response field "meta.metadata.chat_group.name" is "Next week"

  # Prevents: two devices overwriting each other without a word.
  Scenario: a change based on an old revision is refused and changes nothing
    Given I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    And I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "Next week", "revision": 1 }
      """
    When I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "Last week", "revision": 1 }
      """
    Then the call fails with code "session/conflict"
    When I call "session::groups::list" with "{}"
    Then the response field "groups.0.name" is "Next week"

  # Prevents: saving the same thing twice waking every client.
  Scenario: saving what is there already calls nobody
    Given I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    And an observer "b1" of "session::on-meta-updated" delivering to "ui::meta"
    When I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001"] }
      """
    Then the response field "group.revision" is 1
    And function "ui::meta" received no deliveries

  Scenario: a conversation is in one group, and an empty group is gone
    Given I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    And I call "session::groups::save" with:
      """
      { "group_id": "later", "name": "Later", "session_ids": ["s_004"] }
      """
    When I call "session::groups::assign" with:
      """
      { "session_ids": ["s_004"], "group_id": "week" }
      """
    Then the response field "moved" is ["s_004"]
    When I call "session::groups::list" with "{}"
    Then the response field "groups" has length 1
    And the response field "groups.0.session_ids" has length 3
    When I call "session::groups::assign" with:
      """
      { "session_ids": ["s_004"], "group_id": "later" }
      """
    Then the call fails with code "session/not_found"
    When I call "session::groups::assign" with:
      """
      { "session_ids": ["s_001", "s_003", "s_004"] }
      """
    Then the response field "moved" has length 3
    When I call "session::groups::list" with "{}"
    Then the response field "groups" has length 0

  # Prevents: an undo that brings the name back but not the group.
  Scenario: a deleted group comes back whole with what delete answered
    Given I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    When I call "session::groups::delete" with:
      """
      { "group_id": "week" }
      """
    Then the response field "session_ids" has length 2
    And the response field "group.icon" is "TW"
    When I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    Then the response field "group.id" is "week"
    And the response field "group.color" is "blue"
    When I call "session::groups::list" with "{}"
    Then the response field "groups.0.session_ids" has length 2

  Scenario: groups are listed by place, and a new one goes on top
    Given I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    And I call "session::groups::save" with:
      """
      { "group_id": "later", "name": "Later", "session_ids": ["s_004"] }
      """
    When I call "session::groups::list" with "{}"
    Then the response field "groups.0.id" is "later"
    When I call "session::groups::save" with:
      """
      { "group_id": "later", "name": "Later", "position": 7.5 }
      """
    And I call "session::groups::list" with "{}"
    Then the response field "groups.0.id" is "week"
    And the response field "groups.1.position" is 7.5

  Scenario Outline: what can't be a group is refused
    Given I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    When I call "session::groups::save" with:
      """
      <request>
      """
    Then the call fails with code "session/invalid_request"

    Examples:
      | request                                                          |
      | { "name": "THIS WEEK", "session_ids": ["s_004"] }                |
      | { "name": "Empty" }                                              |
      | { "name": " ", "session_ids": ["s_004"] }                        |
      | { "name": "Child", "session_ids": ["s_004", "s_002"] }           |
      | { "group_id": "a/b", "name": "Path", "session_ids": ["s_004"] }  |

  Scenario: a fork joins its source's group, awake
    Given a user message "first" appended to "s_001"
    And I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    And I call "session::snooze" with:
      """
      { "session_id": "s_001" }
      """
    When I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_001" }
      """
    Then the response field "meta.metadata.chat_group.id" is "week"
    And the response has no field "meta.metadata.snoozed"

  # Prevents: a side chat that holds a group nobody can take it out of. It is
  # made by a fork, which joins its source's group.
  Scenario: a side chat is in no group
    Given a user message "first" appended to "s_001"
    And I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    And I call "session::fork" with:
      """
      { "session_id": "s_001", "entry_id": "e_001" }
      """
    When I call "session::patch-meta" with:
      """
      { "session_id": "s_005", "set": { "side_chat_of": "s_001" } }
      """
    Then the response field "meta.metadata.side_chat_of" is "s_001"
    And the response has no field "meta.metadata.chat_group"
    When I call "session::list" with:
      """
      { "grouped": true }
      """
    Then the response field "sessions" has length 2
    When I call "session::groups::delete" with:
      """
      { "group_id": "week" }
      """
    Then the response field "session_ids" has length 2
    When I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    Then the call succeeds
    When I call "session::groups::assign" with:
      """
      { "session_ids": ["s_001", "s_003"] }
      """
    And I call "session::groups::list" with "{}"
    Then the response field "groups" has length 0

  Scenario: a conversation that becomes a side chat leaves its group
    Given I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    When I call "session::set-meta" with:
      """
      { "session_id": "s_003", "metadata": { "side_chat_of": "s_001" } }
      """
    Then the response has no field "meta.metadata.chat_group"

  Scenario: no other function writes the group
    Given I call "session::groups::save" with:
      """
      { "group_id": "week", "name": "This week", "icon": "TW", "color": "blue", "session_ids": ["s_001", "s_003"] }
      """
    When I call "session::patch-meta" with:
      """
      { "session_id": "s_004", "set": { "chat_group": { "id": "week" } } }
      """
    Then the call fails with code "session/invalid_request"
    When I call "session::set-meta" with:
      """
      { "session_id": "s_001", "metadata": {} }
      """
    Then the response field "meta.metadata.chat_group.id" is "week"
