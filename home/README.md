# home

The Home of the [iii app](https://github.com/iii-hq/app) is kept by the
[`cockpit`](https://github.com/iii-hq/workers/tree/main/cockpit) worker, which serves `home::*`. This one has no function
of its own: it depends on `cockpit`, so that a project that names `home` gets it.

## Install

```bash
iii call compose::add worker=home
```

A new project needs only `cockpit`, which that brings: `iii call compose::add worker=cockpit`.

## Coming from home 0.2

```bash
iii call compose::update worker=home
```

brings `cockpit` beside it. What the person and the agents made is still there, and `home` may then be taken out of the
project.

## Configuration

None.
