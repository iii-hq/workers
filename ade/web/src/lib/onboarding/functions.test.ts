import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  awaitFunctions,
  missingFunctions,
  notRegisteredMessage,
  ownersOf,
  waitingNote,
} from './functions'

const call = vi.fn()
const handlers = new Map<string, (payload: unknown) => void>()
const observers: { function_id: string; target: string; active: boolean }[] = []

vi.mock('@/lib/iii-client', () => ({
  getIiiClient: async () => ({
    call,
    browserId: 'tab',
    on: (id: string, handler: (payload: unknown) => void) => {
      handlers.set(`${id}::tab`, handler)
      return () => handlers.delete(`${id}::tab`)
    },
    observe: (
      source: { function_id: string },
      target: string,
    ): (() => void) => {
      const observer = { function_id: source.function_id, target, active: true }
      observers.push(observer)
      return () => {
        observer.active = false
      }
    },
  }),
}))

/** The registry as the fake engine lists it. */
let registry: Set<string>

function emit(functionId: string) {
  for (const observer of observers) {
    if (observer.active && observer.function_id === functionId) {
      handlers.get(observer.target)?.({ event: 'functions_changed' })
    }
  }
}

const settle = () => vi.advanceTimersByTimeAsync(0)

beforeEach(() => {
  vi.useFakeTimers()
  call.mockReset()
  handlers.clear()
  observers.length = 0
  registry = new Set()
  call.mockImplementation(
    async (fn: string, payload: Record<string, unknown>) => {
      if (fn !== 'engine::functions::list') return null
      const prefix = String(payload.prefix ?? '')
      return {
        functions: [...registry]
          .filter((id) => id.startsWith(prefix))
          .map((function_id) => ({ function_id })),
      }
    },
  )
})

afterEach(() => {
  vi.useRealTimers()
})

describe('missingFunctions', () => {
  it('names the ids the engine does not list, internal ones included', async () => {
    registry = new Set(['compose::add', 'judge::models::list'])
    await expect(
      missingFunctions([
        'compose::add',
        'compose::operation',
        'judge::models::list',
      ]),
    ).resolves.toEqual(['compose::operation'])
    expect(call).toHaveBeenCalledWith(
      'engine::functions::list',
      { prefix: 'judge::models::list', include_internal: true },
      { timeoutMs: 10_000 },
    )
  })

  it('treats an engine that cannot list as having everything', async () => {
    call.mockImplementation(async () => null)
    await expect(missingFunctions(['compose::add'])).resolves.toEqual([])
    call.mockImplementation(async () => {
      throw { code: 'function_not_found', message: 'no such function' }
    })
    await expect(missingFunctions(['compose::add'])).resolves.toEqual([])
  })
})

describe('awaitFunctions', () => {
  it('returns at once when everything is registered, without observing', async () => {
    registry = new Set(['compose::add', 'compose::operation'])
    const report = vi.fn()
    await awaitFunctions(['compose::add', 'compose::operation'], { report })
    expect(report).not.toHaveBeenCalled()
    expect(observers.every((observer) => !observer.active)).toBe(true)
  })

  it('observes the registry first, says who it waits on, and goes on once they register', async () => {
    const report = vi.fn()
    const done = awaitFunctions(['compose::add'], { report })
    await settle()
    // Observers were created before the first read: a registration between
    // the two is seen.
    expect(observers.map((observer) => observer.function_id)).toEqual([
      'engine::on-functions-changed',
      'engine::on-workers-changed',
    ])
    expect(report).toHaveBeenCalledWith({
      note: 'Waiting for the Compose daemon to register compose::add',
    })
    let resolved = false
    void done.then(() => {
      resolved = true
    })
    // An unrelated change: still missing, still waiting.
    emit('engine::on-functions-changed')
    await settle()
    expect(resolved).toBe(false)
    registry.add('compose::add')
    emit('engine::on-functions-changed')
    await settle()
    await settle()
    expect(resolved).toBe(true)
    expect(observers.every((observer) => !observer.active)).toBe(true)
  })

  it('fails at the deadline naming the worker that never came', async () => {
    const done = awaitFunctions(['secrets::set'], { timeoutMs: 5_000 })
    const outcome = done.then(
      () => 'resolved',
      (error: Error) => error.message,
    )
    await vi.advanceTimersByTimeAsync(5_100)
    await expect(outcome).resolves.toBe(
      'secrets::set is not registered: the secrets worker is not running.',
    )
  })

  it('ends at once when the run is cancelled', async () => {
    const signal = { cancelled: false }
    const done = awaitFunctions(['router::models::list'], { signal })
    await settle()
    signal.cancelled = true
    emit('engine::on-workers-changed')
    await expect(done).rejects.toThrow('cancelled')
  })
})

describe('the words', () => {
  it('names owners once each and says how to bring the daemon', () => {
    expect(ownersOf(['compose::add', 'compose::operation'])).toBe(
      'the Compose daemon',
    )
    expect(
      ownersOf(['compose::add', 'router::models::list', 'other::fn']),
    ).toBe('the Compose daemon, llm-router and the other worker')
    expect(waitingNote(['judge::models::list'])).toBe(
      'Waiting for the decision worker to register judge::models::list',
    )
    expect(notRegisteredMessage(['compose::add', 'compose::operation'])).toBe(
      'compose::add, compose::operation are not registered: the Compose daemon is not running. Start the project with `iii compose --up`, then try again.',
    )
  })
})
