# The originals' tests that speak to a worker that runs

Written by `lang/tests/all.py suites`, from what the files say. None of them was run.

`all.py build --release` puts the programs in `/home/user/all-builds/<worker>/build/<worker>`; `PROGRAM` below is that path. `III_ENGINE_BIN` is the engine (`/tmp/iii-now`).

How a suite is pointed at the program in iii:

- **program**: a Rust test starts `CARGO_BIN_EXE_<worker>`, which cargo sets when it compiles. It needs a crate `<worker>/iii/tests/rust` whose `[[test]]` takes the original file by `path`, and whose `src/bin/<worker>.rs` becomes `PROGRAM` (`exec`, with `--url` put into `III_URL`), as in `cron/iii/tests/rust`. A test that passes `--config` or other arguments needs them translated there too.
- **in process**: a Rust test starts the worker's own library in itself. It needs the same crate with a `src/lib.rs` that has the library's name, hands on the original's types, and whose `boot`/`register` starts `PROGRAM`, as in `state/iii/tests/rust`. Cases that reach into the library's insides can not be pointed elsewhere.
- **script**: a shell script; the variable that is named gives it `PROGRAM`.
- **engine only**: it speaks to an engine or a stand-in, and starts neither the program nor, as far as its text says, the library. Look before you count on it.

## acp

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, beside the source | `cd acp && cargo test --lib` | they are part of the library (`src/handler.rs`): to be written again | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |

## acp-client

No test of the original speaks to an engine or starts the program.

