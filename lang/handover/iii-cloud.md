# Gaps met in iii-cloud

1. Solved: `observer()` says who made the observer of a call.
2. **A second engine.** The original calls `cloud::*` at `wss://<host>/_iii/ws` with a bearer token, and HTTP when that fails.
   Needed: a resource `engine(setting "cloud_url")` with `call(id, args)`. Meanwhile: HTTP only.
3. **`None` as `null`.** A record leaves the field out. Needed: a mark on a type or field that writes `null`. Meanwhile: README.
   Smallest example: `type A = { x: Int? }`, `const j: Json = A { x: None }` is `{}`.
4. Solved by `misread (why) => ..`. Left: fields that start with `_` can't be let through while others are refused.
5. **HTTP is written by hand** here and in `iii-directory/iii/src/http.iii`: the same 60 lines. Needed: a client in the library.
6. **The host's name.** Only `HOSTNAME` is read, and not `/proc/sys/kernel/hostname`: no resource for one file outside the data
   folder was added for it. Without it the device is "this machine".
7. **Teams asked at the same time.** `conn.teams.map(t => of_team(t, ..))` runs one after another, because a call may sign out.
8. **An event stream as a client.** iii cloud tells deployments, health and log lines as server-sent events. Needed: a connection that
   is read line by line for as long as it is open, in the library. Smallest example: `for e in Cloud.events("/x") { .. }`. Meanwhile:
   deployments are asked for every 5 s; `alerts`, `logs::follow` and `stream::follow` are not there.
9. **`String.yaml()` is only in `/home/user/lang/iiic/target/release/iiic`**, not in `/home/user/lang/bin/iiic`. Maps of a YAML text do
   not keep the order of the file, so containers are not told in the order in which they stand there.
10. **A match on a call that throws and answers an option** (`f() ?> { Some(v) => .., None => .. }`) has to be split in two lines. The
    message says to match `Ok` and `Err`; it could say to put the call on its own line.

Needed of others:

- **The build of the pages**: `ui/dist` and `native-ui/dist` of the original are empty here.
- **shell**: nothing more so far. The run of `check` will need a process that stays, its output from a line on, and its stop.
