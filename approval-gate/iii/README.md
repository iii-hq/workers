# approval-gate, in iii

The `approval-gate` worker written in the iii language: the same functions, settings, stored records and events as the
Rust worker in the folder above, which stays the one that is released.

```bash
iiic build .
iiic test .          # the rules, the floor, the grants, the redaction
tests/run.sh         # also the gate, the inbox and the decision together, with a State and a harness that are played
```

What is different:

- A stored setting that does not fit ends the worker at the start. Later, `null` or a setting that does not fit keeps the
  last good one. What is wrong is logged by its place, never with its value.
- In `equals` and `one_of`, `1` and `1.0` are the same number.
- Changes of the settings of one session take turns.
- `approval::on-config-change` is the function of the language. The strict reading is an observer beside it.

What is not there:

- `--config <file>`: the first settings from a file. With it the worker does not start, so nobody runs without the rules of
  that file. `--manifest` is not there either.
- In the schema of the settings, the parts of a rule and the patterns that the floor refuses. The worker refuses them itself.
- A log line that says whether the engine took the observer of `harness::hook::on-pre-call`.
- Patterns in `matches` with `\p{..}` or `&&` in a set. Such a rule is refused, and then only the deny lines run.
