import type { ExtensionIii } from '@iii-dev/console-ui'
import { BUILT_IN_PROVIDER, listProviders } from '../configuration'

/** The console's bus client: calls, plus the observers that push changes. */
export type Engine = Pick<ExtensionIii, 'call' | 'on' | 'observe' | 'browserId'>

/** An added judge that has not registered by then is reported as stuck. */
export const ADD_GIVE_UP_MS = 10 * 60_000
/**
 * How long a judge whose add succeeded gets to show up in the list. Compose
 * reports success once the worker is ready, but also when a worker that is
 * not required failed to start, or was already declared and is stopped.
 */
export const REGISTER_GRACE_MS = 15_000

export function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error)
}

/** How long the Compose daemon gets to register its functions after the project starts. */
export const COMPOSE_REGISTER_TIMEOUT_MS = 120_000

/**
 * Resolve once `functionId` is registered, in any namespace. Right after a
 * project starts the Compose daemon may not have registered `compose::add`
 * yet: the registry is observed first, read once, and read again on each
 * change, so a registration between the two is never missed. `onNote` says
 * who is being waited on. Rejects at the deadline naming the daemon.
 */
export function awaitFunction(
  iii: Engine,
  functionId: string,
  onNote: (note: string | null) => void,
  timeoutMs = COMPOSE_REGISTER_TIMEOUT_MS,
  /** Ends the wait early (the operation it served settled); it rejects as `aborted`. */
  abort?: AbortSignal,
): Promise<void> {
  const registered = async (): Promise<boolean> => {
    try {
      const answer = await iii.call<{ functions?: { function_id?: unknown }[] }>(
        'engine::functions::list',
        { prefix: functionId, include_internal: true },
        { timeoutMs: 10_000 },
      )
      // No list at all says nothing (an engine that does not list): the call itself will.
      if (!Array.isArray(answer?.functions)) return true
      return answer.functions.some((row) => row?.function_id === functionId)
    } catch {
      return true
    }
  }
  return registered().then((yes) => {
    // The common case: one read, no observer.
    if (yes) return
    return observedWait()
  })

  function observedWait(): Promise<void> {
  return new Promise((resolve, reject) => {
    let settled = false
    let checking = false
    let again = false
    const handlerId = `iii::judge-ui::functions::${++followSeq}`
    const offObservers: (() => void)[] = []
    const finish = (error?: Error) => {
      if (settled) return
      settled = true
      clearTimeout(giveUp)
      for (const off of offObservers) {
        try {
          off()
        } catch {
          // already gone
        }
      }
      offHandler()
      onNote(null)
      if (error) reject(error)
      else resolve()
    }
    const giveUp = setTimeout(
      () =>
        finish(
          new Error(
            `${functionId} is not registered: the Compose daemon is not running. Start the project with \`iii compose --up\`, then try again.`,
          ),
        ),
      timeoutMs,
    )
    if (abort?.aborted) return finish(new Error('aborted'))
    abort?.addEventListener('abort', () => finish(new Error('aborted')), { once: true })
    const check = async () => {
      if (settled) return
      if (checking) {
        again = true
        return
      }
      checking = true
      try {
        if (await registered()) return finish()
        onNote(`Waiting for the Compose daemon to register ${functionId}`)
      } finally {
        checking = false
      }
      if (again) {
        again = false
        void check()
      }
    }
    const offHandler = iii.on(handlerId, () => void check())
    // Observed before the first read, so nothing registers unseen.
    for (const source of ['engine::on-functions-changed', 'engine::on-workers-changed']) {
      try {
        offObservers.push(iii.observe({ function_id: source, capture: [] }, `${handlerId}::${iii.browserId}`))
      } catch {
        // An engine without the event: the first read, and the deadline, decide.
      }
    }
    void check()
  })
  }
}

/** A decision model provider running on the engine, with what its settings say. */
export interface JudgeProvider {
  /** `typesafe` for the `judge-typesafe` worker. */
  provider: string
  worker: string
  /** Its configuration entry (`judge-<provider>::configuration-id`), when it answers. */
  configurationId: string | null
  /** The model its settings name, when they name one. */
  model: string | null
  /** Why it cannot answer, from its `status` (a hosted judge with no usable key); null when it can or does not say. */
  problem: string | null
}

