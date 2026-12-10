// @vitest-environment jsdom

import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import {
  BACKGROUND_LIST_FN,
  BACKGROUND_ON_CHANGED_FN,
  BACKGROUND_READ_FN,
  BACKGROUND_STOP_FN,
} from './background-items'
import {
  BACKGROUND_HANDLER,
  type BackgroundClient,
  type BackgroundTray,
  useBackgroundTray,
} from './use-background-tray'

const T0 = 1_765_357_200_000

function wire(extra: Record<string, unknown> = {}) {
  return {
    id: 'b1',
    kind: 'shell',
    n: 1,
    tool_call_id: 'toolu_1',
    command: 'npm run dev',
    state: 'running',
    started_at_ms: T0,
    bytes: 10,
    ...extra,
  }
}

type Handler = (payload: unknown) => void

/** A fake page client: records calls and observers, answers by function id. */
function fakeClient(answers: Record<string, (payload: unknown) => unknown>) {
  const handlers = new Map<string, Handler[]>()
  const calls: Array<{ fn: string; payload: unknown }> = []
  const observers: unknown[] = []
  const connection: Array<(state: string) => void> = []
  const order: string[] = []
  const client: BackgroundClient = {
    browserId: 'tab',
    call: (async (fn: string, payload?: Record<string, unknown>) => {
      calls.push({ fn, payload })
      order.push(`call ${fn}`)
      const answer = answers[fn]
      if (!answer) throw { code: 'function_not_found', message: fn }
      return answer(payload)
    }) as BackgroundClient['call'],
    on: ((id: string, handler: Handler) => {
      handlers.set(id, [...(handlers.get(id) ?? []), handler])
      return () => {
        handlers.set(
          id,
          (handlers.get(id) ?? []).filter((h) => h !== handler),
        )
      }
    }) as BackgroundClient['on'],
    observe: (source, target) => {
      observers.push({ source, target })
      order.push('observe')
      return () => {
        observers.splice(observers.indexOf(source), 1)
      }
    },
    addConnectionStateListener: (listener) => {
      connection.push(listener as (state: string) => void)
      return () => {}
    },
  }
  const emit = (payload: unknown) => {
    for (const handler of handlers.get(BACKGROUND_HANDLER) ?? [])
      handler(payload)
  }
  const setConnection = (state: string) => {
    for (const listener of connection) listener(state)
  }
  return { client, calls, observers, order, emit, setConnection }
}

let container: HTMLDivElement
let root: Root
let latest: BackgroundTray

function Probe(props: Parameters<typeof useBackgroundTray>[0]) {
  latest = useBackgroundTray(props)
  return null
}

async function mount(
  fake: ReturnType<typeof fakeClient>,
  extra: { registered?: boolean; sessionId?: string; enabled?: boolean } = {},
) {
  const deps = {
    getClient: async () => fake.client,
    registered: async () => extra.registered ?? true,
  }
  await act(async () => {
    root.render(
      <Probe
        sessionId={extra.sessionId ?? 's_1'}
        enabled={extra.enabled ?? true}
        deps={deps}
      />,
    )
  })
  // The client, the observe and the first list resolve over a few ticks.
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 0))
  })
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  container = document.createElement('div')
  document.body.append(container)
  root = createRoot(container)
})

afterEach(async () => {
  await act(() => root.unmount())
  container.remove()
  vi.unstubAllGlobals()
})

