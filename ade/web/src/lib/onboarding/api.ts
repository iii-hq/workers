/**
 * The setup wizard's calls on the engine. Everything the wizard changes goes
 * through `runStep`, one `PlanStep` at a time, reporting progress as it goes
 * so the activity log shows the real operation — the compose phase of a
 * worker being added, the model count arriving — not a spinner.
 *
 * A key the user pastes travels browser → engine → `secrets::set` and is kept
 * nowhere else; a key found on the machine is imported by the secrets worker
 * itself (`secrets::import`), so its value never reaches the browser at all.
 */

import { resolveConfigurationFamily } from '@/lib/configuration-family'
import { fetchConsoleConfigValue } from '@/lib/console-config'
import { getIiiClient } from '@/lib/iii-client'
import { normalizeErrorMessage } from '@/lib/providers'
import { isMissingFunction, storeKey } from '@/lib/secrets'
import { fetchEngineWorkersList } from '@/pages/Workers/api/workers'
import { JUDGE_HUB_WORKER, workerSource } from './catalog'
import { type Done, type ObservedSource, waitForEvents } from './event-wait'
import { awaitFunctions } from './functions'
import type { PlanStep, ProviderState, ToolScan } from './plan'
import { setPath } from './plan'

export type OnboardingStatus = 'new' | 'dismissed' | 'completed'

export interface OnboardingState {
  status: OnboardingStatus
  updated_at: number
  completed_at?: number
  summary?: unknown
  /**
   * Whether the wizard may open by itself on this ADE: `false` where the
   * configuration's `onboarding.auto_open` or the worker's
   * `III_CONSOLE_ONBOARDING_AUTO_OPEN` turns it off (a deployed ADE).
   * Absent from a backend older than the switch.
   */
  auto_open?: boolean
}

/** Progress a running step reports; `progress` is 0..1 when known. */
export interface StepProgress {
  note?: string
  progress?: number
}

export interface StepResult {
  /** Shown beside the finished entry (`14 models`, `already running`). */
  note?: string
}

const COMPOSE_ADD_TIMEOUT_MS = 600_000
/** The project setup adds providers to is the one running the router. */
const ROUTER_WORKER = 'llm-router'
/** A worker built from source can take minutes to compile on first start. */
const WORKER_START_TIMEOUT_MS = 600_000
/** How long a removed worker may take to disconnect. */
const WORKER_STOP_TIMEOUT_MS = 60_000
const MODELS_TIMEOUT_MS = 90_000
/** A local judge may download its model on first start. */
const JUDGE_TIMEOUT_MS = 600_000
/** The longest a judge provider waits for its model to load in one call. */
const JUDGE_LOAD_WAIT_MS = 300_000
const CONFIGURATION_TIMEOUT_MS = 30_000

/**
 * Every wait below is event-driven (see `./event-wait`): these are the quiet
 * spells after which it reads the state once more, in case an event was
 * missed — never a repeating timer.
 */
const COMPOSE_SILENCE_MS = 30_000
const WORKERS_SILENCE_MS = 30_000
const MODELS_SILENCE_MS = 15_000
const JUDGE_SILENCE_MS = 30_000
/** How often setup re-checks that the hub's default followed a new setting. */
const JUDGE_DEFAULT_ATTEMPTS = 4
/** The default provider is loaded by then: its answer is quick. */
const JUDGE_DEFAULT_WAIT_MS = 30_000
const JUDGE_DEFAULT_PAUSE_MS = 1_000
const CONFIGURATION_SILENCE_MS = 10_000

/** Compose calls this with each progress event of an add. */
const COMPOSE_OPERATION_PROGRESS_FN = 'compose::on-operation-progress'
/** The engine calls this when a worker connects, updates, or leaves. */
const WORKERS_CHANGED_FN = 'engine::on-workers-changed'
/** ...and this when the function registry changes. */
const FUNCTIONS_CHANGED_FN = 'engine::on-functions-changed'

/**
 * The functions each step calls, registered by other workers. A step waits
 * for them first (see `./functions`): the Compose daemon may still be
 * starting, the secrets worker the previous step added may not have
 * registered yet, llm-router may be coming back from a restart. The engine's
 * own `configuration::*` are listed too: one read, and the same path for
 * every step.
 */
function stepFunctions(step: PlanStep): string[] {
  switch (step.kind) {
    case 'add-workers':
      return ['compose::add', 'compose::operation']
    case 'remove-workers':
      return ['compose::remove', 'compose::operation']
    case 'store-secret':
      return step.input.mode === 'import'
        ? ['secrets::import', 'secrets::access']
        : ['secrets::set', 'secrets::access']
    case 'set-config':
      return ['configuration::list', 'configuration::get', 'configuration::set']
    case 'wait-models':
      return ['router::provider::list', 'router::models::list']
    case 'check-judge':
      return ['judge::models::list']
  }
}
const CONFIGURATION_UPDATED_FN = 'configuration::on-updated'
const ROUTER_MODELS_CHANGED_FN = 'router::models::on-changed'
const ROUTER_PROVIDER_CHANGED_FN = 'router::provider::on-changed'

/**
 * An error as the wizard shows it: its own messages keep their sentence
 * case, an engine `{ code, message }` shows the message. (The console's
 * `normalizeErrorMessage` lowercases, which reads badly as a full sentence.)
 */
export function readableError(error: unknown): string {
  if (error instanceof Error) return error.message.replace(/^Error:\s*/i, '')
  if (error && typeof error === 'object') {
    const { message, code } = error as { message?: unknown; code?: unknown }
    if (typeof message === 'string' && message.trim()) return message.trim()
    if (typeof code === 'string' && code) return code
  }
  return normalizeErrorMessage(error)
}