/** The hub's configuration entry and the default provider it stores. */
export interface JudgeSettings {
  configurationId: string
  provider: string
}

async function configurationIdOf(iii: Engine, functionId: string): Promise<string | null> {
  const identity = await iii.call<{ id?: unknown }>(functionId, {}, { timeoutMs: 5_000 })
  return typeof identity?.id === 'string' && identity.id ? identity.id : null
}

/**
 * The `model` a configuration entry names. Read raw, so a `${VAR}` stays a
 * template here instead of expanding (with whatever else the entry holds)
 * into the browser.
 */
async function configuredModel(iii: Engine, configurationId: string): Promise<string | null> {
  const entry = await iii.call<{ value?: { model?: unknown } | null }>(
    'configuration::get',
    { id: configurationId, raw: true },
    { timeoutMs: 5_000 },
  )
  const model = entry?.value?.model
  return typeof model === 'string' && model.trim() ? model : null
}

/**
 * Why `provider` cannot answer, from `judge-<provider>::status`: it resolves
 * the key the way an evaluation would, with no network call and no model load.
 */
async function statusProblem(iii: Engine, provider: string): Promise<string | null> {
  const status = await iii.call<{ configured?: unknown; reason?: unknown }>(
    `judge-${provider}::status`,
    {},
    { timeoutMs: 5_000 },
  )
  if (status?.configured !== false) return null
  return typeof status.reason === 'string' && status.reason.trim() ? status.reason : 'no usable key'
}

/**
 * Every registered decision model provider with its configuration entry, model and
 * status. Nothing here asks a provider for its models: a local one would
 * start loading gigabytes just because the picker opened.
 */
export async function listJudges(iii: Engine): Promise<JudgeProvider[]> {
  const registered = await listProviders(iii)
  return Promise.all(
    registered.map(async ({ provider, worker, status }) => {
      const [configurationId, problem] = await Promise.all([
        configurationIdOf(iii, `judge-${provider}::configuration-id`).catch(() => null),
        status ? statusProblem(iii, provider).catch(() => null) : null,
      ])
      const model = configurationId ? await configuredModel(iii, configurationId).catch(() => null) : null
      return { provider, worker, configurationId, model, problem }
    }),
  )
}

export async function readJudgeSettings(iii: Engine): Promise<JudgeSettings | null> {
  const configurationId = await configurationIdOf(iii, 'judge::configuration-id')
  if (!configurationId) return null
  const entry = await iii.call<{ value?: { provider?: unknown } }>(
    'configuration::get',
    { id: configurationId },
    { timeoutMs: 5_000 },
  )
  const provider = entry?.value?.provider
  return { configurationId, provider: typeof provider === 'string' && provider ? provider : BUILT_IN_PROVIDER }
}

/** The router provider whose ChatGPT sign-in the OpenAI judge can answer with. */
const CODEX_PROVIDER = 'openai-codex'
/** The judge that can borrow it (`judge-openai`, `auth: codex`). */
export const CODEX_JUDGE = 'openai'

/**
 * Whether Codex is signed in here: its provider serves models through the
 * router. Anything else (no router, no provider, signed out) is `false`.
 */
export async function codexConnected(iii: Engine): Promise<boolean> {
  try {
    const answer = await iii.call<{ models?: unknown }>(
      'router::models::list',
      { provider: CODEX_PROVIDER },
      { timeoutMs: 5_000 },
    )
    return Array.isArray(answer?.models) && answer.models.length > 0
  } catch {
    return false
  }
}

/**
 * Have the OpenAI judge answer with the Codex sign-in instead of a key of
 * its own: one setting (`auth: codex`), written over the entry as it is
 * stored, so a key already there stays for switching back.
 */
