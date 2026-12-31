// @vitest-environment jsdom
import type { IIIConnectionState, ISdk } from 'iii-browser-sdk'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { CloudError } from './cloud'
import { findGoneComputers } from './cloud-gone'
import {
  __resetSwitchForTests,
  __setCloudForTests,
  __setEngineCheckDepsForTests,
  __setReloadForTests,
  cancelSwitch,
  checkEngine,
  ENGINE_RELOAD_STUCK_MS,
  ENGINE_SWITCH_SETTLE_MS,
  getSwitchState,
  projectNamespace,
  stayAfterSwitch,
  switchEngine,
} from './engine-switch'
import {
  activeEngineId,
  engineChoices,
  HOME_ENGINE_ID,
  loadSavedEngines,
  pinRawStores,
  setEngineTrust,
  takeArriving,
  upsertSavedEngine,
} from './engines'

type Behaviour = {
  /** What the socket does: open, fail, or open and then close. */
  socket: 'open' | 'fail' | 'open-then-close'
  /** What `engine::workers::list` answers, or throws. */
  list?: unknown
  error?: unknown
}

const opened: Array<{ url: string; options: unknown; shutdown: () => void }> =
  []

function fakeRegister(behaviour: Behaviour) {
  return (url: string, options: unknown): ISdk => {
    let listener: ((s: IIIConnectionState) => void) | undefined
    const shutdown = vi.fn(async () => undefined)
    opened.push({ url, options, shutdown })
    const sdk = {
      addConnectionStateListener(handler: (s: IIIConnectionState) => void) {
        listener = handler
        handler('connecting')
        queueMicrotask(() => {
          if (behaviour.socket === 'fail') {
            listener?.('disconnected')
            listener?.('failed')
          } else {
            listener?.('connected')
            if (behaviour.socket === 'open-then-close') {
              listener?.('disconnected')
              listener?.('failed')
            }
          }
        })
        return () => {
          listener = undefined
        }
      },
      call: vi.fn(async () => {
        if (behaviour.error) throw behaviour.error
        return behaviour.list
      }),
      shutdown,
    }
    return sdk as unknown as ISdk
  }
}

const engine = {
  id: 'engine-b',
  name: 'Engine B',
  url: 'ws://127.0.0.1:49241',
  addedAt: 1,
}

beforeEach(() => {
  localStorage.clear()
  sessionStorage.clear()
  pinRawStores(localStorage, sessionStorage)
  opened.length = 0
  __resetSwitchForTests()
})
afterEach(() => {
  __setCloudForTests(null)
  __setEngineCheckDepsForTests(null)
  __setReloadForTests(null)
  vi.useRealTimers()
})

describe('checking an engine', () => {
  it('finds where the engine’s project runs', () => {
    expect(
      projectNamespace({
        workers: [
          { name: 'iii-http', namespace: 'default' },
          { name: 'harness', namespace: 'my-project' },
        ],
      }),
    ).toBe('my-project')
    expect(
      projectNamespace({
        workers: [{ name: 'harness', namespace: 'default' }],
      }),
    ).toBeUndefined()
    expect(projectNamespace(null)).toBeUndefined()
  })

  it('answers with the namespace and closes its own connection', async () => {
    __setEngineCheckDepsForTests({
      register: fakeRegister({
        socket: 'open',
        list: { workers: [{ name: 'ade', namespace: 'pn-engine' }] },
      }),
    })
    const result = await checkEngine({ ...engine, token: 'tok' })
    expect(result).toEqual({ ok: true, namespace: 'pn-engine', workers: 1 })
    expect(new URL(opened[0].url).searchParams.get('token')).toBe('tok')
    expect(opened[0].options).toMatchObject({
      reconnectionConfig: { maxRetries: 0 },
    })
    expect(opened[0].shutdown).toHaveBeenCalled()
  })

  it('tells an unreachable engine from one that closed or refused', async () => {
    __setEngineCheckDepsForTests({ register: fakeRegister({ socket: 'fail' }) })
    expect(await checkEngine(engine)).toMatchObject({
      ok: false,
      reason: 'unreachable',
    })

    __setEngineCheckDepsForTests({
      register: fakeRegister({
        socket: 'open-then-close',
        error: new Error('not connected'),
      }),
    })
    const closed = await checkEngine(engine)
    expect(closed).toMatchObject({ ok: false, reason: 'closed' })
    expect(closed.ok ? '' : closed.message).toMatch(/access token/)

    __setEngineCheckDepsForTests({
      register: fakeRegister({
        socket: 'open',
        // What the SDK rejects with, not an `Error`.
        error: { code: 'invocation_failed', message: 'forbidden' },
      }),
    })
    const refused = await checkEngine(engine)
    expect(refused).toMatchObject({ ok: false, reason: 'refused' })
    expect(refused.ok ? '' : refused.message).toContain('(forbidden)')
  })

  it('never opens an insecure socket from an HTTPS page', async () => {
    const register = vi.fn()
    __setEngineCheckDepsForTests({ register })
    const original = window.location
    Object.defineProperty(window, 'location', {
      configurable: true,
      value: { ...original, protocol: 'https:' },
    })
    try {
      const result = await checkEngine({ ...engine, url: 'ws://10.0.0.2:1' })
      expect(result).toMatchObject({ ok: false, reason: 'insecure' })
      expect(register).not.toHaveBeenCalled()
    } finally {
      Object.defineProperty(window, 'location', {
        configurable: true,
        value: original,
      })
    }
  })
})

