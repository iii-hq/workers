---
name: iii-node
description: >-
  Build and maintain portable TypeScript/Node.js iii workers using a
  single-package backend plus injectable Console UI structure, configuration
  integration, coordinated development watchers, and worker-compose wiring.
---

# iii-node

Use this skill to create or restructure a Node.js/TypeScript iii worker, especially when the worker ships an injectable UI into the iii Console. This skill is self-contained and may be copied into a different project; do not assume any example worker, monorepo, sibling package, or repository-specific path exists.

## Required references

Read the relevant references before implementing:

- [`configuration.md`](./configuration.md) — bundled beside this file: schema-validated configuration registration, reads, updates, and reacting to updates through `configuration::on-updated`.
- The UI half lives in the `ade-worker-design` skill (`directory::skills::get { "id": "kanban/ade-worker-design/<name>" }`) and belongs to the iii ADE Worker Designer profile:
  - `console-injectable-ui` — the complete injectable UI contract, host APIs, asset registration, hot reload, responsiveness, and validation requirements.
  - `console-design` — the Console visual system, component grammar, tokens, typography, spacing, and interaction rules.
  - `patterns` — concrete recipes for record-shaped UIs: boards with lanes and drag-and-drop, a record screen that opens as its own pane, activity timelines with threaded comments, creation modals, chat cards for agent calls, settings forms, and live updates.

This file still owns the worker-side half of an injectable UI — the build script, the asset content function and its observers, the dev watchers — because those ship inside the worker package. The pages, renderers, forms and styles themselves are the designer's work; when a ticket needs them, hand them to `ade-worker-designer` rather than improvising markup here.

### Precedence for this Node scaffold

This file is the source of truth for the **single-package Node layout, npm dependency, build outputs, worker-side UI delivery, development process, and Compose block**. Use the references above as the source of truth for the **current host API, UI components, accessibility, responsive behavior, configuration semantics, and visual design**.

The injectable UI reference may describe repository-internal `workspace:*` dependencies, local `file:` dependencies, a root workspace file, or a separate `<worker>/ui/package.json`. Those instructions do **not** apply to this portable Node scaffold. Use one package at the worker root and consume the public npm package:

```json
"@iii-dev/console-ui": "0.1.0"
```

Do not use `file:`, `link:`, or `workspace:*` for this dependency.

Any repository path mentioned by a reference—such as `packages/console-ui`, `ade/`, `database/`, `state/`, `iii-directory/`, or `app/`—is an optional upstream example, not a required destination-project file. If such a path is absent, do not search for it, recreate its surrounding monorepo, or block implementation on it. Use the self-contained templates in this file, the installed `@iii-dev/console-ui` public types, and the runtime contracts available in the destination project.

## Choose project identifiers once

Before creating files, resolve these placeholders and use them consistently:

| Placeholder | Meaning | Example form |
|---|---|---|
| `<worker-name>` | Stable lowercase worker identity used by iii and asset paths | `issue-board` |
| `<worker-directory>` | Directory containing the worker package, relative to `worker-compose.yaml` | `./workers/issue-board` |
| `<worker-title>` | Human-readable title in natural casing | `Issue board` |
| `<worker-description>` | One-line capability description | `Tracks project issues and activity.` |
| `<configuration-id>` | Stable configuration form family; normally `<worker-name>` | `issue-board` |
| `<page-id>` | Globally distinct Console extension page id | `issue-board-manager` |
| `<env-prefix>` | Upper-snake-case environment prefix derived from the worker name | `ISSUE_BOARD` |

Do not copy an example name into generated code. Replace every angle-bracket placeholder. Keep `<worker-name>` consistent across:

- `registerWorker({ workerName })`;
- function ids such as `<worker-name>::resource::action`;
- UI content function id `<worker-name>::ui-content`;
- injectable asset paths `<worker-name>/page.js` and `<worker-name>/styles.css`;
- CSS scope `[data-iii-ui="<worker-name>"]`;
- configuration id unless the domain requires a separate stable form family;
- `iii.worker.yaml` name;
- the `worker-compose.yaml` container key when practical.

Use lowercase `[a-z0-9._-]` path segments for injectable assets. Never derive identifiers from a display title at runtime.

## Canonical project shape

Keep backend and UI in one Node package:

```text
<worker-directory>/
  package.json
  pnpm-lock.yaml
  tsconfig.json
  iii.worker.yaml
  scripts/
    dev.mjs
  src/
    index.ts
    ...domain modules
  test/
    ...Node tests
  ui/
    build.mjs
    tsconfig.json
    page.tsx
    styles.css
    ...renderers, parsers, hooks, and widgets
  dist/                         # generated; do not hand-edit
    index.js                    # compiled backend
    ...compiled backend modules
    ui/
      page.js                   # injectable ESM bundle
      styles.css                # injectable scoped CSS
```

