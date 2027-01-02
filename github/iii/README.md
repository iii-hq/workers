# github, in iii

The `github` worker written in iii: the `gh` functions, the reads of the native app, webhooks for pull requests, the page of the
ADE and the native app. All function ids, fields and error codes are those of the Rust worker.

## What is not there

- **Running `gh`.** iii can not run another program yet. Every function that needs GitHub fails with `spawn_failed` until then:
  only functions that answer from what is here work. The arguments for `gh`, the reading of its answers, the limits, the
  masking of the token and the errors are written. `program` in `src/gh.iii` stands for it.
- **Webhooks.** iii lacks three things for them, and with `webhooks.enabled` on, the worker logs that the storage did not open, and
  each function for webhooks that needs it fails, as the Rust worker does without its database:
  - SQLite (`open_db` and `sql` in `src/hookstore.iii`);
  - telling one observer of `github::pr::on-event` and hearing its answer (`notify` in `src/hooks.iii`);
  - observers whose arguments come from the settings (`observe_sources` in `src/hooks.iii`).
- **Smaller pictures.** With `width`, the whole picture is answered (`smaller` in `src/media.iii`).
- A proxy of the environment for pictures and files. They are fetched directly.
- `--config <file>`, which seeds the settings, `--manifest`, and `III_GITHUB_UI_WATCH`.

## What differs

- There is no `config.yaml` that seeds the settings. The one of the Rust worker sets `webhooks.notifications` to the profile
  `agent_actionable` and `ignore_self: true`. Without it the defaults in the code count: `all` and `false`.
- The settings are read by the runtime of iii, so there is no `github::on-config-change`.
- The ids of events are made from other bytes than in Rust. After a change from one worker to the other on the same database, an
  event may be told once more.
- Past 4096 marks of what was already told, the oldest one goes. In Rust it is the one with the smallest hash.
- When a cached file was last read is kept in memory, and not on the disk. After a restart the time it was fetched counts.
- An address of a picture or a file with `..` or a backslash in it is refused.
