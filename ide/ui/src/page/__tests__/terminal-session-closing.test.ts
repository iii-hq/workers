import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

// One render of the hook, driven by hand: there is no DOM here. Effects are
// collected for the test to run, and the restart token's setter is kept,
// because a restart after a lost shell is what opens a new one.
const hooks = vi.hoisted(() => ({
  effects: [] as Array<() => unknown>,
  restart: null as { mock: { calls: unknown[] } } | null,
}))

vi.mock('react', () => ({
  useCallback: (callback: unknown) => callback,
  useEffect: (effect: () => unknown) => {
    hooks.effects.push(effect)
  },
  useMemo: (factory: () => unknown) => factory(),
  useReducer: (_reducer: unknown, arg: unknown, init: (arg: unknown) => unknown) => [init(arg), () => undefined],
  useRef: (current: unknown) => ({ current }),
  useState: (initial: unknown) => {
    const set = vi.fn()
    // The restart token is the hook's one numeric state.
    if (initial === 0) hooks.restart = set
    return [initial, set]
  },
  useSyncExternalStore: (_subscribe: unknown, snapshot: () => unknown) => snapshot(),
}))

vi.mock('@iii-dev/console-ui', () => ({ components: {} }))

import {
  loadRecoverableTerminalLeases,
  loadTerminalLeases,
  saveRecoverableTerminalLease,
  saveTerminalLease,
} from '../terminal-leases'
import { createTerminalOutputRouter } from '../terminal-output-router'
import { useTerminalSession } from '../terminal-session'
import { createTerminalConnectionCoordinator } from '../terminal-session-state'

const pageEvents = new Map<string, (event: unknown) => void>()

beforeEach(() => {
  pageEvents.clear()
  vi.stubGlobal('window', {
    addEventListener: (type: string, listener: (event: unknown) => void) =>
      pageEvents.set(type, listener),
    removeEventListener: (type: string) => pageEvents.delete(type),
    setInterval: () => 0,
    clearInterval: () => undefined,
    setTimeout: () => 0,
    clearTimeout: () => undefined,
  })
})

afterEach(() => {
  vi.unstubAllGlobals()
})