This is intentionally **not** a second UI package. The root `package.json` owns TypeScript, React types, esbuild, and `@iii-dev/console-ui`. Backend TypeScript compiles to `dist/`; esbuild writes UI assets to `dist/ui/`.

Keep domain logic, validation, persistence, and iii registrations under `src/`. Keep Console-only parsing, rendering, hooks, and scoped styles under `ui/`. The UI invokes backend functions through `host.iii`; it does not import backend implementation modules or access backend files directly.

## Root `package.json`

Use this shape and adapt only versions the destination project deliberately controls:

```json
{
  "name": "<worker-name>",
  "version": "0.1.0",
  "private": true,
  "description": "<worker-description>",
  "type": "module",
  "engines": {
    "node": ">=22"
  },
  "packageManager": "pnpm@10.18.2",
  "scripts": {
    "build": "tsc -p tsconfig.json && pnpm run build:ui",
    "build:ui": "tsc -p ui/tsconfig.json --noEmit && node ui/build.mjs",
    "typecheck": "tsc -p tsconfig.json --noEmit && tsc -p ui/tsconfig.json --noEmit",
    "test": "tsx --test test/*.test.ts",
    "start": "node dist/index.js",
    "dev": "node scripts/dev.mjs"
  },
  "dependencies": {
    "iii-sdk": "<project-approved-version>"
  },
  "devDependencies": {
    "@iii-dev/console-ui": "0.1.0",
    "@types/node": "^22.10.0",
    "@types/react": "^19.2.14",
    "esbuild": "^0.25.0",
    "tsx": "^4.19.0",
    "typescript": "^5.9.2"
  }
}
```

Pin `@iii-dev/console-ui` to exactly `0.1.0` unless the user explicitly requests another published version. Run `pnpm install` after writing or changing the package file. Verify the lockfile resolves it from npm and contains no `file:`, `link:`, or workspace resolution for that package.

pnpm 10+ refuses to run dependency build scripts until they are approved, and pnpm 11 re-checks that before every `pnpm run` — so `pnpm test` and `pnpm build` fail with `ERR_PNPM_IGNORED_BUILDS` even though `pnpm install` “succeeded”. Approve esbuild declaratively instead of running the interactive `pnpm approve-builds`: create `pnpm-workspace.yaml` beside `package.json` with

```yaml
allowBuilds:
  esbuild: true
```

(add whatever else the install reports as ignored, with `false` for packages that do not need scripts) and run `pnpm install` again.

Do not guess the `iii-sdk` version. Preserve the destination project's compatible version when one exists; otherwise select a published version intentionally and validate it against the current SDK reference.

## TypeScript configuration

Create a backend `tsconfig.json`:

```json
{
  "compilerOptions": {
    "target": "ES2023",
    "module": "NodeNext",
    "moduleResolution": "NodeNext",
    "outDir": "dist",
    "rootDir": "src",
    "strict": true,
    "noUncheckedIndexedAccess": true,
    "esModuleInterop": true,
    "skipLibCheck": true,
    "types": ["node"]
  },
  "include": ["src/**/*.ts"]
}
```

Create `ui/tsconfig.json`:

```json
{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "Bundler",
    "jsx": "react-jsx",
    "strict": true,
    "skipLibCheck": true,
    "noEmit": true,
    "types": ["react"]
  },
  "include": ["./**/*.ts", "./**/*.tsx"]
}
```

Use explicit `.js` extensions in relative imports written in backend TypeScript when required by `NodeNext`, even though the source file itself ends in `.ts`.

## Node SDK rules

Before writing or changing worker SDK code, read the current Node SDK reference at <https://iii.dev/docs/reference/sdk-node.md>. Do not write SDK calls from memory.

Import the factory and call registration methods on the returned client:

```ts
import { registerWorker } from 'iii-sdk'

const iii = registerWorker(
  process.env.III_ENGINE_URL ?? process.env.III_URL,
  {
    workerName: '<worker-name>',
    workerDescription: '<worker-description>',
    invocationTimeoutMs: 30_000,
  },
)
```

If passing `undefined` as the address is incompatible with the installed SDK types, omit the first argument and let `III_URL` resolve according to the current SDK reference. Do not invent connection setup beyond the documented API.

Import only actual top-level SDK exports such as `registerWorker` and, when needed, `CallAction`, `ObserveRejection`, `EngineSources` or documented types. Do not import or destructure `registerFunction`, `observe`, `call`, or other client methods as top-level exports. Call `iii.registerFunction(...)`, `iii.observe(...)`, and `iii.call(...)`. The `IIIClient`, `Observer` and `Call` types come from `iii-sdk`.

