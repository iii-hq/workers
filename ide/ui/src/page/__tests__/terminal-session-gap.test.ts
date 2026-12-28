import { afterEach, beforeEach, expect, it, vi } from 'vitest'

// One render of the hook, driven by hand, as in terminal-session-closing.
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
  useReducer: (
    _reducer: unknown,
    arg: unknown,
    init: (arg: unknown) => unknown,
  ) => [init(arg), () => undefined],
  useRef: (current: unknown) => ({ current }),
  useState: (initial: unknown) => {
    const set = vi.fn()
    // The restart token is the hook's one numeric state.
    if (initial === 0) hooks.restart = set
    return [initial, set]
  },
  useSyncExternalStore: (_subscribe: unknown, snapshot: () => unknown) =>
    snapshot(),
}))

vi.mock('@iii-dev/console-ui', () => ({ components: {} }))

import { saveRecoverableTerminalLease } from '../terminal-leases'
import { createTerminalOutputRouter } from '../terminal-output-router'
import { useTerminalSession } from '../terminal-session'
import { createTerminalConnectionCoordinator } from '../terminal-session-state'

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('window', { ...globalThis, atob, btoa })
})

afterEach(() => {
  vi.unstubAllGlobals()
  vi.useRealTimers()
})

/** A pane whose shell is attached; `output` is a piece of it arriving. */
async function attachedPane(storageKey: string) {
  let deliver: (event: unknown) => void = () => undefined
  const host = {
    iii: {
      browserId: 'console-test',
      on: (_id: string, handler: typeof deliver) => {
        deliver = handler
        return () => undefined
      },
      addConnectionStateListener: () => () => undefined,
      call: async (id: string) =>
        id === 'shell::pty::attach'
          ? {
              access_key: 'key',
              reconnect_token: 'reconnect-2',
              frames: [],
              truncated: false,
              next_sequence: 1,
              cwd: '/repo',
              status: 'attached',
            }
          : {},
    },
  } as never
  saveRecoverableTerminalLease(null, storageKey, {
    paneId: 'pane-1',
    sessionId: 'session-1',
    reconnectToken: 'reconnect-1',
    lastSequence: 0,
  })
  hooks.effects = []
  hooks.restart = null
  useTerminalSession({
    paneId: 'pane-1',
    root: '/repo',
    visible: true,
    router: createTerminalOutputRouter(host),
    leaseStore: null,
    storageKey,
    connectionCoordinator: createTerminalConnectionCoordinator(
      () => 'request-1',
    ),
  })
  const cleanups = hooks.effects.map((effect) => effect())
  await vi.advanceTimersByTimeAsync(0)
  return {
    output: (sequence: number) =>
      deliver({
        session_id: 'session-1',
        sequence,
        data: btoa(`${sequence}`),
        eof: false,
      }),
    attachesAgain: () => hooks.restart?.mock.calls.length ?? 0,
    leave: () => {
      for (const cleanup of cleanups)
        if (typeof cleanup === 'function') cleanup()
    },
  }
}

it('waits for output that is only late', async () => {
  const pane = await attachedPane('late')
  pane.output(2)
  await vi.advanceTimersByTimeAsync(3_000)
  pane.output(1)
  await vi.advanceTimersByTimeAsync(60_000)
  expect(pane.attachesAgain()).toBe(0)
})

it('attaches again when output is lost', async () => {
  const pane = await attachedPane('lost')
  pane.output(2)
  await vi.advanceTimersByTimeAsync(5_000)
  expect(pane.attachesAgain()).toBe(1)
})

it('attaches no pane again that has left', async () => {
  const pane = await attachedPane('left')
  pane.output(2)
  pane.leave()
  await vi.advanceTimersByTimeAsync(60_000)
  expect(pane.attachesAgain()).toBe(0)
})
