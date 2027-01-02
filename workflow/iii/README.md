# workflow in iii

The same orchestrator as the Rust worker beside it: the same functions, arguments, answers, texts, settings, queues and stored records,
so it goes on with runs that the other one started. The page in `dist` comes from `ui/` (`build.sh`).

`graph`, `conditions` and `materialize` say what is next, `tick` does it, `outcomes` reads what the harness says, and `starting` begins a
run. `request`, `validate` and `checks` refuse what could not work.

## What differs

- **The schema of `workflow::start`.** Every mistake of a request is told at once, as in the original. For that the arguments must come in
  as they are, so their schema says only JSON, and the fields of a node are described in the text of `nodes`. A field beside `nodes` that
  nobody knows is refused by the language, in its own words.
- **The sweep runs each minute.** `sweep_expression` is read, and only a warning says that another one is not followed.
- **The guidance hook** stays when `inject_guidance` is off, and then changes nothing.
- **Who observes a run that is over** hears its end half a second later. All who wait for that one run hear it again then, with
  `again: true`.
- **JSON Schemas** are checked by `schema.iii` and not by a library: no `format`, `if`/`then`, `dependentSchemas`, `contains`,
  `propertyNames`, and no `$ref` to another document. What it does not know it lets pass. The texts of its faults are its own.
- **Without `default_max_concurrency`** the number of processors comes from Linux, without the limit of a container. Elsewhere it is 1.
- Each `start` and `list` asks the engine whether the stamp hook is there, where the original asks once.
- A JSON answer that can't be read is refused without the position of the fault.
- `workflow::on-config-change` is the function that the language has under that name. There is no `--config` file to start from.

## What is not there yet

- The metrics of the original (runs started and ended, ticks, nodes, how long they took), and the baggage it puts on its calls.
- An empty text finds something in every map that is not empty, a fault of the compiler. Ids are guarded against it. See
  `gaps/workflow.md`.