/** `null` when the ADE backend predates the wizard. */
export async function fetchOnboardingState(): Promise<OnboardingState | null> {
  const client = await getIiiClient()
  try {
    return await client.call<OnboardingState>(
      'ade::onboarding::get',
      {},
      { timeoutMs: 5_000 },
    )
  } catch (error) {
    if (isMissingFunction(error)) return null
    throw error
  }
}

export async function saveOnboardingState(
  status: OnboardingStatus,
  summary?: unknown,
): Promise<void> {
  const client = await getIiiClient()
  await client.call(
    'ade::onboarding::set',
    summary === undefined ? { status } : { status, summary },
    { timeoutMs: 5_000 },
  )
}

export async function scanMachine(): Promise<ToolScan[]> {
  const client = await getIiiClient()
  const result = await client.call<{ tools?: ToolScan[] }>(
    'ade::onboarding::scan',
    {},
    { timeoutMs: 15_000 },
  )
  return Array.isArray(result?.tools) ? result.tools : []
}

/**
 * The workers connected in this console's namespace. One engine can serve
 * several projects, and another one's worker is not installed in this one.
 */
export async function installedWorkerNames(options?: {
  timeoutMs?: number
}): Promise<Set<string>> {
  const [client, list] = await Promise.all([
    getIiiClient(),
    fetchEngineWorkersList(options),
  ])
  // Unset: the console joined the default one.
  const own = client.connection?.namespace ?? 'default'
  return new Set(
    list.workers
      .filter((worker) => !worker.namespace || worker.namespace === own)
      .map((worker) => worker.name)
      .filter((name): name is string => typeof name === 'string'),
  )
}

export { detectKeys } from '@/lib/secrets'

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null
}

function asString(value: unknown): string | undefined {
  return typeof value === 'string' && value ? value : undefined
}

/** `router::provider::list` joined with each provider's chat model count. */
export async function readProviderStates(): Promise<ProviderState[]> {
  const client = await getIiiClient()
  const [providers, models] = await Promise.all([
    client.call<{ providers?: unknown }>('router::provider::list', {}),
    client.call<{ models?: unknown }>('router::models::list', {}),
  ])
  const counts = new Map<string, number>()
  for (const raw of Array.isArray(models?.models) ? models.models : []) {
    const provider = asString(asRecord(raw)?.provider)
    if (provider) counts.set(provider, (counts.get(provider) ?? 0) + 1)
  }
  const out: ProviderState[] = []
  for (const raw of Array.isArray(providers?.providers)
    ? providers.providers
    : []) {
    const row = asRecord(raw)
    const id = asString(row?.id)
    if (!row || !id) continue
    const available = row.available !== false
    out.push({
      id,
      title: asString(row.display_name) ?? id,
      configured: row.configured === true,
      available,
      // The router keeps a removed provider's catalog; its models are not
      // usable until the worker is back, so they do not count.
      modelCount: available ? (counts.get(id) ?? 0) : 0,
      credentialSource: asString(row.credential_source),
      credentialRef: asString(row.credential_ref),
      credentialError: asString(row.credential_error),
      ownsAuthentication: asString(row.credential_env_var) === undefined,
    })
  }
  return out
}

export async function readConsoleConfig(): Promise<Record<
  string,
  unknown
> | null> {
  try {
    return await fetchConsoleConfigValue()
  } catch {
    return null
  }
}

/**
 * The `provider` the judge hub answers with: `null` when it has none set,
 * `undefined` when the read failed — unknown is not the same as none, or
 * an Apply would replace a default it could not see.
 */
export async function readJudgeProvider(): Promise<string | null | undefined> {
  try {
    const id = await configurationId(JUDGE_HUB_WORKER)
    if (!id) return null
    const client = await getIiiClient()
    const entry = await client.call<{ value?: unknown }>('configuration::get', {
      id,
    })
    return asString(asRecord(entry?.value)?.provider) ?? null
  } catch {
    return undefined
  }
}

/**
 * The hosted judges that run but hold no key: the hub brings Jev in as its
 * default, so it is "installed" before anyone gave it a key. Each answers
 * `judge-<id>::status` with `configured: false` until it has one.
 */
export async function readKeylessJudges(
  workers: readonly { id: string; worker: string }[],
): Promise<Set<string>> {
  const client = await getIiiClient()
  const keyless = new Set<string>()
  await Promise.all(
    workers.map(async ({ id, worker }) => {
      try {
        const status = await client.call<{ configured?: unknown }>(
          `${worker}::status`,
          {},
          { timeoutMs: 10_000 },
        )
        if (status?.configured === false) keyless.add(id)
      } catch {
        // An older provider without `status`: nothing to say about its key.
      }
    }),
  )
  return keyless
}

interface ConfigurationListing {
  configurations?: { id: string; metadata?: unknown }[]
}

/** The live entry id of a worker family (`default-llm-router` for `llm-router`). */
async function configurationId(family: string): Promise<string | null> {
  const client = await getIiiClient()
  const listing = await client.call<ConfigurationListing>(
    'configuration::list',
    {},
  )
  const resolution = resolveConfigurationFamily(
    family,
    listing.configurations ?? [],
  )
  if (resolution.kind === 'ambiguous') {
    throw new Error(
      `more than one ${family} configuration is registered (${resolution.ids.join(', ')}); set it from Settings → Workers`,
    )
  }
  return resolution.kind === 'resolved' ? resolution.id : null
}

