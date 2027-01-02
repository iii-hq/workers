# ui-runtime: what the language lacks

1. **A JavaScript engine** (blocks the whole worker). It must be the app's own: QuickJS 2026-06-04 with the C of `vendor/iiiui`, because
   the app expects its bin-v1 messages byte for byte. What `script(vm, ask)` in `src/engine.iii` needs:
   - a VM with a heap of 64 MiB, a stack of 1 MiB, no `eval`, and the globals `console`, timers, `queueMicrotask`, `performance.now`
     and `__host_send` (8 MiB a message, encoded as bin-v1);
   - compile a source in another VM within 5 s, and run the result in this one; keep the result by its SHA-256 (64 of them);
   - `deliver(text)`, `run_timers()`, `run_jobs()`, `next_timer()`, `has_jobs()`, `gc()`, `memory()`;
   - a limit in ms for each step, and a stop from another call while it runs;
   - what it sends, while it runs and not only at its end;
   - a thread of its own, so a script of 250 ms holds up nobody.
   Smallest: `using vm = js(heap: 67108864) then vm.close()`, `vm.load(source, within: 2000)`, `vm.call("__vm_receive", text, within: 250)`.
   Another way: the worker stays in Rust, or this part of it does, as a worker that this one calls.
2. **Waking a call that waits**: a promise that another call fulfils. Meanwhile each post starts a turn, and `turn(name)` keeps the order.
3. **A private function that is no event**, and a call to an own function that surely goes through the engine, for the fence. Whether
   `call("ui-runtime::fence", {})` goes there isn't said on any page. If it is answered in the process, the limit for events on their
   way is no limit.
4. **Arguments of the program as settings**, with the environment as the other way to say them.
5. What `misread (why)` says should be usable when values are secret: a text with the place and the expected type, never the value.
