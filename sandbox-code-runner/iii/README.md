# sandbox-code-runner, in iii

The `sandbox-code-runner` worker written in iii: `run`, `teardown`, `list_runtimes`, the events, the guidance, the settings
and the page of the ADE. All code runs in the VMs of the `iii-sandbox` worker, and gets the same programs and the same
client for iii as with the Rust worker (`guest/` and `dist/`).

**`register_function` does not publish yet.** It checks what it is asked, and then fails with `sandbox-code-runner::engine`
before a VM starts. A function in iii names its arguments, and there is no way to offer one that takes any.
The rest of it is written, and waits behind `can_publish` in `src/runner.iii`.

## What differs

- The guidance is added by a call of `sandbox-code-runner::inject-guidance` at each step. The Rust worker leaves its text with
  the harness. While `inject_guidance` is off, that function changes nothing.
- Of the file of the operator (`--config`, `config.yaml` by default) the three limits are read, one on a line. It has to be in the
  folder in which the worker starts, or below it.
- First functions of different namespaces start their VMs side by side.
- `list_runtimes` refuses arguments. The Rust worker passes over them.
- Errors of the daemon that are in no known form say `remote error (<code>): <message>`, and can differ in a word.

## What is not there

- Publishing a function, as said above.
- `--manifest`, and `III_SANDBOX_CODE_RUNNER_UI_WATCH`.