export interface RunContext {
  consoleConfig: Record<string, unknown> | null
  report: (progress: StepProgress) => void
  signal: { cancelled: boolean }
}

/** Execute one plan step. Throws a readable error on failure. */
export async function runStep(
  step: PlanStep,
  context: RunContext,
): Promise<StepResult> {
  await awaitFunctions(stepFunctions(step), context)
  switch (step.kind) {
    case 'add-workers':
      return addWorkers(step.workers, context)
    case 'remove-workers':
      return removeWorkers(step.workers, context)
    case 'store-secret':
      return storeSecret(step)
    case 'set-config':
      return setConfigurationValue(
        step.configuration,
        step.path,
        step.value,
        context.signal,
      )
    case 'wait-models':
      return waitForModels(step.providerId, step.title, context)
    case 'check-judge':
      return checkJudge(
        step.title,
        step.hosted,
        step.provider,
        context,
        step.via,
      )
  }
}

interface OperationSnapshot {
  status: 'running' | 'succeeded' | 'failed' | 'cancelled'
  phase: string
  completed: number
  total: number
  last_event?: { detail?: string; container?: string | null } | null
}

/** One `compose::on-operation-progress` event (iii-compose `ProgressEvent`). */
export interface ComposeProgressEvent {
  operation_id: string
  phase: string
  detail: string
  container?: string | null
  current?: number | null
  total?: number | null
  terminal: boolean
}

function asComposeEvent(payload: unknown): ComposeProgressEvent | null {
  const row = asRecord(payload)
  const operationId = asString(row?.operation_id)
  if (!row || !operationId) return null
  const number = (value: unknown) =>
    typeof value === 'number' && Number.isFinite(value) ? value : undefined
  return {
    operation_id: operationId,
    phase: typeof row.phase === 'string' ? row.phase : '',
    detail: typeof row.detail === 'string' ? row.detail : '',
    container: asString(row.container) ?? null,
    current: number(row.current),
    total: number(row.total),
    terminal: row.terminal === true,
  }
}

/** The activity-log line for one compose event: `phase · container · detail`. */
export function composeEventProgress(
  event: ComposeProgressEvent,
): StepProgress {
  const container =
    event.container && !event.detail.includes(event.container)
      ? event.container
      : undefined
  const { current, total } = event
  return {
    note: [event.phase, container, event.detail].filter(Boolean).join(' · '),
    // `total` is a tree depth on some phases; only a real count is progress.
    progress:
      current != null && total != null && total > 0 && current <= total
        ? current / total
        : undefined,
  }
}

/**
 * The terminal event names no status; it is read from `compose::operation`.
 * When that read fails, its detail is the last word (iii-compose
 * `ADD_DETAILS`: success says the workers are ready, a partial success says
 * it still succeeded).
 */
function terminalDetailOutcome(detail: string): Done<undefined> {
  if (/all requested workers are ready|still succeeded/i.test(detail)) {
    return { value: undefined }
  }
  throw new Error(detail || 'compose failed')
}

/** A caller-chosen operation id, so its events can be bound before it starts. */
function newOperationId(): string {
  const id =
    typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function'
      ? crypto.randomUUID()
      : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`
  return `ade-setup:${id}`
}

function operationProgress(operationId: string): ObservedSource {
  return {
    function_id: COMPOSE_OPERATION_PROGRESS_FN,
    filters: { 'input.operation_id': { $eq: operationId } },
  }
}

/**
 * The compose file the daemon has loaded, for `compose::add` and
 * `compose::remove`. Without it, compose looks for `worker-compose.yaml` in
 * its own working directory — not where a daemon started with `--file`
 * from another directory (`workers-dev` at the repo root, the harness's
 * file under `harness/`) keeps its project, which fails with "no
 * worker-compose.yaml here". This ADE's own file when its worker reports
 * it; else, of the projects in the namespace this ADE is connected to (when
 * none is, of those that name none), the one running any of `near` (the
 * workers being removed, or `llm-router` for an add); else the first with a
 * file. `undefined` when the daemon cannot say, in which case compose keeps its
 * default. Throws when it only has other namespaces' projects: the default may
 * be one of them.
 */
async function composeProjectFile(
  near: readonly string[],
): Promise<string | undefined> {
  const client = await getIiiClient()
  const own = client.connection?.composeFile
  if (own) return own
  let list: ComposeList | null
  try {
    list = await client.call<ComposeList>(
      'compose::list',
      {},
      { timeoutMs: 10_000 },
    )
  } catch {
    return undefined
  }
  const file = projectFileFor(list, near, client.connection)
  const others = (list?.projects ?? []).filter((project) => project.file)
  if (!file && others.length > 0) {
    throw new Error(
      `Compose has no project loaded in this console's namespace (${client.connection?.namespace ?? 'default'}), only in others: ${others.map((project) => project.namespace).join(', ')}.`,
    )
  }
  return file
}

interface ComposeList {
  projects?: {
    file?: string
    namespace?: string
    containers?: { container?: string }[]
  }[]
}

/** The loaded project running any of `near`, else the first with a file. With
 * `own`, those of its namespace (unset: `default`) go first, then those that name
 * none. One that names another namespace is never taken: it is another
 * project's. */
