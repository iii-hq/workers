# Changelog

## Unreleased

### Changed

- **`github::pr::merge` needs `head_sha`,** the commit you have read. Until now a
  call without it merged whatever had been pushed last. Now it is refused with
  `head_needed`, and the message names the newest commit: look at it, then call
  again with it. With a newer commit than the one you name nothing is merged
  (`head_moved`), as before.
- **`github::pr::merge` can be refused with `merge_unknown`,** while GitHub is
  still working out whether the pull request can go in. Try again in a moment.
- **A write that GitHub never answered has the code `unavailable`,** or `timeout`
  when `gh` ran out of time, and says that it may have happened. When only the
  look before it got no answer, nothing was sent and the code is `offline`. Until
  now only a timeout had a code, `timeout`, also when it was the look.
- **`github::issue::edit` assigns people in a request of its own,** so nobody who
  was assigned meanwhile is taken off. An unknown login no longer stops the rest:
  it is `not_assigned`, or `half_done` when something else was changed before.
- **`github::pr::files` fails with `head_moved` or `base_moved`** when somebody
  pushes while more than one page is read (100 files or more). Past 300 files it
  answers `next`.
- **`github::pr::review` takes `on` in a comment** in place of `path` and `line`.
  With neither, the comment is refused with `invalid_comment`, and an `on`
  without its `version` with `version_needed`.
- **`webhooks.max_watch_days` is 90 by default, and can be up to 90.** Until now a
  watch lasted 30 days at most, because of the tunnel, which only webhooks use.
  With webhooks a pull request is still watched for 30 days at most. A
  configuration that is stored with 30 keeps that.
- **A new watch of what is done already tells no event.** The answer to
  `github::pr::watch` or `github::issue::watch` says `completed`, and until now the
  last event followed and said it again. Who observes every watch, beside one that
  names this one, is still told.
- **Two checks of one name no longer hide each other** in the lists and in what
  is said of a pull request, when they are of two apps, or of two workflows of one
  name. Until now only the later one counted, so one that failed could look green.

### Added

- `was` in `github::pr::edit` and `github::issue::edit`: a new body is refused
  with `changed` when somebody else changed the old one meanwhile.
- `watch_id` in `github::pr::merge`: your own watch of the pull request ends with
  the merge and tells no event about it. What it had found and nobody was told is
  in the answer.
- `github::pr::stack` puts an open pull request in a GitHub stack with the
  open pull requests below it. It returns the stack and which ones it added.
  Nothing is merged, and Home asks each time an agent wants it.
- Working on a pull request and on comments, reading files and commits, and
  lists for a page: see the README.
- `job_id` in `github::run::failed-log` and `github::run::rerun`, in place of
  `run_id`: one job by its number, never by its name. Its log is there while
  other jobs of the run go on.
- A page needs no timer: `github::items::on-change` takes the items somebody has
  open as `ids`, reads them again when they are due and tells when one changed.
  It looks at lists at their own pace, and tells when GitHub answers again.
  `github::items::sources` says so in `watches`.
- Watch a pull request or issue without setting up webhooks.
- `watch`, `unwatch` and `watch-status` return a `title` such as `acme/shop#12`
  for both pull requests and issues.
- `github::pr::merge` takes `without_agent_credits` to leave agent credit lines
  out of merge and squash commits, including auto-merge. By default it follows
  the repository setting.
