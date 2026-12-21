import { beforeEach, describe, expect, it, vi } from 'vitest'
import type { StoredSpan, TraceSummary } from '../api/traces'
import type { TraceSource } from '../host'

const fetchTraceSpansMock = vi.fn()
const fetchTracesMock = vi.fn()
const source = {
  listTraces: fetchTracesMock,
  traceSpans: fetchTraceSpansMock,
} as unknown as TraceSource

import {
  fetchLiveSpanSeed,
  type HeldSpan,
  isContextFreeInternalSpan,
  mergeSeed,
  pendingTraceIdsOf,
  selectSeedTraceIds,
} from './useAllSpans'

function span(
  overrides: Partial<StoredSpan> & { span_id: string },
): StoredSpan {
  return {
    trace_id: 't-1',
    name: 'op',
    start_time_unix_nano: 1,
    end_time_unix_nano: 2,
    status: 'OK',
    attributes: [],
    events: [],
    links: [],
    ...overrides,
  }
}

function summary(traceId: string, spanCount: number): TraceSummary {
  return {
    trace_id: traceId,
    name: `trace ${traceId}`,
    start_time_unix_nano: 1,
    status: 'ok',
    span_count: spanCount,
    error_count: 0,
  }
}

beforeEach(() => {
  fetchTraceSpansMock.mockReset()
  fetchTracesMock.mockReset()
})

// Mirrors `is_context_free_internal_span` in the engine's observability
// worker: the seed must exclude exactly what the live all-spans feed
// excludes, or builtin bars flip in and out of the masthead across reseeds.
describe('isContextFreeInternalSpan', () => {
  it('flags parentless internal spans (engine machinery)', () => {
    expect(
      isContextFreeInternalSpan(
        span({
          span_id: 's1',
          name: 'call stream::send',
          attributes: [['iii.function.kind', 'internal']],
        }),
      ),
    ).toBe(true)
    expect(
      isContextFreeInternalSpan(
        span({
          span_id: 's2',
          name: 'call engine::functions::list',
          attributes: [['function_id', 'engine::functions::list']],
        }),
      ),
    ).toBe(true)
  })

  it('keeps parented internal spans — built-in calls inside a real trace', () => {
    expect(
      isContextFreeInternalSpan(
        span({
          span_id: 's3',
          parent_span_id: 'step-1',
          name: 'call configuration::list',
          attributes: [
            ['function_id', 'configuration::list'],
            ['iii.function.kind', 'internal'],
          ],
        }),
      ),
    ).toBe(false)
  })

  it('keeps ordinary parentless user roots', () => {
    expect(
      isContextFreeInternalSpan(
        span({ span_id: 's4', name: 'execute harness::send' }),
      ),
    ).toBe(false)
  })
})

describe('selectSeedTraceIds', () => {
  it('selects newest traces until their span counts fill the seed budget', () => {
    const traces = [summary('t-1', 220), summary('t-2', 280), summary('t-3', 5)]

    expect(selectSeedTraceIds(traces)).toEqual(['t-1', 't-2'])
  })

  it('counts an empty legacy summary as at least one span', () => {
    const traces = Array.from({ length: 501 }, (_, index) =>
      summary(`t-${index}`, 0),
    )

    expect(selectSeedTraceIds(traces)).toHaveLength(500)
  })
})

describe('fetchLiveSpanSeed', () => {
  it('loads compact summaries before fetching recent spans by trace id', async () => {
    const recentSpan = span({ span_id: 'recent' })
    fetchTracesMock.mockResolvedValue({
      traces: [summary('t-1', 300), summary('t-2', 200), summary('t-3', 100)],
      total: 3,
      offset: 0,
      limit: 500,
    })
    fetchTraceSpansMock.mockResolvedValue({
      spans: [recentSpan],
      total: 1,
      offset: 0,
      limit: 500,
    })

    await expect(fetchLiveSpanSeed(source, 1_000_000)).resolves.toEqual([
      recentSpan,
    ])
    expect(fetchTracesMock).toHaveBeenCalledWith({
      include_internal: false,
      sort_by: 'start_time',
      sort_order: 'desc',
      limit: 120,
    })
    expect(fetchTraceSpansMock).toHaveBeenCalledWith({
      trace_ids: ['t-1', 't-2'],
      search_all_spans: true,
      include_internal: true,
      include_events: false,
      start_time: 880_000,
      sort_by: 'start_time',
      sort_order: 'desc',
      limit: 500,
    })
  })

  it('skips the full-span request when no trace summary exists', async () => {
    fetchTracesMock.mockResolvedValue({
      traces: [],
      total: 0,
      offset: 0,
      limit: 500,
    })

    await expect(fetchLiveSpanSeed(source)).resolves.toEqual([])
    expect(fetchTraceSpansMock).not.toHaveBeenCalled()
  })

  it('keeps the global seed for engines that return the legacy list contract', async () => {
    const legacySpan = span({ span_id: 'legacy' })
    fetchTracesMock.mockResolvedValue({
      traces: [summary('t-legacy', 1)],
      total: 1,
      offset: 0,
      limit: 500,
      legacyContract: true,
    })
    fetchTraceSpansMock.mockResolvedValue({
      spans: [legacySpan],
      total: 1,
      offset: 0,
      limit: 500,
    })

    await expect(fetchLiveSpanSeed(source)).resolves.toEqual([legacySpan])
    expect(fetchTraceSpansMock).toHaveBeenCalledWith({
      search_all_spans: true,
      include_internal: true,
      include_events: false,
      sort_by: 'start_time',
      sort_order: 'desc',
      limit: 500,
    })
  })
})