export function projectFileFor(
  list: ComposeList | null | undefined,
  near: readonly string[],
  own?: { namespace?: string },
): string | undefined {
  const loaded = (list?.projects ?? []).filter((project) => project.file)
  const same = own
    ? loaded.filter((one) => one.namespace === (own.namespace ?? 'default'))
    : []
  const projects =
    same.length > 0 ? same : loaded.filter((one) => !own || !one.namespace)
  const owner = projects.find((project) =>
    project.containers?.some(
      (entry) =>
        entry.container !== undefined && near.includes(entry.container),
    ),
  )
  return (owner ?? projects[0])?.file
}

/**
 * `compose::add` and follow its operation to the end through
 * `compose::on-operation-progress` events: observed before the add starts, one
 * `compose::operation` read to catch up, one more when the terminal event
 * arrives (it carries no status), and one after a long silence.
 */
async function composeAdd(
  sources: readonly (string | Record<string, unknown>)[],
  { report, signal }: Pick<RunContext, 'report' | 'signal'>,
): Promise<void> {
  const client = await getIiiClient()
  const requested = newOperationId()
  // `null` once compose answered without an operation (finished in-line).
  let operationId: string | null = requested
  let terminal: ComposeProgressEvent | null = null
  let heard = false
  await waitForEvents<undefined>({
    handler: 'iii::console::onboarding::compose',
    sources: [operationProgress(requested)],
    start: async (observe) => {
      report({ note: 'Adding to worker-compose.yaml' })
      const file = await composeProjectFile([ROUTER_WORKER])
      const accepted = await client.call<{ operation_id?: string }>(
        'compose::add',
        {
          ...(file ? { file } : {}),
          workers: sources,
          operation_id: requested,
        },
        { timeoutMs: COMPOSE_ADD_TIMEOUT_MS },
      )
      const id = accepted?.operation_id ?? null
      if (id && id !== requested) {
        // An older compose ignored ours: follow the id it chose.
        operationId = id
        await observe(operationProgress(id))
      } else if (!id) {
        operationId = null
      }
    },
    onEvent: (payload) => {
      const event = asComposeEvent(payload)
      if (!event || event.operation_id !== operationId) return 'ignore'
      heard = true
      report(composeEventProgress(event))
      if (!event.terminal) return 'progress'
      terminal = event
      return 'check'
    },
    check: async (cause) => {
      if (!operationId) return { value: undefined }
      let snapshot: OperationSnapshot
      try {
        snapshot = await client.call<OperationSnapshot>(
          'compose::operation',
          { operation_id: operationId },
          { timeoutMs: 10_000 },
        )
      } catch (error) {
        if (terminal) return terminalDetailOutcome(terminal.detail)
        throw error
      }
      const detail = snapshot.last_event?.detail
      if (!heard) {
        report({
          note: [snapshot.phase, detail].filter(Boolean).join(' · '),
          progress:
            snapshot.total > 0
              ? snapshot.completed / snapshot.total
              : undefined,
        })
      }
      if (snapshot.status === 'failed' || snapshot.status === 'cancelled') {
        throw new Error(detail || `compose ${snapshot.status}`)
      }
      if (snapshot.status === 'succeeded') return { value: undefined }
      // Still running by the snapshot although the event said it ended.
      if (cause.kind === 'event' && terminal) {
        return terminalDetailOutcome(terminal.detail)
      }
      return null
    },
    timeoutMs: COMPOSE_ADD_TIMEOUT_MS,
    onTimeout: () => {
      throw new Error('compose did not finish adding them in time')
    },
    silenceMs: COMPOSE_SILENCE_MS,
    signal,
  })
}

/**
 * Wait until every worker in `names` is connected: re-read the worker list
 * once now and once per `engine::on-workers-changed` event (a worker
 * connected, updated or left).
 */
export async function waitForWorkers(
  names: readonly string[],
  { report, signal }: Pick<RunContext, 'report' | 'signal'>,
  /** Looks for a reason to give up, at first and when `source` is called; a
      throw ends the wait. */
  giveUp?: { source: ObservedSource; check: () => Promise<void> },
): Promise<void> {
  let waiting = [...names]
  await waitForEvents<undefined>({
    handler: 'iii::console::onboarding::workers',
    sources: [
      { function_id: WORKERS_CHANGED_FN },
      ...(giveUp ? [giveUp.source] : []),
    ],
    check: async () => {
      const connected = await installedWorkerNames()
      waiting = names.filter((worker) => !connected.has(worker))
      if (waiting.length === 0) return { value: undefined }
      await giveUp?.check()
      report({ note: `Waiting for ${waiting.join(', ')} to connect` })
      return null
    },
    timeoutMs: WORKER_START_TIMEOUT_MS,
    onTimeout: () => {
      throw new Error(`${waiting.join(', ')} did not start in time`)
    },
    silenceMs: WORKERS_SILENCE_MS,
    signal,
  })
}

/**
 * Wait until every worker in `names` has left: the mirror of
 * `waitForWorkers`, re-reading the list on the same events.
 */
async function waitForWorkersGone(
  names: readonly string[],
  { report, signal }: Pick<RunContext, 'report' | 'signal'>,
): Promise<void> {
  let lingering = [...names]
  await waitForEvents<undefined>({
    handler: 'iii::console::onboarding::workers-gone',
    sources: [{ function_id: WORKERS_CHANGED_FN }],
    check: async () => {
      const connected = await installedWorkerNames()
      lingering = names.filter((worker) => connected.has(worker))
      if (lingering.length === 0) return { value: undefined }
      report({ note: `Waiting for ${lingering.join(', ')} to disconnect` })
      return null
    },
    timeoutMs: WORKER_STOP_TIMEOUT_MS,
    onTimeout: () => {
      throw new Error(`${lingering.join(', ')} did not stop in time`)
    },
    silenceMs: WORKERS_SILENCE_MS,
    signal,
  })
}

