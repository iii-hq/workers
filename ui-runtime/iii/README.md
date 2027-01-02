# ui-runtime, in iii

Runs workers' native-UI scripts for the iii app, written in the iii language.

## What is not there yet: the engine that runs the scripts

This worker is the loop around a JavaScript engine, and the language has none. `ui-runtime::open` checks its arguments, finds the
bundle, checks its hash, and then fails with `NO_SCRIPT_ENGINE`. So no screen opens, and `post`, `renew` and `gc` know no VM. Keep the
original for the iPhone and the iPad.

What is there: the functions and their checks, the order of the posts and how they are held, the queue, the lease, the turns with their
limits, the events with one `seq` for each VM, and the limit for events on their way. `script` and `script_engine` in `src/engine.iii`
stand for the engine. The turns were never run with one.

## What differs

- The settings are `UI_RUNTIME_MAX_VMS` and `UI_RUNTIME_LEASE_MS`. The flags `--max-vms` and `--lease-ms` are not there.
- A request that can't be read is refused with `INVALID_ARGS` and one text for all. The original says which field it was. Neither
  repeats a value.
- `ui-runtime::fence` is internal, but not private.
- No bytecode is kept between two VMs of one bundle.
- An observer's arguments with a wrong name are refused in the language's words.