describe('useBackgroundTray', () => {
  it('stays inert when acp-client has no background functions', async () => {
    const fake = fakeClient({})
    await mount(fake, { registered: false })
    expect(latest.available).toBe(false)
    expect(fake.calls).toEqual([])
    expect(fake.observers).toEqual([])
  })

  it('stays inert when not enabled (not an acp-<key> conversation)', async () => {
    const fake = fakeClient({})
    await mount(fake, { enabled: false })
    expect(latest.available).toBe(false)
    expect(fake.observers).toEqual([])
  })

  it('observes the session, then lists everything it knows', async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()] }),
    })
    await mount(fake)
    expect(fake.order.slice(0, 2)).toEqual([
      'observe',
      `call ${BACKGROUND_LIST_FN}`,
    ])
    expect(fake.observers).toEqual([
      {
        source: {
          function_id: BACKGROUND_ON_CHANGED_FN,
          filters: { 'input.session_id': { $eq: 's_1' } },
        },
        target: `${BACKGROUND_HANDLER}::tab`,
      },
    ])
    expect(fake.calls[0].payload).toEqual({ session_id: 's_1', all: true })
    expect(latest.available).toBe(true)
    expect(latest.items.map((i) => i.id)).toEqual(['b1'])
    expect(latest.byToolCallId.get('toolu_1')?.command).toBe('npm run dev')
  })

  it("takes this session's notices, not another's", async () => {
    const fake = fakeClient({ [BACKGROUND_LIST_FN]: () => ({ items: [] }) })
    await mount(fake)
    await act(async () => {
      fake.emit({ ...wire(), session_id: 's_1', change: 'added' })
      fake.emit({ ...wire({ id: 'b9' }), session_id: 's_2', change: 'added' })
    })
    expect(latest.items.map((i) => i.id)).toEqual(['b1'])
    await act(async () => {
      fake.emit({
        ...wire({ state: 'exited', exit_code: 0, ended_at_ms: T0 + 5 }),
        session_id: 's_1',
        change: 'state',
      })
    })
    expect(latest.items[0].state).toBe('exited')
    expect(latest.items[0].exitCode).toBe(0)
  })

  it('stop asks the agent and reads "Stopping…" at once; the end comes as a notice', async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()] }),
      [BACKGROUND_STOP_FN]: () => ({
        id: 'b1',
        state: 'stopping',
        via: 'turn',
      }),
    })
    await mount(fake)
    await act(() => latest.stop('b1'))
    expect(fake.calls.at(-1)).toEqual({
      fn: BACKGROUND_STOP_FN,
      payload: { session_id: 's_1', id: 'b1' },
    })
    expect(latest.items[0].state).toBe('stopping')
    await act(async () => {
      fake.emit({
        ...wire({ state: 'stopped', ended_at_ms: T0 + 9 }),
        session_id: 's_1',
        change: 'state',
      })
    })
    expect(latest.items[0].state).toBe('stopped')
  })

  it('keeps a refused stop as an error, and a stop_error notice runs it again', async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()] }),
      [BACKGROUND_STOP_FN]: () => {
        throw { code: 'handler_error', message: 'b1 already ended' }
      },
    })
    await mount(fake)
    await act(() => latest.stop('b1'))
    expect(latest.stopError('b1')).toContain('b1 already ended')
    expect(latest.items[0].state).toBe('running')
    await act(async () => {
      fake.emit({
        ...wire(),
        session_id: 's_1',
        change: 'state',
        stop_error: 'the steer was refused',
      })
    })
    expect(latest.stopError('b1')).toBe('the steer was refused')
  })

  it("reads a monitor's events once, then follows the notices and fills a gap", async () => {
    const ev = (seq: number) => ({ seq, at_ms: T0 + seq, line: `event ${seq}` })
    const reads: unknown[] = []
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({
        items: [wire({ id: 'm1', kind: 'monitor', event_count: 2 })],
      }),
      [BACKGROUND_READ_FN]: (payload) => {
        reads.push(payload)
        const after = (payload as { after: number }).after
        return after === 0
          ? { events: [ev(1), ev(2)], next: 2, more: false, truncated: false }
          : { events: [ev(3), ev(4)], next: 4, more: false, truncated: false }
      },
    })
    await mount(fake)
    expect(latest.events('m1').map((e) => e.seq)).toEqual([1, 2])
    await act(async () => {
      fake.emit({
        ...wire({ id: 'm1', kind: 'monitor', event_count: 6 }),
        session_id: 's_1',
        change: 'events',
        events: [ev(5), ev(6)],
        next: 6,
      })
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect(reads).toEqual([
      { session_id: 's_1', id: 'm1', after: 0 },
      { session_id: 's_1', id: 'm1', after: 2 },
    ])
    expect(latest.events('m1').map((e) => e.seq)).toEqual([1, 2, 3, 4, 5, 6])
  })

  it('lists again after a reconnect', async () => {
    let round = 0
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => {
        round += 1
        return {
          items: [round === 1 ? wire() : wire({ state: 'lost' })],
        }
      },
    })
    await mount(fake)
    expect(latest.items[0].state).toBe('running')
    await act(async () => {
      fake.setConnection('reconnecting')
      fake.setConnection('connected')
      await new Promise((resolve) => setTimeout(resolve, 0))
    })
    expect(round).toBe(2)
    expect(latest.items[0].state).toBe('lost')
  })

  it('reads a shell from the start, then from next', async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()] }),
      [BACKGROUND_READ_FN]: (payload) => ({
        id: 'b1',
        kind: 'shell',
        state: 'running',
        from: (payload as { after?: number }).after ?? 0,
        next: 20,
        text: 'listening on :3000\n',
        more: false,
        truncated: false,
      }),
    })
    await mount(fake)
    await act(() => latest.readShell('b1'))
    await act(() => latest.readShell('b1', 10))
    expect(fake.calls.slice(-2).map((c) => c.payload)).toEqual([
      { session_id: 's_1', id: 'b1' },
      { session_id: 's_1', id: 'b1', after: 10, limit: 262_144 },
    ])
  })

  it('opens and closes the view of one item', async () => {
    const fake = fakeClient({
      [BACKGROUND_LIST_FN]: () => ({ items: [wire()] }),
    })
    await mount(fake)
    await act(() => latest.openView('b1'))
    expect(latest.viewing).toBe('b1')
    await act(() => latest.closeView())
    expect(latest.viewing).toBeNull()
  })
})
