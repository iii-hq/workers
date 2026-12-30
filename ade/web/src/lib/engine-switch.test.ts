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
  finishSwitch,
  getSwitchState,
  projectNamespace,
  stayAfterSwitch,
  switchEngine,
} from './engine-switch'
import {
  activeEngineId,
  changeEngine,
  engineChoices,
  HOME_ENGINE_ID,
  loadSavedEngines,
  pinRawStores,
  setEngineTrust,
  takeArriving,
  upsertSavedEngine,
} from './engines'

type Behaviour = {
  /** By function, before `list`. */
  answers?: Record<string, unknown>
  /** What the socket does: open, fail, or open and then close. */
  socket: 'open' | 'fail' | 'open-then-close'
  /** What `engine::workers::list` answers, or throws. */
  list?: unknown
  error?: Error
  /** The call is never answered, as when its socket closes. */
  silent?: boolean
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
      call: vi.fn(async ({ function_id }: { function_id: string }) => {
        const own = behaviour.answers?.[function_id]
        if (own instanceof Error) throw own
        if (own !== undefined) return own
        if (behaviour.error) throw behaviour.error
        if (behaviour.silent) await new Promise(() => {})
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
        error: new Error('forbidden'),
      }),
    })
    expect(await checkEngine(engine)).toMatchObject({
      ok: false,
      reason: 'refused',
    })
  })

  it('says at once that an engine closed the connection', async () => {
    __setEngineCheckDepsForTests({
      register: fakeRegister({ socket: 'open-then-close', silent: true }),
    })
    expect(await checkEngine(engine)).toMatchObject({
      ok: false,
      reason: 'closed',
    })
  })

  it('tells an engine that is silent from one that refuses', async () => {
    __setEngineCheckDepsForTests({
      register: fakeRegister({ socket: 'open', silent: true }),
    })
    expect(await checkEngine(engine, 20)).toMatchObject({
      ok: false,
      reason: 'unreachable',
    })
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

  it('switches to nothing that another tab changed during the check', async () => {
    const reload = vi.fn()
    __setReloadForTests(reload)
    upsertSavedEngine(engine)
    __setEngineCheckDepsForTests({
      register: (url, options) => {
        upsertSavedEngine({ ...engine, url: 'ws://10.0.0.9:1' })
        return fakeRegister({ socket: 'open', list: { workers: [] } })(
          url,
          options,
        )
      },
    })
    const target = engineChoices().find((c) => c.id === engine.id)
    if (!target) throw new Error('missing engine')
    await switchEngine(target)
    expect(getSwitchState()).toMatchObject({ phase: 'failed' })
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
    expect(loadSavedEngines()[0].url).toBe('ws://10.0.0.9:1')
  })

  it.each([
    ['switched off', { off: true }, /switched off/],
    ['given another namespace', { namespace: 'other' }, /changed/],
  ])('goes to none that was %s during the check', async (_, change, says) => {
    __setReloadForTests(vi.fn())
    upsertSavedEngine(engine)
    __setEngineCheckDepsForTests({
      register: (url, options) => {
        upsertSavedEngine({ ...engine, ...change })
        return fakeRegister({ socket: 'open', list: { workers: [] } })(
          url,
          options,
        )
      },
    })
    const target = engineChoices().find((c) => c.id === engine.id)
    if (!target) throw new Error('missing engine')
    await switchEngine(target)
    const state = getSwitchState()
    expect(state.phase === 'failed' && state.message).toMatch(says)
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
    // The other tab's change stands.
    expect(loadSavedEngines()[0]).toMatchObject(change)
  })

  it('takes the choice back when the engine changes right before the reload', async () => {
    vi.useFakeTimers()
    const reload = vi.fn()
    __setReloadForTests(reload)
    __setEngineCheckDepsForTests({
      register: fakeRegister({ socket: 'open', list: { workers: [] } }),
    })
    upsertSavedEngine(engine)
    const target = engineChoices().find((c) => c.id === engine.id)
    if (!target) throw new Error('missing engine')
    await switchEngine(target)
    expect(getSwitchState().phase).toBe('connected')
    upsertSavedEngine({ ...engine, url: 'ws://127.0.0.1:1' })
    vi.advanceTimersByTime(ENGINE_SWITCH_SETTLE_MS)
    expect(reload).not.toHaveBeenCalled()
    expect(getSwitchState().phase).toBe('failed')
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
  })

  it('compares once more when the overlay reloads', async () => {
    vi.useFakeTimers()
    const reload = vi.fn()
    __setReloadForTests(reload)
    __setEngineCheckDepsForTests({
      register: fakeRegister({ socket: 'open', list: { workers: [] } }),
    })
    upsertSavedEngine(engine)
    const target = engineChoices().find((c) => c.id === engine.id)
    if (!target) throw new Error('missing engine')
    await switchEngine(target)
    vi.advanceTimersByTime(ENGINE_SWITCH_SETTLE_MS + ENGINE_RELOAD_STUCK_MS)
    expect(getSwitchState()).toMatchObject({ phase: 'connected', stuck: true })
    upsertSavedEngine({ ...engine, off: true })
    finishSwitch()
    expect(reload).toHaveBeenCalledTimes(1)
    expect(getSwitchState().phase).toBe('failed')
  })

  it('puts back what new tabs open on, and never one that is off', async () => {
    vi.useFakeTimers()
    __setReloadForTests(vi.fn())
    __setEngineCheckDepsForTests({
      register: fakeRegister({ socket: 'open', list: { workers: [] } }),
    })
    const other = { ...engine, id: 'other', url: 'ws://127.0.0.1:2' }
    upsertSavedEngine(engine)
    upsertSavedEngine(other)
    localStorage.setItem('iii-engine-active', 'other')
    const target = engineChoices().find((c) => c.id === engine.id)
    if (!target) throw new Error('missing engine')
    await switchEngine(target)
    expect(localStorage.getItem('iii-engine-active')).toBe(engine.id)
    stayAfterSwitch()
    expect(localStorage.getItem('iii-engine-active')).toBe('other')
    sessionStorage.clear()
    expect(activeEngineId()).toBe('other')
    // Also when the chosen one is switched off in between.
    await switchEngine(target)
    changeEngine(engine.id, { off: true })
    finishSwitch()
    expect(getSwitchState().phase).toBe('failed')
    expect(localStorage.getItem('iii-engine-active')).toBe('other')
    sessionStorage.clear()
    upsertSavedEngine({ ...other, off: true })
    expect(activeEngineId()).toBe(HOME_ENGINE_ID)
  })

  it('takes a namespace that another tab found at the same time', async () => {
    __setReloadForTests(vi.fn())
    upsertSavedEngine(engine)
    __setEngineCheckDepsForTests({
      register: (url, options) => {
        upsertSavedEngine({ ...engine, namespace: 'proj' })
        return fakeRegister({
          socket: 'open',
          list: { workers: [{ name: 'harness', namespace: 'proj' }] },
        })(url, options)
      },
    })
    const target = engineChoices().find((c) => c.id === engine.id)
    if (!target) throw new Error('missing engine')
    await switchEngine(target)
    expect(getSwitchState().phase).toBe('connected')
  })

  it('remembers what was to be removed when the way home fails', async () => {
    __setReloadForTests(vi.fn())
    __setEngineCheckDepsForTests({ register: fakeRegister({ socket: 'fail' }) })
    upsertSavedEngine(engine)
    await switchEngine(engineChoices()[0], { removing: engine.id })
    expect(getSwitchState()).toMatchObject({
      phase: 'failed',
      removing: engine.id,
    })
    expect(loadSavedEngines()).toHaveLength(1)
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

describe('what an engine calls itself', () => {
  const ours = { metadata: { iii_console: 'engine-name' } }
  const check = (answers: Record<string, unknown>, withName = true) => {
    __setEngineCheckDepsForTests({
      register: fakeRegister({
        socket: 'open',
        list: { workers: [] },
        answers,
      }),
    })
    return checkEngine(engine, 1_000, { withName })
  }

  it('comes with a check that asks for it', async () => {
    const answers = {
      'configuration::schema': ours,
      'configuration::get': { value: 'Server' },
    }
    expect(await check(answers)).toMatchObject({ ok: true, name: 'Server' })
    expect(await check(answers, false)).not.toHaveProperty('name')
    expect(
      await check({ ...answers, 'configuration::get': { value: null } }),
    ).toMatchObject({ name: null })
  })

  it('never makes an engine that answers look like one that does not', async () => {
    for (const schema of [new Error('no such entry'), { metadata: null }]) {
      const result = await check({ 'configuration::schema': schema })
      expect(result.ok).toBe(true)
      expect(result).not.toHaveProperty('name')
    }
  })
})