## ade

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 2 tests, 1 ignored | `cd ade && cargo test --test configuration_delivery -- --include-ignored` | `ade/iii/tests/rust` with `src/lib.rs` as `ade` | `CONFIG_DELIVERY_CASE` `III_CONFIG_NAME` |
| program, 14 tests | `cd ade && cargo test --test integration` | `ade/iii/tests/rust` with `src/bin/ade.rs` | `ADE_E2E_CHILD` `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| program, 1 tests | `cd ade && cargo test --test manifest` | `ade/iii/tests/rust` with `src/bin/ade.rs` | - |

## approval-gate

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 2 tests | `cd approval-gate && cargo test --test engine_bootstrap` | `approval-gate/iii/tests/rust` with `src/lib.rs` as `approval_gate` | - |
| program, 4 tests | `cd approval-gate && cargo test --test seed_config` | `approval-gate/iii/tests/rust` with `src/bin/approval-gate.rs` | - |
| in process, beside the source | `cd approval-gate && cargo test --lib` | they are part of the library (`src/testkit/engine.rs`): to be written again | `III_ENGINE_BIN` `III_STATE_BIN` |

## bridge

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 2 tests | `cd bridge && cargo test --test e2e_bridge` | `bridge/iii/tests/rust` with `src/lib.rs` as `iii_bridge` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 1 tests | `cd bridge && cargo test --test e2e_reload` | `bridge/iii/tests/rust` with `src/lib.rs` as `iii_bridge` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| program, 1 tests | `cd bridge && cargo test --test local_control_url` | `bridge/iii/tests/rust` with `src/bin/bridge.rs` | `III_ENGINE_BIN` |

## browser

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| script | `bash browser/tests/e2e/run-tests.sh --no-build` | `WORKER_BIN_TARGET=PROGRAM` | Chromium; `E2E_PORT` `HARNESS_FILTER` `HARNESS_REPORT_PATH` `HARNESS_TIMEOUT` `III_BIN` `III_URL` `SCRAPLING_CHROMIUM_EXECUTABLE` `WORKER_BIN_TARGET` `WORKER_SRC` |
| program, 26 tests | `cd browser && cargo test --test adversarial_native_viewer` | `browser/iii/tests/rust` with `src/bin/browser.rs` | Chromium, Playwright; `BROWSER_TEST_REQUIRE_ENGINE` `BROWSER_TEST_WORKER_LOG` `BROWSER_TEST_WORKER_RUST_LOG` |
| program, 4 tests | `cd browser && cargo test --test crawl_feed_live` | `browser/iii/tests/rust` with `src/bin/browser.rs` | Chromium, Playwright; `BROWSER_CRAWL_LIVE_KEEP` `BROWSER_TEST_REQUIRE_ENGINE` |
| program, 28 tests | `cd browser && cargo test --test integration` | `browser/iii/tests/rust` with `src/bin/browser.rs` | Chromium, Playwright; `BROWSER_TEST_LIGHTPANDA` `BROWSER_TEST_OBSCURA` `BROWSER_TEST_OBSCURA_INSTALL` `BROWSER_TEST_REQUIRE_ENGINE` `BROWSER_TEST_WORKER_LOG` |
| program, 1 tests | `cd browser && cargo test --test manifest` | `browser/iii/tests/rust` with `src/bin/browser.rs` | - |
| program, 14 tests, 2 ignored | `cd browser && cargo test --test native_viewer -- --include-ignored` | `browser/iii/tests/rust` with `src/bin/browser.rs` | Chromium, Playwright; `BROWSER_TEST_REQUIRE_ENGINE` `BROWSER_TEST_WORKER_LOG` `BROWSER_TEST_WORKER_RUST_LOG` |
| program, 2 tests | `cd browser && cargo test --test observe_live` | `browser/iii/tests/rust` with `src/bin/browser.rs` | `BROWSER_OBSERVE_LIVE_KEEP` `BROWSER_TEST_REQUIRE_ENGINE` |

## canvas

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 1 tests | `cd canvas && cargo test --test logs` | `canvas/iii/tests/rust` with `src/bin/canvas.rs` | - |

## claude-code

No test of the original speaks to an engine or starts the program.

## code-runner

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| script | `bash code-runner/tests/e2e/run-tests.sh` | no variable: `WORKER_BIN="$TARGET_DIR/release/code-runner"` has to be `PROGRAM`, so a copy of the script, or `CARGO_TARGET_DIR` with `PROGRAM` at that place | `CARGO_TARGET_DIR` `ENGINE_PID` `HARNESS_FILTER` `HARNESS_REPORT_PATH` `III_BIN` `III_E2E_PORT` `III_URL` `WORKER_PID` |
| in process, 1 tests | `cd code-runner && cargo test --test guest_observers` | `code-runner/iii/tests/rust` with `src/lib.rs` as `code_runner` | `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_ENGINE_WS_URL` `III_TEST_ENGINE_PORT` |
| program, 1 tests | `cd code-runner && cargo test --test manifest` | `code-runner/iii/tests/rust` with `src/bin/code-runner.rs` | - |

## codex

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 1 tests | `cd codex && cargo test --test feed_observers` | `codex/iii/tests/rust` with `src/lib.rs` as `codex` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |

## context-manager

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 0 tests | `cd context-manager && cargo test --test bdd` | `context-manager/iii/tests/rust` with `src/lib.rs` as `context_manager` | `III_ENGINE_WS_URL` |
| in process, 8 tests, 2 ignored | `cd context-manager && cargo test --test context_replay -- --include-ignored` | `context-manager/iii/tests/rust` with `src/lib.rs` as `context_manager` | `CONTEXT_REPLAY_DIR` `III_ENGINE_WS_URL` |
| program, 2 tests, 1 ignored | `cd context-manager && cargo test --test integration -- --include-ignored` | `context-manager/iii/tests/rust` with `src/bin/context-manager.rs` | `CONTEXT_MANAGER_E2E_CHILD` `III_E2E_REQUIRE` `III_ENGINE_BIN` |
| program, 1 tests | `cd context-manager && cargo test --test manifest` | `context-manager/iii/tests/rust` with `src/bin/context-manager.rs` | - |
| in process, 1 tests | `cd context-manager && cargo test --test router_stub` | `context-manager/iii/tests/rust` with `src/lib.rs` as `context_manager` | - |

## control-plane

No test of the original speaks to an engine or starts the program.

## cron

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 6 tests | `cd cron/iii/tests/rust && cargo test --test e2e_on_tick` | the crate has it | `III_E2E_ALLOW_DEFAULT_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_ENGINE_WS_URL` `III_STATE_BIN` |
| program, 15 tests | `cd cron/iii/tests/rust && cargo test --test e2e_saved` | the crate has it | `III_E2E_ALLOW_DEFAULT_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_ENGINE_WS_URL` `III_STATE_BIN` |
| program, 1 tests | `cd cron/iii/tests/rust && cargo test --test e2e_schedule` | the crate has it | `III_E2E_ALLOW_DEFAULT_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_ENGINE_WS_URL` `III_STATE_BIN` |
| program, 2 tests | `cd cron/iii/tests/rust && cargo test --test e2e_schedules` | the crate has it | `III_E2E_ALLOW_DEFAULT_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_ENGINE_WS_URL` `III_STATE_BIN` |
| program, 3 tests | `cd cron && cargo test --test engine_url` | `cron/iii/tests/rust` with `src/bin/cron.rs` | `III_E2E_ALLOW_DEFAULT_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_ENGINE_WS_URL` `III_STATE_BIN` |

## cursor

No test of the original speaks to an engine or starts the program.

## database

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| script | `bash database/tests/e2e/run-tests.sh --no-build` | `WORKER_BIN_TARGET=PROGRAM` | docker, Postgres, MySQL; `COMPOSE` `HARNESS_FILTER` `HARNESS_MODE` `HARNESS_REPORT_PATH` `HARNESS_TIMEOUT` `HEALTH_TIMEOUT` `III_BIN` `III_URL` `TEST_MYSQL_URL` `TEST_POSTGRES_URL` |
| script | `bash database/tests/e2e/run-local.sh` | it starts no program of its own; see the test that it runs | docker, Postgres, MySQL; `HARNESS_FILTER` `HARNESS_MODE` `HARNESS_REPORT_PATH` `III_URL` `OUT` `PORT` `TEST_MYSQL_URL` `TEST_POSTGRES_URL` |
| in process, 12 tests | `cd database && cargo test --test observe` | `database/iii/tests/rust` with `src/lib.rs` as `database`; `III_TEST_ENGINE_BIN` name other programs | Postgres, MySQL; `III_TEST_ENGINE_BIN` `III_TEST_ENGINE_URL` `III_TEST_PROXY_PORT` `III_TEST_RESTART_PORT` |

## devin

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 1 tests | `cd devin && cargo test --test feed_observers` | `devin/iii/tests/rust` with `src/lib.rs` as `devin` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |

## document

No test of the original speaks to an engine or starts the program.

## email

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 0 tests | `cd email && cargo test --test bdd` | `email/iii/tests/rust` with `src/bin/email.rs` | `III_ENGINE_WS_URL` |
| in process, 1 tests | `cd email && cargo test --test on_new_mail` | `email/iii/tests/rust` with `src/lib.rs` as `email` | `III_ENGINE_BIN` |

## eval

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 45 tests | `cd eval && cargo test --test flow` | `eval/iii/tests/rust` with `src/lib.rs` as `eval` | docker, Redis, git |
| program, 3 tests | `cd eval && cargo test --test manifest` | `eval/iii/tests/rust` with `src/bin/eval.rs` | - |

## fp

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 5 tests | `cd fp && cargo test --test gate_flip` | `fp/iii/tests/rust` with `src/lib.rs` as `fp` | - |

## github

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 21 tests | `cd github && cargo test --test acts` | `github/iii/tests/rust` with `src/bin/github.rs` | - |
| in process, 2 tests | `cd github && cargo test --test on_called` | `github/iii/tests/rust` with `src/lib.rs` as `github` | `III_ENGINE_BIN` |
| program, 2 tests | `cd github && cargo test --test queue_restart` | `github/iii/tests/rust` with `src/bin/github.rs` | `III_ENGINE_BIN` |
| program, 1 tests | `cd github && cargo test --test traces` | `github/iii/tests/rust` with `src/bin/github.rs` | - |
| in process, 8 tests | `cd github && cargo test --test webhooks_integration` | `github/iii/tests/rust` with `src/lib.rs` as `github` | - |

## grok

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 1 tests | `cd grok && cargo test --test feed_observers` | `grok/iii/tests/rust` with `src/lib.rs` as `grok` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |

## harness

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| script | `bash harness/tests/quickstart/run-ci.sh` | it starts no program of its own; see the test that it runs | Playwright; `ANTHROPIC_API_KEY` `HARNESS_QUICKSTART_ADD_TIMEOUT_SECONDS` `HARNESS_QUICKSTART_ARTIFACTS_DIR` `HARNESS_QUICKSTART_PLAYWRIGHT_BIN` `HARNESS_QUICKSTART_RELEASE_VERSION` `HARNESS_QUICKSTART_RELEASE_WORKER` `HARNESS_QUICKSTART_TRACE` `HARNESS_QUICKSTART_WAIT_SECONDS` `III_CHANNEL` `III_CLI_CHANNEL` |
| script | `bash harness/tests/e2e/run-deployed-ci.sh` | it starts no program of its own; see the test that it runs | `HARNESS_E2E_ARTIFACTS_DIR` `HARNESS_E2E_BIN` `HARNESS_E2E_JUDGE_MODEL` `HARNESS_E2E_JUDGE_PROVIDER` `HARNESS_E2E_MODEL` `HARNESS_E2E_PROVIDER` `HARNESS_E2E_RELEASE_RUN_ID` `HARNESS_E2E_RELEASE_TAG` `HARNESS_E2E_RELEASE_VERSION` `HARNESS_E2E_RELEASE_WORKER` |
| script | `bash harness/tests/e2e/run-ci.sh` | it starts no program of its own; see the test that it runs | `HARNESS_E2E_ARTIFACTS_DIR` `HARNESS_E2E_BIN` `HARNESS_E2E_DATABASE_CONFIG` `HARNESS_E2E_ENGINE_CONFIG` `HARNESS_E2E_JUDGE_MODEL` `HARNESS_E2E_JUDGE_PROVIDER` `HARNESS_E2E_MODEL` `HARNESS_E2E_PORT` `HARNESS_E2E_PROVIDER` `HARNESS_E2E_RUNS` |
| in process, 61 tests | `cd harness && cargo test --test accounts_engine` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | `III_ENGINE_BIN` `III_ENGINE_BIN_028` `III_TEST_ENGINE_PORT` |
| in process, 1 tests | `cd harness && cargo test --test ask_relay_engine` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | `III_ENGINE_BIN` `III_ENGINE_BIN_028` `III_TEST_ENGINE_PORT` |
| in process, 18 tests | `cd harness && cargo test --test autocompact` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | - |
| in process, 14 tests | `cd harness && cargo test --test compact_command` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | `III_ENGINE_BIN` |
| in process, 5 tests | `cd harness && cargo test --test configuration_engine` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | `III_ENGINE_BIN` `III_ENGINE_BIN_028` `III_TEST_ENGINE_PORT` |
| in process, 4 tests | `cd harness && cargo test --test delegation_contract` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | - |
| in process, 72 tests | `cd harness && cargo test --test delete_session_tree` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | - |
| in process, 16 tests | `cd harness && cargo test --test event_driven` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | - |
| in process, 4 tests | `cd harness && cargo test --test ext_turn_contract` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | - |
| in process, 11 tests | `cd harness && cargo test --test foreign_session_status` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | - |
| program, 2 tests | `cd harness && cargo test --test manifest` | `harness/iii/tests/rust` with `src/bin/harness.rs` | - |
| in process, 11 tests | `cd harness && cargo test --test observe_engine` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | `III_ENGINE_BIN` `III_ENGINE_BIN_028` `III_TEST_ENGINE_PORT` |
| in process, 1 tests | `cd harness && cargo test --test observe_namespace_engine` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | `III_ENGINE_BIN` `III_ENGINE_BIN_028` `III_TEST_ENGINE_PORT` |
| in process, 1 tests | `cd harness && cargo test --test pre_generate_budget` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | - |
| in process, 7 tests | `cd harness && cargo test --test provider_hooks` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | - |
| in process, 1 tests | `cd harness && cargo test --test read_only` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | `III_ENGINE_BIN` |
| in process, 2 tests | `cd harness && cargo test --test stop_released_call` | `harness/iii/tests/rust` with `src/lib.rs` as `harness` | - |

## hermes

No test of the original speaks to an engine or starts the program.

## home

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 21 tests | `cd home && cargo test --test chat` | `home/iii/tests/rust` with `src/bin/home.rs` | `III_E2E_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_STATE_BIN` |
| program, 7 tests | `cd home && cargo test --test deeds` | `home/iii/tests/rust` with `src/bin/home.rs` | `III_E2E_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_STATE_BIN` |
| program, 19 tests | `cd home && cargo test --test e2e` | `home/iii/tests/rust` with `src/bin/home.rs` | `III_E2E_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_STATE_BIN` |
| program, 4 tests | `cd home && cargo test --test fixtures` | `home/iii/tests/rust` with `src/bin/home.rs` | `HOME_FIXTURES` `III_E2E_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_STATE_BIN` |
| program, 50 tests | `cd home && cargo test --test keeper` | `home/iii/tests/rust` with `src/bin/home.rs` | `III_E2E_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_STATE_BIN` |
| program, 1 tests | `cd home && cargo test --test random` | `home/iii/tests/rust` with `src/bin/home.rs` | `III_E2E_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_STATE_BIN` |
| program, 34 tests | `cd home && cargo test --test undo` | `home/iii/tests/rust` with `src/bin/home.rs` | `III_E2E_PORT` `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_STATE_BIN` `SEED` |

## http

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 5 tests, 1 ignored | `cd http && cargo test --test e2e_consumer_restart -- --include-ignored` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 4 tests | `cd http && cargo test --test e2e_cors` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 2 tests | `cd http && cargo test --test e2e_errors` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 8 tests | `cd http && cargo test --test e2e_methods` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 4 tests | `cd http && cargo test --test e2e_middleware` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 8 tests | `cd http && cargo test --test e2e_otel` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 2 tests | `cd http && cargo test --test e2e_otel_metrics` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 4 tests | `cd http && cargo test --test e2e_reload` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 3 tests | `cd http && cargo test --test e2e_request_body` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 9 tests | `cd http && cargo test --test e2e_routing` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 4 tests | `cd http && cargo test --test e2e_streaming` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 4 tests | `cd http && cargo test --test e2e_timeout` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 20 tests | `cd http && cargo test --test on_request` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 8 tests | `cd http && cargo test --test webhook_listener` | `http/iii/tests/rust` with `src/lib.rs` as `iii_http` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |

## identity

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 3 tests | `cd identity && cargo test --test e2e` | `identity/iii/tests/rust` with `src/bin/identity.rs` | `III_E2E_REQUIRE` |

## iii-cloud

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 31 tests | `cd iii-cloud && cargo test --test acts` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 3 tests | `cd iii-cloud && cargo test --test alerts` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 42 tests | `cd iii-cloud && cargo test --test check` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | docker, git; `FLAG` `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `NAME` `POOL_SIZE` |
| in process, 10 tests | `cd iii-cloud && cargo test --test clone` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 39 tests | `cd iii-cloud && cargo test --test cloud` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | Postgres, git; `HOSTNAME` `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 2 tests | `cd iii-cloud && cargo test --test cloud_functions` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 1 tests | `cd iii-cloud && cargo test --test cloud_functions_namespace` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 6 tests | `cd iii-cloud && cargo test --test console` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | Postgres, Redis, git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 8 tests | `cd iii-cloud && cargo test --test copy` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 37 tests | `cd iii-cloud && cargo test --test create` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 114 tests | `cd iii-cloud && cargo test --test deploy` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | Postgres, git, npm packages; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `NAME` `OPENAI_API_KEY` `POOL_SIZE` `REGION` `SUPABASE_URL` `TOKEN` |
| in process, 1 tests | `cd iii-cloud && cargo test --test docker_cleanup` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | docker, git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 1 tests | `cd iii-cloud && cargo test --test docker_probe` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | docker, Postgres, git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 32 tests | `cd iii-cloud && cargo test --test elsewhere` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `CITY` `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 5 tests, 1 ignored | `cd iii-cloud && cargo test --test engine -- --include-ignored` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `IIICLOUD_PROBE_NAMESPACE` `IIICLOUD_PROBE_SESSION` `IIICLOUD_PROBE_URL` `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 6 tests | `cd iii-cloud && cargo test --test follow` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 10 tests | `cd iii-cloud && cargo test --test generate` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 40 tests | `cd iii-cloud && cargo test --test git` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 1 tests | `cd iii-cloud && cargo test --test git_identity` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 117 tests | `cd iii-cloud && cargo test --test handoff` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | docker, git, npm packages; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` `REDIS_URL` |
| in process, 12 tests | `cd iii-cloud && cargo test --test handoffs` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 10 tests | `cd iii-cloud && cargo test --test identity` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `IDENTITY_BIN` `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 26 tests | `cd iii-cloud && cargo test --test live_fix` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 3 tests | `cd iii-cloud && cargo test --test observers` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 5 tests | `cd iii-cloud && cargo test --test options` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 8 tests | `cd iii-cloud && cargo test --test permissions` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 7 tests | `cd iii-cloud && cargo test --test pipe` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 28 tests | `cd iii-cloud && cargo test --test power` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 8 tests | `cd iii-cloud && cargo test --test production` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 16 tests | `cd iii-cloud && cargo test --test promote` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 5 tests | `cd iii-cloud && cargo test --test propose` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 3 tests | `cd iii-cloud && cargo test --test recover` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 39 tests | `cd iii-cloud && cargo test --test review` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 69 tests | `cd iii-cloud && cargo test --test rules` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | Postgres, git, npm packages; `DATABASE_URL` `DB_URL` `EMPTY` `FLAG` `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `OK` `POOL_SIZE` `PORT` `WITH` |
| in process, 43 tests | `cd iii-cloud && cargo test --test run_guard` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | docker, Postgres, git; `GH_TOKEN` `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `NAME` `POOL_SIZE` |
| in process, 2 tests, 2 ignored | `cd iii-cloud && cargo test --test run_here -- --include-ignored` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | docker, Postgres, git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 67 tests | `cd iii-cloud && cargo test --test said` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | Postgres, Redis, git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` `SAID_ALL` |
| in process, 4 tests | `cd iii-cloud && cargo test --test schemas` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 1 tests | `cd iii-cloud && cargo test --test traces` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 37 tests | `cd iii-cloud && cargo test --test values` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | Postgres, git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `NAME` `OPTIONAL_FLAG` `POOL_SIZE` `RELEASE_SHA` `TOKEN` |
| in process, 59 tests | `cd iii-cloud && cargo test --test verify` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 22 tests | `cd iii-cloud && cargo test --test version` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | docker, Postgres, Redis, git; `CITY` `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 27 tests | `cd iii-cloud && cargo test --test who` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git; `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |
| in process, 12 tests | `cd iii-cloud && cargo test --test who_engine` | `iii-cloud/iii/tests/rust` with `src/lib.rs` as `iii_cloud` | git, npm packages; `BROWSER_SDK` `III_CLOUD_SKIP_REAL_ENGINE` `III_ENGINE_BIN` `POOL_SIZE` |

