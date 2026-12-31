import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  checkProviderKey,
  composeEventProgress,
  installedWorkerNames,
  judgeFunctionsSignature,
  projectFileFor,
  runStep,
  SignInRequiredError,
  type StepProgress,
  waitForWorkers,
} from './api'
import type { PlanStep } from './plan'

const call = vi.fn()

/** A fake engine: browser-local handlers plus the observers that target them. */
interface Observer {
  function_id: string
  target: string
  filters?: Record<string, Record<string, unknown>>
  active: boolean
}
const handlers = new Map<string, (payload: unknown) => void>()
const observers: Observer[] = []
/** Observers and calls in the order they happened. */
const order: string[] = []
const connected = new Set<string>()
/** Workers of the engine's list that name a namespace, and the console's own. */
const spaced: { name: string; namespace: string }[] = []
let connection: { namespace?: string } | undefined

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call,
    browserId: 'tab',
    connection,
    on: (id: string, handler: (payload: unknown) => void) => {
      handlers.set(`${id}::tab`, handler)
      return () => handlers.delete(`${id}::tab`)
    },
    observe: (source: Omit<Observer, 'target' | 'active'>, target: string) => {
      const observer = { ...source, target, active: true }
      observers.push(observer)
      order.push(`observe ${source.function_id}`)
      return () => {
        observer.active = false
      }
    },
  }),
}))

vi.mock('@/pages/Workers/api/workers', () => ({
  fetchEngineWorkersList: async () => {
    order.push('engine::workers::list')
    return { workers: [...[...connected].map((name) => ({ name })), ...spaced] }
  },
}))

/** The `$eq` / `$in` filters on `input.<field>` the onboarding observers use. */
function matches(observer: Observer, payload: unknown): boolean {
  const input = (payload ?? {}) as Record<string, unknown>
  return Object.entries(observer.filters ?? {}).every(([path, op]) => {
    const value = input[path.replace(/^input\./, '')]
    if ('$eq' in op) return value === op.$eq
    if ('$in' in op) return (op.$in as unknown[]).includes(value)
    return false
  })
}

/** Deliver one call of `functionId` to every active observer it matches. */
function emit(functionId: string, payload: unknown) {
  for (const observer of observers) {
    if (
      observer.active &&
      observer.function_id === functionId &&
      matches(observer, payload)
    ) {
      handlers.get(observer.target)?.(payload)
    }
  }
}

const live = (functionId: string) =>
  observers.filter(
    (observer) => observer.active && observer.function_id === functionId,
  )

const calls = (fn: string) =>
  call.mock.calls.filter(([name]) => name === fn).length

/** Let the awaited calls behind an event settle. */
const settle = () => vi.advanceTimersByTimeAsync(0)

function resetBus() {
  call.mockReset()
  handlers.clear()
  observers.length = 0
  order.length = 0
  connected.clear()
  spaced.length = 0
  connection = undefined
}

const META = {
  name: 'DEEPSEEK_API_KEY',
  hint: 'sk-e2e…7777',
  consumers: ['llm-router'],
}

const context = {
  consoleConfig: null,
  signal: { cancelled: false },
  report: () => undefined,
}

function storeStep(
  input: Extract<PlanStep, { kind: 'store-secret' }>['input'],
): PlanStep {
  return {
    kind: 'store-secret',
    name: 'DEEPSEEK_API_KEY',
    input,
    owner: 'DeepSeek',
    consumers: ['llm-router'],
    envFile: '.env.staging',
  }
}

describe('runStep store-secret', () => {
  beforeEach(() => {
    call.mockReset()
    call.mockImplementation(async (fn: string) =>
      fn === 'secrets::get' ? null : META,
    )
  })

  it('shares a variable as it is, without claiming it was stored', async () => {
    const result = await runStep(storeStep({ mode: 'env' }), context)
    expect(result.note).toBeUndefined()
    expect(call).toHaveBeenCalledWith(
      'secrets::access',
      { name: 'DEEPSEEK_API_KEY', consumers: ['llm-router'], store: 'env' },
      expect.anything(),
    )
  })

  it('says a pasted key was saved, without the key or its hint', async () => {
    const result = await runStep(
      storeStep({ mode: 'paste', value: 'sk-e2e-pasted-7777', store: 'env' }),
      context,
    )
    expect(result.note).toBe('saved')
  })

  it('says the same for the encrypted store, never the reference', async () => {
    const result = await runStep(
      storeStep({ mode: 'paste', value: 'sk-e2e-pasted-7777' }),
      context,
    )
    expect(result.note).toBe('saved')
    expect(result.note).not.toContain('secret://')
  })
})

type Snapshot = {
  status: 'running' | 'succeeded' | 'failed' | 'cancelled'
  phase: string
  completed: number
  total: number
  last_event?: { detail?: string } | null
}

