# Changelog

## Unreleased

### Added

- The console can read a page of run summaries with `workflow::list-all`.
  The worker signals changes to those runs with `workflow::on-run-changed`.
  Agents still list their own chat and its sub-agents with `workflow::list`.
- **Workflows shows runs across chats.** Runs that need approval come first.
  Expand a run to see its steps or open its chat to review a request.
  If the approval check fails, the page says so and lets you try again.
  The list updates on run and approval changes. It checks once a minute
  only while the run observer is unavailable or a read failed.
  An ended run stays for a day, or up to 365 days with the setting
  `keep_runs_days`, and says until when.
  An ended run can be continued in a new chat, which starts as an unsent
  message with the run's steps and result.
