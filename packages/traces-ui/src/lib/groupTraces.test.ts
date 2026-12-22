import { describe, expect, it } from 'vitest'
import type { TraceGroup } from '../api/traces'
import type { TraceListItem } from '../hooks/useTraceData'
import {
  FUNCTION_GROUP_BY,
  groupsFromList,
  groupTraceRows,
  orderTraceGroups,
  summarizeGroup,
  traceRootFunction,
} from './groupTraces'

function group(value: string, firstSeenMs: number): TraceGroup {
  return {
    value,
    trace_ids: [`${value}-t`],
    span_count: 1,
    first_seen_ms: firstSeenMs,
    last_seen_ms: firstSeenMs + 1,
    duration_ms: 1,
    error_count: 0,
  }
}

describe('orderTraceGroups', () => {
  it('orders newest first and breaks first_seen ties by value, whatever the input order', () => {
    // Two sessions spawned in the same millisecond: the engine returns
    // them in hash-map order, which differs call to call.
    const a = group('a', 1_000)
    const b = group('b', 1_000)
    const newer = group('z', 2_000)
    expect(orderTraceGroups([b, newer, a]).map((g) => g.value)).toEqual([
      'z',
      'a',
      'b',
    ])
    expect(orderTraceGroups([a, b, newer]).map((g) => g.value)).toEqual([
      'z',
      'a',
      'b',
    ])
  })

  it('returns the input array when it is already in order', () => {
    const groups = [group('z', 2_000), group('a', 1_000)]
    expect(orderTraceGroups(groups)).toBe(groups)
  })
})

function listRow(
  traceId: string,
  overrides: Partial<TraceListItem> = {},
): TraceListItem {
  return {
    traceId,
    rootOperation: 'execute shop::checkout',
    status: 'ok',
    startTime: 1_000,
    endTime: 1_100,
    spanCount: 4,
    workers: ['iii-node'],
    ...overrides,
  }
}

describe('summarizeGroup', () => {
  it('prints counts with thousands separators', () => {
    expect(
      summarizeGroup({
        value: 'shop::checkout',
        trace_ids: Array.from({ length: 4446 }, (_, i) => String(i)),
        span_count: 34476,
        first_seen_ms: 0,
        last_seen_ms: 821_000,
        duration_ms: 821_000,
        error_count: 1,
      }),
    ).toBe('4,446 traces, 34,476 spans, across 13m41s, 1 error')
  })

  it('reads sampled counts as a share of the sample', () => {
    expect(
      summarizeGroup(
        {
          value: 'durable::publish',
          trace_ids: Array.from({ length: 306 }, (_, i) => String(i)),
          span_count: 306,
          first_seen_ms: 0,
          last_seen_ms: 36_820,
          duration_ms: 36_820,
          error_count: 0,
        },
        500,
      ),
    ).toBe('306 of 500 sampled, 306 spans, across 36.82s, 0 errors')
  })
})

describe('groupsFromList', () => {
  it('builds Function groups from list rows, always', () => {
    expect(groupsFromList(FUNCTION_GROUP_BY, false)).toBe(true)
  })

  it('uses the engine aggregate for other attributes until narrowed', () => {
    expect(groupsFromList('iii.session.id', false)).toBe(false)
    expect(groupsFromList('iii.session.id', true)).toBe(true)
    expect(groupsFromList('none', true)).toBe(false)
  })
})

describe('traceRootFunction', () => {
  it('takes the function id, else the root name without its verb', () => {
    expect(traceRootFunction(listRow('a', { functionId: 'fn::x' }))).toBe(
      'fn::x',
    )
    expect(traceRootFunction(listRow('a'))).toBe('shop::checkout')
    expect(traceRootFunction(listRow('a', { rootOperation: 'GET /api' }))).toBe(
      'GET /api',
    )
  })
})

describe('groupTraceRows', () => {
  it('files each trace under its ROOT function only', () => {
    const groups = groupTraceRows(
      [
        listRow('c1', { startTime: 3_000, endTime: 3_120 }),
        listRow('g1', {
          rootOperation: 'execute webhooks::github',
          spanCount: 15,
          status: 'error',
        }),
        listRow('c2', { startTime: 2_000, endTime: 2_100 }),
      ],
      FUNCTION_GROUP_BY,
    )
    const byValue = new Map(groups.map((g) => [g.value, g]))
    expect([...byValue.keys()].sort()).toEqual([
      'shop::checkout',
      'webhooks::github',
    ])
    const checkout = byValue.get('shop::checkout')
    expect(checkout?.trace_ids).toEqual(['c1', 'c2'])
    expect(checkout?.span_count).toBe(8)
    expect(checkout?.first_seen_ms).toBe(2_000)
    expect(checkout?.last_seen_ms).toBe(3_120)
    expect(checkout?.duration_ms).toBe(1_120)
    expect(checkout?.rows.map((r) => r.traceId)).toEqual(['c1', 'c2'])
    expect(byValue.get('webhooks::github')?.error_count).toBe(1)
  })

  it('groups by a trace tag, labelled by the newest row carrying one', () => {
    const groups = groupTraceRows(
      [
        listRow('old', {
          startTime: 1,
          traceTags: { 'iii.session.id': 's1', 'iii.session.name': 'Old' },
        }),
        listRow('new', {
          startTime: 9,
          traceTags: { 'iii.session.id': 's1', 'iii.session.name': 'Renamed' },
        }),
        listRow('none'),
      ],
      'iii.session.id',
      'iii.session.name',
    )
    expect(groups).toHaveLength(1)
    expect(groups[0].label).toBe('Renamed')
    expect(groups[0].trace_ids).toEqual(['new', 'old'])
  })
})