## iii-directory

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| script | `bash iii-directory/tests/e2e/run-tests.sh --no-build` | it starts no program of its own; see the test that it runs | `CALL_TIMEOUT` `III` `PORT` `SKIP_GIT` `WORKER_SRC` |
| in process, 0 tests | `cd iii-directory && cargo test --test bdd` | `iii-directory/iii/tests/rust` with `src/lib.rs` as `iii_directory` | git; `GIT_CONFIG_GLOBAL` `III_ENGINE_WS_URL` |

## judge

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 3 tests | `cd judge && cargo test --test boot` | `judge/iii/tests/rust` with `src/bin/judge.rs` | - |
| in process, 4 tests | `cd judge && cargo test --test configuration` | `judge/iii/tests/rust` with `src/lib.rs` as `judge` | - |
| in process, 2 tests, 2 ignored | `cd judge && cargo test --test engine -- --include-ignored` | `judge/iii/tests/rust` with `src/lib.rs` as `judge` | `III_ENGINE_BIN` `JUDGE_E2E_REPORT_DIR` |
| in process, 5 tests | `cd judge && cargo test --test register` | `judge/iii/tests/rust` with `src/lib.rs` as `judge` | - |
| program, 1 tests | `cd judge && cargo test --test trace_payloads` | `judge/iii/tests/rust` with `src/bin/judge.rs` | - |

