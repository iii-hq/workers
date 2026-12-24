# What is proved of `state`

Twelve functions of `state` are proven, from the parsed request to the reply and the event, and so is
the store under them. The proofs are about the Rust that runs: `../src/decide.rs` and `../src/decide/`.

## What the engine checks

Whatever the store answers, each of these never panics, and touches what is in its row and nothing else.

| Function | Effects | Laws |
| --- | --- | --- |
| `compare-and-set`, `set` | reads and writes `state:Entry`, calls `state::on-changed` | `retry` |
| `delete` | reads and deletes `state:Entry`, calls `state::on-changed` | `retry` |
| `update` | reads and writes `state:Entry`, calls `state::on-changed` | none: to add one twice is to add two |
| `barrier` | reads and writes `state:Entry` | none: an arrival counts |
| `get`, `list_groups`, `scopes`, `scope-options` | reads `state:Entry` | `retry`, `same-reply`, `silent` |
| `list`, `list_keys` | reads `state:Entry` | `retry`, `silent` |
| `on-changed` | nothing | `retry`, `same-reply`, `silent` |

`retry`: after any failure, if nobody else changed the entry meanwhile, it is as after no call, or as after
one. `same-reply`: a second call replies the same. `silent`: a second call tells nobody anything new.

It checks one more thing for each of them, `*_stands`: the store that answers is proven too (`kv_keeps`).
That holds when `state` keeps the entries itself. Set to Redis, `state` does not say so, and the engine
shows `assumes: store state:Entry` for these functions.

## What else is proved

These are built with the others, so a change that breaks one stops `fx::prove`.

| Theorem | What it says |
| --- | --- |
| `set_truth`, `update_truth`, `compare_and_set_truth`, `delete_truth` | The reply and the one event say what the store did: the value that was there, and the one that is there now. A swap that did not happen changes nothing and tells nobody. |
| `get_truth`, `list_truth`, `list_keys_truth` | The reply is what the store has: every key of the scope, once. |
| `list_groups_truth`, `scopes_truth`, `scope_options_truth` | Every scope that has a key and that is not private, once, in order, with the right number of keys. `scope-options`: the first ones of them, the fullest first. |
| `step_is`, `kv_keeps`, `set_on_store` | The store in memory does each step to its entry and to no other, and what it changed is owed to the disk. A call on it comes to its end. |
| `one_winner` | At most one of any number of claims is told that it got the entry, however they fall between each other, with lost answers and callers that ask again. |
| `retry_tells_the_truth` | A claim that heard nothing can ask again: the reply says that the entry is its own exactly when it holds its value. The values must tell the callers apart. |
| `reply_changes`, `announces_again`, `null_has_two_winners` | What does **not** hold: the first claim is told `swapped` and the same claim again is not, to write the same value again is a change each time, and a claim with the value `null` can be won twice. |
| `one_all`, `all_when_the_last_arrives` | A barrier says `allow` once at most, and exactly to the arrival that completes it. |
| `at_is`, `sum_exact`, `apply_ends` | An operation of `update` changes the value at its path and nothing beside it, one that is not done changes nothing, and a whole number is added exactly or not at all. |
| `encoded_back`, `file_is_its_own` | The name of a file says which scope it is of, and no two scopes have one file, also where `a` and `A` are the same to the disk. |
| `begin_keeps`, `end_keeps`, `all_there` | At every moment, what the disk does not have is owed to it or in the hands of the save that goes, and each file is something that its scope held, whole. With nothing owed, the disk has everything. |

**A worker that is killed loses what it still owed.** `kv` saves every five seconds (`save_interval_ms`),
so a claim that was answered in the last seconds before a kill can be won again after it. `one_winner` is
about a store that goes on. An ordinary stop saves everything first.

## What is tested, and not proved

- **Redis** does its steps in a script of its own. `../tests/same_store.rs` gives a real Redis and the
  proven store the same thousands of random steps, and both must say and hold the same. Two limits of the
  script are left out there: a whole number past 2^53 loses its last digits, and it cannot tell `[]` from `{}`.
- **The save on a real disk**, stopped at random moments: `whenever_it_stops_…` in
  `../src/store_memory_tests.rs`.

## What is taken for granted

- `Vec`, `HashMap`, `IndexMap` and `String <` of Rust, one method at a time: `Scope` and the map of the
  scopes in `../src/store.rs`, `Stack` in `../src/functions.rs`, `Taken` in `../src/store.rs`.
- `serde_json`: to parse and write JSON, `==`, `is_null` and `clone` of a value, and the methods of `Json`
  in `../src/update_ops.rs`. A sum with a fraction is an `f64`.
- The lock around each step (`KvStore::step`), and that each trait method in `../src/functions.rs`,
  `../src/store.rs`, `../src/barrier.rs` and `../src/update_ops.rs` does the one thing that its comment
  says. They are short on purpose: read them beside `Entry.lean`.
- The disk: a file that was written holds what was written, a rename is done whole or not at all, and a
  sync that says yes is true. `../src/disk_format.rs`, which packs the bytes, has tests against files of
  the engine's old store.
- The checks before a function decides: the size of a value, and the paths and values that `update`
  refuses.
- The translation (`fx::prove` takes `async` out, then Charon and Aeneas), and the Rust compiler.

## Not proven yet

| Function | What it takes |
| --- | --- |
| `entries` | Its read also moves the last place of the store. The proof must say what that write is. |
| `claim-namespace` | It reads and writes the claims, asks the engine who calls, and registers functions. Its decision is not apart from that yet. |
| `watchers` | Its decision is about what the engine answers, in the types of the engine. |
| `on-config-change`, `ui-content`, `native-ui` | They work on settings and pages, and few callers need more than their file grade. |

They register and run as before, with the grade that they have without a proof.

## The files

| File | |
| --- | --- |
| `Entry.lean` | What the worker gives the Rust when it asks, and the store. It proves nothing: read it beside `../src/functions.rs` and `../src/store.rs`. |
| `Functions.lean` | What each function asks for, replies and tells, and what holds of that. |
| `Rust.lean` | The Rust is those functions, and the claims for the engine. |
| `Swap.lean` | Many callers of `compare-and-set` at once. |
| `Names.lean` | The lists of a reply: what is left out, and the order. Rust's library sorts first, because it is quick. `listed` checks the order, and sorts itself when it is wrong. |
| `Kept.lean`, `Disk.lean` | The store in memory, and on the disk. |
| `Barrier.lean`, `Edits.lean` | The barrier, and the operations of an update. |
| `Claims.lean` | All of it together, and that the store under each function is the proven one. |
| `StateDecide/` | `../src/decide.rs` and `../src/decide/` in Lean. Made by the build: do not change it. |
| `proven.gz` | The proof that the worker sends to the engine. Made by the build. |

## Prove it again

After each change of `../src/decide.rs`, of `../src/decide/` or of a file here:

```sh
iii call fx::prove path=state
```

It needs a release of Aeneas (`III_FX_AENEAS`) and Lean 4.36 (`III_FX_LEAN`). A change that breaks a
theorem stops there, and says which one. A worker whose code changed and whose proof did not still
registers and runs, without the grade `proven`.

The engine checks the claims of `iii.json` each time that it sees a new proof, so what they use must stay
quick to check. `omega`, `scalar_tac` and anything with a `usize` or a `Vec` add seconds: keep them to
`Disk.lean`, `Barrier.lean` and `Edits.lean`, which no claim uses.