describe('switching engines', () => {
  it('checks, saves the choice and its namespace, then reloads', async () => {
    vi.useFakeTimers()
    const reload = vi.fn()
    __setReloadForTests(reload)
    __setEngineCheckDepsForTests({
      register: fakeRegister({
        socket: 'open',
        list: { workers: [{ name: 'harness', namespace: 'pn-engine' }] },
      }),
    })
    upsertSavedEngine(engine)
    const target = engineChoices().find((c) => c.id === engine.id)
    if (!target) throw new Error('missing engine')
    await switchEngine(target)
    expect(getSwitchState().phase).toBe('connected')
    expect(activeEngineId()).toBe(engine.id)
    expect(loadSavedEngines()[0].namespace).toBe('pn-engine')
    expect(takeArriving()).toBe('Engine B')
    expect(reload).not.toHaveBeenCalled()
    vi.advanceTimersByTime(ENGINE_SWITCH_SETTLE_MS)
    expect(reload).toHaveBeenCalledOnce()
  })

  it('keeps what another tab changed on the engine during the check', async () => {
    __setReloadForTests(vi.fn())
    upsertSavedEngine(engine)
    setEngineTrust(engine.id, true)
    const target = engineChoices().find((c) => c.id === engine.id)
    if (!target) throw new Error('missing engine')
    __setEngineCheckDepsForTests({
      register: fakeRegister({
        socket: 'open',
        list: { workers: [{ name: 'harness', namespace: 'pn-engine' }] },
      }),
    })
    const switching = switchEngine(target)
    setEngineTrust(engine.id, false)
    await switching
    expect(getSwitchState().phase).toBe('connected')
    expect(loadSavedEngines()).toEqual([{ ...engine, namespace: 'pn-engine' }])
  })

  it('stays on the current engine when the target does not answer', async () => {
    const reload = vi.fn()
    __setReloadForTests(reload)
    __setEngineCheckDepsForTests({ register: fakeRegister({ socket: 'fail' }) })
    upsertSavedEngine(engine)
    const target = engineChoices().find((c) => c.id === engine.id)
    if (!target) throw new Error('missing engine')
    await switchEngine(target)
    const state = getSwitchState()
    expect(state.phase).toBe('failed')
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
    expect(reload).not.toHaveBeenCalled()
  })
})

