import { describe, expect, it } from 'vitest'
import type { TraceSummary } from '../api/traces'
import {
  buildTraceListRequestParams,
  fillShortPage,
  filterHiddenTraceRows,
  heldArrivalCount,
  hiddenFunctionsKey,
  isShortPage,
  mergeHeldUpdates,
  mergeNewTraceIds,
  previousAnswerState,
  shouldDeferTraceUpdate,
  type TraceListItem,
  traceRowComparator,
  traceTotalForResponse,
} from './useTraceData'

function item(
  traceId: string,
  overrides: Partial<TraceListItem> = {},
): TraceListItem {
  return {
    traceId,
    rootOperation: 'execute fn',
    status: 'ok',
    startTime: 1,
    spanCount: 1,
    workers: ['w'],
    ...overrides,
  }
}

describe('mergeHeldUpdates', () => {
  it('keeps the rows and their order, taking in-place updates only', () => {
    const rendered = [item('a', { status: 'pending' }), item('b')]
    const latest = [item('new'), item('b'), item('a', { status: 'ok' })]
    const merged = mergeHeldUpdates(rendered, latest)
    expect(merged.map((t) => t.traceId)).toEqual(['a', 'b'])
    expect(merged[0].status).toBe('ok')
    expect(merged[1]).toBe(latest[1])
  })

  it('returns the rendered array itself when nothing on screen changed', () => {
    const a = item('a')
    const rendered = [a]
    expect(mergeHeldUpdates(rendered, [item('new'), a])).toBe(rendered)
  })

  it('keeps a row the latest answer no longer lists', () => {
    const rendered = [item('a'), item('gone')]
    expect(
      mergeHeldUpdates(rendered, [item('a')]).map((t) => t.traceId),
    ).toEqual(['a', 'gone'])
  })
})

describe('mergeNewTraceIds', () => {
  it('keeps rows still flashing when the next answer adds more', () => {
    const merged = mergeNewTraceIds(
      new Set(['a']),
      new Set(['b']),
      new Set(['a', 'b', 'c']),
    )
    expect([...merged].sort()).toEqual(['a', 'b'])
  })

  it('drops ids that left the page so the set stays bounded', () => {
    const merged = mergeNewTraceIds(
      new Set(['gone', 'a']),
      new Set(['b']),
      new Set(['a', 'b']),
    )
    expect([...merged].sort()).toEqual(['a', 'b'])
  })
})

describe('shouldDeferTraceUpdate', () => {
  it('renders the first answer of an empty scope while hovered', () => {
    expect(shouldDeferTraceUpdate(true, false)).toBe(false)
  })

  it('freezes updates to an existing list while hovered', () => {
    expect(shouldDeferTraceUpdate(true, true)).toBe(true)
  })

  it('renders updates immediately when the list is not hovered', () => {
    expect(shouldDeferTraceUpdate(false, true)).toBe(false)
  })
})

describe('buildTraceListRequestParams', () => {
  it('preserves the requested server page and projects only requested attributes', () => {
    expect(
      buildTraceListRequestParams({
        filterParams: { offset: 100, limit: 50, status: 'error' },
        showSystem: false,
        debouncedSearch: '',
        hiddenFunctions: undefined,
        attributeProjection: ['custom.label'],
      }),
    ).toMatchObject({
      offset: 100,
      limit: 50,
      status: 'error',
      include_internal: false,
      attribute_projection: ['custom.label'],
    })
  })

  it('adds child-span search and root exclusions without replacing pagination', () => {
    expect(
      buildTraceListRequestParams({
        filterParams: { offset: 50, limit: 25 },
        showSystem: true,
        debouncedSearch: 'old failure',
        hiddenFunctions: ['noisy::heartbeat'],
        attributeProjection: undefined,
      }),
    ).toMatchObject({
      offset: 50,
      limit: 25,
      name: 'old failure',
      search_all_spans: true,
      include_internal: true,
      exclude_attributes: [
        ['faas.invoked_name', 'noisy::heartbeat'],
        ['function_id', 'noisy::heartbeat'],
      ],
    })
  })
})

describe('legacy hidden-function compatibility', () => {
  const trace = (functionId: string): TraceListItem => ({
    traceId: functionId,
    rootOperation: functionId,
    functionId,
    status: 'ok',
    startTime: 1,
    spanCount: 1,
    workers: [],
  })

  it('preserves commas inside function IDs', () => {
    const key = hiddenFunctionsKey(['worker::function,variant'])
    const rows = [trace('worker::function,variant'), trace('worker::function')]

    expect(filterHiddenTraceRows(rows, key)).toEqual([
      trace('worker::function'),
    ])
  })

  it('uses the locally filtered total only for legacy responses', () => {
    const base = { traces: [], total: 50, offset: 0, limit: 50 }

    expect(traceTotalForResponse(base, 2)).toBe(50)
    expect(traceTotalForResponse({ ...base, legacyContract: true }, 2)).toBe(2)
  })
})

describe('isShortPage', () => {
  const rows = (n: number) =>
    Array.from({ length: n }, (_, i) => ({ trace_id: `t${i}` }) as TraceSummary)

  it('flags an empty first page over a non-zero total', () => {
    expect(
      isShortPage({ traces: [], total: 27_727, offset: 0, limit: 50 }),
    ).toBe(true)
  })

  it('flags a page with fewer rows than its total promises', () => {
    expect(
      isShortPage({ traces: rows(9), total: 27_727, offset: 0, limit: 50 }),
    ).toBe(true)
  })

  it('accepts a full page, and a last page holding the remainder', () => {
    expect(
      isShortPage({ traces: rows(50), total: 900, offset: 0, limit: 50 }),
    ).toBe(false)
    expect(
      isShortPage({ traces: rows(3), total: 103, offset: 100, limit: 50 }),
    ).toBe(false)
    expect(isShortPage({ traces: [], total: 0, offset: 0, limit: 50 })).toBe(
      false,
    )
  })

  it('never flags a legacy answer (its total is its own rows)', () => {
    expect(
      isShortPage({
        traces: [],
        total: 10,
        offset: 0,
        limit: 50,
        legacyContract: true,
      }),
    ).toBe(false)
  })
})