export async function answerThroughCodex(iii: Engine, configurationId: string): Promise<void> {
  const entry = await iii.call<{ value?: Record<string, unknown> | null }>(
    'configuration::get',
    { id: configurationId, raw: true },
    { timeoutMs: 5_000 },
  )
  await iii.call(
    'configuration::set',
    { id: configurationId, value: { ...(entry?.value ?? {}), auth: 'codex' } },
    { timeoutMs: 10_000 },
  )
}

/** Make `provider` the judge every chat follows unless it chose its own. */
export async function setDefaultJudge(iii: Engine, settings: JudgeSettings, provider: string): Promise<void> {
  const entry = await iii.call<{ value?: Record<string, unknown> | null }>(
    'configuration::get',
    { id: settings.configurationId, raw: true },
    { timeoutMs: 5_000 },
  )
  await iii.call(
    'configuration::set',
    { id: settings.configurationId, value: { ...(entry?.value ?? {}), provider } },
    { timeoutMs: 10_000 },
  )
}

/** A compose operation's latest snapshot (`compose::operation`). */
interface OperationSnapshot {
  status?: string
  last_event?: { terminal?: boolean; detail?: string } | null
}

/** A `compose::on-operation-progress` event; observed terminal-only, so the last one. */
interface ProgressEvent {
  operation_id?: string
  terminal?: boolean
}

/**
 * Why a compose operation failed. A worker with no build for this platform
 * is the common case, and its detail wraps the reason in advice for the
 * publisher, so only that sentence is shown.
 */
function failureReason(detail: string | undefined, fallback: string): string {
  if (!detail) return fallback
  return /[^.]*does not support platform[^.]*\./.exec(detail)?.[0].trim() ?? detail
}

let followSeq = 0

/** How a compose operation ended: its last snapshot, or why it never did. */
interface ComposeOutcome {
  snapshot: OperationSnapshot | null
  error?: string
}

/**
 * Run `compose::add` or `compose::remove` for `worker` and resolve when the
 * operation ends.
 *
 * The call only accepts the work: the operation installs or removes, and
 * starts or stops, the worker afterwards. Its end is pushed, never polled
 * for: a terminal-only observer of `compose::on-operation-progress` goes in
 * BEFORE the call, under an operation id chosen here, and
 * `compose::operation` is read once after the accept (an operation that
 * ended before the observer was active) and once when the terminal event
 * arrives, for the status the event does not carry.
 */