/** Take workers out of the project and wait until they disconnect. */
async function removeWorkers(
  workers: readonly string[],
  { report, signal }: RunContext,
): Promise<StepResult> {
  const client = await getIiiClient()
  const before = await installedWorkerNames()
  const present = workers.filter((worker) => before.has(worker))
  if (present.length === 0) return { note: 'already removed' }
  const file = await composeProjectFile(present)
  await detachDependents(present, before, file, { report, signal })
  report({ note: 'Removing from worker-compose.yaml' })
  const accepted = await client.call<{ operation_id?: string }>(
    'compose::remove',
    { ...(file ? { file } : {}), workers: present },
    { timeoutMs: COMPOSE_ADD_TIMEOUT_MS },
  )
  if (accepted?.operation_id) {
    // Removal is quick; one read of the operation is enough to learn its
    // outcome, and the worker list below is the proof.
    const snapshot = await client.call<OperationSnapshot>(
      'compose::operation',
      { operation_id: accepted.operation_id },
      { timeoutMs: 10_000 },
    )
    if (snapshot.status === 'failed') {
      throw new Error(snapshot.last_event?.detail || 'compose failed')
    }
  }
  await waitForWorkersGone(present, { report, signal })
  return { note: `${present.join(', ')} removed` }
}

/** How long a dependency edit may take to land before the removal goes on. */
const DETACH_TIMEOUT_MS = 60_000

/**
 * A worker that stays may list one being removed under `start_after` (the
 * template's judge hub waits for Jev): compose refuses the removal while
 * the file names a container it no longer declares. Drop those references
 * first, through this ADE's compose edit. Only the judge hub is looked at:
 * it is the one dependency the wizard creates. An older ADE without the
 * edit function changes nothing, and the removal reports as before.
 */
async function detachDependents(
  removing: readonly string[],
  installed: ReadonlySet<string>,
  file: string | undefined,
  { report, signal }: Pick<RunContext, 'report' | 'signal'>,
): Promise<void> {
  const dependent = JUDGE_HUB_WORKER
  if (!installed.has(dependent) || removing.includes(dependent)) return
  const client = await getIiiClient()
  let entry: { start_after?: unknown } | null = null
  try {
    entry = await client.call<{ start_after?: unknown }>(
      'ade::compose::container',
      { container: dependent, ...(file ? { file } : {}) },
      { timeoutMs: 10_000 },
    )
  } catch {
    return
  }
  const startAfter = Array.isArray(entry?.start_after)
    ? entry.start_after.filter(
        (name): name is string => typeof name === 'string',
      )
    : []
  const kept = startAfter.filter((name) => !removing.includes(name))
  if (kept.length === startAfter.length) return
  report({ note: `Letting ${dependent} start without ${removing.join(', ')}` })
  const accepted = await client.call<{ operation_id?: string }>(
    'ade::compose::edit',
    { container: dependent, start_after: kept, ...(file ? { file } : {}) },
    { timeoutMs: COMPOSE_ADD_TIMEOUT_MS },
  )
  const operationId = accepted?.operation_id
  if (!operationId) return
  const deadline = Date.now() + DETACH_TIMEOUT_MS
  while (Date.now() < deadline && !signal.cancelled) {
    const snapshot = await client
      .call<OperationSnapshot>(
        'compose::operation',
        { operation_id: operationId },
        { timeoutMs: 10_000 },
      )
      .catch(() => null)
    if (snapshot?.status === 'failed') {
      throw new Error(snapshot.last_event?.detail || 'compose failed')
    }
    if (snapshot && snapshot.status !== 'running') return
    await new Promise((resolve) => setTimeout(resolve, 1_000))
  }
}

async function addWorkers(
  workers: readonly string[],
  { consoleConfig, report, signal }: RunContext,
): Promise<StepResult> {
  const before = await installedWorkerNames()
  const missing = workers.filter((worker) => !before.has(worker))
  if (missing.length === 0) return { note: 'already running' }
  const sources = missing.map((worker) => workerSource(worker, consoleConfig))
  await composeAdd(sources, { report, signal })
  await waitForWorkers(missing, { report, signal })
  return { note: `${missing.join(', ')} running` }
}

async function storeSecret(
  step: Extract<PlanStep, { kind: 'store-secret' }>,
): Promise<StepResult> {
  await storeKey(
    step.name,
    step.input,
    step.consumers,
    `Added by the ADE setup wizard for ${step.consumers.join(', ')}`,
  )
  // The masked hint tells which key it was; the reference it got does not
  // belong in setup's log.
  return step.input.mode === 'stored' || step.input.mode === 'env'
    ? {}
    : { note: 'saved' }
}

/**
 * The entry id of `family` once its worker registered it: re-listed once per
 * `configuration` registered/updated event. The binding names no
 * configuration id on purpose — a per-id binding keeps that entry's TTL
 * slot, and dropping it would start the entry's expiry countdown.
 */
function waitForConfiguration(
  family: string,
  signal?: RunContext['signal'],
): Promise<string> {
  const missing = () =>
    new Error(`the ${family} configuration is not registered`)
  return waitForEvents<string>({
    handler: 'iii::console::onboarding::configuration',
    sources: [
      {
        function_id: CONFIGURATION_UPDATED_FN,
        filters: {
          'input.event_type': {
            $in: ['configuration:registered', 'configuration:updated'],
          },
        },
      },
    ],
    check: async () => {
      const id = await configurationId(family)
      return id ? { value: id } : null
    },
    timeoutMs: CONFIGURATION_TIMEOUT_MS,
    onTimeout: async () => {
      const id = await configurationId(family)
      if (!id) throw missing()
      return id
    },
    silenceMs: CONFIGURATION_SILENCE_MS,
    signal,
  })
}