## judge-clef

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 3 tests | `cd judge-clef && cargo test --test boot` | `judge-clef/iii/tests/rust` with `src/bin/judge-clef.rs` | - |
| in process, 4 tests | `cd judge-clef && cargo test --test configuration` | `judge-clef/iii/tests/rust` with `src/lib.rs` as `judge_clef` | - |
| in process, 1 tests, 1 ignored | `cd judge-clef && cargo test --test engine -- --include-ignored` | `judge-clef/iii/tests/rust` with `src/lib.rs` as `judge_clef` | `III_ENGINE_BIN` `JUDGE_E2E_REPORT_DIR` |
| in process, 4 tests | `cd judge-clef && cargo test --test register` | `judge-clef/iii/tests/rust` with `src/lib.rs` as `judge_clef` | - |
| program, 1 tests | `cd judge-clef && cargo test --test trace_payloads` | `judge-clef/iii/tests/rust` with `src/bin/judge-clef.rs` | - |

## judge-decider

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 3 tests | `cd judge-decider && cargo test --test boot` | `judge-decider/iii/tests/rust` with `src/bin/judge-decider.rs` | - |
| in process, 4 tests | `cd judge-decider && cargo test --test configuration` | `judge-decider/iii/tests/rust` with `src/lib.rs` as `judge_decider` | - |
| in process, 1 tests, 1 ignored | `cd judge-decider && cargo test --test engine -- --include-ignored` | `judge-decider/iii/tests/rust` with `src/lib.rs` as `judge_decider` | `III_ENGINE_BIN` `JUDGE_E2E_REPORT_DIR` |
| in process, 4 tests | `cd judge-decider && cargo test --test register` | `judge-decider/iii/tests/rust` with `src/lib.rs` as `judge_decider` | - |
| program, 1 tests | `cd judge-decider && cargo test --test trace_payloads` | `judge-decider/iii/tests/rust` with `src/bin/judge-decider.rs` | - |

