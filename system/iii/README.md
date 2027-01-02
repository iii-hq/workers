# system in iii

The same worker as the Rust one beside it: the same functions, series, events, texts and native app. The app comes from `native-ui/`
(`build.sh`).

`places` and `devices` say what the machine has, `sensors` its temperatures and fans. `reading` takes one sample, `history` keeps them,
`sampler` is the loop, and `snapshot` tells everything now. `streams` runs what is measured only while somebody observes it, from
`processes`, `roster` (iii's workers) and `containers`.

## What differs

- **Settings** are in the entry `system` of the configuration worker, with the names and defaults of `config.yaml`, and a change is there
  at once. There is no `--config`, and a field that nobody knows is not refused.
- **A figure that is not known** is left out of `system::snapshot` where the original says `null` (`pressure`, `battery`, `cpu.usage`, ..).
  In lists (`cpu.cores`, the points of `system::history`) it is `null` as before.
- Docker is asked at `/run/docker.sock` only.

## What is not there yet

Each waits for something that the language has no function for (`gaps/system.md`):

- **The space of volumes.** `system::snapshot` has no `volumes`, `system::volumes` lists them without their size, and `space` and
  `space:<mount>` are only gaps.
- **NVIDIA GPUs**, which answer only through their library (NVML). AMD's are there.
- **The health of NVMe drives.** Each says `unsupported`, with its model and temperature. The original says `permission` when it is not
  root, which is the usual case.
- **macOS.** The worker ends at its start there, and says why.
- The command line: `--sample`, `--options`, `--soak`, `--manifest`.

It has not run against an engine or a real `/proc` yet: the tests have the texts of these files, and not the files.