async function setConfigurationValue(
  family: string,
  path: readonly string[],
  value: string,
  signal?: RunContext['signal'],
): Promise<StepResult> {
  const client = await getIiiClient()
  // A worker added a moment ago registers its entry as it boots.
  const id =
    (await configurationId(family)) ??
    (await waitForConfiguration(family, signal))
  const current = await client.call<{ value?: unknown }>('configuration::get', {
    id,
    raw: true,
  })
  await client.call('configuration::set', {
    id,
    value: setPath(current?.value ?? null, path, value),
  })
  return {}
}

/** The provider a `router::models::on-changed` / `router::provider::on-changed` event is about. */
function eventProvider(payload: unknown): string | undefined {
  return asString(asRecord(payload)?.provider)
}

/** The router's events about one provider; everything else is ignored. */
function providerEvents(providerId: string) {
  return {
    sources: [
      {
        function_id: ROUTER_MODELS_CHANGED_FN,
        filters: { 'input.provider': { $eq: providerId } },
      },
      {
        function_id: ROUTER_PROVIDER_CHANGED_FN,
        filters: { 'input.provider': { $eq: providerId } },
      },
    ] satisfies ObservedSource[],
    onEvent: (payload: unknown) =>
      eventProvider(payload) === providerId ? ('check' as const) : 'ignore',
  }
}

async function countProviderModels(providerId: string): Promise<number> {
  const client = await getIiiClient()
  const result = await client.call<{ models?: unknown[] }>(
    'router::models::list',
    { provider: providerId },
  )
  return Array.isArray(result?.models) ? result.models.length : 0
}

/**
 * A provider that signs in by itself answered that its session has to be
 * signed in again (rejected, expired, or none): waiting cannot fix that, so
 * the step fails at once and setup offers the sign-in.
 */
export class SignInRequiredError extends Error {
  readonly providerId: string

  constructor(providerId: string, message: string) {
    super(message)
    this.name = 'SignInRequiredError'
    this.providerId = providerId
  }
}

/** `provider/auth_expired`, `provider/models_auth_expired`, `provider/models_not_configured`. */
const SIGN_IN_CODE = /^provider\/(models_)?(auth_expired|not_configured)$/

function needsSignIn(error: unknown): boolean {
  const code = asString(asRecord(error)?.code)
  return code !== undefined && SIGN_IN_CODE.test(code)
}

/**
 * A provider rejects a key by answering with no models, so a failed
 * `refresh_models` is never the key's fault. Providers say
 * `models fetch failed: <send error>` when no HTTP answer came back (no
 * network, a proxy, TLS), and `models fetch http <status>` when the API
 * answered with an error such as a rate limit.
 */
const NOT_REACHED =
  /models fetch failed|error sending request|timed out|connection (refused|reset|closed)|dns error|certificate/i

function refreshFailedMessage(title: string, refusal: string): string {
  const reason = refusal.trim().replace(/[.\s]+$/, '')
  return NOT_REACHED.test(reason)
    ? `Could not reach ${title} to list its models: ${reason}. Check this machine's connection (a proxy or firewall can block it), then connect again.`
    : `${title} did not list its models: ${reason}. Try connecting again in a moment.`
}

/**
 * Wait for the provider's chat models to reach the router: re-read once per
 * `router::models::on-changed` / `router::provider::on-changed` event about it (a
 * catalog reconciled, the provider registered or came back).
 */
async function waitForModels(
  providerId: string,
  title: string,
  { report, signal }: RunContext,
): Promise<StepResult> {
  const client = await getIiiClient()
  const found = (count: number): Done<StepResult> => ({
    value: { note: `${count} ${count === 1 ? 'model' : 'models'}` },
  })
  let state: ProviderState | undefined
  let asked = 0
  return waitForEvents<StepResult>({
    handler: 'iii::console::onboarding::models',
    ...providerEvents(providerId),
    check: async () => {
      const count = await countProviderModels(providerId)
      if (count > 0) return found(count)
      state = (await readProviderStates()).find(
        (provider) => provider.id === providerId,
      )
      if (state?.credentialError) throw new Error(state.credentialError)
      // The router holds no key for a provider that signs in by itself, so
      // it never reads as configured: that one is asked once registered.
      if (!state?.configured && !state?.ownsAuthentication) {
        report({
          note: state
            ? `Waiting for ${title} to list its models`
            : `Waiting for ${title} to register with llm-router`,
        })
        return null
      }
      // Once the router holds a credential, ask the provider for its
      // catalog: a rejected key comes back as an empty list, and saying so
      // now beats a timeout a minute and a half later. The answer also
      // arrives as a `router::models::on-changed` event, which asks once more.
      report({ note: `Waiting on response from ${title}` })
      const signsIn = state?.ownsAuthentication === true
      let refreshed: { count?: number } | null = null
      let refusal: string | undefined
      try {
        refreshed = await client.call<{ count?: number }>(
          `provider::${providerId}::refresh_models`,
          {},
          { timeoutMs: 30_000 },
        )
      } catch (error) {
        if (signsIn && needsSignIn(error)) {
          throw new SignInRequiredError(providerId, readableError(error))
        }
        refusal = readableError(error)
      }
      asked++
      if ((refreshed?.count ?? 0) > 0) {
        const listed = await countProviderModels(providerId)
        if (listed > 0) return found(listed)
      } else if (asked >= 2) {
        throw new Error(
          signsIn
            ? (refusal ??
                `${title} returned no models. Check its sign-in in the model picker.`)
            : refusal !== undefined
              ? refreshFailedMessage(title, refusal)
              : `${title} returned no models for this key. Check that the key is valid and has API access, then connect again — or paste a different key.`,
        )
      }
      return null
    },
    timeoutMs: MODELS_TIMEOUT_MS,
    onTimeout: () => {
      throw new Error(
        state
          ? `${title} has not listed any models yet. Open the model picker to check its credentials.`
          : `${title} did not register with llm-router.`,
      )
    },
    silenceMs: MODELS_SILENCE_MS,
    signal,
  })
}

