# Skills and permissions

How agent-facing skill docs and default permissions are managed.

## Skill documentation lifecycle

### Authoring

Each worker may ship `skills/SKILL.md` — a lean intent doc for agents (when to
use, boundaries, function catalogue). It is optional, including when other
markdown documents exist under `skills/`. **Not** JSON schemas or worked
examples; those live in `iii get function info`.

Author per [`DOCUMENTATION_GUIDELINES.md`](../../DOCUMENTATION_GUIDELINES.md).

### PR validation

Skill documents are optional for every worker. PR validation does not require a
canonical `skills/SKILL.md` entrypoint.

### Publish

Skills travel inside the deployment descriptor. `deployment_compiler.py` calls
`build_skills_payload.collect_skills` for every worker and writes the result to
`registry_projection.skills`, keyed exactly as `POST /w/<worker>/skills`
expects:

| Source file | Payload key |
|---|---|
| `<worker>/skills/SKILL.md` | `SKILL.md` |
| `<worker>/skills/<rel>.md` (any depth; `prompts/` and `agents/` segments excluded) | `skills/<rel>.md` |
| `<worker>/agents/<id>.md` | `agents/<id>.md` |

A worker with no markdown projects `skills: {}`, which is the Registry's
explicit "no skills on this version" snapshot. Release Control reads the
projection from the build manifest and publishes it with
`POST /w/<worker>/skills` right after `/publish`, for every version it
publishes: the Registry attaches skills per immutable version, and neither a
channel move nor `releases/finalize` copies them from a candidate to the
stable version.

## iii-permissions.yaml

Repo-root [`iii-permissions.yaml`](../../iii-permissions.yaml) defines default
agent-callable surfaces. No worker loads it when it runs: the policy in force is
the `approval-gate` configuration entry, which a person changes in the console.
Tests of `fp` keep the calls it refuses as steps in line with the denies here.

### Rule syntax

```yaml
rules:
  - '!function_id'    # deny (quote required — bare ! is YAML tag syntax)
  - 'worker::*'       # allow glob
  - function_id       # allow exact match
```

**First match wins.** No match → `needs_approval`.

### Conventions for new workers

| Surface type | Default |
|---|---|
| Transcript / config mutators | Deny (`!session::append`, `!configuration::set`, …) |
| Operator / health signals | Deny (`!shell::config-status`, internal reload hooks) |
| Read-only introspection | Allow (`engine::functions::list`, `coder::read-file`, …) |
| Sensitive reads | Leave unmatched → approval-gated |

Precedent: `session-manager` block — deny all writes and `session::store::*`;
reads stay at default approval. The harness refuses these writes to its agents
whatever the policy says, all but `session::archive` and `session::unarchive`.

For the configuration worker, `configuration::list` and
`configuration::schema` are read-only and allowed. `configuration::get` is a
sensitive read and needs approval by default when the gate is configured. When
approval-gate configuration is unavailable, the Console fallback permits both
`configuration::get` and `configuration::set` for existing entries. With the
gate configured, `configuration::set` follows its deployment rules; the
repository default denies it. Agents cannot call
`configuration::register`. Direct Console configuration pages and
worker-to-worker configuration calls use privileged paths; this agent policy
does not change them.

A function that gets a new name and goes on under the old one has a line in
[`crates/renamed-functions`](../../crates/renamed-functions/src/lib.rs): a rule
that a person wrote to refuse it, or to be asked first, then holds under both
names. An allow does not carry over, so the new name needs its own rule here,
before a deny of the old name that is not meant for it.
The same crate says which function goes by what is said of another:
`cockpit::widgets::push` by `cockpit::widgets::write`. It needs no rule here,
and one that names it counts for itself: the first rule that fits decides, and a
person's rule about a push alone is their choice. In the lists of a turn
(`functions.allow`, `deny`, `ask`) a deny wins over everything, so there a deny of
`write` refuses the push too, whatever list names it. The two differ on purpose.
`approval-gate` and `harness` read both tables. `workflow` does not: it reads the
caller's policy for a function node alone, whose functions are all of `fp`, and
needs the table on the day one of those is renamed.

Update [`iii-permissions.yaml`](../../iii-permissions.yaml) when adding a worker
whose functions agents should or should not call without approval.

## Related

- New worker checklist: [`../sops/new-worker.md`](../sops/new-worker.md) §7–§8
- session-manager integration permissions: [`session-manager/architecture/integration.md`](../../session-manager/architecture/integration.md) §2
