# Agent contract

Run your chat worker against a real iii engine and a scripted agent. You supply
the worker and put a stand-in behind it. The worker can use any language. No
account, router or model provider is needed.

## Run Pine

From this folder, put the engine and workers in one folder on disk.

```bash
export III_WORKERS_DIR=/path/to/bin
cargo build --bins
target/debug/agent-contract --worker "$PWD/target/debug/pine" --id pine \
  --script examples/pine.json --json results.json
```

The runner looks for `iii`, `state`, `queue`, `cron`, `session-manager`,
`context-manager`, `approval-gate` and `harness`. Override any path with
`III_ENGINE_BIN`, `III_STATE_BIN`, `III_QUEUE_BIN`, `III_CRON_BIN`,
`III_SESSION_MANAGER_BIN`, `III_CONTEXT_MANAGER_BIN`,
`III_APPROVAL_GATE_BIN` or `III_HARNESS_BIN`. The engine hosts configuration.

Each run gets a free loopback port and a temporary home, working directory,
configuration, state, sessions and logs. The runner starts one trusted command
with `sh -c 'exec …'`. Use absolute paths or names on PATH. It passes PATH,
temporary directories, `III_URL`, `III_ENGINE_WS_URL` and `AGENT_CONTRACT_DIR`.
It drops other inherited variables. Only use offline fixtures. The runner
doesn't block outbound connections. Keep the worker in the foreground and have
its stand-in exit on EOF.

## Write a script

Start with these two required cases. Use the words that make your stand-in
answer. The expected text is exact.

```json
{"discovery": {}, "reply": {"say": "Say hello", "expect": "hello"}}
```

```bash
target/debug/agent-contract --worker "/path/to/worker --fixture" --id pine --script contract.json
```

