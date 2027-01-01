# Workers documentation

This folder collects **procedures** (SOPs) and **shared architecture** for
workers in this monorepo. Per-worker deep docs stay inside each worker folder
(e.g. [`session-manager/architecture/`](https://github.com/iii-hq/workers/tree/main/session-manager/architecture)).

## I want to…

| Goal | Read |
|---|---|
| Add a new worker to the repo | [`sops/new-worker.md`](sops/new-worker.md) |
| Let another coding agent run iii's chats | [`sops/add-an-agent.md`](sops/add-an-agent.md) |
| Scaffold a Rust `deploy: binary` worker | [`sops/binary-worker.md`](sops/binary-worker.md) |
| Wire a Rust worker's console UI into its binary (authoring the UI itself is [`ade/skills/`](../ade/skills/)) | [`sops/injectable-console-ui.md`](sops/injectable-console-ui.md) |
| Ship a version to the registry | [`sops/release.md`](sops/release.md) |
| Show a worker's screenshots in the Worker Store | [`sops/screenshots.md`](sops/screenshots.md) |
| Fix a failed release | [`sops/release.md`](sops/release.md) § Troubleshooting |
| Write a consumer `README.md` | [`worker-readme.md`](https://github.com/iii-hq/workers/blob/main/worker-readme.md) |
| Author `skills/SKILL.md` | [`DOCUMENTATION_GUIDELINES.md`](https://github.com/iii-hq/workers/blob/main/DOCUMENTATION_GUIDELINES.md) |
| Understand public `iii.worker.yaml` fields | [`architecture/iii-worker-yaml.md`](architecture/iii-worker-yaml.md) |
| Understand public Compose and private release metadata | [`architecture/worker-compose.md`](architecture/worker-compose.md) |
| Understand CI gates on a PR | [`architecture/testing-and-ci.md`](architecture/testing-and-ci.md) |
| Integrate with session-manager | [`session-manager/architecture/integration.md`](https://github.com/iii-hq/workers/blob/main/session-manager/architecture/integration.md) |
| Drive a desktop (computer use) | [`computer/architecture/integration.md`](https://github.com/iii-hq/workers/blob/main/computer/architecture/integration.md) |

## Layout

```text
docs/
├── README.md                 # this file
├── sops/                     # step-by-step procedures
│   ├── new-worker.md         # cross-cutting onboarding
│   ├── add-an-agent.md       # what a chat's agent needs, and what is optional
│   ├── binary-worker.md      # Rust binary scaffold
│   ├── screenshots.md        # store screenshots per version
│   └── release.md            # cut, monitor, verify releases
└── architecture/             # shared reference (not step-by-step)
    ├── worker-model.md
    ├── iii-worker-yaml.md
    ├── worker-compose.md
    ├── deploy-modes.md
    ├── testing-and-ci.md
    ├── skills-and-permissions.md
    └── per-worker-architecture.md
```

## Related docs (repo root)

- [`worker-readme.md`](https://github.com/iii-hq/workers/blob/main/worker-readme.md) — consumer README contract
- [`DOCUMENTATION_GUIDELINES.md`](https://github.com/iii-hq/workers/blob/main/DOCUMENTATION_GUIDELINES.md) — `skills/SKILL.md` authoring
- [`tech-specs/`](https://github.com/iii-hq/workers/tree/main/tech-specs) — product-level specs before or alongside implementation
