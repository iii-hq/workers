// @vitest-environment jsdom

import {
  type TraceSource,
  type TracesSessions,
  TracesView,
} from '@iii-dev/traces-ui'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeEach, expect, it, onTestFinished, vi } from 'vitest'

type Spans = Awaited<ReturnType<TraceSource['traceSpans']>>['spans']

const NOW = 1_783_628_073_000
const SESSION = 'console-abc'

/** A chat's turn that runs: a closed span with its tags, a pending one without. */
const runningTurn: Spans = [
  {
    trace_id: 't-live',
    span_id: 'turn',
    name: 'execute session::set-status',
    start_time_unix_nano: NOW * 1e6,
    end_time_unix_nano: (NOW + 4) * 1e6,
    status: 'ok',
    attributes: [
      ['iii.tag.kind', 'harness.turn'],
      ['iii.session.id', SESSION],
      ['iii.message.id', 'turn-1'],
    ],
    events: [],
    links: [],
  },
  {
    trace_id: 't-live',
    span_id: 'queue',
    name: 'fn_queue default',
    start_time_unix_nano: NOW * 1e6,
    end_time_unix_nano: 0,
    pending: true,
    status: 'unset',
    attributes: [['iii.tag.kind', 'queue.process']],
    events: [],
    links: [],
  },
]

/** What `t-1` did: one closed span. */
const order: Spans = [
  {
    trace_id: 't-1',
    span_id: 'order',
    name: 'charge the card',
    start_time_unix_nano: NOW * 1e6,
    end_time_unix_nano: (NOW + 1) * 1e6,
    status: 'ok',
    attributes: [],
    events: [],
    links: [],
  },
]

/** A trace store with a few traces, and what the page asked it for. */
const store = () => {
  const watchers = new Set<{
    changed: (traceIds: string[]) => void
    resync?: () => void
  }>()
  const asked: string[] = []
  /** Table reads under way, and the most there were at once. */
  const reading = { now: 0, most: 0 }
  const state = {
    /** The roots of the traces, by id. */
    traces: ['t-1', 't-2'],
    spans: order,
    /** The socket is dead: nothing sent now is ever answered. */
    isDead: false,
    /** The engine refuses. */
    fails: false,
    /** How long the engine takes over an answer. */
    delay: 0,
  }
  const answer = async <T,>(value: () => T): Promise<T> => {
    if (state.isDead) await new Promise<never>(() => {})
    const { delay } = state
    if (delay > 0) await new Promise((resolve) => setTimeout(resolve, delay))
    if (state.fails) throw new Error('the engine is away')
    return value()
  }
  const source: TraceSource = {
    listTraces: (options) => {
      const isTable = options?.start_time === undefined
      asked.push(isTable ? 'table' : 'strip')
      if (isTable) reading.most = Math.max(reading.most, ++reading.now)
      return answer(() => ({
        traces: state.traces.map((id) => ({
          trace_id: id,
          name: `orders::${id}`,
          service_name: 'orders',
          start_time_unix_nano: NOW * 1e6,
          end_time_unix_nano: (NOW + 1) * 1e6,
          status: 'ok' as const,
          span_count: 1,
          error_count: 0,
        })),
        total: state.traces.length,
        offset: 0,
        limit: 50,
      })).finally(() => {
        if (isTable) reading.now--
      })
    },
    traceSpans: (options) => {
      const id = options?.trace_id
      asked.push(id === undefined ? 'strip spans' : id)
      return answer(() => {
        const spans = state.spans.filter(
          (span) => id === undefined || span.trace_id === id,
        )
        return { spans, total: spans.length, offset: 0, limit: 50 }
      })
    },
    groupTraces: async () => {
      asked.push('groups')
      return { groups: [] } as never
    },
    logs: async () => ({ logs: [], total: 0 }) as never,
    hiddenFunctionIds: async () => {
      asked.push('functions')
      return new Set<string>()
    },
    watch: (changed, resync) => {
      const watcher = { changed, resync }
      watchers.add(watcher)
      return () => watchers.delete(watcher)
    },
  }
  return {
    asked,
    reading,
    source,
    state,
    changed: (id = 't-1') => {
      for (const { changed } of [...watchers]) changed([id])
    },
    reconnected: () => {
      for (const { resync } of [...watchers]) resync?.()
    },
  }
}

/** Longer than the page's debounce and its floor of one read a second. */
const pass = () =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(1_500)
  })

/** The browser tab is hidden, or is back. */
const browserTab = async (state: DocumentVisibilityState) => {
  vi.spyOn(document, 'visibilityState', 'get').mockReturnValue(state)
  await act(async () => document.dispatchEvent(new Event('visibilitychange')))
  await pass()
}

