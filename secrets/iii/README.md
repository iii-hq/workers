# secrets, in iii

The `secrets` worker written in the iii language: the same 11 functions, event, settings and files as the Rust worker in the
folder above, which stays the one that is released.

**It does not start yet.** `start` refuses, with an error that says what is missing, because without these it could not keep a
value safe:

- XChaCha20-Poly1305. `seal` and `unseal` in `src/crypto.iii` stand for it and throw. Everything around them is there: the
  key file, the nonce, the fields of `vault.json`, the fingerprints and the check of the key.
- Functions that nobody can observe. An observer of `secrets::resolve` or `secrets::set` would get the values.
- Whether an observer made a call. The Rust worker gives such a call no caller, so that nobody borrows the rights of a worker
  by placing an observer on it.

What else is not there yet:

- A variable of the process as a fallback of the `env` store. Names have to be known when the worker is built.
- Variables of the login shell, which needs another program to run.
- The mark `writeOnly` in the schemas of `value`, `expected` and `manager_token`.
- Wiping of values and keys from memory, and removing `III_SECRETS_KEY` and `III_SECRETS_MANAGER_TOKEN` from the environment.

What differs:

- It looks at the time and size of `.env` each second, where the Rust worker hears of a change from the system.
- A change of `data_dir` or `key_file` takes effect at the next start.
- An error about a `vault.json` that does not read does not say at which line.
- `secrets::compare-and-set` refuses the field `_caller_worker_id` as unknown.

```bash
iiic check .
iiic test .
```

The tests read and write a `vault.json` in the layout of the Rust worker. No sealed value was ever read or written.