### Namespaces

A Compose project usually runs its workers in a project namespace (`III_NAMESPACE` is set by Compose); the engine-hosted workers (`configuration`, `state`, `engine::*`) live in `default`. Consequences:

- Calls to engine-hosted functions from the worker need `namespace: 'default'` on `iii.call`; calls to the worker's own functions and other project workers omit it.
- `iii.observe` of an engine-hosted source (`configuration::on-updated`) and of another project worker's function (`ade::ui::asset`) both resolve without a source `namespace`; do not set one.
- An event function the worker registers lands in the worker's namespace; console tabs and the harness observe it without extra configuration.
- The harness and the console reach the worker's functions by bare id; never prefix ids with a namespace.

Every public function must provide:

- a stable namespaced id such as `<worker-name>::resource::action`;
- a concise description;
- `request_format` and `response_format` JSON Schemas;
- a handler whose input/output actually matches those schemas.

A small helper can keep registrations consistent:

```ts
function registerFunction<TInput, TOutput>(
  id: string,
  description: string,
  requestFormat: Record<string, unknown>,
  responseFormat: Record<string, unknown>,
  handler: (payload: TInput) => Promise<TOutput>,
) {
  return iii.registerFunction(id, handler, {
    description,
    request_format: requestFormat,
    response_format: responseFormat,
  })
}
```

Handle shutdown cleanly:

```ts
const shutdown = async () => {
  await iii.shutdown()
  process.exit(0)
}

process.on('SIGINT', shutdown)
process.on('SIGTERM', shutdown)
```

Keep data validation and domain logic in backend modules rather than duplicating it in the injected UI.

## Configuration

Follow [`configuration.md`](./configuration.md). For a configurable worker:

1. Choose a stable `<configuration-id>`, normally `<worker-name>`.
2. Read any existing value before registration when preserving operator data matters.
3. Call `configuration::register` at startup with an id, name, description, JSON Schema, and an `initial_value` only when no value exists.
4. Read and validate the effective value before constructing resources that depend on it.
5. Register an internal reload function with accurate request/response schemas and `metadata: { internal: true }` when appropriate.
6. Observe `configuration::on-updated` with that function as the target, filtered on `input.id` and `input.event_type`, with `capture: ['output']` (the target reads the event at `payload.output`).
7. In the UI, register a purpose-built form with `host.configForms.register(...)`; never fall back to a raw JSON textarea.
8. Set `configurationId` on the page registration so the Console exposes the standard settings action.

A worker-to-worker call still routes through iii:

```ts
async function configurationCall<T>(
  functionId: string,
  payload: Record<string, unknown>,
): Promise<T> {
  return iii.call({
    function_id: functionId,
    namespace: 'default',
    payload,
    timeoutMs: 10_000,
  }) as Promise<T>
}
```

Use an explicit namespace only when required by the destination deployment (see Namespaces above; `default` is required for `configuration::*` when the project runs under a Compose namespace). Copy the exact event fields from `engine::functions::info { function_id: 'configuration::on-updated' }` (its `response_format`) rather than assuming them. Preserve unknown configuration fields and `${ENV:default}` templates as required by the bundled references.

Contract details the live registry does not advertise:

- `configuration::register` is hidden from `engine::functions::list` and `engine::functions::info` reports it as not available; it still exists (see `engine::workers::info { name: 'configuration' }`). Its payload is `{ id, name, description, schema, initial_value?, metadata: { ui_form: '<configuration-id>' } }`. Re-registering with `initial_value` **replaces** the stored value, so pass it only when the read below returned nothing.
- `configuration::get { id }` throws when the id is not registered yet; treat that error as “no value” during startup, register, then read again (with defaults expanded) to obtain the effective value.
- The persisted file is `<config dir>/<id>.yaml` with `id`, `name`, `description`, `metadata`, and `value`.
- `configuration::on-updated` is called with `{ id, event_type, name, description, schema, old_value, new_value, type: 'configuration' }` and takes no args; observe it with `filters: { 'input.id': { $eq: '<configuration-id>' }, 'input.event_type': { $eq: 'configuration:updated' } }` and `capture: ['output']`.
- Relative paths in configuration should resolve from a stable root. Resolve them against the project root (the nearest ancestor of the worker directory that contains `worker-compose.yaml`, overridable by an env var), not the process cwd, and expose the resolved path through a small `<worker-name>::config::info` function so the settings form can show it.

## Live updates (own event function)