describe('runStep add-workers', () => {
  let snapshot: Snapshot | Error
  let acceptedId: string | null | undefined
  let report: ReturnType<typeof vi.fn<(progress: StepProgress) => void>>
  const addStep: PlanStep = {
    kind: 'add-workers',
    workers: ['judge'],
    why: { judge: 'runs the judge' },
  }
  const operationId = () =>
    (
      call.mock.calls.find(([fn]) => fn === 'compose::add')?.[1] as {
        operation_id: string
      }
    )?.operation_id

  beforeEach(() => {
    vi.useFakeTimers()
    resetBus()
    snapshot = { status: 'running', phase: 'accepted', completed: 0, total: 1 }
    acceptedId = undefined
    report = vi.fn<(progress: StepProgress) => void>()
    call.mockImplementation(
      async (fn: string, payload: Record<string, unknown>) => {
        order.push(fn)
        if (fn === 'compose::add') {
          return {
            operation_id:
              acceptedId === undefined ? payload.operation_id : acceptedId,
          }
        }
        if (fn === 'compose::operation') {
          if (snapshot instanceof Error) throw snapshot
          return snapshot
        }
        return null
      },
    )
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  const start = (signal = { cancelled: false }) =>
    runStep(addStep, { consoleConfig: null, report, signal })

  it('observes the operation progress before compose::add and follows its events', async () => {
    const done = start()
    await settle()
    const id = operationId()
    expect(id).toMatch(/^ade-setup:/)
    expect(
      order.indexOf('observe compose::on-operation-progress'),
    ).toBeLessThan(order.indexOf('compose::add'))
    expect(live('compose::on-operation-progress')[0].filters).toEqual({
      'input.operation_id': { $eq: id },
    })
    // One read covers the instant before the observer was active.
    expect(calls('compose::operation')).toBe(1)

    emit('compose::on-operation-progress', {
      operation_id: id,
      phase: 'starting',
      container: 'judge',
      detail: 'pulling the image',
      current: 1,
      total: 2,
      terminal: false,
    })
    await settle()
    expect(report).toHaveBeenLastCalledWith({
      note: 'starting · judge · pulling the image',
      progress: 0.5,
    })
    // Progress is enough on its own: no read per event.
    expect(calls('compose::operation')).toBe(1)

    snapshot = {
      status: 'succeeded',
      phase: 'complete',
      completed: 1,
      total: 1,
    }
    connected.add('judge')
    emit('compose::on-operation-progress', {
      operation_id: id,
      phase: 'complete',
      detail: 'all requested workers are ready',
      current: 1,
      total: 1,
      terminal: true,
    })
    await expect(done).resolves.toEqual({ note: 'judge running' })
    // The terminal event carries no status: exactly one read for it.
    expect(calls('compose::operation')).toBe(2)
    expect(observers.every((observer) => !observer.active)).toBe(true)
    expect(handlers.size).toBe(0)
  })

  it('fails with the operation detail when the terminal read says failed', async () => {
    const done = start()
    await settle()
    snapshot = {
      status: 'failed',
      phase: 'complete',
      completed: 0,
      total: 1,
      last_event: { detail: 'one or more workers failed' },
    }
    emit('compose::on-operation-progress', {
      operation_id: operationId(),
      phase: 'complete',
      detail: 'one or more workers failed',
      terminal: true,
    })
    await expect(done).rejects.toThrow('one or more workers failed')
  })

  it('reads the terminal detail when the status read fails', async () => {
    const done = start()
    await settle()
    snapshot = new Error('compose::operation unavailable')
    connected.add('judge')
    emit('compose::on-operation-progress', {
      operation_id: operationId(),
      phase: 'complete',
      detail: 'all requested workers are ready',
      terminal: true,
    })
    await expect(done).resolves.toEqual({ note: 'judge running' })
  })

  it('catches up when the operation finished before the observer was active', async () => {
    snapshot = {
      status: 'succeeded',
      phase: 'complete',
      completed: 1,
      total: 1,
    }
    const compose = call.getMockImplementation()
    call.mockImplementation(
      async (fn: string, payload: Record<string, unknown>) => {
        // The worker is up by the time compose answers.
        if (fn === 'compose::add') connected.add('judge')
        return compose?.(fn, payload)
      },
    )
    await expect(start()).resolves.toEqual({ note: 'judge running' })
    expect(calls('compose::operation')).toBe(1)
  })

  it('follows the operation id an older compose chose instead of ours', async () => {
    acceptedId = 'compose:theirs'
    const done = start()
    await settle()
    expect(
      live('compose::on-operation-progress').map(
        (o) => o.filters?.['input.operation_id'].$eq,
      ),
    ).toEqual([operationId(), 'compose:theirs'])
    expect(call).toHaveBeenCalledWith(
      'compose::operation',
      { operation_id: 'compose:theirs' },
      expect.anything(),
    )
    emit('compose::on-operation-progress', {
      operation_id: operationId(),
      phase: 'ignored',
      detail: 'not this one',
      terminal: false,
    })
    emit('compose::on-operation-progress', {
      operation_id: 'compose:theirs',
      phase: 'starting',
      detail: 'judge',
      terminal: false,
    })
    await settle()
    expect(report).toHaveBeenLastCalledWith({
      note: 'starting · judge',
      progress: undefined,
    })
    snapshot = {
      status: 'succeeded',
      phase: 'complete',
      completed: 1,
      total: 1,
    }
    connected.add('judge')
    emit('compose::on-operation-progress', {
      operation_id: 'compose:theirs',
      phase: 'complete',
      detail: 'all requested workers are ready',
      terminal: true,
    })
    await expect(done).resolves.toEqual({ note: 'judge running' })
  })

  it('reads once after a silence and not again until another event', async () => {
    const done = start()
    await settle()
    expect(calls('compose::operation')).toBe(1)
    await vi.advanceTimersByTimeAsync(30_000)
    expect(calls('compose::operation')).toBe(2)
    await vi.advanceTimersByTimeAsync(120_000)
    expect(calls('compose::operation')).toBe(2)

    emit('compose::on-operation-progress', {
      operation_id: operationId(),
      phase: 'starting',
      detail: 'still going',
      terminal: false,
    })
    await vi.advanceTimersByTimeAsync(29_000)
    expect(calls('compose::operation')).toBe(2)
    await vi.advanceTimersByTimeAsync(1_000)
    expect(calls('compose::operation')).toBe(3)

    snapshot = {
      status: 'succeeded',
      phase: 'complete',
      completed: 1,
      total: 1,
    }
    connected.add('judge')
    emit('compose::on-operation-progress', {
      operation_id: operationId(),
      phase: 'complete',
      detail: 'all requested workers are ready',
      terminal: true,
    })
    await expect(done).resolves.toEqual({ note: 'judge running' })
  })

  it('waits for the worker to connect on engine::on-workers-changed', async () => {
    acceptedId = null // compose finished in-line, no operation to follow
    const done = start()
    await settle()
    expect(report).toHaveBeenLastCalledWith({
      note: 'Waiting for judge to connect',
    })
    expect(live('engine::on-workers-changed')).toHaveLength(1)
    const lists = order.filter((entry) => entry === 'engine::workers::list')
    // Nothing more is asked while nothing happens.
    await vi.advanceTimersByTimeAsync(20_000)
    expect(order.filter((entry) => entry === 'engine::workers::list')).toEqual(
      lists,
    )
    connected.add('judge')
    emit('engine::on-workers-changed', {
      event: 'worker_connected',
      worker_id: 'w1',
    })
    await expect(done).resolves.toEqual({ note: 'judge running' })
    expect(live('engine::on-workers-changed')).toHaveLength(0)
  })

  it('gives up when the worker never connects', async () => {
    acceptedId = null
    const done = start()
    const failed = expect(done).rejects.toThrow('judge did not start in time')
    await vi.advanceTimersByTimeAsync(600_000)
    await failed
  })

  it('ends at once when the run is cancelled, without waiting for an event', async () => {
    const signal = { cancelled: false }
    const done = start(signal)
    await settle()
    const failed = expect(done).rejects.toThrow('cancelled')
    signal.cancelled = true
    await failed
    expect(live('compose::on-operation-progress')).toHaveLength(0)
    // The token is a plain object again.
    expect(Object.getOwnPropertyDescriptor(signal, 'cancelled')).toMatchObject({
      value: true,
      writable: true,
    })
  })
})

describe('installedWorkerNames', () => {
  beforeEach(resetBus)

  it('leaves out a worker of another project on the same engine', async () => {
    connection = { namespace: 'orchard' }
    connected.add('state')
    spaced.push(
      { name: 'judge', namespace: 'orchard' },
      { name: 'ide', namespace: 'pantry' },
    )
    expect(await installedWorkerNames()).toEqual(new Set(['state', 'judge']))
  })

  it('takes an unset namespace of its own for the default one', async () => {
    connected.add('state')
    spaced.push(
      { name: 'judge', namespace: 'default' },
      { name: 'ide', namespace: 'pantry' },
    )
    expect(await installedWorkerNames()).toEqual(new Set(['state', 'judge']))
  })
})

describe('waitForWorkers with a reason to give up', () => {
  beforeEach(() => {
    resetBus()
    vi.useFakeTimers()
  })
  afterEach(() => vi.useRealTimers())

  it('looks at first and when its source is called, not on a timer', async () => {
    const check = vi.fn(async () => {})
    const done = waitForWorkers(['ide'], context, {
      source: { function_id: 'ade::compose::on-changed' },
      check,
    })
    await settle()
    await vi.advanceTimersByTimeAsync(20_000)
    expect(check).toHaveBeenCalledTimes(1)
    emit('ade::compose::on-changed', { kind: 'state' })
    await settle()
    expect(check).toHaveBeenCalledTimes(2)
    const failed = expect(done).rejects.toThrow('went down')
    check.mockRejectedValue(new Error('went down'))
    emit('ade::compose::on-changed', { kind: 'state' })
    await failed
    expect(live('ade::compose::on-changed')).toHaveLength(0)
  })

  it('does not look once the worker is there', async () => {
    const check = vi.fn(async () => {})
    const done = waitForWorkers(['ide'], context, {
      source: { function_id: 'ade::compose::on-changed' },
      check,
    })
    await settle()
    connected.add('ide')
    check.mockRejectedValue(new Error('went down'))
    emit('ade::compose::on-changed', { kind: 'state' })
    await expect(done).resolves.toBeUndefined()
  })
})

describe('composeEventProgress', () => {
  it('names the container once and ignores a depth posing as a total', () => {
    expect(
      composeEventProgress({
        operation_id: 'op',
        phase: 'waiting',
        container: 'judge',
        detail: 'judge waits for llm-router',
        current: null,
        total: 3,
        terminal: false,
      }),
    ).toEqual({
      note: 'waiting · judge waits for llm-router',
      progress: undefined,
    })
  })
})

describe('runStep set-config', () => {
  let entries: { id: string }[]

  beforeEach(() => {
    vi.useFakeTimers()
    resetBus()
    entries = []
    call.mockImplementation(async (fn: string) => {
      order.push(fn)
      if (fn === 'configuration::list') return { configurations: entries }
      if (fn === 'configuration::get') return { value: {} }
      return null
    })
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  const step: PlanStep = {
    kind: 'set-config',
    configuration: 'judge',
    path: ['provider'],
    value: 'laya',
    owner: 'Laya',
  }

  it('writes straight away when the entry exists, without observing', async () => {
    entries = [{ id: 'judge' }]
    // The entry id is the engine's business, not a line in setup's log.
    await expect(runStep(step, context)).resolves.toEqual({})
    expect(observers).toHaveLength(0)
  })

  it('waits for the entry on configuration events, observed without an id', async () => {
    const done = runStep(step, context)
    await settle()
    const [observer] = live('configuration::on-updated')
    // No id filter: the family's entry id is what the wait is looking for.
    expect(observer.filters).toEqual({
      'input.event_type': {
        $in: ['configuration:registered', 'configuration:updated'],
      },
    })
    expect(calls('configuration::list')).toBe(2)
    entries = [{ id: 'judge' }]
    emit('configuration::on-updated', {
      event_type: 'configuration:registered',
      id: 'judge',
    })
    await expect(done).resolves.toEqual({})
    expect(call).toHaveBeenCalledWith('configuration::set', {
      id: 'judge',
      value: { provider: 'laya' },
    })
  })

  it('looks one last time at the deadline, then says it is missing', async () => {
    const done = runStep(step, context)
    const failed = expect(done).rejects.toThrow(
      'the judge configuration is not registered',
    )
    await vi.advanceTimersByTimeAsync(30_000)
    await failed
    // first look, the subscribed check, one silence check, the deadline look
    expect(calls('configuration::list')).toBe(4)
  })
})

describe('runStep wait-models', () => {
  let models: number
  let refreshCount: number
  let configured: boolean
  /** What Codex's `refresh_models` rejects with, when set. */
  let codexRefusal: { code: string; message: string } | null = null
  /** What DeepSeek's `refresh_models` rejects with, when set. */
  let deepseekRefusal: { code: string; message: string } | null = null

  beforeEach(() => {
    vi.useFakeTimers()
    resetBus()
    models = 0
    refreshCount = 0
    configured = true
    call.mockImplementation(async (fn: string) => {
      order.push(fn)
      if (fn === 'router::models::list') {
        return { models: Array.from({ length: models }, () => ({})) }
      }
      if (fn === 'router::provider::list') {
        return {
          providers: [
            {
              id: 'deepseek',
              configured,
              available: true,
              credential_env_var: 'DEEPSEEK_API_KEY',
            },
            // Signs in by itself: the router never holds a key for it.
            { id: 'openai-codex', configured: false, available: true },
          ],
        }
      }
      if (fn === 'provider::deepseek::refresh_models') {
        if (deepseekRefusal) throw deepseekRefusal
        models = refreshCount
        return { count: refreshCount }
      }
      if (fn === 'provider::openai-codex::refresh_models') {
        if (codexRefusal) throw codexRefusal
        models = refreshCount
        return { count: refreshCount }
      }
      return null
    })
  })

  afterEach(() => {
    vi.useRealTimers()
    codexRefusal = null
    deepseekRefusal = null
  })

  const step: PlanStep = {
    kind: 'wait-models',
    providerId: 'deepseek',
    title: 'DeepSeek',
  }
  const codex: PlanStep = {
    kind: 'wait-models',
    providerId: 'openai-codex',
    title: 'Codex',
  }

  it('asks a provider that signs in by itself without waiting for a key', async () => {
    refreshCount = 3
    await expect(runStep(codex, context)).resolves.toEqual({ note: '3 models' })
  })

  it('fails at once when that provider needs a sign-in', async () => {
    codexRefusal = {
      code: 'provider/auth_expired',
      message:
        'Codex rejected the current session. Sign in with ChatGPT again.',
    }
    const error = await runStep(codex, context).catch((e: unknown) => e)
    expect(error).toBeInstanceOf(SignInRequiredError)
    expect(error).toMatchObject({
      providerId: 'openai-codex',
      message:
        'Codex rejected the current session. Sign in with ChatGPT again.',
    })
    expect(calls('provider::openai-codex::refresh_models')).toBe(1)
  })

  it('reports any other refusal by its own message after a second ask', async () => {
    codexRefusal = {
      code: 'provider/models_fetch_failed',
      message: 'connection reset',
    }
    const done = runStep(codex, context).catch((e: unknown) => e)
    await settle()
    expect(calls('provider::openai-codex::refresh_models')).toBe(1)
    emit('router::provider::on-changed', { provider: 'openai-codex' })
    const error = await done
    expect(error).not.toBeInstanceOf(SignInRequiredError)
    expect(error).toMatchObject({ message: 'connection reset' })
  })

  it('counts the models a refresh with the new key brings in', async () => {
    refreshCount = 4
    await expect(runStep(step, context)).resolves.toEqual({ note: '4 models' })
  })

  it('says the key was rejected after the second empty answer', async () => {
    const done = runStep(step, context)
    const failed = expect(done).rejects.toThrow(
      'DeepSeek returned no models for this key',
    )
    await settle()
    expect(calls('provider::deepseek::refresh_models')).toBe(1)
    // Someone else's catalog changing is not a reason to ask again.
    emit('router::models::on-changed', { provider: 'openai', count: 9 })
    await settle()
    expect(calls('provider::deepseek::refresh_models')).toBe(1)
    emit('router::models::on-changed', { provider: 'deepseek', count: 0 })
    await failed
    expect(calls('provider::deepseek::refresh_models')).toBe(2)
  })

  it('says the provider was not reached, not that the key is wrong, when no answer came back', async () => {
    // A rejected key answers with no models; `models fetch failed` means no HTTP answer at all.
    deepseekRefusal = {
      code: 'provider/upstream_unavailable',
      message:
        'models fetch failed: error sending request for url (https://api.deepseek.com/models).',
    }
    const done = runStep(step, context).catch((e: unknown) => e)
    await settle()
    expect(calls('provider::deepseek::refresh_models')).toBe(1)
    emit('router::provider::on-changed', { provider: 'deepseek' })
    const error = await done
    expect(error).toBeInstanceOf(Error)
    const message = (error as Error).message
    expect(message).toBe(
      "Could not reach DeepSeek to list its models: models fetch failed: error sending request for url (https://api.deepseek.com/models). Check this machine's connection (a proxy or firewall can block it), then connect again.",
    )
    expect(message).not.toContain('for this key')
    expect(calls('provider::deepseek::refresh_models')).toBe(2)
  })

  it('names the API error, blaming neither the key nor the connection, when the API answered', async () => {
    // The API answered (a rate limit): neither the key nor the network is the cause.
    deepseekRefusal = {
      code: 'provider/upstream_unavailable',
      message: 'models fetch http 429 Too Many Requests',
    }
    const done = runStep(step, context).catch((e: unknown) => e)
    await settle()
    emit('router::provider::on-changed', { provider: 'deepseek' })
    const error = await done
    expect((error as Error).message).toBe(
      'DeepSeek did not list its models: models fetch http 429 Too Many Requests. Try connecting again in a moment.',
    )
    expect(calls('provider::deepseek::refresh_models')).toBe(2)
  })

  it('waits for the credential on router events', async () => {
    configured = false
    const done = runStep(step, context)
    await settle()
    expect(calls('provider::deepseek::refresh_models')).toBe(0)
    configured = true
    refreshCount = 2
    emit('router::provider::on-changed', {
      provider: 'deepseek',
      op: 'register',
    })
    await expect(done).resolves.toEqual({ note: '2 models' })
  })
})

describe('runStep check-judge', () => {
  let answer: unknown

  beforeEach(() => {
    vi.useFakeTimers()
    resetBus()
    call.mockImplementation(async (fn: string) => {
      order.push(fn)
      if (fn === 'judge::models::list') {
        if (answer instanceof Error) throw answer
        return answer
      }
      return null
    })
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  const step: PlanStep = {
    kind: 'check-judge',
    title: 'Laya',
    hosted: false,
    provider: 'laya',
  }
  const functions = (...ids: string[]) => ({
    event: 'functions_changed',
    functions: ids.map((function_id) => ({ function_id })),
  })

  it('asks again only when new judge functions register', async () => {
    answer = { status: 'error', code: 'provider_unavailable' }
    const done = runStep(step, context)
    await settle()
    expect(calls('judge::models::list')).toBe(1)
    // The long wait lets a local provider finish loading inside the call.
    // It asks the chosen provider by name, not whatever the hub defaults to.
    expect(call).toHaveBeenCalledWith(
      'judge::models::list',
      { provider: 'laya', timeout_ms: 300_000 },
      { timeoutMs: 310_000 },
    )
    emit('engine::on-functions-changed', functions('judge::evaluate', 'x::y'))
    await settle()
    expect(calls('judge::models::list')).toBe(2)
    // The same judge functions again (another worker changed): no new ask.
    emit('engine::on-functions-changed', functions('judge::evaluate', 'z::w'))
    await settle()
    expect(calls('judge::models::list')).toBe(2)
    answer = { models: [{ name: 'laya' }] }
    emit(
      'engine::on-functions-changed',
      functions('judge::evaluate', 'judge-laya::models::list'),
    )
    await expect(done).resolves.toEqual({ note: 'answering' })
  })

  it('falls back to the default wait when the provider refuses the long one', async () => {
    answer = { status: 'error', code: 'invalid_request' }
    call.mockImplementation(
      async (fn: string, payload: Record<string, unknown>) => {
        if (fn !== 'judge::models::list') return null
        // Only the provider's own long wait is refused.
        return 'provider' in payload && 'timeout_ms' in payload
          ? answer
          : { models: [] }
      },
    )
    await expect(runStep(step, context)).resolves.toEqual({ note: 'answering' })
  })

  it('fails at once on a rejected hosted key', async () => {
    answer = { status: 'error', http_status: 401 }
    await expect(
      runStep(
        {
          kind: 'check-judge',
          title: 'Jev',
          hosted: true,
          provider: 'typesafe',
        },
        context,
      ),
    ).rejects.toThrow('Jev rejected this key')
  })

  it('writes the default again when the hub still answers with its old one', async () => {
    // The hub booted on typesafe and missed the clef setting written while it
    // was still starting: its default answer is typesafe's missing key.
    let stale = true
    const sets: unknown[] = []
    call.mockImplementation(
      async (fn: string, payload: Record<string, unknown>) => {
        if (fn === 'judge::models::list') {
          if (payload.provider === 'clef')
            return { models: [{ name: 'clef-flash' }] }
          return stale
            ? { status: 'error', code: 'missing_key' }
            : { models: [{ name: 'clef-flash' }] }
        }
        if (fn === 'configuration::list') {
          return {
            configurations: [
              { id: 'default-judge', metadata: { ui_form: 'judge' } },
            ],
          }
        }
        if (fn === 'configuration::get') return { value: { provider: 'clef' } }
        if (fn === 'configuration::set') {
          sets.push(payload)
          stale = false
          return {}
        }
        return null
      },
    )
    const done = runStep(
      { kind: 'check-judge', title: 'Clef', hosted: false, provider: 'clef' },
      context,
    )
    await vi.advanceTimersByTimeAsync(5_000)
    await expect(done).resolves.toEqual({ note: 'answering' })
    expect(sets).toEqual([{ id: 'default-judge', value: { provider: 'clef' } }])
  })

  it('fails on a bus error instead of rewriting the default blindly', async () => {
    // Laya answers by name; the hub's default read then fails at the bus
    // level (a timeout, not a provider answer): that says nothing about the
    // default, so it is an error, not four rewrites and wrong advice.
    const sets: unknown[] = []
    call.mockImplementation(
      async (fn: string, payload: Record<string, unknown>) => {
        if (fn === 'judge::models::list') {
          if (payload.provider === 'laya') return { models: [{ name: 'laya' }] }
          throw new Error('call timed out')
        }
        if (fn === 'configuration::set') sets.push(payload)
        return null
      },
    )
    // Attached before the timers run: the step rejects while they advance.
    const failed = expect(runStep(step, context)).rejects.toThrow(
      /Laya answers, but the decision worker did not/,
    )
    await vi.advanceTimersByTimeAsync(5_000)
    await failed
    expect(sets).toEqual([])
  })

  it('reads the judge functions out of a registry event', () => {
    expect(
      judgeFunctionsSignature(
        functions('state::get', 'judge-laya::evaluate', 'judge::evaluate'),
      ),
    ).toBe('judge-laya::evaluate,judge::evaluate')
    expect(judgeFunctionsSignature({ event: 'other' })).toBeNull()
  })
})

describe('checkProviderKey', () => {
  let configured: boolean

  beforeEach(() => {
    vi.useFakeTimers()
    resetBus()
    configured = false
    call.mockImplementation(async (fn: string) => {
      if (fn === 'router::provider::list') {
        return { providers: [{ id: 'deepseek', configured, available: true }] }
      }
      if (fn === 'router::models::list') return { models: [{}, {}] }
      if (fn === 'provider::deepseek::refresh_models') return { count: 2 }
      return { models: [] }
    })
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('looks again when the router reports the provider', async () => {
    const done = checkProviderKey('deepseek')
    await settle()
    expect(calls('router::provider::list')).toBe(2)
    configured = true
    emit('router::models::on-changed', { provider: 'deepseek', count: 2 })
    await expect(done).resolves.toEqual({ configured: true, models: 2 })
  })

  it('takes what is there at the deadline', async () => {
    const done = checkProviderKey('deepseek', { settleMs: 6_000 })
    await vi.advanceTimersByTimeAsync(6_000)
    await expect(done).resolves.toEqual({
      configured: false,
      models: 0,
      error: undefined,
    })
    expect(calls('router::provider::list')).toBe(3)
  })
})

describe('runStep add-workers: the compose file', () => {
  const FILE = '/repo/harness/worker-compose.yaml'
  const addStep: PlanStep = {
    kind: 'add-workers',
    workers: ['provider-claude-code'],
    why: { 'provider-claude-code': 'Claude Code' },
  }
  const answer = (listing: () => unknown) => async (fn: string) => {
    if (fn === 'compose::list') return listing()
    if (fn === 'compose::add') {
      // The worker is up by the time compose answers, with no operation to follow.
      connected.add('provider-claude-code')
      return {}
    }
    return null
  }

  beforeEach(() => {
    vi.useFakeTimers()
    resetBus()
  })

  afterEach(() => {
    vi.useRealTimers()
  })

  it('names the file the daemon loaded, not whatever is in its working directory', async () => {
    call.mockImplementation(
      answer(() => ({ projects: [{ file: FILE, namespace: 'my-project' }] })),
    )
    await expect(runStep(addStep, context)).resolves.toEqual({
      note: 'provider-claude-code running',
    })
    expect(call).toHaveBeenCalledWith(
      'compose::add',
      expect.objectContaining({
        file: FILE,
        workers: ['provider-claude-code'],
      }),
      expect.anything(),
    )
  })

  it('adds nothing when only other projects are loaded', async () => {
    connection = { namespace: 'orchard' }
    call.mockImplementation(
      answer(() => ({ projects: [{ file: FILE, namespace: 'pantry' }] })),
    )
    await expect(runStep(addStep, context)).rejects.toThrow(
      "no project loaded in this console's namespace (orchard), only in others: pantry.",
    )
    expect(call.mock.calls.some(([fn]) => fn === 'compose::add')).toBe(false)
  })

  it('lets compose keep its default when the daemon cannot say', async () => {
    call.mockImplementation(
      answer(() => {
        throw new Error('function_not_found')
      }),
    )
    await expect(runStep(addStep, context)).resolves.toEqual({
      note: 'provider-claude-code running',
    })
    const payload = call.mock.calls.find(([fn]) => fn === 'compose::add')?.[1]
    expect(payload).toMatchObject({ workers: ['provider-claude-code'] })
    expect(payload).not.toHaveProperty('file')
  })
})

describe('projectFileFor', () => {
  const list = {
    projects: [
      {
        file: '/work/other/worker-compose.yaml',
        containers: [{ container: 'todo' }],
      },
      {
        file: '/work/harness/worker-compose.yaml',
        containers: [{ container: 'llm-router' }, { container: 'onboarding' }],
      },
    ],
  }

  it('picks the loaded project that runs the worker, not the first one', () => {
    expect(projectFileFor(list, ['onboarding'])).toBe(
      '/work/harness/worker-compose.yaml',
    )
    expect(projectFileFor(list, ['llm-router'])).toBe(
      '/work/harness/worker-compose.yaml',
    )
  })

  it('keeps to the projects of its own namespace', () => {
    const named = (namespace: string, container: string) => ({
      file: `/${namespace}.yaml`,
      namespace,
      containers: [{ container }],
    })
    const both = {
      projects: [named('pantry', 'llm-router'), named('orchard', 'todo')],
    }
    const near = ['llm-router']
    expect(projectFileFor(both, near)).toBe('/pantry.yaml')
    expect(projectFileFor(both, near, { namespace: 'orchard' })).toBe(
      '/orchard.yaml',
    )
    // All of them are other namespaces' projects: none is taken.
    expect(projectFileFor(both, near, { namespace: 'cellar' })).toBe(undefined)
    expect(projectFileFor(both, near, {})).toBe(undefined)
    // Projects that name none are taken as before.
    expect(projectFileFor(list, near, { namespace: 'orchard' })).toBe(
      '/work/harness/worker-compose.yaml',
    )
  })

  it('falls back to the first project with a file, then to none', () => {
    expect(projectFileFor(list, ['nowhere'])).toBe(
      '/work/other/worker-compose.yaml',
    )
    expect(projectFileFor({ projects: [{ containers: [] }] }, ['x'])).toBe(
      undefined,
    )
    expect(projectFileFor(null, ['x'])).toBe(undefined)
  })
})

describe('runStep waits for the functions a step calls', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    resetBus()
  })
  afterEach(() => {
    vi.useRealTimers()
  })

  it('observes the registry, waits for compose::add, then adds', async () => {
    // The project just started: the Compose daemon has not registered yet.
    const registry = new Set<string>(['compose::operation'])
    const notes: string[] = []
    call.mockImplementation(
      async (fn: string, payload: Record<string, unknown>) => {
        order.push(fn)
        if (fn === 'engine::functions::list') {
          const prefix = String(payload.prefix ?? '')
          return {
            functions: [...registry]
              .filter((id) => id.startsWith(prefix))
              .map((function_id) => ({ function_id })),
          }
        }
        if (fn === 'compose::add') {
          connected.add('secrets')
          return { operation_id: 'op-1' }
        }
        if (fn === 'compose::operation') return { status: 'succeeded' }
        return null
      },
    )
    const done = runStep(
      { kind: 'add-workers', workers: ['secrets'], why: {} },
      {
        ...context,
        report: (progress) => void notes.push(progress.note ?? ''),
      },
    )
    await settle()
    expect(calls('compose::add')).toBe(0)
    expect(notes).toContain(
      'Waiting for the Compose daemon to register compose::add',
    )
    expect(live('engine::on-functions-changed')).toHaveLength(1)
    registry.add('compose::add')
    emit('engine::on-functions-changed', { event: 'functions_changed' })
    await vi.advanceTimersByTimeAsync(1_000)
    await expect(done).resolves.toEqual({ note: 'secrets running' })
    expect(order.indexOf('compose::add')).toBeGreaterThan(
      order.lastIndexOf('engine::functions::list'),
    )
  })
})

describe('runStep remove-workers', () => {
  beforeEach(() => {
    vi.useFakeTimers()
    resetBus()
  })
  afterEach(() => {
    vi.useRealTimers()
  })

  it('lets the decision worker start without a strategy before removing it', async () => {
    // The template's hub waits for Jev (`start_after`): compose refuses to
    // remove judge-typesafe while the file still names it. The reference
    // goes first, through this ADE's compose edit, then the removal.
    connected.add('judge')
    connected.add('judge-typesafe')
    const edits: unknown[] = []
    call.mockImplementation(
      async (fn: string, payload: Record<string, unknown>) => {
        order.push(fn)
        if (fn === 'ade::compose::container') {
          return { name: 'judge', start_after: ['judge-typesafe'] }
        }
        if (fn === 'ade::compose::edit') {
          edits.push(payload)
          return { operation_id: 'op-edit', status: 'accepted' }
        }
        if (fn === 'compose::operation') return { status: 'succeeded' }
        if (fn === 'compose::remove') {
          connected.delete('judge-typesafe')
          return {}
        }
        return null
      },
    )
    const done = runStep(
      { kind: 'remove-workers', workers: ['judge-typesafe'] },
      context,
    )
    await vi.advanceTimersByTimeAsync(5_000)
    await expect(done).resolves.toEqual({ note: 'judge-typesafe removed' })
    expect(edits).toEqual([{ container: 'judge', start_after: [] }])
    expect(order.indexOf('ade::compose::edit')).toBeLessThan(
      order.indexOf('compose::remove'),
    )
  })

  it('removes straight away when nothing waits on the worker', async () => {
    connected.add('judge')
    connected.add('judge-laya')
    call.mockImplementation(async (fn: string) => {
      order.push(fn)
      if (fn === 'ade::compose::container') {
        return { name: 'judge', start_after: ['judge-typesafe'] }
      }
      if (fn === 'compose::remove') {
        connected.delete('judge-laya')
        return {}
      }
      return null
    })
    const done = runStep(
      { kind: 'remove-workers', workers: ['judge-laya'] },
      context,
    )
    await vi.advanceTimersByTimeAsync(5_000)
    await expect(done).resolves.toEqual({ note: 'judge-laya removed' })
    expect(calls('ade::compose::edit')).toBe(0)
  })

  it('removes nothing when only other projects are loaded', async () => {
    // A connection without a namespace is in the engine's default one.
    connection = {}
    connected.add('judge-laya')
    call.mockImplementation(async (fn: string) =>
      fn === 'compose::list'
        ? { projects: [{ file: '/pantry.yaml', namespace: 'pantry' }] }
        : null,
    )
    await expect(
      runStep({ kind: 'remove-workers', workers: ['judge-laya'] }, context),
    ).rejects.toThrow('(default), only in others: pantry.')
    expect(calls('compose::remove')).toBe(0)
  })
})
