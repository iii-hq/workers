# github, in iii

The `github` worker written in iii: the `gh` functions, the reads of the native app, webhooks for pull requests, the page of the
ADE and the native app. All function ids, fields and error codes are those of the Rust worker.

## What is not there

- **Webhooks do not arrive yet.** The store, the jobs and the telling of subscribers are there, but iii can not yet observe a
  function with arguments from the settings (`observe_sources` in `src/hooks.iii`): no route, queue, tunnel or clock calls this
  worker. With `webhooks.enabled` on, the worker logs it, and `watch-status` has it as the last error.
- **Smaller pictures.** With `width`, the whole picture is answered (`smaller` in `src/media.iii`).
- A proxy of the environment for pictures and files. They are fetched directly.
- `--config <file>`, which seeds the settings, `--manifest`, and `III_GITHUB_UI_WATCH`.

## What differs

- `gh` runs in the `shell` worker (`shell::program::run`, which nobody can observe), with the limits of its settings: its longest
  time, and the most output that it keeps. An answer over that is an error that says it is too big.
- **The webhook store is a connection `github-webhooks` of the `database` worker**, and whoever may observe that worker sees its
  rows: the events of watched repositories. The keys of the webhooks are not in them: they are in files for this user alone, in
  `data/github-webhooks/keys`. At the first start the keys of a store of the Rust worker move there, so the Rust worker can not
  use that store afterwards. The worker does not set `synchronous` and `journal_mode`: those of the `database` worker count.
  The lock against a second process is always `data/github-webhooks/store.lock`, also with another `storage_path`, and the
  folder of another path has to be there.
- This store has not run with a real database yet.
- There is no `config.yaml` that seeds the settings. The one of the Rust worker sets `webhooks.notifications` to the profile
  `agent_actionable` and `ignore_self: true`. Without it the defaults in the code count: `all` and `false`.
- The settings are read by the runtime of iii, so there is no `github::on-config-change`.
- The ids of events are made from other bytes than in Rust. After a change from one worker to the other on the same database, an
  event may be told once more.
- Past 4096 marks of what was already told, the oldest one goes. In Rust it is the one with the smallest hash.
- When a cached file was last read is kept in memory, and not on the disk. After a restart the time it was fetched counts.
- An address of a picture or a file with `..` or a backslash in it is refused.