const mount = (
  source: TraceSource,
  more: {
    sessions?: TracesSessions
    subscribeFocus?: (listener: (traceId: string) => void) => () => void
  } = {},
  client = new QueryClient(),
) => {
  const host = document.body.appendChild(document.createElement('div'))
  const root = createRoot(host)
  onTestFinished(() => {
    act(() => root.unmount())
    client.clear()
    host.remove()
    vi.unstubAllGlobals()
    vi.restoreAllMocks()
    vi.useRealTimers()
  })
  return {
    host,
    close: () => act(() => root.unmount()),
    show: async (visible: boolean, sessions = more.sessions) => {
      await act(async () => {
        root.render(
          <QueryClientProvider client={client}>
            <TracesView
              source={source}
              visible={visible}
              {...more}
              sessions={sessions}
            />
          </QueryClientProvider>,
        )
      })
      await pass()
    },
    open: async (id: string) => {
      await act(async () => {
        host
          .querySelector(`[data-trace-row-id="${id}"]`)
          ?.querySelector('button')
          ?.click()
      })
      await pass()
    },
    press: async (label: string) => {
      const button = host.querySelector<HTMLElement>(`[aria-label="${label}"]`)
      expect(button, label).not.toBeNull()
      await act(async () => button?.click())
      await pass()
    },
  }
}

beforeEach(() => {
  vi.useFakeTimers({ now: NOW + 1_000 })
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  vi.stubGlobal('matchMedia', () =>
    Object.assign(new EventTarget(), { matches: false }),
  )
})

const countOf = (asked: readonly string[], what: string) =>
  asked.filter((each) => each === what).length

it('is not even mounted before it is first seen', async () => {
  const { asked, changed, source } = store()
  const { host, show } = mount(source)
  await show(false)
  changed()
  await pass()
  expect(asked).toEqual([])
  expect(host.textContent).toBe('')

  await show(true)
  expect(asked).toEqual(expect.arrayContaining(['table', 'strip', 'functions']))
  expect(host.textContent).toContain('orders::t-1')
})

it('asks for nothing while it is covered, and reads once it is back', async () => {
  const { asked, changed, source } = store()
  const { host, open, show } = mount(source)
  await show(true)
  await open('t-1')
  expect(host.textContent).toContain('charge the card')
  asked.length = 0
  changed()
  await pass()
  expect(asked).toEqual(expect.arrayContaining(['table', 'strip', 't-1']))

  await show(false)
  asked.length = 0
  for (let i = 0; i < 3; i++) {
    changed()
    await pass()
  }
  expect(asked).toEqual([])
  // What it showed is still there.
  expect(host.textContent).toContain('charge the card')

  await show(true)
  expect(countOf(asked, 'table')).toBe(1)
  expect(countOf(asked, 'strip')).toBe(1)
  expect(countOf(asked, 't-1')).toBe(1)
})

it('reads nothing on the way back where nothing changed', async () => {
  const { asked, source } = store()
  const { show } = mount(source)
  await show(true)
  await show(false)
  asked.length = 0
  await show(true)
  expect(asked).toEqual([])
})

it('stays paused through being covered', async () => {
  const { asked, changed, source } = store()
  const { host, press, show } = mount(source)
  await show(true)
  await press('Pause live updates')
  await show(false)
  asked.length = 0
  changed()
  await show(true)
  expect(asked).toEqual([])
  expect(
    host.querySelector('[aria-label="Pause live updates"]')?.ariaPressed ??
      host
        .querySelector('[aria-label="Pause live updates"]')
        ?.getAttribute('aria-pressed'),
  ).toBe('true')
})

it('keeps the trace the person opened while a chat they follow runs on', async () => {
  const { asked, changed, source, state } = store()
  state.traces = ['t-1', 't-live']
  state.spans = [...order, ...runningTurn]
  const session = { id: SESSION, status: 'working' }
  const { host, open, show } = mount(source, {
    sessions: {
      active: session,
      activeId: SESSION,
      open: () => {},
      sessions: [session],
    },
  })
  await show(true)
  await open('t-1')
  expect(host.textContent).toContain('charge the card')
  await show(false)
  asked.length = 0
  changed('t-live')
  await show(true)
  // The turn's new spans were read, and the page stayed where it was.
  expect(asked).toContain('strip spans')
  expect(asked).not.toContain('t-live')
  expect(host.textContent).toContain('charge the card')
})

it('follows only the chat that is active when it is back, not each one passed', async () => {
  const { asked, source } = store()
  const chat = (id: string): TracesSessions => {
    const session = { id, status: 'idle' }
    return {
      active: session,
      activeId: id,
      open: () => {},
      sessions: [session],
    }
  }
  const { host, show } = mount(source)
  await show(true, chat('chat-1'))
  await show(false, chat('chat-1'))
  asked.length = 0
  for (const id of ['chat-2', 'chat-3', 'chat-4']) await show(false, chat(id))
  expect(asked).toEqual([])
  await show(true, chat('chat-4'))
  expect(host.textContent).toContain('chat-4')
  expect(countOf(asked, 'table')).toBe(1)
})

