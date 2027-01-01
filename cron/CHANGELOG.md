# Changelog

## Unreleased

### Changed

- Cron checks a run's chat when a turn starts or ends. If nothing comes,
  it checks less often as it waits. Even a run shorter than five seconds
  gets a chance to see its agent finish.