When other tabs, agents, or workers must react to changes without polling, the worker hosts an event function and calls it after each change. Its handler returns the event, and that return value is what every observer receives as the `output` of the `Observed` envelope:

```ts
import { CallAction } from 'iii-sdk'

const CHANGE_FN = '<worker-name>::on-change'

type ChangeEvent = {
  event: string
  event_id: string // '<record id>/<its version>': the same when a change is delivered twice
  record_id: string
  record?: Record<string, unknown>
  at: string
}

iii.registerFunction(CHANGE_FN, (event: ChangeEvent) => event, {
  description:
    'Called after every mutation with the whole record. Observe it; filter on input.record_id or input.event.',
  request_format: changeEventSchema,
  response_format: changeEventSchema,
  private: true, // only this worker calls it; anyone may observe it
})

async function emit(event: ChangeEvent) {
  if (!iii.isObserved(CHANGE_FN)) return // nobody is watching: skip the call
  // fire-and-forget: a slow observer must not hold the write that produced the event
  await iii.call({ function_id: CHANGE_FN, payload: event, action: CallAction.Void() })
}
```

Emit from the store after each persisted mutation and include the **whole record** in the payload so consumers can upsert without a round trip, unless it holds private text or text written by others: then send its id, and consumers read it with your function whenever an event has no record. The UI side of this contract is in the designer's `console-injectable-ui` (`host.iii` → live data) and `patterns` §8.

When a person follows one thing the worker reads until it is done (an issue, a channel, a page), give it a watch as well: `<worker-name>::<thing>::watch`, `unwatch` and `watch-status` beside a private `<worker-name>::<thing>::on-event`. The caller chooses a `watch_id`, observes with it as an arg, waits until the observer is active, then calls `watch`, which answers the state now. Require `watch_id` in `args_format` and compare it in `onObservationMatch`: without that hook every observer gets every watch's events.

```ts
const EVENT_FN = '<worker-name>::<thing>::on-event'

iii
  .registerFunction(EVENT_FN, (event: WatchEvent) => event, {
    description: 'Something to act on in a watched <thing>. Observe it with args { watch_id } before you call watch.',
    args_format: {
      type: 'object',
      properties: { watch_id: { type: 'string' } },
      required: ['watch_id'],
      additionalProperties: false,
    },
    request_format: watchEventSchema,
    response_format: watchEventSchema,
    private: true,
  })
  .onObservationMatch({
    observer: (obs) => String(obs.args.watch_id),
    call: (call) => call.input.watch_id,
  })

// Ask for this watch, right before the call. `iii.isObserved(EVENT_FN)` alone is true as soon as
// anybody observes any watch, and the news of a chat that is away would go to nobody.
const isThere = (watch_id: string) => iii.isObserved(EVENT_FN, { input: { watch_id } })
```

- **What an event says:** `event_id`, `watch_id`, `final_event`, and `items` with one entry for each change, each with its own `event_id` and `kind`. An observer skips the items it has seen.
- **When it is called:** only for something to act on, never for the account's own changes. While `isThere` says no, hold the news and tell it as one event when the chat observes again.
- **Store each watch, and what it has already reported,** in `state` or the worker's own store, and load them at the start before you look at anything. A watch in memory alone is gone after a restart, and its chat waits forever. Write news down before you call `on-event`, with a plain `iii.call` that you wait for, not with `CallAction.Void()` as above, and mark it as told when the call has returned. A restart then loses nothing that was not told, and can tell something twice, with the same ids: an observer that must act once keeps the ids it has handled in `state` or a store of its own, so that its restart does not repeat the action. The call does not say whether an observer's target got the event, so one that leaves at that moment can miss it: say in the description of `watch` that a chat reads the thing once more after it observes again.
- **It ends by itself:** when the thing is done, at `expires_at`, when nobody has observed it for a while, or after repeated read failures. Its last event has `final_event: true` and says why in `stopped_because`, as `watch-status` does, and waits for an observer like other news. Only a watch that ended because nobody observed it, or by `unwatch`, has no last event.

Consumers choose what they want with filters on the event, each with an explicit operator, and pass their metadata as an observe option:

```ts
iii.observe(
  {
    function_id: '<worker-name>::on-change',
    filters: { 'input.record_id': { $eq: recordId }, 'input.event': { $in: ['record.updated'] } },
    capture: ['output'],
  },
  '<other-worker>::on-record-changed',
  { metadata: { team: 'ops' } },
)
```

**Observer metadata stays with the observer.** The engine hands it to the target as the handler's **second argument** on every delivery; the worker that hosts the event function never sees it and never forwards it. Never merge metadata into the event.

