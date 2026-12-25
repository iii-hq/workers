# Swap `state` and `state-blood` in a local project

> **This is an experiment, and it writes to the real data folder of the project.** The backup that each
> switch makes is the only protection. The owner of the project must agree first. Do not use it in production.

Use this guide to run `state-blood` in place of `state` in a project that `iii compose` starts on Linux, and to
go back. It is for a person or an agent. The data stays in the same folder, and each switch copies it first.

```
 prepare (once, restarts the project)        switch (as often as you want)

 copy both programs to .iii/state-swap       stop state and the workers that start after it
 point scripts.run at the link "current"     copy the data to .iii/backups/state-swap
 restart the Compose daemon                  move the link "current"
                                             start them again, then check

        state  ── switch state-blood ──>  state-blood
        state  <── switch state-rust ───  state-blood
```

We ran these steps with `state` 0.24.2 and 0.24.3, `cron`, `queue` and `session-manager`, on `iii` 0.28.1-rc.2, in both
directions. We did not run them with `harness`, or with a `package://` worker.

## Before you start

Do not swap, and tell the owner, if one of these is true:

| Check | Why |
|---|---|
| The compose file has a section `fx` | `state-blood` does not know `iii fx`: calls that a tier limits are refused |
| `state` uses `adapter.name: redis` or `store_method: in_memory` | `state-blood` does not know Redis, and a stop loses all that is only in memory |
| A file in the data folder is larger than 1 GiB | `state` 0.23.5 and later write such a scope in a format that `state-blood` cannot read |
| Somebody started a second `state` by hand on the same folder | Compose does not know it, so `swap.sh` cannot see it |
| You are an agent that runs inside this project | The switch stops the workers you run on. Work from outside the project |

While `state` runs, `swap.sh` also checks the first three, before it changes something.

`state-blood` is a copy of `state` 0.23.0. While it runs, a project made for 0.24 does not have:

- the functions `state::entries`, `state::scopes`, `state::watchers`, `state::scope-options` and
  `state::native-ui`. The State screen in the iii app uses them;
- the fields `writer` and `order` in the events of `state::on-changed`;
- the field `create` of `state::compare-and-set`. It is ignored: a stored `null` then counts as absent;
- the protection against a power cut. `state` 0.24 waits until the disk has the data, and `state-blood` does
  not: a power cut can leave a damaged file.

Search the workers of the project for these names. In the `workers` repository, only `state` itself uses them.

## 1. Set up the commands