## judge-laya

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 3 tests | `cd judge-laya && cargo test --test boot` | `judge-laya/iii/tests/rust` with `src/bin/judge-laya.rs` | - |
| in process, 4 tests | `cd judge-laya && cargo test --test configuration` | `judge-laya/iii/tests/rust` with `src/lib.rs` as `judge_laya` | - |
| in process, 1 tests, 1 ignored | `cd judge-laya && cargo test --test engine -- --include-ignored` | `judge-laya/iii/tests/rust` with `src/lib.rs` as `judge_laya` | `III_ENGINE_BIN` `JUDGE_E2E_REPORT_DIR` |
| in process, 4 tests | `cd judge-laya && cargo test --test register` | `judge-laya/iii/tests/rust` with `src/lib.rs` as `judge_laya` | - |
| program, 1 tests | `cd judge-laya && cargo test --test selection` | `judge-laya/iii/tests/rust` with `src/bin/judge-laya.rs` | - |
| program, 1 tests | `cd judge-laya && cargo test --test trace_payloads` | `judge-laya/iii/tests/rust` with `src/bin/judge-laya.rs` | - |

## judge-openai

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 3 tests | `cd judge-openai && cargo test --test boot` | `judge-openai/iii/tests/rust` with `src/bin/judge-openai.rs` | - |
| in process, 3 tests | `cd judge-openai && cargo test --test codex` | `judge-openai/iii/tests/rust` with `src/lib.rs` as `judge_openai` | - |
| in process, 4 tests | `cd judge-openai && cargo test --test configuration` | `judge-openai/iii/tests/rust` with `src/lib.rs` as `judge_openai` | - |
| in process, 2 tests, 2 ignored | `cd judge-openai && cargo test --test engine -- --include-ignored` | `judge-openai/iii/tests/rust` with `src/lib.rs` as `judge_openai` | `III_ENGINE_BIN` `JUDGE_E2E_REPORT_DIR` |
| in process, 14 tests | `cd judge-openai && cargo test --test register` | `judge-openai/iii/tests/rust` with `src/lib.rs` as `judge_openai` | - |
| in process, 5 tests | `cd judge-openai && cargo test --test secrets` | `judge-openai/iii/tests/rust` with `src/lib.rs` as `judge_openai` | - |
| program, 1 tests | `cd judge-openai && cargo test --test trace_payloads` | `judge-openai/iii/tests/rust` with `src/bin/judge-openai.rs` | - |

## judge-semif

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 3 tests | `cd judge-semif && cargo test --test boot` | `judge-semif/iii/tests/rust` with `src/bin/judge-semif.rs` | - |
| in process, 4 tests | `cd judge-semif && cargo test --test configuration` | `judge-semif/iii/tests/rust` with `src/lib.rs` as `judge_semif` | - |
| in process, 1 tests, 1 ignored | `cd judge-semif && cargo test --test engine -- --include-ignored` | `judge-semif/iii/tests/rust` with `src/lib.rs` as `judge_semif` | `III_ENGINE_BIN` `JUDGE_E2E_REPORT_DIR` |
| in process, 4 tests | `cd judge-semif && cargo test --test register` | `judge-semif/iii/tests/rust` with `src/lib.rs` as `judge_semif` | - |
| program, 1 tests | `cd judge-semif && cargo test --test trace_payloads` | `judge-semif/iii/tests/rust` with `src/bin/judge-semif.rs` | - |

## judge-typesafe

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 3 tests | `cd judge-typesafe && cargo test --test boot` | `judge-typesafe/iii/tests/rust` with `src/bin/judge-typesafe.rs` | - |
| in process, 4 tests | `cd judge-typesafe && cargo test --test configuration` | `judge-typesafe/iii/tests/rust` with `src/lib.rs` as `judge_typesafe` | - |
| in process, 2 tests, 2 ignored | `cd judge-typesafe && cargo test --test engine -- --include-ignored` | `judge-typesafe/iii/tests/rust` with `src/lib.rs` as `judge_typesafe` | `III_ENGINE_BIN` `JUDGE_E2E_REPORT_DIR` |
| in process, 14 tests | `cd judge-typesafe && cargo test --test register` | `judge-typesafe/iii/tests/rust` with `src/lib.rs` as `judge_typesafe` | - |
| in process, 4 tests | `cd judge-typesafe && cargo test --test secrets` | `judge-typesafe/iii/tests/rust` with `src/lib.rs` as `judge_typesafe` | - |
| program, 1 tests | `cd judge-typesafe && cargo test --test trace_payloads` | `judge-typesafe/iii/tests/rust` with `src/bin/judge-typesafe.rs` | - |

## kanban

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 11 tests | `cd kanban && cargo test --test e2e_events` | `kanban/iii/tests/rust` with `src/lib.rs` as `iii_kanban` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |

## llm-router

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 54 tests | `cd llm-router && cargo test --test integration` | `llm-router/iii/tests/rust` with `src/lib.rs` as `llm_router`; `III_STATE_BIN` name other programs | Redis; `III_ENGINE_BIN` `III_STATE_BIN` |
| in process, 8 tests | `cd llm-router && cargo test --test request_retry` | `llm-router/iii/tests/rust` with `src/lib.rs` as `llm_router`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## mcp-client

No test of the original speaks to an engine or starts the program.

## mcp-server

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 0 tests | `cd mcp-server && cargo test --test bdd` | `mcp-server/iii/tests/rust` with `src/bin/mcp-server.rs` | `III_ENGINE_HTTP_URL` `III_ENGINE_WS_URL` |

