---
name: system
description: >-
  Read the machine the iii engine runs on: CPU, memory and swap, load,
  temperatures, GPUs, disk I/O and space, and network, now or over the last
  minute, 15 minutes, hour or 24 hours. Use it to answer "is the machine
  busy, hot, out of memory or out of disk?", to see what a build or a model
  did to the GPU, or to check a container's or VM's limits.
---

# system

The system worker reads the host the engine runs on (Linux `/proc` and
`/sys`, macOS IOKit) and keeps up to 24 hours of each figure in memory.

## Now

```bash
iii call system::snapshot
```

The host (name, OS, kernel, uptime, `virtual` when it runs in a container or
a VM, whose `/proc` then describes that sandbox), the CPU (model, threads,
`usage` %, `mhz`, `load` 1/5/15), memory and swap in bytes, every
temperature sensor (`temps`, the CPU's first with id `cpu`), each GPU (`busy`
%, `vram_used`/`vram_total` bytes, `c`), disk (`read_bps`, `write_bps`,
`busy` %), volume (`total`, `used`, `available` bytes) and physical network
interface (`rx_bps`, `tx_bps`). `net_virtual` names the interfaces left out
(Docker bridges and veths, tunnels, loopback).

## Over time

```bash
iii call system::history series='["cpu","ram","temp"]' window=1h
```

`window` is `1m` (a point a second, only filled while someone observes
`system::on-sample`), `15m` (10 s points), `1h` (1 min) or `24h` (15 min).
The answer is `{ window, step_s, end_at, series: { <key>: [number | null] } }`,
oldest first; `null` is a gap (the worker was not running, or the figure was
unknown). Leave `series` out for every series.

Keys: `cpu`, `ram`, `swap`, `gpu`, `vram` (%), `load`, `temp` (°C),
`disk.read`, `disk.write`, `net.rx`, `net.tx` (B/s), `space` (% of `/`), and
per device `gpu:<id>`, `vram:<id>`, `disk.read:<id>`, `disk.write:<id>`,
`net.rx:<id>`, `net.tx:<id>`, `space:<mount>`.

## Notes

- Percentages of memory are of the total (`used` = total − available);
  `space` is of what can be filled, as `df` counts it.
- An agent does not need to observe `system::on-sample`: one snapshot or one
  history read answers a question, and observing makes the worker sample
  every second until the observer is disposed of.
