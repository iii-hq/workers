# The rewrite of the workers in iii: where it stopped

Stopped by Mike on 2027-01-01. Nothing here is finished. Both branches are `claude/project-thread-s8n620`, in `iii-hq/iii` (the compiler in `lang/`) and `iii-hq/workers` (`<worker>/iii`). No pull request is open.

## What is there
- 83 workers have an `iii/` folder. All 83 pass the compiler's check and their own `test` blocks with the compiler of this commit. That is no proof that they work: of these workers only `state`, `cron` and `provider-anthropic` were tested against the original's suites on an engine, before the latest compiler changes.
- One run of 73 together on one engine: they connect; 111 of 204 functions that only read answer, 93 refuse the smallest input. Only 33 of 83 have all functions and fields of the original, as far as a script can tell. Details per worker: `ALL.md`. The originals' suites were found (`SUITES.md`) and not run.
- Largely incomplete: iii-cloud, provider-claude-code, voice, tmux, mcp-client, acp-client. Each `iii/README.md` says what is missing.

## What is wrong with it
- The same source is copied into many workers: about 24,700 lines. `salvage.iii` is in 15 providers, `chat.iii` and `http.iii` in 12, `serve.iii` and `sockets.iii` in 8 workers, `agent.iii` in 6. Mike's rule: iii shares code through workers, over the engine. Each such piece belongs in one worker that the others depend on. Nothing of this was moved.
- Manifests name `shell` as a dependency. The registry serves `shell` as another name of `ide` (`alias_of: ide`), so it resolves there, but the worker in the repo is `ide`. Name `ide`. Only the function ids are `shell::*`.
- Four workers are named that do not exist anywhere: `code-engine` (code-runner), `pdf-read` (pdf), `voice-models` (voice), `whatsapp-link` (whatsapp). Their interfaces are only proposals, in the notes of those workers.
- Running programs moved from the worker's own process to `shell::program::*` and `shell::exec`, so those programs run where `ide` runs.

## The harness
- `harness/iii`: 32,300 lines in 167 files, of them 24,800 code, 4,000 comments, 2,000 tests. The Rust one has 63,000 lines of code without tests. Three helpers wrote it side by side, file by file after the Rust, so its structure is that of the Rust.
- It checks, and its 203 own tests pass. It has NEVER run on an engine and never held a conversation.
- All 100 function ids with a golden schema exist; only argument names and which are required were compared.
- Missing: the topic `harness:usage`, moving old settings keys (a stored old key ends the worker at start), language detection, synthetic capture.
- `harness-1.next`, `harness-2.next`, `harness-3.next` say what each part did and left.

## Known faults of the compiler and the runtime
- `home` ends with signal 11 in most runs of all workers together, not beside three others. Not found yet. `GDB=home lang/tests/all.py live` shows where.
- `kanban` and `provider-claude-code` lose their connection under load.
- A chain of about 10 calls with lambdas takes the checker exponentially long: it looks like a hang.
- A stream that is left unread makes the process spin.
- An own `channel()` can't be read with a time limit. Events refuse `all` parameters. A second engine connection is not there.
- A starting value of a field that breaks a `where` rule is refused only when it runs.
- The last round of the compiler's additions (run-time `to:`, AES-GCM, `places`, YAML, XML) was cut off: all workers pass with it, the compiler's own full check was not run after it, and `learn.md` may miss parts.

## Build and run one
    # the compiler: lang/README.md. A Linux x64 program of this commit is beside this file: iiic-linux-x64
    export III_TELEMETRY_ENABLED=false
    iiic learn                      # how iii is written
    iiic check harness/iii
    iiic test harness/iii
    # on an engine: a folder with worker-compose.yaml, and iiic on the PATH; tried with `state` at the end
    #   engine:
    #     url: ws://127.0.0.1:51434
    #   containers:
    #     state:
    #       worker: path:///path/to/workers/state/iii
    iii compose --up
    iii call --engine ws://127.0.0.1:51434 state::set scope=a key=k value=1
    IIIC=.. python3 lang/tests/all.py /path/to/engine build live -w state,harness

## Changes outside the rewrite that may be of use
- `ide`: `shell::program::{open,write,status,stop,run}`, for programs that one talks to over pipes, in Rust, with tests. Delivery of output to a real other worker was not tested.
- Faults in the originals that helpers noted are in the notes of each worker, under "original". They were read in the code, mostly not run.
