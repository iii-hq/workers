# approval-gate

Each point: what it is for, the smallest example, what stands in for it now.

1. **`config strict` says why in its own words.** It would end the worker and keep the last settings as this one needs, but its
   text can have the value that does not fit, and a secret may have been filled in there. Also the rules on `allowed_effects`
   are on a whole value (10). Now: `start()` and `reload()` in `settings.iii` read the settings again with `misfit`, and the
   worker has its own copy in `InUse`. Wanted: `config strict (why) => { .. }`.
4. **The schema of the settings.** `where !it.matches("..")` is only in `x-iii-rule`, a `Json` field has no schema (the
   original describes each part of `rules`), and an optional `policy` does not take `null`.
5. **The first settings from a file** (`--config x.yaml`), before the language registers its defaults. There is no reader of
   YAML and no step before `ensure`. Now: `NoSeed` ends the worker.
6. (Solved: `observe` with `news`.)
7. **`text.pattern()` with `\p{L}` and `&&` in a set.** Now: an error, so the rules are not valid and only the denies run.
8. **`with` in a test for a worker without a file.** `with state::get = ..` needs the function in `mesh/`, but a file there
   would be used by the build too. Now: `tests/run.sh` tests a copy of the folder with `tests/mesh`.
   Wanted: `test/mesh/`, read only by `iiic test`.
9. **`with engine::functions::info = ..`** is taken, and then the played engine answers all the same. So what the policy
   sees of a contract, and the reach of a call, are only tested in parts.
10. **`where` on a `Json`**, for a rule on a whole value. Now: `rules_in` checks it.
