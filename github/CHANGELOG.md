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

### Added

- `was` in `github::pr::edit` and `github::issue::edit`: a new body is refused
  with `changed` when somebody else changed the old one meanwhile.
- Working on a pull request and on comments, reading files and commits, and
  lists for a page: see the README.
- Watch a pull request or issue without setting up webhooks.
- `watch`, `unwatch` and `watch-status` return a `title` such as `acme/shop#12`
  for both pull requests and issues.
- `github::pr::merge` takes `without_agent_credits` to leave agent credit lines
  out of merge and squash commits, including auto-merge. By default it follows
  the repository setting.
