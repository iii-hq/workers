// @vitest-environment jsdom
import { TracesView, type TracesViewState } from '@iii-dev/traces-ui'
import type {
  StoredSpan,
  TraceSummary,
} from '@iii-dev/traces-ui/src/api/traces'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { act, type ComponentProps } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'

type Source = ComponentProps<typeof TracesView>['source']

const T0 = Date.now() * 1e6
/** The chat's newest turn, which Traces opens by itself. */
const newest: TraceSummary = {
  trace_id: 'newest',
  name: 'turn',
  start_time_unix_nano: T0,
  end_time_unix_nano: T0 + 1e6,
  status: 'ok',
  trace_tags: { 'iii.session.id': 'a', 'iii.tag.kind': 'harness.turn' },
  attributes: {},
  span_count: 1,
  error_count: 0,
}
const span = (trace_id: string, at = T0): StoredSpan => ({
  trace_id,
  span_id: `${trace_id}-${at}`,
  name: 'turn',
  start_time_unix_nano: at,
  end_time_unix_nano: at + 1e6,
  status: 'ok',
  attributes: [
    ['iii.session.id', 'a'],
    ['iii.tag.kind', 'harness.turn'],
  ],
  events: [],
  links: [],
})
const left: TracesViewState = {
  list: {
    groupBy: 'none',
    hiddenFunctions: [],
    label: { mode: 'function' },
    filters: { status: 'error', timeRangeMs: 3_600_000 },
  },
  viewId: null,
  search: 'login',
  detail: 'waterfall',
}

let root: Root
let known: Set<string>
/** What the activity strip reads, and with it the chat's turns. */
let live: StoredSpan[]
let client: QueryClient
let source: Source
const kept = vi.fn<(state: TracesViewState) => void>()
const opened = () => [
  ...new Set(
    vi
      .mocked(source.traceSpans)
      .mock.calls.flatMap(([options]) => options?.trace_id ?? []),
  ),
]

async function show(
  initialState?: TracesViewState,
  settings?: ComponentProps<typeof TracesView>['settings'],
  subscribeFocus?: ComponentProps<typeof TracesView>['subscribeFocus'],
) {
  await act(async () =>
    root.render(
      <QueryClientProvider client={client}>
        <TracesView
          source={source}
          settings={settings}
          sessions={{
            activeId: 'a',
            active: { id: 'a' },
            sessions: [{ id: 'a' }],
            open: () => {},
          }}
          initialState={initialState}
          subscribeFocus={subscribeFocus}
          onStateChange={kept}
        />
      </QueryClientProvider>,
    ),
  )
  await act(async () => {
    await new Promise((done) => setTimeout(done, 400))
  })
}

const search = () => {
  const field = document.querySelector<HTMLInputElement>(
    'input[aria-label="search traces"]',
  )
  if (!field) throw new Error('no search field')
  return field
}
async function type(text: string) {
  const set = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    'value',
  )?.set
  await act(async () => {
    set?.call(search(), text)
    search().dispatchEvent(new Event('input', { bubbles: true }))
  })
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () =>
    Object.assign(new EventTarget(), { matches: false }),
  )
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  )
  kept.mockClear()
  known = new Set(['newest', 'picked', 'running', 'next'])
  live = [span('newest')]
  client = new QueryClient({ defaultOptions: { queries: { retry: false } } })
  source = {
    listTraces: vi.fn(async () => ({
      traces: [newest],
      total: 1,
      offset: 0,
      limit: 50,
    })),
    traceSpans: vi.fn(async (options) => {
      const id = options?.trace_id
      const spans = id ? (known.has(id) ? [span(id)] : []) : live
      return { spans, total: spans.length, offset: 0, limit: 50 }
    }),
    groupTraces: vi.fn(async () => ({ groups: [], total: 0 }) as never),
    logs: vi.fn(async () => ({ logs: [], total: 0 }) as never),
  }
  root = createRoot(document.body.appendChild(document.createElement('div')))
})
afterEach(async () => {
  await act(async () => root.unmount())
  document.body.replaceChildren()
  vi.unstubAllGlobals()
})

