# control-plane: gaps

## The clock of a test overtakes an answer
A function that leaves a wait behind (`later() with { wait: false }` with a `sleep(60000)` in it) can not be tested with a call after it: among the orders that `iiic test` tries is one where the 60 seconds pass before a played worker answers, and the call ends with `TIMEOUT`.

```iii
fn later() { sleep(60000) }
test "a call after a wait" {
  with state::get = () => null
  later() with { wait: false }
  const v: Json = call("state::get", { scope: "a", key: "b" })
  expect v == null
}
```
Wanted: time passes only when no answer of a played worker is on its way, or `with clock = ..`.
Meanwhile: `src/whole.iii` puts the portrait in place by hand and does not go through `update`, so the timers of `keeper.iii` and `writer.iii` have no test.

## `x.or("")` on a type with a rule
`config.summary.model.or("")` with `type ModelName = String where ..` stops the call, since the `""` is made a `ModelName`, also when there is a model. The check could say so, since `""` is written there.
Meanwhile: `.map(m => "${m}").or("")`.

## No function kept in a `const`
`const of = (s: String) => ..` is refused. A named `fn` does it.
