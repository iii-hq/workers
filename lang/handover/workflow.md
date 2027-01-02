# What the workflow worker needs of the language

1. **WRONG ANSWERS: a map or set that is not empty says that it has `""`**: as 3 of kanban.md. `graph.iii` and `checks.iii` guard the ids.
2. **All arguments as one value, with a schema of a type.** `workflow::start` tells every mistake of a request at once, also unknown fields.
   Wanted: `export fn start(...request: Json as RunRequest)`. Now: each argument is `Json?`, and the prose of `nodes` is the contract.
   `all request: Json` takes unknown fields too, but its schema is open: it would say nothing of any field.
   A field that nobody knows is refused before the function runs, so it is told alone.
6. **JSON Schema in the library**: `schema.misfits(value): String[]` and `schema.fault(): String?`. Now: `schema.iii` and `schema_fault`
   in `shapes.iii`, for the usual keywords.
7. **Globs in the library**, as the harness reads them: `glob.fits(id): Bool?`. Now: `glob_fits` in `caller.iii`.
8. **Metrics**: `metric.count("runs_started")`, a histogram and a gauge. Nothing stands for it.
9. **How many processors this process may use**: `processors()`. Now: `/sys/devices/system/cpu/online`.
10. **Where JSON breaks off**: `text.json()` says no position.
12. **Text or object or array** in a schema (`reads`, `output`, `fanout`, `at`): as 6 of kanban.md.