it('starts with the filters and the trace it was left with', async () => {
  await show({ ...left, trace: 'picked' })
  // The activity strip reads on its own, without the list's filters.
  const listed = vi
    .mocked(source.listTraces)
    .mock.calls.flatMap(([options]) => (options?.status ? [options] : []))
  expect(listed[0]?.status).toBe('error')
  expect(Number(listed[0]?.start_time)).toBeGreaterThan(Date.now() - 3_700_000)
  // The chat's turn has just finished, and doesn't take its place.
  expect(opened()).toEqual(['picked'])
  expect(search().value).toBe('login')
  // Coming back is no change.
  expect(kept).not.toHaveBeenCalled()
  await type('logout')
  expect(kept.mock.lastCall?.[0]).toMatchObject({
    search: 'logout',
    detail: 'waterfall',
    trace: 'picked',
    list: { filters: { status: 'error', timeRangeMs: 3_600_000 } },
  })
})

it('opens the trace that was asked for, not the one it was left with', async () => {
  // A click on a trace opens the page, which hears of it while it mounts.
  await show({ ...left, trace: 'picked' }, undefined, (open) => {
    open('newest')
    return () => {}
  })
  expect(kept.mock.lastCall?.[0]).toMatchObject({ trace: 'newest' })
  expect(opened()).toEqual(['newest'])
})

it('opens the newest turn when the trace is gone', async () => {
  known.delete('picked')
  await show({ ...left, trace: 'picked' })
  expect(opened()).toEqual(['picked', 'newest'])
  expect(kept).toHaveBeenCalled()
  expect(kept.mock.lastCall?.[0]).not.toHaveProperty('trace')
  expect(document.body.textContent).not.toContain('no span data')
})

it('shows any other error, and keeps the trace', async () => {
  const read = vi.mocked(source.traceSpans).getMockImplementation()
  vi.mocked(source.traceSpans).mockImplementation(async (options) => {
    if (options?.trace_id === 'picked') throw new Error('engine is away')
    return (await read?.(options)) as never
  })
  await show({ ...left, trace: 'picked' })
  expect(opened()).toEqual(['picked'])
  expect(kept).not.toHaveBeenCalled()
})

const later = () => (Date.now() + 1_000) * 1e6

it('keeps the trace while a turn from before is still at work', async () => {
  live = [span('running'), span('running', later())]
  await show({ ...left, trace: 'picked' })
  expect(opened()).toEqual(['picked'])
  expect(kept).not.toHaveBeenCalled()
})

it('leaves a closed trace closed until the chat runs another turn', async () => {
  live = [span('running'), span('running', later())]
  await show({ ...left, trace: null })
  expect(opened()).toEqual([])
  await act(async () => root.unmount())
  root = createRoot(document.body.appendChild(document.createElement('div')))
  live = [span('next', later())]
  await show({ ...left, trace: null })
  expect(opened()).toEqual(['next'])
})

const view = { ...left.list, filters: {}, name: 'x' }
const queryKey = ['settings']
const settingsOf = (read: () => unknown) =>
  ({
    queryKey,
    read: async () => read(),
    update: read,
    settled: async () => {},
  }) as NonNullable<ComponentProps<typeof TracesView>['settings']>

it('comes back with its saved view as that is saved now', async () => {
  const saved = (status: string) => ({
    traces: { views: [{ ...view, id: 'mine', filters: { status } }] },
  })
  // This window still has the older one, and reads the newer.
  client.setQueryData(queryKey, saved('error'), { updatedAt: 1 })
  await show(
    { ...left, viewId: 'mine' },
    settingsOf(() => saved('ok')),
  )
  await type('logout')
  expect(kept.mock.lastCall?.[0]).toMatchObject({
    viewId: 'mine',
    list: { filters: { status: 'ok' } },
  })
  expect(kept.mock.lastCall?.[0]).not.toHaveProperty('modified')
})

it('writes nothing when it comes back with an unchanged saved view', async () => {
  await show(
    { ...left, viewId: 'mine', trace: 'picked' },
    settingsOf(() => ({
      traces: { views: [{ ...left.list, id: 'mine', name: 'x' }] },
    })),
  )
  expect(kept).not.toHaveBeenCalled()
})

