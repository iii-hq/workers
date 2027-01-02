# effects

Answers questions about what calls can touch, from the effects that functions declare to the engine. Any agent and any worker can ask.
Nothing that it answers runs a call or grants anything.

- `effects::dependents` tells who else depends on what a call changes: who reads it, who changes it too, and who observes the call.
- `effects::instead` finds functions that work on the same things and stay within given limits, for whoever was refused.
- `effects::plan` says for some calls what each can touch, whether it may run twice, and which of them can run side by side.

The answers go through other functions: one that calls `shop::orders` reads what `shop::orders` reads. Functions that say nothing of
their effects are in `unknown`, so that a short list is never taken for the whole. An effect names a resource and not a key in it: two
functions that keep different things in the `state` worker count as touching the same. So an answer can name too many, and not too few.

`iiic build .` builds it, `iiic test .` runs its tests, and `node tests/live.mjs <engine>` asks it on a real engine.