Each case starts a fresh chat. See [Pine's full script](examples/pine.json).
For workers with settings, supply a top-level `settings` object with the
registered entry's `id` and `value`. The runner waits for registration and
calls `configuration::set` on its temporary engine.

| Case | What to arrange |
|---|---|
| discovery | Use `{}`. The id matches the namespace, the picker shows Ready, promised functions exist and advertised models load. |
| reply | Send `say`. Save one reply with `expect`, agent, turn id and stop reason. Report one end. |
| late | Like reply. Send extra output from the stand-in after the end. It may become a message of its own. The finished reply stays as it is. Use receipts below. |
| queue | Keep the first turn busy and decline steering. Expect `expect` first, then one new turn for `next` with reply `then`. |
| failed_start | Refuse the start, or accept it and report failure with a reason. Both must show a readable error in the chat. |
| slow | Keep working until Stop. Report cancelled before the harness's 15-second deadline. The runner sends the reply case again in the same chat. |
| early_stop | Pause before startup. Use receipts to show one cancellation report and no delivery. |
| steer | Take `next` in the running turn and reply with `expect`. Use receipts for delivery. Without steering, give `then` for the queued reply. |
| race | End as `next` arrives. Use receipts. Give the first reply in `expect` and the second in `then`. The message may join the turn or start the next one. Either way it arrives once and gets its reply. |
| ask | Open a card. Receive `answer` and reply with `expect`. |
| dismiss | Open a card. Continue after dismissal and reply with `expect`. |
| ask_stop | Leave a card open until Stop. Close it. |
| ask_end | Leave the card visible long enough to read. Close it as the turn ends. The runner sends a late `answer` directly to the worker, which should return `delivered:false`. |
| ask_two | Ask two questions. Show both cards together or the second after the first answer. Receive `answer` and `second` in question id order for cards shown together and reply with `expect`. |
| allow, deny | Open a permission card for each case. Give each its own `answer`. Only delivery and successful completion count. |
| plan | Show the step named in `expect` running beside a pending step, then complete it on the same Plan card. Pine waits for `$AGENT_CONTRACT_DIR/plan-seen` before the update. |
| usage | Send `say` and `next` in one chat, one progress reading each. Repeat the reading at completion. Supply `readings` as two pairs of used tokens and window size. Make `then` hit the usage limit with the given `resets_at_ms`. |
| effort | Try every level on every model, including Off when available. Put a word from the error for an unavailable level in `expect`. If every level is available, the negative check stays OPEN. |
| picture | Send a one-pixel PNG, then a missing file. Fail the turn with a readable reason or continue and name the missing file in the reply, a notice or the message itself. Set `expect` to the text to look for (default `missing.txt`). |
| restart | Interrupt `say` in the middle of a turn. Report the interruption once. Answer `next` with `expect` without changing the earlier rows. Set `resume` to true to check the agent's own session id too. |
| hand_over | Stay busy on `say`, then finish. Release the idle chat twice. Open a fresh agent session on `next`. |
| take_over | Receive a chat from the runner's Spruce agent. Send `say` and `next`. Repeat with a slash command from `then` first and restart the worker after that command. |
| chat_key | Register the fixture digest on the turn connection. A second connection must be refused. |

Plan and usage have no shared flag. Include the case to offer that check.
The runner counts progress reports at the engine. For effort and picture,
set `receipts` and use `event` of `effort` with the level the stand-in used
in `text`, or `image/png` with the base64 bytes it received.

### Restart and moving a chat

These cases use `receipts:true`. The runner restarts only your worker,
with its original command, home and engine. Signal files live under
`$AGENT_CONTRACT_DIR`.

- **restart**. Record `ready` after saving the running turn, before
  starting a reply. Wait there for the runner to stop the worker.
  For `resume:true`, record a `native` event per turn with the agent's
  session id in `text`, before `ready` on the first turn.
- **hand_over**. Record `native` on both turns. On the first, record
  `ready`, wait for `finish-release`, then write `closed` after reporting
  completion. Use an id that distinguishes a new session across processes.
- **take_over**. Record one `prompt` per turn containing the actual text
  the stand-in received. The runner compares the observed render result
  with that text, checks the cutoff and tries a stale report from Spruce.
- **chat_key**. For this fixture only, register a synthetic digest of 64
  lowercase a characters. Write `ready`, wait for `finish-key`, then finish.

Use one question per card. Give the option label or free text. The runner
compares saved messages and counts end events again after 600 ms. Set
`quiet_ms` on a case to cover a longer delay. This checks a finite window.

### Prove delivery

The runner observes `<id>::harness::turn` and `harness::turn::report` before
sending a message. It records each turn call in
`$AGENT_CONTRACT_DIR/turns.jsonl` as `{"session":"s1","turn":"t1","text":"Wait"}`.
A stand-in that must pause or refuse startup before receiving a prompt can
look up its session there. Wait for a complete line. A turn call alone
cannot prove that the agent got the message.

Set `"receipts":true` on cases that need the stand-in's view. Append one
JSON line per event to `$AGENT_CONTRACT_DIR/receipts.jsonl`. For example,

```json
{"session":"s1","turn":"t1","event":"received","text":"More"}
```

Use the real chat id. Include the real turn id if the agent gets it.
Otherwise omit `turn`. The runner matches distinct messages in that chat
against the observed starts and reports.

- For queue, steer and race, log every delivery, including repeats. Use
  distinct messages. Write `closed` once the first turn can no longer
  take a message. With `"ready":true` on steer, write `ready` once the
  first prompt is accepted. The runner waits up to five seconds for it
  before sending the second message. Without that key it sends at once.
- For race, write `finishing` and wait for `$AGENT_CONTRACT_DIR/finish`.
  The runner creates it as it sends the second message.
- For early_stop, write `starting` before handing over the message. Record
  every `received`. Write `closed` once no more deliveries are possible.
  The runner counts completion reports itself and expects one cancellation.
- For late, wait for `$AGENT_CONTRACT_DIR/emit-late` after reporting the end.
  Emit the extra output and write `late`.

## Read the result

PASS means the check ran and passed. MISS explains the fallback for a feature
the worker doesn't offer. FAIL means a required or advertised behavior broke.
OPEN means the script or evidence is missing. An omitted case always reads
`OPEN … no script for it`. The last line points to
[Add an agent](../../docs/sops/add-an-agent.md). The JSON report contains
`cases` and `first`. Exit 1 means a FAIL or an OPEN for discovery or reply.
Setup and usage errors exit 2. Otherwise the runner exits 0.

## Try the examples

The real-engine tests are ignored by default. They check Pine and its
`wrong-namespace`, `late-accept`, `no-report`, `writes-after-end` and
`stop-ignored` arguments. Try `frozen-plan`, `double-meter`, `lost-reset`,
`wrong-effort` or `lost-picture` to break the other checks. The remaining
faults are `repeat-report`, `keep-session`, `skip-history`, `repeat-history`
and `no-key`.

```bash
cargo test -- --include-ignored --test-threads=1
```

[The ACP example](examples/acp.py) uses the existing scripted ACP program.
It runs 22 cases twice, once with a v1 entry and once with v2.
Usage and chat key registration stay OPEN.
The stand-in records each prompt's text blocks, picture bytes, current
effort and ACP session id. New sessions get distinct ids across restarts.
A v1 agent queues the second message, so steering reads MISS. On v2 a slash
command tests queueing and a plain message tests steering. The two-card
case asks both questions at once, also on workers that show only one.

```bash
cargo build --manifest-path ../../acp-client/Cargo.toml --features test-fixtures --bins
python3 examples/acp.py target/debug/agent-contract \
  ../../acp-client/target/debug/acp-client ../../acp-client/target/debug/fake-acp-agent
```
