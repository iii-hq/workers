# Experiments for the design of the harness in iii

Not the harness. Two small programs that tested the risky ideas of its design.

- `turn/`: `next`, which decides what a turn does next from what is written down, the judgement of a call, and the order of the calls of one reply. `iiic test turn`
- `limits/`: what the engine does for a conversation with limits by effect. Start an engine of this branch's `iii` with `limits/engine.yaml`, then `node limits/run.mjs`. `know.mjs` asks who depends on a thing and what else a refused agent may do
