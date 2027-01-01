# state-blood

> **Never use it on original data. Use test data or a copy of a real data folder.**
> **Never run two workers on one data folder at the same time**, of any kind. Each one writes whole
> scopes, and removes what the other one wrote.
>
> The one exception for original data is [SWAP.md](SWAP.md): a local project, with the agreement of its owner,
> and a backup before each switch.

Experiment: the iii `state` worker written in [Blood](https://blood-lang.org/) 0.0.19, to see how the
language does on a real worker. **Not for production.**

It is a copy of `state` 0.23.0 without the Redis adapter and without telemetry. What `state` got after that
version is not here: see [SWAP.md](SWAP.md#before-you-start). It has the same:

- functions: `state::set`, `state::get`, `state::delete`, `state::update`, `state::list`,
  `state::list_keys`, `state::list_groups`, `state::compare-and-set`, `state::barrier` and
  `state::claim-namespace`
- private namespaces, with their `<name>::state::get`, `list` and `compare-and-set`
- events: observers watch `state::on-changed`
- configuration entry, and live changes of it
- page in the iii console
- files on disk

One can replace the other on the same folder.

## Build

Needs Linux, Clang 16 or later, Node and pnpm.

```bash
curl -fsSLO https://github.com/anomalyco/blood/raw/v0.0.19/tools/install/install.sh
sh install.sh --version 0.0.19 --no-default   # installs to ~/.blood only
export BLOOD=~/.blood/toolchains/v0.0.19/blood

cd state-blood
node tools/build-ui.mjs                       # builds the console page from ../state/ui
mkdir -p dist
$BLOOD build --release state_blood.main -o dist/state-blood
```

`tools/build-ui.mjs` writes `src/ui_assets.blood`, which git ignores. Without this file, no Blood
command compiles. Run the script in each new checkout, before the first Blood command. Run it again
after each change in `state/ui`: the build does not see that the file is old.

## Run

**Test data or a copy only, and one worker per data folder.** This command uses the configuration
entry `state` and its data folder, `data/state` by default.

```bash
dist/state-blood --url ws://127.0.0.1:49134
```

| Option | Default | Meaning |
|---|---|---|
| `--url` | `III_URL`, then `ws://127.0.0.1:49134` | Engine address, `ws://` or `wss://` |
| `--config` | none | YAML file with settings. The engine stores them only when it has none for this worker |
| `--manifest` | | Print what this worker is, as JSON, and exit |

| Variable | Default | Meaning |
|---|---|---|
| `III_NAMESPACE` | none | Namespace of the functions |
| `III_WORKER_NAME` | `state` | Name of the worker |
| `III_TOKEN` | none | Sent to the engine as a bearer token |
| `III_ISOLATION` | none | Kind of isolation, told to the engine |
| `III_CONFIG_NAME` | `state` | Name of the configuration entry |
| `III_COMPOSE_DIR` | current folder | Base of a relative data folder |
| `III_STATE_UI_WATCH` | off | Reload the console page from a build folder. `1` or `true` means `ui/dist` |

The settings are in the configuration entry, as for `state`:

| Setting | Default | Meaning |
|---|---|---|
| `adapter.name` | `kv` | `redis` stops the start |
| `adapter.config.store_method` | `file_based` | `in_memory` keeps nothing on disk |
| `adapter.config.file_path` | `data/state` | One `.bin` file per scope |
| `save_interval_ms` | `5000` | Time between saves, 100 to 3600000. Also `adapter.config.save_interval_ms` |
| `events_enabled` | `true` | Call `state::on-changed` after each write |
| `max_value_bytes` | no limit | Largest value that `state::set` takes |

The worker also saves on Ctrl+C and SIGTERM. A crash or `kill -9` loses the changes since the last
save, as in `state`. A private `compare-and-set` with `durable: true` gets its
reply only after the save.

The exit code is 0 after a stop. It is 1 when the last save fails, when the start fails, and when the
engine refuses the worker, for example because the name is taken.

The engine must be release 0.26 or later, as for `state`: it announces `observe.v1` and `observe.v2`.
We tested with 0.28.1-rc.2. With an engine that does not announce them (0.24), each claim fails with
`UNKNOWN_CALLER`, nobody gets events, and the log does not say why. Release 0.25 announces only
`observe.v1`; we did not test it.

### A file that does not load

The data folder must hold only files of this worker: another file with the ending `.bin` can get a new name
at the start.

| File in the data folder | What the start does |
|---|---|
| `<scope>.bin` that cannot be read: no permission, disk error, link to nothing | It fails with exit code 1. The log names the file and the cause |
| `<scope>.bin` with damaged content | It renames the file to `<scope>.bin.unreadable`, and the scope starts empty. The log gives both names and the cause |
| `__state_private_namespaces.bin`, damaged or with a folder in its place | It fails with exit code 1 and renames nothing |
| `*.bin` that is a folder or a named pipe, or whose name is not the name of a scope | It skips it, with a line in the log |

If `<scope>.bin.unreadable` exists, the new name ends in `.unreadable.2`, then `.3`: no file is
replaced. If the file cannot be renamed, the start fails with exit code 1.

To get the data back, stop the worker, repair the file and give it its old name. This replaces what was
written to the scope after the start.

### Replace `state`

In a local project that `iii compose` starts, follow [SWAP.md](SWAP.md): it switches in both directions, and
copies the data first. By hand:

**Test data or a copy only, and one worker per data folder.**

1. Stop `state`. The engine must not run its built-in `iii-state` worker: `state-blood` then does not
   start.
2. Copy the data folder. The copy is your backup: `state-blood` uses the folder of the entry.
3. Start `state-blood` with the same `III_*` variables, from the same folder.

It then reads the same configuration entry and the same files. To go back, do the same in reverse.

### Run beside `state`

Give it its own namespace, configuration entry and data folder:

```bash
cat > dist/state-blood.yaml <<'EOF'
adapter:
  name: kv
  config:
    file_path: ./data/state-blood
EOF
III_NAMESPACE=blood III_CONFIG_NAME=state-blood dist/state-blood --config dist/state-blood.yaml
```

Call the functions with the namespace `blood`. If the entry `state-blood` already has settings, the
engine keeps them and does not use the file.

Each worker offers its console page in its own namespace, so a console in `default` gets the page of
`state` and not the page of `state-blood`.

## Test

```bash
node tools/build-ui.mjs                       # once, see Build
$BLOOD test                                   # unit tests

# tests against a real engine and the Rust worker
mkdir -p dist && $BLOOD build --release state_blood.main -o dist/state-blood
cargo build --release --manifest-path ../state/Cargo.toml   # needs pnpm: it also builds state/ui
cd parity && npm install && npm test
node --test --test-name-pattern='serves set and get' live.test.mjs   # one test
```

`npm test` runs three files: `live.test.mjs` (the worker with an engine), `files.test.mjs` (files that are
damaged, or that cannot be read or saved) and `parity.test.mjs` (the same calls to both workers).

The tests start their own engine (`iii` on the `PATH`, or `III_BIN`) on a free port, with temporary
directories. They do not use port 49134. `STATE_BLOOD_BIN` and `STATE_RUST_BIN` replace the two
worker binaries. We ran them with Node 24.

## Layout

| File | Role |
|---|---|
| `src/main.blood` | Options, signals and the main loop: answer, save, reconnect |
| `src/boot.blood` | The start: configuration, data folder, manifest |
| `src/reload.blood`, `src/config.blood` | Live changes of the settings; the settings and their schema |
| `src/session.blood` | The engine connection. Knows the protocol, nothing about state |
| `src/conn.blood` | One WebSocket, which can send a message in parts |
| `src/wire.blood` | Protocol messages as text |
| `src/calls.blood` | Calls to the engine that wait for an answer |
| `src/specs.blood` | What the engine shows about each function |
| `src/input.blood` | Reads function input, with the error texts of the Rust worker |
| `src/handlers.blood` | What each function does |
| `src/store.blood` | Scopes in memory |
| `src/update_ops.blood` | The operations of `state::update` |
| `src/barrier.blood` | `state::barrier` |
| `src/claims.blood` | Private namespaces |
| `src/observers.blood` | Who watches `state::on-changed` |
| `src/saver.blood` | What to save and when; the second thread writes the files |
| `src/disk.blood`, `src/rkyv.blood` | File names and file format |
| `src/canon.blood` | JSON in the form serde_json gives it |
| `src/ui.blood`, `src/page.blood` | The console page |
| `src/marker.blood` | The file that `iii ps` reads |
| `tools/build-ui.mjs` | Builds the console page into `src/ui_assets.blood` |
| `tools/swap.sh` | The commands of [SWAP.md](SWAP.md) |

## What differs from `state`

### Safer on purpose

- If the data folder exists but cannot be read, the start fails. `state` starts empty.
- If a file of a scope cannot be read, the start fails. If it is damaged, it gets another name, see
  [above](#a-file-that-does-not-load). `state` skips the file, and the next write to the scope replaces it.
- A file with a value deeper than 128 levels loads. `state::update` can make such a value. `state` skips
  the whole file, and the next write to the scope replaces it: think of this before you go back to `state`.
- If the file of the private namespaces (`__state_private_namespaces.bin`) is damaged, the start
  fails. `state` starts, and all private scopes are public.
- If one stored claim is damaged, the scopes that can still be read from it stay closed, and the log
  names them. A scope that cannot be read from it becomes public. `state` opens all of them.
- If one stored claim conflicts with another, its scopes stay closed and the log names them. `state`
  opens those that the other claim does not hold.
- The scope with the empty name comes back after a restart. `state` writes it to `.bin` and does not
  load it.

### Not here

- The Redis adapter.
- Telemetry: no spans, metrics or logs go to the engine. A reply carries no trace context. Calls that
  the worker makes still pass `traceparent` on.
- Connections over IPv6, and TLS older than 1.3.
- `SSL_CERT_FILE`. For `wss://`, the worker reads only the system certificates.

### Limits

- To save a scope, the main loop first copies all of it, and answers nobody during the copy. With a
  large scope you can see this pause.
- A new connection attempt waits up to 10 s for a save that runs. A save that is due can wait up to 10 s
  for an attempt to end, plus the lookup of the host name. `state` does both at once.
- If the engine does not read, or its address does not answer, a stop takes about 1 s longer. While the
  engine does not read, a save can wait up to 60 s for each part of a message.
- A lookup of the engine's host name that hangs can still delay a stop: nothing ends it.
- If the engine closes the connection during a write, one reply or one event can be lost while somebody
  observes `state::on-changed`.
- One scope that cannot be saved makes each call with `durable: true` fail with `FLUSH_ERROR`, for all
  tenants, as in `state`. For example, `state::set` takes a scope name of 300 letters, which is too long
  for a file name. To delete the key does not help: only a restart does, and it loses that scope. The log
  names the scope and the cause.

### Small differences

- The list of workers shows the runtime `blood`.
- The worker sends the header `x-iii-worker-namespace` when it has a namespace.
- The worker sends the events in the order of the writes, but the engine can deliver a small event before a
  larger one. We wrote a large value and then a small one, 20 times for each size. The small event came
  first:

  | Size of the large value | `state` | `state-blood` |
  |---|---|---|
  | 20 kB | 20 of 20 | 0 of 20 |
  | 100 kB | 3 of 20 | 10 of 20 |
  | 1 MB | 0 of 20 | 18 of 20 |
  | 5 MB | 0 of 20 | 19 of 20 |

  So the last event is not always the last write. `state::get` gives the current value.
- When the last save fails, the exit code is 1. `state` exits with 0.
- An event arrives when its old value and its new value are together up to about 33 MB. With `state`,
  the limit is about 8 MB. We measured this with an observer that gets the input and the output.
- Errors have no `stacktrace`.
- In a wrong-type error, a quoted string keeps combining marks as they are (Hindi, Thai, vowel marks).
  `state` escapes them.
- A very large integer (more than 64 bits) or a float with an extreme exponent can differ in its last
  digit.
- A `--config` file: the YAML error texts differ. The worker also refuses the number `0b11` and settings
  written as a list, which `state` accepts.
- Log lines and `--help` have their own text. `RUST_LOG` does nothing.

## What is proved

`src/saver_verify_tests.blood` and `src/claims_verify_tests.blood` use the model checker `pkg/verify`. It
visits every state that a small model can reach, and each step of the worker calls the real code. The proofs are
part of `blood test`, and take about 7 s.

| This always holds | In a model with | States |
|---|---|---|
| With `file_based`: a `durable: true` call that waits for a save succeeds only when the disk has all that was in memory at the call, or something newer | 3 scopes with one key each (one has the claims), 3 writes or deletes in total, 2 durable calls. Each write to the disk can fail, and the process can end at any moment | 149,786 |
| No change is forgotten: the disk has it, or it waits for a save, or the writer has it | the same | the same |
| The writer never has two jobs, and the claims are the first in each save | the same | the same |
| Each save that somebody asks for ends, if the writer answers and the main loop goes on | 3 scopes, 2 writes or deletes, 2 durable calls, no crash | 11,874 |
| A private scope keeps its owner, also after a restart, if a save wrote the claim before it. It never has two, and is not public again. Only the functions of its owner reach it | 2 prefixes, 3 scopes, any number of claims (each set of scopes) and restarts | 39 |
| A claim gets all its scopes or none | the same | the same |
| After a crash, a private value is not public, if no save ran during the claim and no write to the disk failed | 1 prefix, 1 private and 1 public scope | 2,518 |

For each rule, a test also breaks it on purpose and checks that the proof fails.

Not proved:

- Two known gaps, as in `state` 0.23.0. A private scope can be public after a crash if its claim was granted while
  a save ran, or after any stop if the file of the claims could not be written. The scope is then on the disk
  before its claim. Two tests show how. When a durable call has succeeded, the claim is on the disk too.
- A crash before a save wrote the claim loses the claim, as in `state`. The scope is then public until its worker
  claims it again, and another worker can claim it first.
- Larger models than these.
- Threads, the network, the file system, the compiler and `pkg/verify`. The disk of the model has the old file or the new
  one, never a part. A power cut is not in the model: the worker does not wait until the disk has the data.
- The main loop. The model calls the same functions of the saver, and repeats the rule for the replies. That a
  call with `durable: true` waits for a save is not in the model: other tests check it.

## What each part can use

A function names what it uses outside of memory: `needs { std.sys.Fs }` is the disk, `needs { std.sys.Net }` the
network. The functions that call it must name it too, up to `main`, or `blood check` refuses them.

```
main ── work ─┬─ boot                       network, disk, environment, clock, random, log
              ├─ serve                      network, clock, random, log, TLS roots, process, DNS
              │    └─ talk (main loop)      network, clock, random, log
              │         └─ handlers, claims, store, messages      nothing
              ├─ hear_signal (own task)     signals, log
              ├─ ui.watch (own task)        disk
              └─ saver.run (own thread)     disk
```

- The handlers, the claims, the store, the settings and the messages have no `needs`: 12 of the 23 source files.
- The main loop cannot open a file. To save, it sends a job to the thread of the saver.
- No function asks for `std.sys.Host`, which is all of it. Keep it so: name the services one by one.
- `package.blood` sets the limits of the packages: `yaml` can use nothing, and without `.Net` in
  its line, `http` does not build.

`needs` names a service, not a path: code with `std.sys.Fs` can open any file.

## Notes on Blood

What helped:

- No compiler or standard library bug stopped the work.
- Most compiler errors name the fix, and `blood map` and `blood guide` work offline.
- Effects in the signature (`needs { std.sys.Fs }`) let a test swap the real disk for one in memory,
  or for one that always fails, with no mocks in the code. They also show
  [what each part can use](#what-each-part-can-use).
- `requires` and `ensures` turn a silent bug into a stop that names the file and the line, also in a
  release build. They are here only for what our own code must guarantee: a broken one ends the
  process and loses the unsaved changes. They are checks at run time; for proofs, see
  [What is proved](#what-is-proved).
- `pkg/http` has the WebSocket protocol apart from the socket, so the worker could add sending in
  parts. `pkg/tls` can make test certificates.
- `blood build` has `--tsan` and `--asan`, which work for the whole worker.

What cost time:

- There are no imports. A module calls its sibling by the full name, and a local variable with the
  name of a module hides it. Private names are shared by all files of a namespace, tests included.
- Moves and views: a value inside an enum cannot be changed in place, `.clone()` of a view is still a
  view, and the order of two lines can decide whether a program compiles.
- A contract clause must be total. A lookup in a `Map`, `<` on texts or `push` is refused, and the
  error does not name the cause. So the claims use their own binary search.
- `blood test` repeats a compile error once per test. Run `blood check` first.
- `std.json.Value.parse_bytes` stops at 128 levels, but `encode` writes deeper values.
- `Fs.write` is atomic and waits for the disk twice per file. With one file per scope, a save stopped
  the replies for seconds. `MemFs` cannot show this; only a test with the real binary did.
- A `fork` cannot borrow a `Channel` that is a field of a struct.
- A thread that blocks in a file read cannot be cancelled, and the `scope` waits for it.
- `WsConn.next_event` reports the end of the wait as a `Timeout` failure, and `None` means that the
  connection is closed.
- A write to a closed stderr ends the process, unless it calls `Process.ignore_sigpipe()`.
- `Signals.close` gives the signals back, so a second Ctrl+C ends the process at once. Close it last.
- The build entry names a function, so `state_blood.main` is `fn main` in `namespace state_blood`.
- `namespace` is a reserved word, which this protocol uses often.

## Measurements

Three release builds ran on the same machine against one private engine, with the real console page and with
telemetry off (`OTEL_ENABLED=false`): `state` 0.23.0, which this worker copies, `state` 0.24.3, the version on
`main` on 2026-12-23, and `state-blood`. Other programs used the machine too, so a difference of less than about
10% says nothing. Each value is the median of 7 rounds, engine included.

### Nobody observes `state::on-changed`

One call at a time, time for a reply:

| Call | `state` 0.23.0 | `state` 0.24.3 | `state-blood` | Blood against 0.24.3 |
|---|---|---|---|---|
| get 100 B | 110 µs | 107 µs | 108 µs | +1% |
| set 100 B | 123 µs | 117 µs | 111 µs | -5% |
| get 10 KB | 139 µs | 130 µs | 123 µs | -5% |
| set 10 KB | 196 µs | 201 µs | 182 µs | -10% |
| get 1 MB | 3.6 ms | 3.9 ms | 3.1 ms | -20% |
| set 1 MB | 10.1 ms | 10.7 ms | 10.5 ms | -3% |
| update, 1 operation | 121 µs | 117 µs | 114 µs | -2% |
| update, 6 operations | 140 µs | 123 µs | 120 µs | -3% |
| compare-and-set | 117 µs | 111 µs | 104 µs | -6% |
| set, then delete | 117 µs | 98 µs | 103 µs | +5% |
| list 100 keys | 355 µs | 354 µs | 293 µs | -17% |
| list 1000 keys | 2.6 ms | 2.6 ms | 2.1 ms | -17% |
| list 10000 keys | 22.8 ms | 22.6 ms | 18.5 ms | -18% |
| list_keys, 1000 keys | 345 µs | 335 µs | 292 µs | -13% |
| list_groups, 500 scopes | 275 µs | 270 µs | 187 µs | -31% |

64 calls at the same time, calls per second:

| Call | 0.23.0 | 0.24.3 | `state-blood` | Blood against 0.24.3 |
|---|---|---|---|---|
| get 100 B | 57700 | 57200 | 58600 | +2% |
| set 100 B | 48900 | 49000 | 50700 | +3% |
| 80% get, 20% set | 52000 | 54500 | 55200 | +1% |

| Call | Reply time 0.24.3 | Reply time Blood | CPU for a call 0.24.3 | CPU for a call Blood |
|---|---|---|---|---|
| get 100 B | 1.1 ms | 1.1 ms | 17 µs | 13 µs |
| set 100 B | 1.3 ms | 1.3 ms | 19 µs | 16 µs |
| 80% get, 20% set | 1.2 ms | 1.2 ms | 17 µs | 14 µs |

### One observer of `state::on-changed`

One worker watches the changes. Here `state-blood` is slower for each write, because it sends each reply alone.

One call at a time, time for a reply:

| Call | `state` 0.23.0 | `state` 0.24.3 | `state-blood` | Blood against 0.24.3 |
|---|---|---|---|---|
| get 100 B | 113 µs | 109 µs | 101 µs | -7% |
| set 100 B | 135 µs | 130 µs | 184 µs | +42% |
| update, 1 operation | 131 µs | 119 µs | 177 µs | +49% |

64 calls at the same time, calls per second:

| Call | 0.23.0 | 0.24.3 | `state-blood` | Blood against 0.24.3 |
|---|---|---|---|---|
| get 100 B | 54000 | 55400 | 51700 | -7% |
| set 100 B | 14600 | 14900 | 13600 | -8% |
| 80% get, 20% set | 34700 | 34700 | 32900 | -5% |

| Call | Reply time 0.24.3 | Reply time Blood | CPU for a call 0.24.3 | CPU for a call Blood |
|---|---|---|---|---|
| get 100 B | 1.1 ms | 1.2 ms | 17 µs | 18 µs |
| set 100 B | 1.8 ms | 4.7 ms | 26 µs | 60 µs |
| 80% get, 20% set | 1.4 ms | 1.9 ms | 20 µs | 26 µs |

### The rest

Medians and ranges of 4 to 10 rounds.

| | `state` 0.24.3 | `state-blood` |
|---|---|---|
| Longest wait of a small `get` while 30 MB are saved each second | 3 ms | 3 ms |
| Memory during that | 74 MB | 91 MB |
| Memory, idle | 11 MB | 5 MB |
| Memory with 100,000 values (11 MB on disk) | 111 MB | 57 MB |
| Start, empty folder | 6 ms | 5 ms |
| Start with 100,000 values | 92 ms | 96 ms |
| Stop, with 200 changed scopes to save (the disk decides) | 1.1 to 2.6 s | 1.7 to 3.2 s |
| Binary | 10.4 MB | 3.0 MB |
| Build from zero, page already built | 51 s (268 s of CPU) | 7 to 14 s (17 to 56 s of CPU) |
| Build after a change in one file | 30 s | 3 s |

`state` 0.24.3 does more than this worker: more functions, Redis, telemetry, a native page, and it waits until the
disk has the data. Its release build also uses link-time optimization, which takes time. So the size and the build
time do not compare only the languages.

## Fire, set aside

We also looked at [Fire](https://firelang.si/) 0.0.3.12 for the same worker (December 2026). We read its
documentation and runtime source, but ran nothing.

- Checked Fire, the mode that proves the code, has files, arguments and a clock. It has no network, no
  wait with a time limit, no signals, and no way to rename or delete a file with a free name.
- It has no JSON, map or WebSocket library.
- The `--system` mode can call the operating system, but it skips every proof.
- So the worker would need a small helper program for the connection, the signals and the renames, with
  all the logic in Fire. Checked Fire reads and writes any open descriptor, so this looks possible.
- The repository was 8 days old, with open items about wrong `Float` results. The proofs do not cover
  the compiler, so the comparison with the Rust worker would still be necessary.

To take it up again, start with a minimal Fire program that answers one call from a real engine.