describe('fillShortPage', () => {
  it('keeps rows a short answer is missing, newest first, answer rows winning', () => {
    const rendered = [
      item('a', { startTime: 300 }),
      item('b', { startTime: 200, status: 'pending' }),
      item('c', { startTime: 100 }),
    ]
    const answer = [
      item('d', { startTime: 400 }),
      item('b', { startTime: 200 }),
    ]
    const filled = fillShortPage(rendered, answer, 50)
    expect(filled.map((t) => t.traceId)).toEqual(['d', 'a', 'b', 'c'])
    expect(filled[2].status).toBe('ok')
  })

  it('cuts to the page size', () => {
    const rendered = [item('a', { startTime: 2 }), item('b', { startTime: 1 })]
    expect(
      fillShortPage(rendered, [item('c', { startTime: 3 })], 2).map(
        (t) => t.traceId,
      ),
    ).toEqual(['c', 'a'])
  })
})

describe('heldArrivalCount', () => {
  const base = { heldPageSize: 50, totalNow: 1_340, totalLanded: 1_000 }

  it('counts the page exactly when some held rows were already on screen', () => {
    expect(
      heldArrivalCount({ ...base, newVisible: 12, newOnPage: 12 }),
    ).toEqual({ count: 12, more: false })
  })

  it('reads the real count off the total once the page is all new', () => {
    expect(
      heldArrivalCount({ ...base, newVisible: 50, newOnPage: 50 }),
    ).toEqual({ count: 340, more: false })
  })

  it('says 50+ when the total cannot vouch for more (eviction, filters)', () => {
    expect(
      heldArrivalCount({
        ...base,
        totalNow: 1_020,
        newVisible: 50,
        newOnPage: 50,
      }),
    ).toEqual({ count: 50, more: true })
    expect(
      heldArrivalCount({ ...base, newVisible: 41, newOnPage: 50 }),
    ).toEqual({ count: 41, more: true })
    expect(
      heldArrivalCount({
        ...base,
        totalLanded: null,
        newVisible: 50,
        newOnPage: 50,
      }),
    ).toEqual({ count: 50, more: true })
  })

  it('is zero when nothing new will show', () => {
    expect(heldArrivalCount({ ...base, newVisible: 0, newOnPage: 3 })).toEqual({
      count: 0,
      more: false,
    })
  })
})

describe('previousAnswerState', () => {
  it('is not previous before any answer, or once the scope answered', () => {
    expect(previousAnswerState(null, 'a', false)).toEqual({
      showingPrevious: false,
      previousFailed: false,
    })
    expect(previousAnswerState('a', 'a', true)).toEqual({
      showingPrevious: false,
      previousFailed: false,
    })
  })

  it('keeps the previous rows (to dim) while the new scope loads', () => {
    expect(previousAnswerState('page-1', 'page-2', false)).toEqual({
      showingPrevious: true,
      previousFailed: false,
    })
  })

  it('drops the previous rows when the new scope failed', () => {
    expect(previousAnswerState('page-1', 'page-2', true)).toEqual({
      showingPrevious: false,
      previousFailed: true,
    })
  })
})

describe('traceRowComparator', () => {
  const rows = [
    item('a', { startTime: 100, duration: 5, workers: ['b-worker'] }),
    item('b', { startTime: 300, duration: 50, workers: ['a-worker'] }),
    item('c', { startTime: 200, duration: 500, workers: ['c-worker'] }),
  ]
  const order = (...args: Parameters<typeof traceRowComparator>) =>
    [...rows].sort(traceRowComparator(...args)).map((r) => r.traceId)

  it('orders by the chosen sort, not always newest first', () => {
    expect(order('start_time', 'desc')).toEqual(['b', 'c', 'a'])
    expect(order('start_time', 'asc')).toEqual(['a', 'c', 'b'])
    expect(order('duration', 'desc')).toEqual(['c', 'b', 'a'])
    expect(order('duration', 'asc')).toEqual(['a', 'b', 'c'])
    expect(order('service_name', 'asc')).toEqual(['b', 'a', 'c'])
  })

  it('times a running trace until now and breaks ties by trace id', () => {
    const running = item('r', { startTime: 0, duration: undefined })
    const sorted = [rows[0], running].sort(
      traceRowComparator('duration', 'desc', 1_000),
    )
    expect(sorted[0].traceId).toBe('r')
    const tied = [item('y', { startTime: 1 }), item('x', { startTime: 1 })]
    expect(
      tied.sort(traceRowComparator('start_time', 'asc')).map((r) => r.traceId),
    ).toEqual(['x', 'y'])
  })
})

describe('fillShortPage with a sort', () => {
  it('fills in the sort order of the page, not newest first', () => {
    const filled = fillShortPage(
      [item('slow', { duration: 900 }), item('mid', { duration: 50 })],
      [item('fast', { duration: 1 })],
      50,
      traceRowComparator('duration', 'asc'),
    )
    expect(filled.map((t) => t.traceId)).toEqual(['fast', 'mid', 'slow'])
  })
})
