# hermes

1. Reading the SQLite file of another program. The worker `database` was not looked at for this. Meanwhile the program `sqlite3`
   (`latest_usage` in `src/cli.iii`), and no usage where it is missing.
2. `observe(..)` while running is used for the route of `inbound_api_path` (`open_route` in `src/run.iii`).

Looks like a fault in the original: what a turn cost is the newest row of all sessions, so two sessions at once can get each other's.