function runComposeOperation(
  iii: Engine,
  functionId: 'compose::add' | 'compose::remove',
  worker: string,
  deadline: { ms: number; error: string },
  onNote: (note: string | null) => void = () => undefined,
): Promise<ComposeOutcome> {
  return new Promise((resolve) => {
    let operationId = `compose:${crypto.randomUUID()}`
    const handlerId = `iii::judge-ui::operation-progress::${++followSeq}`
    let settled = false
    let reading = false
    let offObserver: (() => void) | null = null
    const unobserve = () => {
      try {
        offObserver?.()
      } catch {
        // already gone
      }
      offObserver = null
      offHandler()
    }
    let stopWaitingRef: AbortController | null = null
    const settle = (snapshot: OperationSnapshot | null, error?: string) => {
      if (settled) return
      settled = true
      clearTimeout(giveUp)
      stopWaitingRef?.abort()
      unobserve()
      resolve({ snapshot, error })
    }
    // The daemon may be busy right after a terminal event: ask a few times
    // before giving the snapshot up as unknown.
    const read = async (attempts = 3): Promise<OperationSnapshot | null> => {
      for (let attempt = 1; ; attempt += 1) {
        const snapshot = await iii
          .call<OperationSnapshot>('compose::operation', { operation_id: operationId }, { timeoutMs: 5_000 })
          .catch(() => null)
        if (snapshot || attempt >= attempts) return snapshot
        await new Promise((resolve) => setTimeout(resolve, 1_000))
      }
    }
    // The one fallback: an operation that never ends (a daemon gone) is stuck.
    const giveUp = setTimeout(() => settle(null, deadline.error), deadline.ms)
    const observe = () => {
      try {
        offObserver?.()
      } catch {
        // already gone
      }
      offObserver = iii.observe(
        {
          function_id: 'compose::on-operation-progress',
          filters: { 'input.operation_id': { $eq: operationId }, 'input.terminal': { $eq: true } },
        },
        `${handlerId}::${iii.browserId}`,
      )
    }
    const offHandler = iii.on<ProgressEvent>(handlerId, (event) => {
      if (settled || reading || event?.operation_id !== operationId || event.terminal !== true) return
      reading = true
      void read().then((snapshot) => settle(snapshot))
    })
    observe()

    // The daemon may still be registering right after the project started:
    // wait for the function instead of failing with "not found". Never past
    // this operation's own deadline: a registration after it settled must
    // not dispatch an operation nobody is following any more.
    const stopWaiting = new AbortController()
    stopWaitingRef = stopWaiting
    awaitFunction(iii, functionId, onNote, Math.min(COMPOSE_REGISTER_TIMEOUT_MS, deadline.ms), stopWaiting.signal)
      .then(() => {
        if (settled) return undefined
        return iii.call<{ status?: string; operation_id?: string; error?: { message?: string } | null }>(
          functionId,
          { workers: [worker], operation_id: operationId },
          { timeoutMs: 600_000 },
        )
      })
      .then((reply) => {
        if (settled || reply === undefined) return
        if (settled) return
        if (reply?.status === 'failed') return settle(null, reply.error?.message ?? `${functionId} failed`)
        // A daemon that ignores the caller's id ran it under its own.
        if (reply?.operation_id && reply.operation_id !== operationId) {
          operationId = reply.operation_id
          observe()
        }
        // The catch-up read: an operation that already ended sends nothing more.
        return read().then((snapshot) => {
          if (settled || reading || !snapshot?.status || snapshot.status === 'running') return
          reading = true
          settle(snapshot)
        })
      })
      .catch((error: unknown) => settle(null, message(error)))
  })
}

/**
 * Start `compose::add` for `worker` and report a failure through `fail`: no
 * build for this platform, a registry error. Success is settled by the judge
 * registering; `fail` only touches an add still in progress.
 */
export function addWorker(
  iii: Engine,
  worker: string,
  fail: (error: string) => void,
  onNote: (note: string | null) => void = () => undefined,
) {
  void runComposeOperation(
    iii,
    'compose::add',
    worker,
    {
      ms: ADD_GIVE_UP_MS,
      error: 'Not registered after 10 minutes; check Settings → Workers.',
    },
    onNote,
  ).then(({ snapshot, error }) => {
    if (error !== undefined) return fail(error)
    if (snapshot?.status === 'failed') return fail(failureReason(snapshot.last_event?.detail, 'compose::add failed'))
    if (snapshot?.status === 'cancelled') return fail('The add was cancelled.')
    // Done: the judge registering settles it, unless it never does.
    setTimeout(
      () => fail(`${worker} was added but has not started; check its logs in Settings → Workers.`),
      REGISTER_GRACE_MS,
    )
  })
}

/** How long a removal may take before the picker stops waiting on it. */
export const REMOVE_GIVE_UP_MS = 2 * 60_000

/**
 * Remove `worker` from the project with `compose::remove`: it stops, and
 * leaves the compose file, so the registry offers it to add again. Resolves
 * once the operation has ended well; rejects with why it did not.
 */
export async function removeWorker(iii: Engine, worker: string): Promise<void> {
  const { snapshot, error } = await runComposeOperation(iii, 'compose::remove', worker, {
    ms: REMOVE_GIVE_UP_MS,
    error: 'The removal did not finish; check Settings → Workers.',
  })
  if (error !== undefined) throw new Error(error)
  // No snapshot means the outcome is unknown, not that it went well: the
  // row stays until the removal is confirmed.
  if (!snapshot) throw new Error('Could not confirm the removal; check Settings → Workers.')
  if (snapshot.status === 'failed')
    throw new Error(failureReason(snapshot.last_event?.detail, 'compose::remove failed'))
  if (snapshot.status === 'cancelled') throw new Error('The removal was cancelled.')
}
