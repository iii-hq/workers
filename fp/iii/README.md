# fp in iii

The same functions, answers, refusals, limits and guidance as the Rust worker, from `src/`:

- `transforms.iii` has the transforms, `functions.iii` puts them in the mesh and into pipes.
- `refusals.iii` says what a step may not be. `authority.iii` has the approval gate, the file scope and the keys that stay here.
- `pipe.iii`, `batch.iii`, `condition.iii` and `guidance.iii` have the function that they are named after.

## What differs
- `fs_scope` is in the published schemas of `fp::pipe` and `fp::batch`, as iii can not hide a field. The harness still overwrites
  or takes away what a model writes there.
- The observer that adds the guidance is always there. With `inject_guidance` off it changes nothing. The original takes the
  observer away. The original also gives the guidance to the harness as `inject_prompt`; here the function answers with the
  whole prompt, and so the harness calls it at each turn.
- With `concurrency`, the calls of a batch are dealt out to so many lanes. A slow call holds up the later ones of its lane, where
  the original gives the next call to whoever is free. Never more run at once than asked for.
- What is wrong with the arguments of a step is said in iii's words.
- `fp::on-config-change` is not there: the language looks after the settings by itself.
- When the configuration worker does not answer at the start, the original goes on with the defaults. What iii does then has not
  been tried.
- `--url` is not there. `III_URL` is.

## Not tried
No engine has run this. The tests cover the transforms, the refusals, the scope and the pipes that need no call.