Set these three for the project. `STATE_BLOOD` is the folder of this guide, with `dist/state-blood` in it: see
[Build](README.md#build).

```bash
PROJECT=/absolute/path/of/the/project
STATE_BLOOD=/absolute/path/of/state-blood
SWAP=$PROJECT/.iii/state-swap

mkdir -p "$SWAP"
cp "$STATE_BLOOD/tools/swap.sh" "$SWAP/"
cat > "$SWAP/settings" <<EOF
PROJECT="$PROJECT"
ENGINE=ws://127.0.0.1:49134
NS=default
CONTAINER=state
COMPOSE="$PROJECT/worker-compose.yaml"
DATA="$PROJECT/data/state"
EOF
```

Then correct the file `settings`:

| Setting | Value |
|---|---|
| `ENGINE` | `engine.url` of the compose file, with `127.0.0.1` in place of `0.0.0.0` |
| `NS` | `namespace` of the compose file |
| `CONTAINER` | the name of the container that runs `state` |
| `DATA` | `adapter.config.file_path` of the configuration entry. A relative path starts at the folder of the compose file |

To read the configuration entry, use the `config_name` of the container. Without one, the name is
`NAMESPACE-CONTAINER`, for example `default-state`. The entry is always in the namespace `default`:

```bash
iii call --engine ws://127.0.0.1:49134 configuration::get id=CONFIG_NAME
```

Do not set `save_interval_ms` above 10000 during a swap: the commands wait 15 s for a file.

The commands need `iii`, `jq`, `pgrep` and `flock`. Each one ends with an exit code that is not 0 when something
is wrong. A new terminal needs `PROJECT` and `SWAP` again.

## 2. Prepare, one time

```bash
bash "$SWAP/swap.sh" status
git -C "$PROJECT" check-ignore .iii
bash "$SWAP/swap.sh" prepare "$STATE_BLOOD"
```

- `status` shows the program that runs now.
- `check-ignore` must print `.iii`, if the project is a git repository. If it does not, never commit `.iii`: the
  backups hold the data of the project.
- `prepare` copies `state` from the process that runs, so it is the exact version of the project. It also copies
  `state-blood` and the compose file, and prints both versions and a line `run:`.

In the compose file, change only `scripts.run` of the container, to the line that `prepare` printed. Keep the old
line as a comment, and keep `worker`, `config_name`, `environment` and the other lines:

```yaml
  state:
    scripts:
      # before the swap: cargo run --release --locked --bin state
      run: "'/absolute/path/of/the/project/.iii/state-swap/current'"
```

Restart the Compose daemon. **This stops the whole project**, so ask the owner first.

- The daemon reads the compose file only when it starts. With `iii` 0.28.1-rc.2, `compose::up` and
  `compose::restart` after an edit answer `ok` and start the old command again.
- The workers get the environment of the daemon, such as provider keys. Start it again from the same
  terminal or service, in the same folder, with the same options.

```bash
DAEMON=$(bash "$SWAP/swap.sh" call compose::status file="$PROJECT/worker-compose.yaml" | jq .daemon_pid)
tr '\0' ' ' < /proc/$DAEMON/cmdline; echo; readlink /proc/$DAEMON/cwd
bash "$SWAP/swap.sh" call compose::stop
while [ -n "$DAEMON" ] && [ -e "/proc/$DAEMON" ]; do sleep 1; done
```

The second line shows the options and the folder of the daemon. Start it as before, for example with
`iii compose --up --frozen --file worker-compose.yaml`. Then `status` must show
`runs: .../.iii/state-swap/state-rust`: the project still runs `state`, now through the link.

## 3. Go from `state` to `state-blood`

```bash
bash "$SWAP/swap.sh" switch state-blood
```

It is done when the exit code is 0. Before the stop and after the start, the command writes a small value and waits
for its file, to prove that `DATA` is the folder of the worker. This takes some seconds.

Then check a write, and the log:

```bash
bash "$SWAP/swap.sh" call state::set scope=swaptest key=k value=1
bash "$SWAP/swap.sh" call state::get scope=swaptest key=k
bash "$SWAP/swap.sh" call state::delete scope=swaptest key=k
bash "$SWAP/swap.sh" call compose::logs file="$PROJECT/worker-compose.yaml" container=state tail=50
```

A line in the log with `unreadable` names a damaged file that got a new name. See
[A file that does not load](README.md#a-file-that-does-not-load).

Workers with private scopes, such as `cron`, need up to a second after the start before they answer.

## 4. Go back from `state-blood` to `state`

Keep what was written while `state-blood` ran:

```bash
bash "$SWAP/swap.sh" switch state-rust
bash "$SWAP/swap.sh" call compose::logs file="$PROJECT/worker-compose.yaml" container=state tail=200 |
  grep -E 'failed to (load|read|parse) index file|failed to decode index value'
```

Use the name of the container from `settings`. The second command must print nothing for this start: `state` skips
a file that it cannot read, and the next write to that scope replaces the file. The command `switch` finds this for
public scopes (`MISSING SCOPE`), but only the log shows it for private ones.

If a scope is missing, stop the project before something writes to it. Do not run `switch` again: it compares with
what runs now, so the second run does not show the scope. The file is in the backup that the command
named: `restore BACKUP state-blood` brings it back. Two causes are known, both rare: a value deeper than 128
levels, and the scope with the empty name.

To drop what was written since a backup, restore it. The present data moves to a folder that ends in `-replaced`,
which `restore` also takes. Nothing is deleted:

```bash
ls "$PROJECT/.iii/backups/state-swap"
bash "$SWAP/swap.sh" restore "$PROJECT/.iii/backups/state-swap/NAME" state-rust
```

## 5. If a command fails

Read its last line: it says what is wrong.

| What you see | What to do |
|---|---|
| `still runs: process N` | Do not start a second worker on the same folder. Wait for the end of the process, then run the command again |
| `the worker does not save in ...` | Correct `DATA`. If the entry says `redis` or `in_memory`, do not swap |
| `the backup is not complete` | Something else writes to the folder, a file cannot be read, or the disk is full. `state` is stopped, and the link did not move. Correct the cause, then `call compose::up file=...` starts `state` again |
| `compose::up failed` or `does not run` after `switch state-blood` | The log names the file or the setting. Then `switch state-rust` |
| `not ready after this` | The switch is done and no public scope is missing, but this worker did not start. Look at its log. A second `switch` does not show it again |
| `this is not ...` | The daemon did not read the compose file again. Restart it as in step 2 |
| `NOT CHECKED` | `state` did not run before the command. Compare the scopes yourself |

If a stop takes about 10 s, look at the log: Compose ends a worker that needs more than its `stop_timeout`, and the
last writes are then not on the disk.

## 6. Update or remove

The copies do not follow later builds. For a new version of either program:

```bash
bash "$SWAP/swap.sh" update state-rust /absolute/path/of/the/new/state
bash "$SWAP/swap.sh" switch state-rust
```

`update` prints the version that it copied: both programs have the name `iii-state`.

To remove the swap, go back to `state` (step 4), put the old line back in `scripts.run`, and restart the daemon as
in step 2. Then you can delete `.iii/state-swap`. Delete the backups when the owner no longer needs them.