const MS = 1_000_000 // ns per ms

function at(startMs: number, endMs: number | null, id: string, trace = 't-1') {
  return span({
    span_id: id,
    trace_id: trace,
    start_time_unix_nano: startMs * MS,
    end_time_unix_nano: endMs == null ? 0 : endMs * MS,
  })
}

describe('mergeSeed', () => {
  const NOW = 10_000_000

  it('keeps spans an earlier seed brought when a later seed no longer covers them', () => {
    const first = mergeSeed(
      new Map(),
      [at(NOW - 5_000, NOW - 4_900, 'old')],
      NOW,
    )
    const second = mergeSeed(
      first,
      [at(NOW - 100, NOW - 50, 'burst', 't-2')],
      NOW + 1_000,
    )
    expect([...second.keys()].sort()).toEqual(['burst', 'old'])
  })

  it('never regresses a settled span back to pending', () => {
    const settled = mergeSeed(new Map(), [at(NOW - 500, NOW - 100, 's')], NOW)
    const next = mergeSeed(settled, [at(NOW - 500, null, 's')], NOW + 500)
    expect(next.get('s')?.span.end_time_unix_nano).toBe((NOW - 100) * MS)
  })

  it('settles a pending span when a seed brings its close', () => {
    const live = mergeSeed(new Map(), [at(NOW - 500, null, 's')], NOW)
    const next = mergeSeed(live, [at(NOW - 500, NOW, 's')], NOW + 500)
    expect(next.get('s')?.span.end_time_unix_nano).toBe(NOW * MS)
  })

  it('drops a pending span no seed has returned for a while (lost close)', () => {
    const live = mergeSeed(new Map(), [at(NOW - 500, null, 'lost')], NOW)
    expect(mergeSeed(live, [], NOW + 10_000).has('lost')).toBe(true)
    expect(mergeSeed(live, [], NOW + 16_000).has('lost')).toBe(false)
  })

  it('prunes settled spans past the retention window', () => {
    const held = mergeSeed(new Map(), [at(NOW - 1_000, NOW - 900, 'gone')], NOW)
    expect(mergeSeed(held, [], NOW + 125_000).has('gone')).toBe(false)
  })
})

describe('pendingTraceIdsOf', () => {
  it('lists the traces of held pending spans, newest first', () => {
    const held = new Map<string, HeldSpan>([
      ['a', { span: at(100, null, 'a', 't-old'), seenAt: 0 }],
      ['b', { span: at(300, null, 'b', 't-new'), seenAt: 0 }],
      ['c', { span: at(200, 250, 'c', 't-done'), seenAt: 0 }],
    ])
    expect(pendingTraceIdsOf(held)).toEqual(['t-new', 't-old'])
  })
})

describe('fetchLiveSpanSeed pending re-read', () => {
  it('re-reads running traces outside the newest-traces window', async () => {
    fetchTracesMock.mockResolvedValue({
      traces: [summary('t-1', 10)],
      total: 1,
      offset: 0,
      limit: 120,
    })
    const recent = span({ span_id: 'recent' })
    const closed = span({ span_id: 'closed', trace_id: 't-long' })
    fetchTraceSpansMock.mockImplementation(
      async (p: { trace_ids: string[] }) => ({
        spans: p.trace_ids.includes('t-long') ? [closed] : [recent],
        total: 1,
        offset: 0,
        limit: 500,
      }),
    )
    await expect(
      fetchLiveSpanSeed(source, 1_000_000, ['t-1', 't-long']),
    ).resolves.toEqual([recent, closed])
    expect(fetchTraceSpansMock).toHaveBeenCalledTimes(2)
    expect(fetchTraceSpansMock.mock.calls[1][0].trace_ids).toEqual(['t-long'])
  })
})