**Args only for per-observer work.** An event that happens anyway takes no args: consumers select with filters. Give the function `args_format` only when the worker must do something per observer — start a watch or a timer, enforce a cap, shape a different payload — and read `obs.args` in its hooks (`.onObserverAdded`, `.onObserverRemoved`, `.onObservationMatch`). Reject a bad observer by throwing `new ObserveRejection(code, message)` from `onObserverAdded`, and list the codes in the README.

## Injectable UI builder

Create `ui/build.mjs`:

```js
import esbuild from 'esbuild'

const options = {
  entryPoints: ['ui/page.tsx', 'ui/styles.css'],
  bundle: true,
  format: 'esm',
  jsx: 'automatic',
  outdir: 'dist/ui',
  external: [
    'react',
    'react-dom',
    'react-dom/client',
    'react/jsx-runtime',
    '@iii-dev/console-ui',
  ],
  logLevel: 'info',
}

if (process.argv.includes('--watch')) {
  const context = await esbuild.context(options)
  await context.watch()
  console.log('[ui] watching TSX and CSS files')
} else {
  await esbuild.build(options)
}
```

All five externals are required. Bundling React creates a second React instance and causes invalid hook calls. Bundling `@iii-dev/console-ui` bypasses the Console's runtime contract. Do not bundle an editor; use the Console's shared editor components.

## Injectable UI entrypoint

Structure `ui/page.tsx` as ordinary React that default-exports `setup(host)`. Read the package's public types before using components; never guess an export or prop. In this portable layout the types are at `node_modules/@iii-dev/console-ui/index.d.ts` (read it in full after `pnpm install`; `README.md` beside it documents `host.panels.open` and the chat integrations) — the `packages/console-ui/...` path some references mention does not exist here.

The package exports no icon components and injected bundles must not add an icon dependency: author the few 16 px glyphs the page needs as inline SVG components (Lucide path data, `viewBox="0 0 24 24"`, `width`/`height` 16, `stroke="currentColor"`, `strokeWidth` 2, `aria-hidden`), and pass component types (not elements) where a prop such as `EmptyState.icon` asks for one.

```tsx
import {
  PageHeader,
  PageMain,
  PageShell,
  type Host,
  type PageRenderProps,
} from '@iii-dev/console-ui'

function WorkerPage({
  host,
  onRequestClose,
}: PageRenderProps & { host: Host }) {
  return (
    <PageShell className="<worker-name>-ui-shell">
      <PageHeader
        title="<worker-title>"
        description="<worker-description>"
        onClose={onRequestClose}
      />
      <PageMain className="<worker-name>-ui-main">
        {/* Compose the domain-specific page here. */}
      </PageMain>
    </PageShell>
  )
}

export default function setup(host: Host) {
  host.pages.register({
    id: '<page-id>',
    title: '<worker-title>',
    configurationId: '<configuration-id>',
    render: (props) => <WorkerPage host={host} {...props} />,
  })

  // Register only surfaces that are implemented.
  // host.configForms.register('<configuration-id>', WorkerConfigForm)
  // host.functionCalls.register(createFunctionRenderer())
  // host.observerRenderers?.register(createObserverRenderer())
}
```

If the worker has no configuration, omit both `configurationId` and the config form. If it has configuration, implement and register the form; do not advertise settings without a corresponding interface.

The page body is the designer's work: `kanban/ade-worker-design/console-injectable-ui` covers narrow panes, loading/error/empty states, renderer fallthrough, redaction, dirty state, live updates, accessibility, and real-Console testing; `kanban/ade-worker-design/console-design` covers visual decisions.

Every selector in `ui/styles.css` must be scoped under `[data-iii-ui="<worker-name>"]`:

```css
[data-iii-ui="<worker-name>"] .<worker-name>-ui-main {
  min-width: 0;
  min-height: 0;
  overflow: auto;
}
```

Use shared tokens and components from the bundled references. Do not use Tailwind classes in injected markup, unscoped selectors, hard-coded theme colors, decorative gradients, or a custom control system. Prefix custom keyframe names with the worker name because keyframes are global.

## Worker-side asset delivery

Node workers implement the injectable UI wire contract directly:

1. Build first, so `dist/ui/page.js` and `dist/ui/styles.css` exist.
2. From compiled `dist/index.js`, read them with URLs relative to `import.meta.url`.
3. Register one content function accepting `{ path }` and returning `{ content, content_type }`.
4. Observe `ade::ui::asset` once per asset, with the content function as the target:
   - args `{ kind: 'script', path: '<worker-name>/page.js' }`;
   - args `{ kind: 'style', path: '<worker-name>/styles.css' }`.
5. Keep the first path segment equal to `<worker-name>`; it defines the CSS scope.
6. Reject unknown asset paths.

