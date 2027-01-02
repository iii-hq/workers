# eval

## YAML (blocks `eval::start-validation`)

Reading a YAML text as `Json` and writing one, with the order of the names kept. A stack of the E2E gets another `harness` container
and other kits, and goes back as YAML.

```iii
const stack = text.yaml()
stack.yaml_text()
```

Meanwhile `fn stack_yaml(..)` in `src/commits.iii` throws. The name in an `iii.kit.yaml` is found with a pattern.

## The window of an earlier step (blocks `eval::reproduce`), a gap of the Harness and not of iii

The original links the crate `harness` and calls `harness::window::build`, `frozen_runtime_context` and `agent_call_schema`. A worker in
iii has only functions of the mesh, so the Harness needs one: session, entry id in, and out the messages as the model saw them, the
runtime context and the schema of `agent_call`. Meanwhile `fn harness_window(..)` in `src/rebuild.iii` throws.

## Smaller things

- An answer that is one of two records without a field that tells them apart has no type. `eval::start-validation` answers `Json`.
- The JSON schema of a type of the program can not be asked for. The one that the analyst must keep to is `investigation-schema.json`, made
  once from the golden schema; it must be changed together with `InvestigationOutput`.
- An observer can not wait until `start()` is done.
- A float that is whole loses its `.0` as JSON (`5.0` becomes `5`), which changes a hash over it. `float_text` writes it by hand.