it('reads again after a reconnect while it was covered, whatever was under way', async () => {
  const { changed, host, reconnected, show, state } = (() => {
    const traces = store()
    return { ...traces, ...mount(traces.source) }
  })()
  await show(true)
  state.isDead = true
  changed()
  await pass()
  await show(false)
  state.isDead = false
  state.traces = ['t-1', 't-2', 't-3']
  reconnected()
  await show(true)
  expect(host.textContent).toContain('orders::t-3')
})

/** A page a test asks to show a trace, as a `@trace` mention does. */
const withFocus = () => {
  let focus: ((traceId: string) => void) | undefined
  return {
    focus: (traceId: string) => act(async () => focus?.(traceId)),
    subscribeFocus: (listener: (traceId: string) => void) => {
      focus = listener
      return () => {}
    },
  }
}

it('opens a trace asked for while it was covered, however long that lasts', async () => {
  const { asked, source } = store()
  const { focus, subscribeFocus } = withFocus()
  const { host, show } = mount(source, { subscribeFocus })
  await show(true)
  await show(false)
  await focus('t-1')
  await act(() => vi.advanceTimersByTimeAsync(30_000))
  asked.length = 0
  await show(true)
  expect(asked).toEqual([])
  expect(host.textContent).toContain('charge the card')
})

it('says that a trace is gone, also when it was shown before the answer', async () => {
  const { changed, source, state } = store()
  const { focus, subscribeFocus } = withFocus()
  const { host, show } = mount(source, { subscribeFocus })
  await show(true)
  await show(false)
  state.delay = 1_000
  await focus('t-expired')
  changed()
  await show(true)
  await pass()
  expect(host.textContent).toContain('no span data available for this trace')
})

it('shows a trace once a later read brings it, after the first ones failed', async () => {
  const { changed, source, state } = store()
  const { host, open, show } = mount(source)
  await show(true)
  state.delay = 2_000
  await open('t-1')
  // The change's silent read takes over from the opening one, and fails.
  state.delay = 0
  state.fails = true
  changed()
  await pass()
  expect(host.textContent).toContain('failed to load trace')
  state.fails = false
  changed()
  await pass()
  expect(host.textContent).toContain('charge the card')
  expect(host.textContent).not.toContain('failed to load trace')
})

it('never runs two list reads at once, however fast it is covered and shown', async () => {
  const { changed, reading, source, state } = store()
  const { show } = mount(source)
  await show(true)
  state.delay = 8_000
  for (let i = 0; i < 4; i++) {
    await show(false)
    changed()
    await show(true)
  }
  expect(reading.most).toBe(1)
})

it('reads the strip again where a read was still under way', async () => {
  const { asked, changed, source, state } = store()
  const { show } = mount(source)
  await show(true)
  state.delay = 6_000
  changed()
  await pass()
  await show(false)
  asked.length = 0
  changed()
  await show(true)
  await act(() => vi.advanceTimersByTimeAsync(10_000))
  expect(countOf(asked, 'strip')).toBe(1)
  expect(countOf(asked, 'table')).toBe(1)
})

it('goes on reading after it was closed while covered', async () => {
  const { changed, source, state } = store()
  const client = new QueryClient()
  const first = mount(source, {}, client)
  await first.show(true)
  // Covered before the page's debounced read went out, then closed.
  await act(async () => changed())
  await first.show(false)
  first.close()

  const { host, show } = mount(source, {}, client)
  await show(true)
  state.traces = ['t-1', 't-2', 't-3']
  changed()
  await pass()
  expect(host.textContent).toContain('orders::t-3')
})

it('reads once where the browser tab was away meanwhile too', async () => {
  const { asked, changed, source } = store()
  const { open, show } = mount(source)
  await show(true)
  await open('t-1')
  await show(false)
  asked.length = 0
  await browserTab('hidden')
  await browserTab('visible')
  changed()
  await pass()
  expect(asked).toEqual([])
  await show(true)
  expect(countOf(asked, 'table')).toBe(1)
  expect(countOf(asked, 'strip')).toBe(1)
  expect(countOf(asked, 't-1')).toBe(1)
})

it('reads the open trace once after the browser tab was away', async () => {
  const { asked, changed, source } = store()
  const { open, show } = mount(source)
  await show(true)
  await open('t-1')
  await browserTab('hidden')
  asked.length = 0
  changed()
  await pass()
  changed()
  await pass()
  expect(asked).toEqual([])
  await browserTab('visible')
  expect(countOf(asked, 't-1')).toBe(1)
})