## memory

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 1 tests | `cd memory && cargo test --test engine` | `memory/iii/tests/rust` with `src/lib.rs` as `memory` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 33 tests | `cd memory && cargo test --test extraction_history_binding` | `memory/iii/tests/rust` with `src/lib.rs` as `memory` | - |
| in process, 120 tests | `cd memory && cargo test --test incremental_extraction` | `memory/iii/tests/rust` with `src/lib.rs` as `memory` | npm packages |
| in process, 17 tests | `cd memory && cargo test --test local_only` | `memory/iii/tests/rust` with `src/lib.rs` as `memory` | - |
| program, 2 tests | `cd memory && cargo test --test queue_restart` | `memory/iii/tests/rust` with `src/bin/memory.rs` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 12 tests, 2 ignored | `cd memory && cargo test --test recall_quality -- --include-ignored` | `memory/iii/tests/rust` with `src/lib.rs` as `memory` | `III_URL` |
| program, 1 tests | `cd memory && cargo test --test traces` | `memory/iii/tests/rust` with `src/bin/memory.rs` | - |

## memory-consolidate

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 4 tests, 2 ignored | `cd memory-consolidate && cargo test --test judge_golden -- --include-ignored` | `memory-consolidate/iii/tests/rust` with `src/lib.rs` as `memory_consolidate` | Postgres; `III_URL` `JUDGE_MODEL` `UPDATE_CONSOLIDATION` `VERIFY_REPEATS` |
| in process, 1 tests, 1 ignored | `cd memory-consolidate && cargo test --test promote_golden -- --include-ignored` | `memory-consolidate/iii/tests/rust` with `src/lib.rs` as `memory_consolidate` | `III_URL` `JUDGE_MODEL` |

## onboarding

No test of the original speaks to an engine or starts the program.

## opencode

No test of the original speaks to an engine or starts the program.

## opengantry

No test of the original speaks to an engine or starts the program.

## openwiki

No test of the original speaks to an engine or starts the program.

## pdf

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 10 tests | `cd pdf && cargo test --test integration` | `pdf/iii/tests/rust` with `src/lib.rs` as `pdf` | `III_ENGINE_BIN` |
| program, 4 tests | `cd pdf && cargo test --test manifest` | `pdf/iii/tests/rust` with `src/bin/pdf.rs` | - |
| in process, 6 tests | `cd pdf && cargo test --test schemas` | `pdf/iii/tests/rust` with `src/lib.rs` as `pdf` | `III_ENGINE_BIN` |

## pi

No test of the original speaks to an engine or starts the program.

## provider-anthropic

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 6 tests | `cd provider-anthropic/iii/tests/rust && cargo test --test integration` | the crate has it; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## provider-antigravity

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 32 tests, 1 ignored | `cd provider-antigravity && cargo test --test accounts -- --include-ignored` | `provider-antigravity/iii/tests/rust` with `src/lib.rs` as `provider_antigravity` | `DBUS_SESSION_BUS_ADDRESS` |
| in process, 3 tests | `cd provider-antigravity && cargo test --test configuration` | `provider-antigravity/iii/tests/rust` with `src/lib.rs` as `provider_antigravity` | - |
| in process, 3 tests | `cd provider-antigravity && cargo test --test env` | `provider-antigravity/iii/tests/rust` with `src/lib.rs` as `provider_antigravity` | - |
| program, 1 tests | `cd provider-antigravity && cargo test --test mcp_stub` | `provider-antigravity/iii/tests/rust` with `src/bin/provider-antigravity.rs` | - |
| in process, 49 tests | `cd provider-antigravity && cargo test --test provider` | `provider-antigravity/iii/tests/rust` with `src/lib.rs` as `provider_antigravity` | - |
| in process, 5 tests | `cd provider-antigravity && cargo test --test ui` | `provider-antigravity/iii/tests/rust` with `src/lib.rs` as `provider_antigravity` | - |

## provider-claude-code

No test of the original speaks to an engine or starts the program.

## provider-command-code

No test of the original speaks to an engine or starts the program.

## provider-deepseek

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 5 tests | `cd provider-deepseek && cargo test --test integration` | `provider-deepseek/iii/tests/rust` with `src/lib.rs` as `provider_deepseek`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## provider-elevenlabs

No test of the original speaks to an engine or starts the program.

## provider-gemini

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 5 tests | `cd provider-gemini && cargo test --test integration` | `provider-gemini/iii/tests/rust` with `src/lib.rs` as `provider_gemini`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## provider-github-copilot

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 6 tests | `cd provider-github-copilot && cargo test --test integration` | `provider-github-copilot/iii/tests/rust` with `src/lib.rs` as `provider_github_copilot`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## provider-kimi

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 5 tests | `cd provider-kimi && cargo test --test integration` | `provider-kimi/iii/tests/rust` with `src/lib.rs` as `provider_kimi`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## provider-llamacpp

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 6 tests | `cd provider-llamacpp && cargo test --test integration` | `provider-llamacpp/iii/tests/rust` with `src/lib.rs` as `provider_llamacpp`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## provider-openai

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 8 tests | `cd provider-openai && cargo test --test integration` | `provider-openai/iii/tests/rust` with `src/lib.rs` as `provider_openai`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## provider-openai-codex

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 12 tests | `cd provider-openai-codex && cargo test --test credential_store` | `provider-openai-codex/iii/tests/rust` with `src/lib.rs` as `provider_openai_codex` | - |

## provider-opencode-go

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 5 tests | `cd provider-opencode-go && cargo test --test integration` | `provider-opencode-go/iii/tests/rust` with `src/lib.rs` as `provider_opencode_go`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## provider-openrouter

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 5 tests | `cd provider-openrouter && cargo test --test integration` | `provider-openrouter/iii/tests/rust` with `src/lib.rs` as `provider_openrouter`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## provider-sarvam

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 5 tests | `cd provider-sarvam && cargo test --test integration` | `provider-sarvam/iii/tests/rust` with `src/lib.rs` as `provider_sarvam`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## provider-xai

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 6 tests | `cd provider-xai && cargo test --test integration` | `provider-xai/iii/tests/rust` with `src/lib.rs` as `provider_xai`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## provider-zai

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 5 tests | `cd provider-zai && cargo test --test integration` | `provider-zai/iii/tests/rust` with `src/lib.rs` as `provider_zai`; `III_STATE_BIN` name other programs | `III_ENGINE_BIN` `III_STATE_BIN` |