/** The hub's error for a provider that answered, as `judge::*` returns it. */
interface JudgeFailure {
  code?: string
  http_status?: number
  provider_error?: { detail?: { message?: string; error_type?: string } }
}

type JudgeAnswer = JudgeFailure & { models?: unknown[]; status?: string }

/**
 * The judge functions an `engine::on-functions-changed` event lists, as one
 * comparable string — the hub's and every `judge-<provider>`'s. A provider
 * registers its functions once it is ready (a local one after downloading
 * its model), which is the event worth re-asking on; every other registry
 * change (a console tab's handlers) is not.
 */
export function judgeFunctionsSignature(payload: unknown): string | null {
  const functions = asRecord(payload)?.functions
  if (!Array.isArray(functions)) return null
  return functions
    .map((row) => asString(asRecord(row)?.function_id))
    .filter((id): id is string => id?.startsWith('judge') === true)
    .sort()
    .join(',')
}

/**
 * Ask the judge hub for its models. A success proves the strategy is up and,
 * for a hosted judge, that its key works; a 401/403 is the key, said plainly.
 * The call itself waits for a local provider's model to load (up to the
 * provider's 5-minute cap); anything else (the provider not registered yet)
 * is asked again when the registry announces new judge functions.
 */
async function checkJudge(
  title: string,
  hosted: boolean,
  provider: string,
  context: RunContext,
  via?: string,
): Promise<StepResult> {
  const answered = await askJudge(title, hosted, provider, context, via)
  await confirmJudgeDefault(title, provider, answered, context)
  return { note: 'answering' }
}

/** The model names a `judge::models::list` answer lists, sorted and joined. */
function judgeModelNames(answer: JudgeAnswer | null | undefined): string {
  return (Array.isArray(answer?.models) ? answer.models : [])
    .map((model) => asString(asRecord(model)?.name) ?? '')
    .sort()
    .join(',')
}

/**
 * The hub's default answers with `provider` now. A hub that was still
 * starting can miss the setting written a moment ago (it reads it at boot and
 * follows changes only once its observer is active), and then keeps calling
 * its old default. Compare its default answer with `provider`'s own; when
 * they differ, write the setting again: the hub is listening by now.
 */
async function confirmJudgeDefault(
  title: string,
  provider: string,
  expected: string,
  { report, signal }: RunContext,
): Promise<void> {
  // A provider that lists no models leaves nothing to compare with.
  if (!expected) return
  const client = await getIiiClient()
  for (let attempt = 0; attempt < JUDGE_DEFAULT_ATTEMPTS; attempt += 1) {
    if (signal.cancelled) return
    // The hub answers a provider failure as a result with `status: "error"`
    // and the bus rejects with the same shape; anything else that fails
    // (the bus, a timeout) says nothing about the default, so it is an error.
    let answer: JudgeAnswer | null
    try {
      answer = await client.call<JudgeAnswer>(
        'judge::models::list',
        { timeout_ms: JUDGE_DEFAULT_WAIT_MS },
        { timeoutMs: JUDGE_DEFAULT_WAIT_MS + 10_000 },
      )
    } catch (error) {
      if (!isJudgeAnswer(error)) {
        throw new Error(
          `${title} answers, but the decision worker did not: ${readableError(error)}`,
        )
      }
      answer = error
    }
    if (answer?.status !== 'error' && judgeModelNames(answer) === expected) {
      return
    }
    report({ note: `Making ${title} the default` })
    await setConfigurationValue(
      JUDGE_HUB_WORKER,
      ['provider'],
      provider,
      signal,
    )
    await new Promise((resolve) => setTimeout(resolve, JUDGE_DEFAULT_PAUSE_MS))
  }
  throw new Error(
    `${title} answers, but the decision worker still uses its previous default. Restart the decision worker from the Workers page.`,
  )
}

/** A `judge::*` answer, as a result or as the bus rejects it. */
function isJudgeAnswer(value: unknown): value is JudgeAnswer {
  if (!value || typeof value !== 'object') return false
  const answer = value as JudgeAnswer
  return (
    answer.status === 'error' ||
    answer.status === 'ok' ||
    Array.isArray(answer.models)
  )
}