it('keeps its own filters while the saved view can’t be read', async () => {
  await show(
    { ...left, viewId: 'mine', modified: true },
    settingsOf(() => {
      throw new Error('engine is away')
    }),
  )
  await type('logout')
  expect(kept.mock.lastCall?.[0]).toMatchObject({
    viewId: 'mine',
    modified: true,
    list: { filters: { status: 'error' } },
  })
})

it('keeps a filter that is changed before the saved view is read', async () => {
  let answer = (_: unknown) => {}
  await show(
    { ...left, viewId: 'mine' },
    settingsOf(
      () =>
        new Promise((done) => {
          answer = done
        }),
    ),
  )
  const chip = document.querySelector<HTMLElement>(
    '[data-active-filter] button[aria-label^="remove status"]',
  )
  if (!chip) throw new Error('no status chip')
  await act(async () => chip.click())
  await act(async () => {
    answer({ traces: { views: [{ ...left.list, id: 'mine', name: 'x' }] } })
    await new Promise((done) => setTimeout(done, 50))
  })
  const state = kept.mock.lastCall?.[0]
  expect(state).toMatchObject({ viewId: 'mine', modified: true })
  expect(state?.list.filters.status ?? null).toBeNull()
})

it('keeps its own filters while an older saved view is read again', async () => {
  let answer = (_: unknown) => {}
  const saved = (status: string) => ({
    traces: {
      views: [{ ...left.list, id: 'mine', name: 'x', filters: { status } }],
    },
  })
  // What this window still has is what the person had changed it to.
  client.setQueryData(
    queryKey,
    { traces: { views: [{ ...left.list, id: 'mine', name: 'x' }] } },
    { updatedAt: 1 },
  )
  await show(
    { ...left, viewId: 'mine', modified: true },
    settingsOf(
      () =>
        new Promise((done) => {
          answer = done
        }),
    ),
  )
  await type('logout')
  expect(kept.mock.lastCall?.[0]).toMatchObject({ modified: true })
  await act(async () => {
    answer(saved('ok'))
    await new Promise((done) => setTimeout(done, 50))
  })
  expect(kept.mock.lastCall?.[0]).toMatchObject({
    modified: true,
    list: { filters: { status: 'error' } },
  })
})

it('keeps the trace when the settings say only now that it follows', async () => {
  live = [{ ...span('running'), end_time_unix_nano: 0 }]
  const following = (on: boolean) => ({ traces: { followTurns: on } })
  client.setQueryData(queryKey, following(false), { updatedAt: 1 })
  await show(
    { ...left, trace: 'picked' },
    settingsOf(() => following(true)),
  )
  expect(opened()).toEqual(['picked'])
})

it('goes to the turn at work when following is switched on again', async () => {
  live = [{ ...span('running'), end_time_unix_nano: 0 }]
  const following = (on: boolean) => ({ traces: { followTurns: on } })
  await show(
    { ...left, trace: 'picked' },
    settingsOf(() => following(true)),
  )
  expect(opened()).toEqual(['picked'])
  for (const on of [false, true])
    await act(async () => {
      client.setQueryData(queryKey, following(on))
      // The page hears of it a moment later.
      await new Promise((done) => setTimeout(done, 50))
    })
  expect(opened()).toEqual(['picked', 'running'])
})

it('stays on its saved view while another page picks one', async () => {
  let stored: Record<string, unknown> = {
    traces: {
      views: [
        { ...view, id: 'mine' },
        { ...view, id: 'theirs', filters: { status: 'error' } },
      ],
      activeViewId: 'mine',
    },
  }
  await show(
    undefined,
    settingsOf(() => stored),
  )
  await type('login')
  expect(kept.mock.lastCall?.[0]).toMatchObject({ viewId: 'mine' })
  stored = {
    traces: { ...(stored.traces as object), activeViewId: 'theirs' },
  }
  await act(async () => void client.setQueryData(queryKey, stored))
  await type('logout')
  expect(kept.mock.lastCall?.[0]).toMatchObject({
    viewId: 'mine',
    search: 'logout',
  })
  expect(kept.mock.lastCall?.[0]).not.toHaveProperty('modified')
})

it('keeps nothing while nobody has chosen anything', async () => {
  await show()
  expect(opened()).toEqual(['newest'])
  expect(kept).not.toHaveBeenCalled()
})
