# opengantry: what the language lacks

1. **Running programs** (blocks `gantry::verify`). `git -C <root> ..` with its exit code, stdout and stderr (32 MB at most) and
   `GIT_OPTIONAL_LOCKS=0`; and the gate command through `/bin/sh -c` in a folder, with the whole environment and 20 MB at most.
   Smallest: `run("/bin/sh", ["-c", command], in: root, env: {..}, most: 20971520)` giving `{ code, out, err }`.
   Meanwhile `verdict_on` in `src/verify.iii` fails with a clear text.
2. **YAML** (blocks missions in YAML): `text.yaml(): Json?`, in YAML 1.2 as the npm package `yaml` reads it. Meanwhile `yaml_mission`
   in `src/missions.iii` fails.
3. **JSON Schema 2020-12** that is known only at run time: `schema.refuses(value): String[]`, with `allOf`, `oneOf`, `if`/`then`,
   `required`, `additionalProperties`, `pattern`, `const`, `enum`, `minItems`, `minLength`. For the same missions.
4. **Who I am, and who runs**: `pid()` and `is_running(pid)`, for a lock that other programs of this machine respect. Meanwhile a `0`
   is in the lock, and the time decides.
5. **Two callers, one run**: a promise that can be kept in memory, so that an identical call joins one that runs.
6. Descriptions are required at each export. The original has functions without one, and its interface says so.
7. JSON with line breaks: `j.pretty()`.

## Faults in the original

- `gantry::verify` never makes a token. Its description and README say that it returns one, but nothing calls `mintVerdictToken`, and
  its answer has no field for it. So no promote can pass with what this worker gives.
- Its answer has fields that its own closed schema doesn't allow (`envelope_schema_version`, `stdout`, `failures`, ..).
- A spoiled lease file stays spoiled until the worker starts again, also when it was repaired.
