# secrets, in iii

The `secrets` worker written in the iii language: the same 11 functions, event, settings and files as the Rust worker in the
folder above, which stays the one that is released.

What is not there yet:

- A variable of the process as a fallback of the `env` store. Names have to be known when the worker is built.
- Variables of the login shell. `secrets::detect` finds none there and `secrets::import` answers `SOURCE_NOT_FOUND`. `shell::exec`
  could run the shell, but whoever observes it would get every variable of the user.
- Wiping of values and keys from memory, and removing `III_SECRETS_KEY` and `III_SECRETS_MANAGER_TOKEN` from the environment.

What differs:

- It looks at the time and size of `.env` each second, where the Rust worker hears of a change from the system.
- A change of `data_dir` or `key_file` takes effect at the next start.
- An error about a `vault.json` that does not read does not say at which line.
- It never puts what a call carries into traces, so `III_DISABLE_TRACE_PAYLOADS` has nothing to turn off.
- `secrets::compare-and-set` refuses the field `_caller_worker_id` as unknown.

```bash
iiic check .
iiic test .
```

The tests read and write a `vault.json` in the layout of the Rust worker, and open what they sealed themselves. No value that
the Rust worker sealed was opened yet.