## queue

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 3 tests, 1 ignored | `cd queue && cargo test --test e2e_consumer_restart -- --include-ignored` | `queue/iii/tests/rust` with `src/lib.rs` as `iii_queue` | `III_ENGINE_BIN` `III_TEST_ENGINE_PORT` `QUEUE_E2E_HANG_FROM` |
| in process, 6 tests | `cd queue && cargo test --test e2e_durability` | `queue/iii/tests/rust` with `src/lib.rs` as `iii_queue` | docker, Redis; `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 5 tests | `cd queue && cargo test --test e2e_observe` | `queue/iii/tests/rust` with `src/lib.rs` as `iii_queue` | docker, Redis; `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 2 tests | `cd queue && cargo test --test e2e_observer_timeout` | `queue/iii/tests/rust` with `src/lib.rs` as `iii_queue` | `III_ENGINE_BIN` `III_TEST_ENGINE_PORT` |
| in process, 22 tests | `cd queue && cargo test --test e2e_quorum_dlq` | `queue/iii/tests/rust` with `src/lib.rs` as `iii_queue` | docker, Redis; `III_E2E_REQUIRE` `III_ENGINE_WS_URL` `III_QUEUE_RABBITMQ_VERSIONS` |
| in process, 37 tests, 1 ignored | `cd queue && cargo test --test e2e_rabbitmq -- --include-ignored` | `queue/iii/tests/rust` with `src/lib.rs` as `iii_queue` | docker, Redis; `III_E2E_REQUIRE` `III_ENGINE_WS_URL` `QUEUE_TEST_AMQPS_URL` |
| in process, 4 tests | `cd queue && cargo test --test e2e_redis` | `queue/iii/tests/rust` with `src/lib.rs` as `iii_queue` | docker, Redis; `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |
| in process, 10 tests | `cd queue && cargo test --test e2e_scaled_out` | `queue/iii/tests/rust` with `src/lib.rs` as `iii_queue` | docker, Redis; `III_E2E_REQUIRE` `III_ENGINE_RBAC_WS_URL` `III_ENGINE_WS_URL` |

## rbac-proxy

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| script | `bash rbac-proxy/tests/e2e/run-tests.sh --no-build` | `WORKER_BIN_TARGET=PROGRAM` | docker; `ENGINE_PORT` `HARNESS_FILTER` `HARNESS_REPORT_PATH` `HARNESS_TIMEOUT` `III_BIN` `III_URL` `PROXY_PORT` `PROXY_URL` `WORKER_BIN_TARGET` `WORKER_SRC` |
| program, 5 tests | `cd rbac-proxy && cargo test --test ids_in_use` | `rbac-proxy/iii/tests/rust` with `src/bin/rbac-proxy.rs` | - |
| program, 21 tests, 10 ignored | `cd rbac-proxy && cargo test --test integration -- --include-ignored` | `rbac-proxy/iii/tests/rust` with `src/bin/rbac-proxy.rs` | `III_BIN` `RBAC_PROXY_E2E_CHILD` |
| program, 1 tests | `cd rbac-proxy && cargo test --test manifest` | `rbac-proxy/iii/tests/rust` with `src/bin/rbac-proxy.rs` | - |
| in process, 6 tests | `cd rbac-proxy && cargo test --test observe_protocol` | `rbac-proxy/iii/tests/rust` with `src/lib.rs` as `rbac_proxy` | - |
| in process, 2 tests | `cd rbac-proxy && cargo test --test peer_address` | `rbac-proxy/iii/tests/rust` with `src/lib.rs` as `rbac_proxy` | - |
| in process, 5 tests | `cd rbac-proxy && cargo test --test session_max_age` | `rbac-proxy/iii/tests/rust` with `src/lib.rs` as `rbac_proxy` | - |

## sandbox-code-runner

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 1 tests | `cd sandbox-code-runner && cargo test --test fleet_observers` | `sandbox-code-runner/iii/tests/rust` with `src/lib.rs` as `sandbox_code_runner` | `III_E2E_REQUIRE` `III_ENGINE_BIN` `III_ENGINE_WS_URL` `III_TEST_ENGINE_PORT` |
| program, 1 tests | `cd sandbox-code-runner && cargo test --test integration` | `sandbox-code-runner/iii/tests/rust` with `src/bin/sandbox-code-runner.rs` | `ADAPTER_BIN` `III_BIN` `SANDBOX_CODE_RUNNER_E2E` |
| program, 1 tests | `cd sandbox-code-runner && cargo test --test manifest` | `sandbox-code-runner/iii/tests/rust` with `src/bin/sandbox-code-runner.rs` | - |
| in process, 26 tests | `cd sandbox-code-runner && cargo test --test runner_exec` | `sandbox-code-runner/iii/tests/rust` with `src/lib.rs` as `sandbox_code_runner` | `ALLOW_MISSING_INTERPRETERS` `FAKE_SDK_LOG` |

## secrets

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 2 tests | `cd secrets && cargo test --test boot` | `secrets/iii/tests/rust` with `src/bin/secrets.rs` | `III_ENGINE_BIN` |
| in process, 5 tests, 5 ignored | `cd secrets && cargo test --test engine -- --include-ignored` | `secrets/iii/tests/rust` with `src/lib.rs` as `secrets` | `III_ENGINE_BIN` |

## sentinel

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 2 tests | `cd sentinel && cargo test --test e2e_ingest` | `sentinel/iii/tests/rust` with `src/lib.rs` as `sentinel` | `III_E2E_ALLOW_DEFAULT_PORT` `III_E2E_REQUIRE` `III_URL` `SENTINEL_RUN_LIVE_E2E` |
| in process, 3 tests | `cd sentinel && cargo test --test event_functions` | `sentinel/iii/tests/rust` with `src/lib.rs` as `sentinel` | `III_E2E_ALLOW_DEFAULT_PORT` `III_E2E_REQUIRE` `III_URL` |
| program, 10 tests | `cd sentinel && cargo test --test manifest` | `sentinel/iii/tests/rust` with `src/bin/sentinel.rs` | - |

## session-manager

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 1 tests | `cd session-manager && cargo test --test bdd` | `session-manager/iii/tests/rust` with `src/bin/session-manager.rs` | `III_ENGINE_WS_URL` |
| engine only, 17 tests | `cd session-manager && cargo test --test engine_guard` | nothing to point | - |
| program, 1 tests | `cd session-manager && cargo test --test manifest` | `session-manager/iii/tests/rust` with `src/bin/session-manager.rs` | - |

## slack

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 5 tests | `cd slack && cargo test --test attached` | `slack/iii/tests/rust` with `src/lib.rs` as `slack` | - |
| in process, 18 tests | `cd slack && cargo test --test controls` | `slack/iii/tests/rust` with `src/lib.rs` as `slack` | - |
| in process, 2 tests | `cd slack && cargo test --test handlers` | `slack/iii/tests/rust` with `src/lib.rs` as `slack` | - |
| program, 1 tests | `cd slack && cargo test --test manifest` | `slack/iii/tests/rust` with `src/bin/slack.rs` | - |
| program, 2 tests | `cd slack && cargo test --test observers` | `slack/iii/tests/rust` with `src/bin/slack.rs` | `III_E2E_REQUIRE` `III_ENGINE_BIN` |
| in process, 9 tests | `cd slack && cargo test --test stream` | `slack/iii/tests/rust` with `src/lib.rs` as `slack` | - |
| in process, 4 tests | `cd slack && cargo test --test usage` | `slack/iii/tests/rust` with `src/lib.rs` as `slack` | - |

## state

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 18 tests | `cd state/iii/tests/rust && cargo test --test e2e_state` | the crate has it | Redis; `III_E2E_ALLOW_DEFAULT_PORT` `III_E2E_REQUIRE` `III_ENGINE_WS_URL` `III_REDIS_REQUIRE` `III_REDIS_URL` |
| in process, 10 tests | `cd state && cargo test --test entries` | `state/iii/tests/rust` with `src/lib.rs` as `iii_state` | Redis; `III_E2E_ALLOW_DEFAULT_PORT` `III_E2E_REQUIRE` `III_ENGINE_WS_URL` `III_REDIS_REQUIRE` `III_REDIS_URL` |
| in process, 11 tests | `cd state && cargo test --test redis_adapter` | `state/iii/tests/rust` with `src/lib.rs` as `iii_state` | Redis; `III_E2E_ALLOW_DEFAULT_PORT` `III_E2E_REQUIRE` `III_ENGINE_WS_URL` `III_REDIS_REQUIRE` `III_REDIS_URL` |

## storage

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| script | `bash storage/tests/e2e/run-tests.sh --no-build` | `WORKER_BIN_TARGET=PROGRAM` | docker, an S3 store; `CARGO_HOME` `COMPOSE_PROJECT_NAME` `E2E_PORT` `HARNESS_EVENT_PROVIDERS` `HARNESS_FILTER` `HARNESS_PROVIDERS` `HARNESS_REPORT_PATH` `HARNESS_TIMEOUT` `III_BIN` `III_URL` |
| program, 3 tests, 1 ignored | `cd storage && cargo test --test integration -- --include-ignored` | `storage/iii/tests/rust` with `src/bin/storage.rs` | `AWS_ACCESS_KEY_ID` `AWS_SECRET_ACCESS_KEY` `AWS_SESSION_TOKEN` `III_ENGINE_BIN` `S3_TEST_BUCKET` `S3_TEST_ENDPOINT` `S3_TEST_REGION` |
| program, 4 tests | `cd storage && cargo test --test manifest` | `storage/iii/tests/rust` with `src/bin/storage.rs` | - |
| in process, 1 tests | `cd storage && cargo test --test object_events` | `storage/iii/tests/rust` with `src/lib.rs` as `storage` | `III_ENGINE_BIN` |

## system

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 5 tests | `cd system && cargo test --test e2e_sampling` | `system/iii/tests/rust` with `src/lib.rs` as `iii_system` | `III_E2E_REQUIRE` `III_ENGINE_WS_URL` |

## tailscale

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 1 tests | `cd tailscale && cargo test --test configuration_id` | `tailscale/iii/tests/rust` with `src/bin/tailscale.rs` | - |
| program, 1 tests | `cd tailscale && cargo test --test manifest` | `tailscale/iii/tests/rust` with `src/bin/tailscale.rs` | - |

## tmux

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 1 tests | `cd tmux && cargo test --test live_feed` | `tmux/iii/tests/rust` with `src/lib.rs` as `tmux` | - |
| in process, 1 tests | `cd tmux && cargo test --test live_feed_engine` | `tmux/iii/tests/rust` with `src/lib.rs` as `tmux` | `III_ENGINE_BIN` `III_TEST_ENGINE_PORT` |
| program, 2 tests | `cd tmux && cargo test --test manifest` | `tmux/iii/tests/rust` with `src/bin/tmux.rs` | - |
| in process, 1 tests | `cd tmux && cargo test --test terminal_registration` | `tmux/iii/tests/rust` with `src/lib.rs` as `tmux` | - |

## tunnel

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| script | `bash tunnel/tests/fixtures/fake-cloudflared.sh` | it starts no program of its own; see the test that it runs | - |
| in process, 3 tests | `cd tunnel && cargo test --test contracts` | `tunnel/iii/tests/rust` with `src/lib.rs` as `tunnel` | - |
| program, 14 tests | `cd tunnel && cargo test --test process` | `tunnel/iii/tests/rust` with `src/bin/tunnel.rs` | - |

## ui-runtime

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| in process, 1 tests | `cd ui-runtime && cargo test --test schemas` | `ui-runtime/iii/tests/rust` with `src/lib.rs` as `iii_ui_runtime` | - |
| program, 1 tests | `cd ui-runtime && cargo test --test trace_payloads` | `ui-runtime/iii/tests/rust` with `src/bin/ui-runtime.rs` | - |

## voice

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 12 tests | `cd voice && cargo test --test call_harness` | `voice/iii/tests/rust` with `src/bin/voice.rs` | - |
| in process, 62 tests | `cd voice && cargo test --test choices` | `voice/iii/tests/rust` with `src/lib.rs` as `voice` | - |
| in process, 3 tests, 1 ignored | `cd voice && cargo test --test cleanup -- --include-ignored` | `voice/iii/tests/rust` with `src/lib.rs` as `voice` | `VOICE_CLEANUP_MODEL` `VOICE_CLEANUP_URL` |
| program, 6 tests | `cd voice && cargo test --test talk` | `voice/iii/tests/rust` with `src/bin/voice.rs` | - |
| program, 1 tests | `cd voice && cargo test --test trace_payloads` | `voice/iii/tests/rust` with `src/bin/voice.rs` | - |
| program, 7 tests | `cd voice && cargo test --test worker` | `voice/iii/tests/rust` with `src/bin/voice.rs` | - |

## web

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| script | `bash web/tests/run-page-reader-engine.sh` | it starts no program of its own; see the test that it runs | lsof |
| in process, 1 tests, 1 ignored | `cd web && cargo test --test page_reader_engine -- --include-ignored` | `web/iii/tests/rust` with `src/lib.rs` as `web` | `WEB_PAGE_READER_ENGINE_URL` |

## whatsapp

No test of the original speaks to an engine or starts the program.

## workflow

| Kind | Command | Pointed at iii by | Needs |
|---|---|---|---|
| program, 25 tests | `cd workflow && cargo test --test run_completed` | `workflow/iii/tests/rust` with `src/bin/workflow.rs` | `III_E2E_REQUIRE` `III_ENGINE_BIN` |
