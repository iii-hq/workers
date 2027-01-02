# Gaps met by `openwiki`

1. Done: each wiki has an observer of its own (`apply_schedule` in `src/schedule.iii`).
2. **An answer of `http::on-request` that goes on** (server-sent events): `openwiki::http::events`. The smallest example: a function
   that answers a request gets `response: { channel_id, access_key }` and has to write a status, headers and then text into it. Now: 501.
   `mcp-server/iii/src/serving.iii` does it with its own WebSocket (`sockets.iii`, `mesh.iii`). That was not copied for a feed that is only nice to have.
3. **A setting whose default comes from the environment**, as `folder(env "NAME", "default")` has it: `OPENWIKI_MODEL` and two others.

## Faults of the original
- `lint` reads the path of a citation without a check that it stays in the clone (`lint.mjs`, `readSourceFile`). A writer agent chooses
  that path, so it learns whether a file of the machine is there, and how many lines it has.
- `runRefresh` writes back the wiki as it was before the refresh, so a schedule that was set meanwhile is lost.
- When a generation fails, the wiki keeps `generating: true` until the worker starts again, and `write-page` stays open for it. Kept.