```ts
import { readFile } from 'node:fs/promises'

const UI_CONTENT_FUNCTION = '<worker-name>::ui-content'

const uiAssets: Record<string, { content: string; content_type: string }> = {
  '<worker-name>/page.js': {
    content: await readFile(new URL('./ui/page.js', import.meta.url), 'utf8'),
    content_type: 'text/javascript',
  },
  '<worker-name>/styles.css': {
    content: await readFile(new URL('./ui/styles.css', import.meta.url), 'utf8'),
    content_type: 'text/css',
  },
}

iii.registerFunction(
  UI_CONTENT_FUNCTION,
  async ({ path }: { path: string }) => {
    const asset = uiAssets[path]
    if (!asset) throw new Error(`Unknown UI asset: ${path}`)
    return asset
  },
  {
    description: 'Serve this worker’s injectable Console UI assets.',
    request_format: {
      type: 'object',
      properties: { path: { type: 'string' } },
      required: ['path'],
    },
    response_format: {
      type: 'object',
      properties: {
        content: { type: 'string' },
        content_type: { type: 'string' },
      },
      required: ['content', 'content_type'],
    },
  },
)

iii.observe(
  { function_id: 'ade::ui::asset', args: { kind: 'script', path: '<worker-name>/page.js' } },
  UI_CONTENT_FUNCTION,
)

iii.observe(
  { function_id: 'ade::ui::asset', args: { kind: 'style', path: '<worker-name>/styles.css' } },
  UI_CONTENT_FUNCTION,
)
```

The console calls the content function through each observer with `{ path }`. The SDK replays the worker's observers with the same ids after a reconnect.

The in-memory asset map is intentionally populated at process startup. During development, rebuilding `dist/ui` restarts the worker, which reads the new bytes and re-registers the same paths with new content hashes.

## Development loop required for injectable UI

Create `scripts/dev.mjs` with this coordinated build/watch process:

```js
import { spawn } from 'node:child_process'
import { resolve } from 'node:path'

const node = process.execPath
const tsc = resolve('node_modules/typescript/bin/tsc')
const children = new Set()
let shuttingDown = false

function spawnNode(args) {
  const child = spawn(node, args, {
    env: process.env,
    stdio: 'inherit',
  })
  children.add(child)
  child.once('exit', () => children.delete(child))
  return child
}

async function runOnce(label, args) {
  console.log(`[dev] ${label}`)
  const child = spawnNode(args)
  const result = await new Promise((resolveResult, reject) => {
    child.once('error', reject)
    child.once('exit', (code, signal) => resolveResult({ code, signal }))
  })
  if (result.code !== 0) {
    throw new Error(`${label} failed (${result.signal ?? `exit ${result.code}`})`)
  }
}

function watch(label, args) {
  console.log(`[dev] watching ${label}`)
  const child = spawnNode(args)
  child.once('error', (error) => {
    if (shuttingDown) return
    console.error(`[dev] ${label} failed to start:`, error)
    shutdown(1)
  })
  child.once('exit', (code, signal) => {
    if (shuttingDown) return
    console.error(`[dev] ${label} stopped (${signal ?? `exit ${code}`})`)
    shutdown(code || 1)
  })
}

function shutdown(code = 0) {
  if (shuttingDown) return
  shuttingDown = true
  for (const child of children) child.kill('SIGTERM')
  setTimeout(() => {
    for (const child of children) child.kill('SIGKILL')
    process.exit(code)
  }, 1_500)
}

process.once('SIGINT', () => shutdown(0))
process.once('SIGTERM', () => shutdown(0))

try {
  await runOnce('building backend', [tsc, '-p', 'tsconfig.json'])
  await runOnce('checking UI types', [tsc, '-p', 'ui/tsconfig.json', '--noEmit'])
  await runOnce('building UI', ['ui/build.mjs'])

  watch('backend TypeScript', [
    tsc,
    '-p',
    'tsconfig.json',
    '--watch',
    '--preserveWatchOutput',
  ])
  watch('UI TypeScript', [
    tsc,
    '-p',
    'ui/tsconfig.json',
    '--noEmit',
    '--watch',
    '--preserveWatchOutput',
  ])
  watch('UI bundle', ['ui/build.mjs', '--watch'])
  watch('<worker-name> worker', [
    '--watch',
    '--watch-path=dist',
    '--watch-preserve-output',
    'dist/index.js',
  ])
} catch (error) {
  console.error('[dev]', error instanceof Error ? error.message : error)
  shutdown(1)
}
```

Replace `<worker-name>` in the watch label. Keep the commands and lifecycle generic; do not hardcode a repository name or absolute path.