/** The first attach waits for the test; any later one finds the shell gone. */
function mountPane(storageKey: string, options: { closing?: boolean; chat?: string; refusals?: Record<string, string>; store?: Storage } = {}) {
  const calls: string[] = []
  let failFirstAttach: (error: Error) => void = () => undefined
  let finishFirstAttach: () => void = () => undefined
  let attaches = 0
  const host = {
    iii: {
      browserId: 'console-test',
      on: () => () => undefined,
      addConnectionStateListener: () => () => undefined,
      call: async (id: string) => {
        calls.push(id)
        if (id === 'shell::pty::attach') attaches += 1
        const refusal = options.refusals?.[id]
        if (refusal && (id !== 'shell::pty::attach' || attaches > 1)) throw new Error(refusal)
        if (id === 'shell::pty::detach') return {}
        if (id !== 'shell::pty::attach') throw new Error(`unexpected ${id}`)
        if (attaches > 1) throw new Error('terminal session is closed')
        return new Promise((resolve, reject) => {
          finishFirstAttach = () =>
            resolve({
              access_key: 'access',
              reconnect_token: 'reconnect-2',
              frames: [],
              truncated: false,
              next_sequence: 1,
              cwd: '/repo',
              status: 'attached',
            })
          failFirstAttach = reject
        })
      },
    },
  } as never
  const coordinator = createTerminalConnectionCoordinator(() => 'request-1')
  coordinator.closing = options.closing ?? false
  saveRecoverableTerminalLease(options.store ?? null, storageKey, {
    paneId: 'pane-1',
    sessionId: 'session-1',
    reconnectToken: 'reconnect-1',
    lastSequence: 0,
  })
  hooks.effects = []
  hooks.restart = null
  const session = useTerminalSession({
    paneId: 'pane-1',
    root: '/repo',
    visible: true,
    router: createTerminalOutputRouter(host),
    leaseStore: options.store ?? null,
    storageKey,
    connectionCoordinator: coordinator,
    chatRef: options.chat ? { current: options.chat } : undefined,
  })
  for (const effect of hooks.effects) effect()
  return {
    calls,
    session,
    finishFirstAttach: () => finishFirstAttach(),
    failFirstAttach: (error: Error) => failFirstAttach(error),
  }
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

describe('a closing terminal pane', () => {
  it('does not attach when it mounts mid-close', () => {
    const { calls } = mountPane('closing-remount', { closing: true })

    expect(calls).toEqual([])
  })

  it('opens no new shell when its attach finds the old one gone', async () => {
    const { calls, session, failFirstAttach } = mountPane('closing-attach')

    const closed = session.close()
    failFirstAttach(new Error('terminal session is closed'))

    await expect(closed).resolves.toBeNull()
    await settle()
    expect(hooks.restart?.mock.calls).toEqual([])
    expect(calls).not.toContain('shell::pty::open')
  })

  it('says so when another window of this browser has the terminal', async () => {
    const { calls, session, finishFirstAttach } = mountPane('two-windows', {
      refusals: {
        'shell::pty::close': 'terminal session credentials are invalid',
        'shell::pty::attach': 'terminal reconnect token is invalid',
        'shell::pty::adopt': 'terminal session is attached',
      },
    })
    finishFirstAttach()
    await settle()

    await expect(session.close()).resolves.toContain('It keeps running there.')
    expect(calls).toEqual([
      'shell::pty::attach',
      'shell::pty::close',
      'shell::pty::attach',
      'shell::pty::adopt',
    ])
  })

  it('still replaces a lost shell when it is not closing', async () => {
    const { failFirstAttach } = mountPane('lost-shell')

    failFirstAttach(new Error('terminal session is closed'))
    await settle()

    expect(hooks.restart?.mock.calls).toHaveLength(1)
  })
})

describe('two windows of one browser', () => {
  function sharedStorage(): Storage {
    const values = new Map<string, string>()
    return {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => void values.set(key, value),
      removeItem: (key: string) => void values.delete(key),
    } as Storage
  }

  /** The other window has taken the terminal, and stored its own token. */
  async function takenByTheOther(key: string) {
    const store = sharedStorage()
    const pane = mountPane(key, {
      store,
      refusals: {
        'shell::pty::close': 'terminal session credentials are invalid',
        'shell::pty::attach': 'terminal reconnect token is invalid',
        'shell::pty::adopt': 'terminal session is attached',
      },
    })
    pane.finishFirstAttach()
    await settle()
    const theirs = { paneId: 'pane-1', sessionId: 'session-1', reconnectToken: 'theirs', lastSequence: 3 }
    saveTerminalLease(store, key, theirs)
    return { ...pane, store, theirs }
  }

  // What this window reads next decides what it does: a leftover is ended, and
  // a pane that starts fresh attaches to it.
  it.each(['close', 'forget'] as const)('%s leaves the other its lease, unseen here', async (leave) => {
    const key = `shared-${leave}`
    const { session, store, theirs } = await takenByTheOther(key)

    await session[leave]()

    expect(loadTerminalLeases(store, key)).toEqual([theirs])
    expect(loadRecoverableTerminalLeases(store, key)).toEqual([])
    // Nor once the other has started another shell there.
    saveTerminalLease(store, key, { ...theirs, sessionId: 'session-2', reconnectToken: 'next' })
    expect(loadRecoverableTerminalLeases(store, key)).toEqual([])
  })

  it('sees its own shell in that pane again', async () => {
    const { session, store, theirs } = await takenByTheOther('shared-again')
    session.forget()
    const own = { ...theirs, sessionId: 'session-3', reconnectToken: 'mine' }
    saveRecoverableTerminalLease(store, 'shared-again', own)
    expect(loadRecoverableTerminalLeases(store, 'shared-again')).toEqual([own])
  })
})

describe('a window that closes', () => {
  it("lets go of the chat's terminal, so another browser can show it", async () => {
    const { calls, finishFirstAttach } = mountPane('window-closes', { chat: 'chat-a' })
    finishFirstAttach()
    await settle()

    pageEvents.get('pagehide')?.({})

    expect(calls).toEqual(['shell::pty::attach', 'shell::pty::detach'])
  })

  it('attaches again when the browser brings the kept page back', () => {
    mountPane('window-returns', { chat: 'chat-a' })
    pageEvents.get('pageshow')?.({ persisted: false })
    expect(hooks.restart?.mock.calls).toEqual([])
    pageEvents.get('pageshow')?.({ persisted: true })
    expect(hooks.restart?.mock.calls).toHaveLength(1)
  })

  it('changes nothing for a pane without a chat', () => {
    mountPane('no-chat')
    expect(pageEvents.size).toBe(0)
  })
})
