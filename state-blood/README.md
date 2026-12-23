# state-blood

Experiment: the iii `state` worker written in [Blood](https://blood-lang.org/) 0.0.19, to see how the
language does on a real worker. **Not for production.** Point it at test data or at a copy of a real
data directory, never at the original.

It serves the same eight functions as `state`, with the same replies, and it reads and writes the
same files:

`state::set`, `state::get`, `state::delete`, `state::update`, `state::list`, `state::list_keys`,
`state::list_groups`, `state::compare-and-set`

## Build

Needs Clang 16 or later on Linux.

```bash
curl -fsSLO https://github.com/anomalyco/blood/raw/v0.0.19/tools/install/install.sh
sh install.sh --version 0.0.19 --no-default   # installs to ~/.blood only
export BLOOD=~/.blood/toolchains/v0.0.19/blood

cd state-blood
mkdir -p dist
$BLOOD build --release state_blood.main -o dist/state-blood
```

## Run

```bash
dist/state-blood --url ws://127.0.0.1:49134 --namespace blood
```

| Option | Default | Meaning |
|---|---|---|
| `--url` | `III_URL`, then `ws://127.0.0.1:49134` | Engine address |
| `--namespace` | `III_NAMESPACE`, then none | Where the functions are registered. Use one if `state` runs on the same engine |
| `--data-dir` | `data/state-blood` | One `.bin` file per scope |
| `--save-interval-ms` | `5000` | Time between saves, at least 100. It also saves on Ctrl+C and SIGTERM |

A crash or `kill -9` loses the changes since the last save, as in `state`.

## Test

```bash
$BLOOD test                                   # unit tests
cargo build --release --manifest-path ../state/Cargo.toml   # needs pnpm: it also builds state/ui
cd parity && npm install && npm test          # against a real engine and the Rust worker
```

The second suite starts its own engine (`iii` on the `PATH`, or `III_BIN`) on a free port with
temporary directories. `STATE_BLOOD_BIN` and `STATE_RUST_BIN` replace the two worker binaries.

## Layout

| File | Role |
|---|---|
| `src/main.blood` | Options, signals and the one loop: answer, save, reconnect |
| `src/session.blood` | One engine connection. Knows the protocol, nothing about state |
| `src/wire.blood` | Protocol messages as text |
| `src/handlers.blood` | The eight functions |
| `src/store.blood` | Scopes in memory |
| `src/update_ops.blood` | The operations of `state::update` |
| `src/disk.blood`, `src/rkyv.blood` | File names and file format |
| `src/canon.blood` | JSON in the form serde_json gives it |

## What differs from `state`

- Not here: `state::on-changed`, `state::barrier`, `state::claim-namespace`, the console page, the
  `configuration` worker and the Redis adapter. Scopes that `state` keeps private are visible.
- A reply over 16 MiB fails, because this worker cannot split a message as the Rust SDK does.
  `set`, `update` and `delete` answer with the old value, so with values that large they fail too,
  and change nothing. That includes a call that wants no reply, and then nobody sees the error: the
  engine does not tell the worker which calls those are.
- One thread does everything, so nobody gets a reply during a save. That is some milliseconds, but we
  saw 2 to 5 seconds with a scope of many MB on a slow disk. `state` saves in the background.
- A float with an extreme exponent can differ in its last digit.
- Bad input fails with the same code, but the message text is different.
- `state` also accepts the fields by position (`["scope", "key"]`), a side effect of serde. This
  worker accepts only objects.
- `state` writes the scope with the empty name to `.bin` and skips it on the next start. This
  worker loads it.

## Notes on Blood

What helped:

- No compiler or standard library bug got in the way.
- Most compiler errors name the fix, and `blood map` and `blood guide` work offline.
- Effects in the signature (`needs { std.sys.Fs }`) let a test swap the real disk for one in memory,
  or for one that always fails, with no mocks in the code.
- `requires` and `ensures` turn a silent bug into a stop that names the file and the line, also in a
  release build, at no cost that we could measure. They are here only for what our own code must
  guarantee: a broken one ends the process and loses the unsaved changes. Writing the one for
  `rkyv.encode` showed that a scope over 1 GiB would have ended the worker.
- `pkg/http` has a complete WebSocket client.

What cost time:

- There are no imports. A module calls its sibling by the full name, and a local variable with the
  name of a module hides it.
- A value inside an enum cannot be changed in place. The code takes it out, changes it and puts it
  back.
- `.clone()` of a view is still a view; `.to_owned()` makes the copy.
- `WsConn.next_event` reports the end of the wait as a `Timeout` failure, and `None` means that the
  connection is closed. Reading that the other way made the worker drop its own idle connection.
- A contract clause must be total, and the compiler does not accept `contains` or
  `std.bytes.of_str` as such. So "no slash in a file name" is a unit test, not a contract.
- `blood test` repeats a compile error once per test. Run `blood check` first.
- `Fs.write` is atomic and waits for the disk twice per file. With one file per scope, a save stopped
  the replies for seconds. `MemFs` cannot show this; only a test with the real binary did.
- A write to a closed stderr ends the process, unless it calls `Process.ignore_sigpipe()`.
- `Signals.close` gives the signals back, so a second Ctrl+C ends the process at once. Close it last.
- `WsConn` receives a message in parts, but cannot send one in parts.
- The build entry names a function, so `state_blood.main` is `fn main` in `namespace state_blood`.
- `namespace` is a reserved word, which this protocol uses often.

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
