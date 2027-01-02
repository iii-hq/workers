# home

The Home of the [iii app](https://github.com/iii-hq/app) is kept by the
[`cockpit`](https://github.com/iii-hq/workers/tree/main/cockpit) worker, which serves `home::*`. This one has no function
to call: it depends on `cockpit`, so that a project that names `home` gets it. Its only one, `home::moved`, is private,
and tells `cockpit` that no older `home` is coming back, so that it takes over at once.

## Install

```bash
iii call compose::add worker=home
```

A new project needs only `cockpit`, which that brings: `iii call compose::add worker=cockpit`.

## Coming from home 0.2

```bash
iii call compose::update worker=home@latest
```

brings `cockpit` beside it. Without `@latest` a `home` that `compose::add` put in stays at the exact version that it wrote
in `worker-compose.yaml`. What the person and the agents made is still there, and `home` may then be taken out of the
project.

## Configuration

None.