describe('switching to an iii Cloud computer', () => {
  const computer = {
    id: 'engine-computer',
    name: 'ada-dev',
    url: 'wss://ada-dev.iii.cloud/_iii/ws',
    cloud: { team: 'team-1', computer: 'c-1' },
    addedAt: 2,
  }
  const listed = {
    workers: [{ name: 'harness', namespace: 'ada' }],
  }
  const at = (state: string) => ({
    id: 'c-1',
    name: 'ada-dev',
    url: 'https://ada-dev.iii.cloud',
    engine_url: computer.url,
    state,
    can: { open: true, operate: true },
  })
  const choice = () => {
    upsertSavedEngine(computer)
    const found = engineChoices().find((c) => c.id === computer.id)
    if (!found) throw new Error('no choice')
    return found
  }

  it('says a stopped computer is stopped and offers to start it', async () => {
    __setEngineCheckDepsForTests({
      register: fakeRegister({ socket: 'open', list: listed }),
    })
    __setCloudForTests({ computer: vi.fn(async () => at('stopped')) })
    await switchEngine(choice())
    expect(getSwitchState()).toMatchObject({
      phase: 'failed',
      startable: true,
      message: 'ada-dev is stopped. Start it to switch.',
    })
    expect(opened).toHaveLength(0)
  })

  it('says a computer deleted in iii Cloud was deleted, and stays here', async () => {
    __setCloudForTests({
      computer: vi.fn(async () => {
        throw new CloudError(404, 'NOT_FOUND', 'No such computer.')
      }),
    })
    await switchEngine(choice())
    expect(getSwitchState()).toMatchObject({
      phase: 'failed',
      gone: true,
      message: 'ada-dev was deleted in iii Cloud.',
    })
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
    expect(opened).toHaveLength(0)
  })

  it('finds saved computers no longer in their team, and trusts no unreadable team', async () => {
    upsertSavedEngine(computer)
    upsertSavedEngine({
      ...computer,
      id: 'other',
      cloud: { team: 't-gone', computer: 'c-9' },
    })
    const gone = await findGoneComputers(loadSavedEngines(), async (team) => {
      if (team === 't-gone') throw new CloudError(403, 'FORBIDDEN', 'No.')
      return []
    })
    expect(gone).toEqual([computer.id])
    const kept = await findGoneComputers(loadSavedEngines(), async () => [
      at('running'),
      { ...at('running'), id: 'c-9' },
    ])
    expect(kept).toEqual([])
  })

  it('starts it, waits until it runs, then opens it through this ADE', async () => {
    const reload = vi.fn()
    __setReloadForTests(reload)
    __setEngineCheckDepsForTests({
      register: fakeRegister({ socket: 'open', list: listed }),
    })
    const states = ['starting', 'running']
    const power = vi.fn(async () => at('starting'))
    const read = vi.fn(async () => at(states.shift() ?? 'running'))
    const phases: string[] = []
    __setCloudForTests({ power, computer: read }, async () => {
      phases.push(getSwitchState().phase)
    })
    vi.useFakeTimers()
    try {
      await switchEngine(choice(), { start: true })
      vi.advanceTimersByTime(ENGINE_SWITCH_SETTLE_MS)
    } finally {
      vi.useRealTimers()
    }
    expect(power).toHaveBeenCalledWith('team-1', 'c-1', 'start')
    expect(phases).toEqual(['starting', 'starting'])
    expect(opened[0].url).toMatch(/\/cloud\/teams\/team-1\/computers\/c-1\/ws$/)
    expect(getSwitchState().phase).toBe('connected')
    expect(activeEngineId()).toBe(computer.id)
    expect(loadSavedEngines()[0].namespace).toBe('ada')
    expect(reload).toHaveBeenCalled()
  })

  it('stops waiting when asked', async () => {
    __setCloudForTests(
      {
        power: vi.fn(async () => at('starting')),
        computer: vi.fn(async () => at('starting')),
      },
      async () => {
        __resetSwitchForTests()
      },
    )
    await switchEngine(choice(), { start: true })
    expect(getSwitchState().phase).toBe('idle')
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
  })
  it('a cancelled start stays cancelled when the computer comes up late', async () => {
    __setEngineCheckDepsForTests({
      register: fakeRegister({ socket: 'open', list: listed }),
    })
    let answer: (c: ReturnType<typeof at>) => void = () => {}
    __setCloudForTests({
      power: vi.fn(
        () => new Promise<ReturnType<typeof at>>((r) => (answer = r)),
      ),
    })
    const pending = switchEngine(choice(), { start: true })
    cancelSwitch()
    answer(at('running'))
    await pending
    expect(getSwitchState().phase).toBe('idle')
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
    expect(opened).toHaveLength(0)
  })

  it('offers to stay when the reload never comes, and puts the choice back', async () => {
    __setReloadForTests(() => {})
    __setEngineCheckDepsForTests({
      register: fakeRegister({ socket: 'open', list: listed }),
    })
    __setCloudForTests({ computer: vi.fn(async () => at('running')) })
    vi.useFakeTimers()
    try {
      await switchEngine(choice())
      expect(activeEngineId()).toBe(computer.id)
      vi.advanceTimersByTime(ENGINE_SWITCH_SETTLE_MS + ENGINE_RELOAD_STUCK_MS)
    } finally {
      vi.useRealTimers()
    }
    expect(getSwitchState()).toMatchObject({ phase: 'connected', stuck: true })
    stayAfterSwitch()
    expect(getSwitchState().phase).toBe('idle')
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
    expect(takeArriving()).toBeNull()
  })
})