Do not replace this script with only `tsc --watch`. It must:

1. build the backend once;
2. type-check the UI once;
3. bundle the UI once;
4. watch backend TypeScript into `dist/`;
5. watch UI TypeScript for type errors;
6. watch the UI bundle so TSX/CSS changes rewrite `dist/ui/`;
7. run the worker with Node watching `dist/`;
8. terminate all children if any watcher fails;
9. forward `SIGINT`/`SIGTERM` and escalate only after a short grace period.

This enables injectable UI hot development: an edit changes `dist/ui`, Node restarts the worker, the worker reconnects and re-registers the same asset paths with new content, and the Console hot-swaps the asset. The Console itself is not rebuilt.

## Chat mentions (optional)

When users should point the agent at one of the worker's records — a ticket, an event, an email — make the worker a **mention provider**: users type `@<name>` in the ADE composer, Tab into the worker's search and insert `@<name>(id="<id>")`; it renders as a pill that previews on hover and opens on click, and the agent receives the record's one-line summary plus a pre-verified call for the full record. No ADE or harness change is involved: register two functions and declare the provider in the get function's metadata. The full contract (ranking rules, view fields, icon and color vocabulary, open targets) is the ADE worker's `chat-mentions` skill (`directory::skills::get { "id": "ade/mentions" }`); the shape:

```ts
const MENTION = {
  v: 1,
  name: '<name>',                       // what users type after @: lowercase, digits, '-'
  label: '<Plural noun>',               // menu group header, e.g. 'Events'
  description: '<what an id refers to>',
  icon: 'event',                        // ticket, session, event, email, user, doc, …
  color: 'purple',                      // neutral, blue, purple, teal, green, amber, rose
  search: '<worker-name>::mention::search',
  details: { function_id: '<worker-name>::<resource>::get', id_field: 'id' },
}

// { query, limit?, context? } -> { items: [{ id, label, hint?, description?, icon?, color? }] }
iii.registerFunction('<worker-name>::mention::search', searchForMention, {
  description: 'Search <records> for the chat @<name> mention menu; best match first.',
  request_format: mentionSearchRequest,
  response_format: mentionSearchResponse,
  metadata: { internal: true, trace_hidden: true },
})

// { id } -> { id, label, hint?, description?, icon?, color?, fields?, open?, summary?, data? } | null
iii.registerFunction('<worker-name>::mention::get', mentionView, {
  description: 'Resolve a @<name>(id=…) chat mention to its view; null for an unknown id.',
  request_format: mentionGetRequest,
  response_format: mentionViewOrNull,
  metadata: { internal: true, trace_hidden: true, mention: MENTION },
})
```