/** Ask the hub for `provider`'s models until it answers; their names. */
async function askJudge(
  title: string,
  hosted: boolean,
  provider: string,
  { report, signal }: RunContext,
  via?: string,
): Promise<string> {
  const client = await getIiiClient()
  const deadlineAt = Date.now() + JUDGE_TIMEOUT_MS
  // A local judge's first start downloads its model: say so, or the wait
  // reads as a hang.
  const waiting = hosted
    ? `Waiting on response from ${title}`
    : `Waiting for ${title} to load its model (the first start downloads it)`
  let last = ''
  let seen: string | null = null
  // A provider whose operator lowered its timeout cap refuses the long
  // wait as `invalid_request`; ask with the hub's default from then on.
  let longWait = true
  const ask = async (): Promise<JudgeAnswer | null> => {
    const waitMs = Math.min(
      JUDGE_LOAD_WAIT_MS,
      Math.max(1_000, deadlineAt - Date.now()),
    )
    try {
      return await client.call<JudgeAnswer>(
        'judge::models::list',
        longWait ? { provider, timeout_ms: waitMs } : { provider },
        { timeoutMs: (longWait ? waitMs : 30_000) + 10_000 },
      )
    } catch (error) {
      last = readableError(error)
      return error && typeof error === 'object' ? (error as JudgeAnswer) : null
    }
  }
  return waitForEvents<string>({
    handler: 'iii::console::onboarding::judge',
    sources: [{ function_id: FUNCTIONS_CHANGED_FN }],
    onEvent: (payload) => {
      const signature = judgeFunctionsSignature(payload)
      if (signature === null || signature === seen) return 'ignore'
      seen = signature
      return 'check'
    },
    check: async () => {
      report({ note: waiting })
      last = ''
      // The hub answers a provider failure as a result with `status:
      // "error"`, and the bus rejects with the same shape; read both alike.
      let answer = await ask()
      if (longWait && answer?.code === 'invalid_request') {
        longWait = false
        last = ''
        answer = await ask()
      }
      // An auth failure is final: say so now instead of waiting it out.
      const failure = judgeFailure(answer, title, hosted, via)
      if (failure) throw new Error(failure)
      if (!last && answer?.status !== 'error') {
        return { value: judgeModelNames(answer) }
      }
      last = answer?.provider_error?.detail?.message ?? last
      report({ note: last ? `Waiting on ${title}: ${last}` : waiting })
      return null
    },
    timeoutMs: JUDGE_TIMEOUT_MS,
    onTimeout: () => {
      throw new Error(
        `${title} did not answer in time${last ? `: ${last}` : ''}`,
      )
    },
    silenceMs: JUDGE_SILENCE_MS,
    signal,
  })
}

export function judgeFailure(
  value: unknown,
  title: string,
  hosted: boolean,
  /** The sign-in it answers with instead of a key (`Codex`). */
  via?: string,
): string | null {
  if (!value || typeof value !== 'object') return null
  const { code, http_status, provider_error } = value as JudgeFailure
  const message = provider_error?.detail?.message?.trim().replace(/\.+$/, '')
  if (via && (http_status === 401 || http_status === 403)) {
    return `${title} refused your ${via} sign-in${message ? ` — ${message}` : ''}. Sign in to ${via} again, or give ${title} its own key in Decision model settings.`
  }
  if (hosted && (http_status === 401 || http_status === 403)) {
    return `${title} rejected this key${message ? ` — ${message}` : ''}. Paste a different key and set up again.`
  }
  if (code === 'missing_key') {
    return message ?? `${title} has no key to use`
  }
  return null
}

/**
 * Add workers through compose and wait until they connect, reporting the
 * compose phase as it goes — the same action the wizard logs, for any
 * surface that needs a worker before it can continue (a key field without
 * the secrets worker, say).
 */
export async function addWorkersWithProgress(
  workers: readonly string[],
  report: (progress: StepProgress) => void,
): Promise<StepResult> {
  return addWorkers(workers, {
    consoleConfig: await readConsoleConfig(),
    report,
    signal: { cancelled: false },
  })
}

export interface ProviderKeyCheck {
  /** The router resolved a credential for the provider. */
  configured: boolean
  /** Chat models the provider listed with it. */
  models: number
  /** The router's reason when the credential did not resolve. */
  error?: string
}

/**
 * Right after a key changed: wait (briefly) for the router to resolve it,
 * then ask the provider for its catalog and count. A key the upstream
 * rejects comes back as an empty list — the provider swallows the 401 — so
 * zero models with a resolved key is the signal.
 */
export async function checkProviderKey(
  providerId: string,
  { settleMs = 6_000 }: { settleMs?: number } = {},
): Promise<ProviderKeyCheck> {
  const client = await getIiiClient()
  const read = async () =>
    (await readProviderStates()).find((provider) => provider.id === providerId)
  const settled = (state: ProviderState | undefined) =>
    !state || state.configured || state.credentialError !== undefined
  let state = await read()
  if (!settled(state)) {
    // The router resolves the new key, then has the provider re-list its
    // models: the `router::*::changed` events about it are the moments to
    // look again; at `settleMs` look one last time and take what is there.
    state = await waitForEvents<ProviderState | undefined>({
      handler: 'iii::console::provider-key',
      ...providerEvents(providerId),
      check: async () => {
        const next = await read()
        return settled(next) ? { value: next } : null
      },
      timeoutMs: settleMs,
      onTimeout: read,
    })
  }
  if (!state?.configured) {
    return { configured: false, models: 0, error: state?.credentialError }
  }
  const refreshed = await client
    .call<{ count?: number }>(
      `provider::${providerId}::refresh_models`,
      {},
      { timeoutMs: 30_000 },
    )
    .catch(() => null)
  const listed = await client
    .call<{ models?: unknown[] }>('router::models::list', {
      provider: providerId,
    })
    .catch(() => null)
  const models = Math.max(
    refreshed?.count ?? 0,
    Array.isArray(listed?.models) ? listed.models.length : 0,
  )
  return { configured: true, models }
}
