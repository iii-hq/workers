# Changelog

## Unreleased

### Added

- Home asks for approval each time an agent wants to stack a pull request.
- `github::pr::stack` puts an open pull request in a GitHub stack with the
  open pull requests below it. It returns the stack and which ones it added.
  Nothing is merged.
