# harness-e2e without a live model

`subject.py` is a provider worker with one scripted model, `scripted/subject`. `plays.py` says what it does in each test of
[harness-e2e](https://github.com/iii-hq/harness-e2e): it makes the calls that a model makes that knows the answer. So a failure is a fault of iii and not of a model.
Tokens are counted from what the harness really sent, so the costs of two stacks can be compared.

```sh
export III=iii PYTHON=python3 RUNNER=harness-e2e BINS=/path/to/built/iii/workers   # PYTHON has iii-sdk
lang/e2e/stack.sh published /tmp/old 49434 &
lang/e2e/stack.sh iii /tmp/new 49534 &
lang/e2e/run.sh 49534 /tmp/new-results 4 minimal_path persistent_state tool_contract_recovery shell_coder_sandbox
```

The runner that is released still calls `agent_call` by its name from before 0.26, which the harness in iii refuses. Build
harness-e2e with `harness-e2e.patch` for it.

`FOLDERS="harness=<folder> effects=<folder>"` takes single workers from other folders, such as the new harness.

It knows every test of the suites `pr`, `after-release` and `regression`. `restart_recovery` restarts workers, so run it alone.
For times, run one test at a time on fresh stacks: the runner reads the traces, and the engine answers that slower the more of them it keeps.
