# Changelog

## Unreleased

### Changed

- **`github::issue::edit` assigns people in a request of its own,** so nobody who
  was assigned meanwhile is taken off. An unknown login no longer stops the rest:
  it is `not_assigned`, or `half_done` when something else was changed before.

### Added

- `was` in `github::pr::edit` and `github::issue::edit`: a new body is refused
  with `changed` when somebody else changed the old one meanwhile.
- Working on a pull request and on comments, and lists for a page: see the
  README.