- Search: an empty `query` returns recent records; rank exact handles, then title prefix, then title words, then body text; answer within 2.5 s.
- Get: answer with the canonical id (a handle may be accepted as input), `null` for an unknown id, a self-contained one-line `summary` for the agent, and `open: { page: '<page-id>', context: { id } }` to open the record's page.
- Keep both functions internal and deny them in `iii-permissions.yaml`; `details` must name an agent-allowed function.
- Optional: draw the hover card with `host.mentions?.registerRenderer({ provider: '<name>', Preview })` in `ui/page.tsx` (designer's `console-injectable-ui`).
- Verify: `engine::functions::list { include_internal: true }` shows `metadata.mention`; `judge::mentions::resolve { "text": "@<name>(id=\"<id>\")" }` answers `resolved`; `@<name>` appears in the composer.

## Worker manifest

Create `iii.worker.yaml` at the worker root:

```yaml
iii: v1
name: <worker-name>
language: javascript
deploy: bundle
manifest: package.json
license: Apache-2.0
tags: [<domain-tag>, console-ui]
description: <worker-description>

runtime:
  kind: javascript

scripts:
  start: node ./dist/index.js

dependencies:
  configuration: "0.x"
  ade: "0.x"
```

Replace all placeholders. Declare only dependencies the worker actually uses. If there is no configuration integration, remove `configuration`. If there is no injectable UI, remove `ade` and the UI-specific structure from the project.

## Add the worker to `worker-compose.yaml`

Manually edit the destination project's `worker-compose.yaml` and add the worker under its top-level `containers:` map (no Compose function writes this block completely):

```yaml
containers:
  # ...existing containers remain unchanged...

  <worker-name>:
    worker: path://<worker-directory>
    scripts:
      run: pnpm dev
```

Path rules:

- Resolve `<worker-directory>` relative to the directory containing `worker-compose.yaml`.
- If the worker directory is directly beside that file, use `path://./<actual-directory-name>`.
- If it lives elsewhere, use the correct relative path; do not assume `./workers/` or any particular project layout.
- Preserve all existing Compose entries and indentation.
- Use a unique container key.
- Add no `start_after` naming the `ade` container. The worker's `ade::ui::asset` observers stay pending until the ADE worker registers that function, and become active again each time the ADE worker comes back. A `start_after` would make the worker a dependent, and Compose stops a container's dependents when it exits, so an ADE worker exit would take the worker offline.
- Use `pnpm dev`, not the production `start` script, for this local development block.

If the destination Compose file already has a declaration for the worker, update that declaration instead of adding a duplicate.

### Making the running daemon adopt the block

A running Compose daemon does not re-read `worker-compose.yaml` on edit, and `compose::up { container }` answers `UNKNOWN_CONTAINER` for a container it has not loaded. To start the worker without restarting the whole project:

1. Write the block above.
2. Call `compose::add { workers: ['./<actual-directory-name>'] }`. It recognises the existing declaration, pins nothing for a `path://` worker, and starts it — but it may rewrite the block.
3. Diff the file and restore any keys it removed.
4. Confirm with `compose::status`, the worker log under the daemon's `logs/<container>.log`, and `engine::workers::info { name: '<worker-name>' }`.

The first `pnpm dev` run restarts the worker once or twice while the watchers write `dist/`; that is expected.

## Implementation order

1. Resolve all project identifiers and paths.
2. Read this file and the three bundled references.
3. Inspect the destination project's existing package manager, SDK version, Compose shape, and coding conventions.
4. Create the single-package folder structure.
5. Write package and TypeScript configuration, then install dependencies.
6. Implement and test backend domain behavior.
7. Register functions with complete contracts and add configuration integration if needed.
8. Build the injectable UI using shared Console components and scoped CSS.
9. Add worker-side asset delivery and its `ade::ui::asset` observers.
10. Add the coordinated `scripts/dev.mjs` loop.
11. Add or update `iii.worker.yaml`.
12. Manually add or update the `worker-compose.yaml` block.
13. Validate static builds, runtime registration, asset delivery, hot reload, and real rendering. Drive the real Console through the `browser` worker (`browser::sessions::start` on the `url` from `ade::status` (an older ADE worker answers only `http_port`: use `http://127.0.0.1:<http_port>`; never `engine_url`), never an assumed 3113, then `browser::snapshot`, `browser::act`, `browser::evaluate`, `browser::screenshot`) so both light and dark themes, narrow and wide panes, and the chat renderer are checked with screenshots, not assumptions.

## Validation checklist

Before declaring the worker complete:

- No angle-bracket placeholders remain in generated project files.
- No example project name or repository-specific absolute path leaked into identifiers, scripts, or documentation.
- `pnpm install` succeeds and the lockfile resolves `@iii-dev/console-ui` from npm at `0.1.0`, not through `file:`, `link:`, or `workspace:`.
- `pnpm typecheck`, `pnpm test`, and `pnpm build` pass.
- `pnpm dev` builds all outputs before starting watchers and shuts down cleanly.
- The worker appears in the engine with every intended function, and its observers are active (`engine::observers::list`).
- A worker-provided event function is `private`, returns the event it is called with, is called only when `iii.isObserved` says someone watches, and never carries observer metadata in the event.
- Every public function exposes accurate descriptions and request/response schemas.
- Configuration registration, read, update, and reload behavior work without erasing existing or unknown values.
- `dist/ui/page.js` and `dist/ui/styles.css` are non-empty and React remains external.
- The UI content function serves both registered paths and rejects unknown ones.
- Asset paths, CSS scope, worker name, function prefix, and configuration id are internally consistent.
- The Console manifest (`GET <console url>/ui` with the `url` from `ade::status`, or `ade::ui-manifest`) contains both assets, reports no CSS warnings, and changes hashes after a UI edit.
- A real harness call to the worker (e.g. the agent fetching one record) renders through the worker's chat renderer — the result arrives as a `{ content, details }` envelope and must be unwrapped (see the designer's `console-injectable-ui`); confirm a `[data-iii-ui="<worker-name>"]` wrapper exists inside the chat DOM.
- Live updates reach an open page without a reload: mutate through a function from outside the UI and watch the page change.
- A record opens as its own pane in the same workspace tab through `host.panels.open`, and the collection page adapts when the tab splits (narrow mode).
- The real Console renders the page in narrow and wide panes, light and dark themes, with keyboard navigation, visible focus, stable async states, and no browser-console errors.
- Reconnects and repeated UI edits do not accumulate duplicate functions, observers, pages, renderers, or forms.
- `worker-compose.yaml` contains exactly one local worker block and Compose launches it with `pnpm dev` after `ade`.
