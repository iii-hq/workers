import { describe, expect, it } from 'vitest'
import {
  buildFilterParams,
  countActiveFilters,
  engineTextPattern,
  globRowMatcher,
  rowPatternFilter,
  snapshotPinFor,
  validateDurationRange,
  withHiddenFunctionExclusions,
  withSessionScope,
  withSnapshotPin,
} from './traceFilters'

describe('withSessionScope', () => {
  it('is a no-op without a session', () => {
    const params = { service_name: 'harness' }
    expect(withSessionScope(params, null)).toBe(params)
  })

  it('adds the session attribute AND the all-spans search shape', () => {
    // The identity attrs live on child spans — without search_all_spans a
    // roots-only attribute filter matches nothing (verified live).
    expect(withSessionScope({}, 'console-1')).toEqual({
      attributes: [['iii.session.id', 'console-1']],
      search_all_spans: true,
    })
  })

  it('appends after user attribute filters instead of replacing them', () => {
    const scoped = withSessionScope(
      { attributes: [['iii.tag.kind', 'harness.turn']] },
      'console-1',
    )
    expect(scoped.attributes).toEqual([
      ['iii.tag.kind', 'harness.turn'],
      ['iii.session.id', 'console-1'],
    ])
  })

  it('does not mutate the input params', () => {
    const params = { attributes: [['a', 'b']] as [string, string][] }
    withSessionScope(params, 'console-1')
    expect(params.attributes).toEqual([['a', 'b']])
  })
})

describe('withHiddenFunctionExclusions', () => {
  it('is a no-op without hidden functions', () => {
    const params = { service_name: 'harness' }
    expect(withHiddenFunctionExclusions(params, [])).toBe(params)
  })

  it('excludes both supported root function attributes', () => {
    expect(withHiddenFunctionExclusions({}, ['harness::turn'])).toEqual({
      exclude_attributes: [
        ['faas.invoked_name', 'harness::turn'],
        ['function_id', 'harness::turn'],
      ],
    })
  })

  it('preserves existing exclusions and does not mutate them', () => {
    const params = {
      exclude_attributes: [['iii.tag.kind', 'internal']] as [string, string][],
    }
    const result = withHiddenFunctionExclusions(params, ['worker::hidden'])
    expect(result.exclude_attributes).toEqual([
      ['iii.tag.kind', 'internal'],
      ['faas.invoked_name', 'worker::hidden'],
      ['function_id', 'worker::hidden'],
    ])
    expect(params.exclude_attributes).toEqual([['iii.tag.kind', 'internal']])
  })
})

describe('engineTextPattern', () => {
  it('passes plain text through, trimmed', () => {
    expect(engineTextPattern('shop::checkout')).toBe('shop::checkout')
    expect(engineTextPattern('  checkout ')).toBe('checkout')
  })

  it('turns a glob with one run of text into that substring', () => {
    expect(engineTextPattern('shop::*')).toBe('shop::')
    expect(engineTextPattern('*checkout')).toBe('checkout')
    expect(engineTextPattern('*github*')).toBe('github')
    expect(engineTextPattern('post /api/*')).toBe('post /api/')
    expect(engineTextPattern('get *')).toBe('get')
  })

  it('sends the longest run of a glob with several', () => {
    expect(engineTextPattern('execute *github')).toBe('execute')
    expect(engineTextPattern('a*webhooks::github')).toBe('webhooks::github')
  })

  it('is no filter for blank or star-only patterns', () => {
    expect(engineTextPattern(undefined)).toBeUndefined()
    expect(engineTextPattern('')).toBeUndefined()
    expect(engineTextPattern('*')).toBeUndefined()
    expect(engineTextPattern(' * ** ')).toBeUndefined()
  })
})

describe('buildFilterParams text patterns', () => {
  it('sends wildcard patterns as the substring the engine supports', () => {
    const { params } = buildFilterParams({
      page: 1,
      pageSize: 50,
      operationName: 'shop::*',
      workerName: 'iii-*',
    })
    expect(params.name).toBe('shop::')
    expect(params.search_all_spans).toBe(true)
    expect(params.service_name).toBe('iii-')
  })

  it('drops a star-only operation instead of matching a literal star', () => {
    const { params } = buildFilterParams({
      page: 1,
      pageSize: 50,
      operationName: '*',
    })
    expect(params.name).toBeUndefined()
    expect(params.search_all_spans).toBeUndefined()
  })
})

describe('validateDurationRange', () => {
  it('parses both bounds, sub-millisecond values and exponents included', () => {
    expect(validateDurationRange('0.5', '1e3')).toEqual({
      min: 0.5,
      max: 1000,
      valid: true,
    })
    expect(validateDurationRange('', '')).toEqual({
      min: null,
      max: null,
      valid: true,
    })
  })

  it('flags min above max instead of swapping the fields', () => {
    const range = validateDurationRange('500', '100')
    expect(range.valid).toBe(false)
    expect(range.rangeError).toBe('Min must not be more than max')
  })

  it('flags negative values on their own field', () => {
    const range = validateDurationRange('-5', '10')
    expect(range.valid).toBe(false)
    expect(range.minError).toBe('Min must be 0 or more')
    expect(range.maxError).toBeUndefined()
  })
})

describe('withSnapshotPin', () => {
  it('is a no-op without a pin', () => {
    const params = { offset: 50 }
    expect(withSnapshotPin(params, null)).toBe(params)
  })

  it('bounds the list at the pin, keeping a narrower time range', () => {
    const pin = { endMs: 1_000, above: null }
    expect(withSnapshotPin({ offset: 50 }, pin)).toEqual({
      offset: 50,
      end_time: 1_000,
    })
    expect(withSnapshotPin({ end_time: 900 }, pin).end_time).toBe(900)
    expect(withSnapshotPin({ end_time: 2_000 }, pin).end_time).toBe(1_000)
  })

  it('counts pages 2+ from below the rows page 1 showed', () => {
    const pin = { endMs: 1_000, above: new Set(['a', 'b']) }
    expect(withSnapshotPin({ offset: 2, limit: 2 }, pin)).toEqual({
      offset: 0,
      limit: 2,
      end_time: 1_000,
    })
    expect(withSnapshotPin({ offset: 6, limit: 2 }, pin).offset).toBe(4)
  })
})

describe('snapshotPinFor', () => {
  const rows = [
    { traceId: 'a', startTime: 1_000.2 },
    { traceId: 'b', startTime: 1_500.4 },
    { traceId: 'c', startTime: 900.5 },
  ]

  it('continues newest-first lists below the oldest row on screen', () => {
    for (const pin of [
      snapshotPinFor(rows, 'start_time', 'desc', 9_999),
      snapshotPinFor(rows, undefined, undefined, 9_999),
    ]) {
      expect(pin.endMs).toBe(901)
      expect([...(pin.above ?? [])]).toEqual(['a', 'b', 'c'])
    }
  })

  it('pins any other order at the moment of leaving', () => {
    const now = { endMs: 9_999, above: null }
    expect(snapshotPinFor(rows, 'duration', 'desc', 9_999)).toEqual(now)
    expect(snapshotPinFor(rows, 'start_time', 'asc', 9_999)).toEqual(now)
    expect(snapshotPinFor([], 'start_time', 'desc', 9_999)).toEqual(now)
  })
})

describe('globRowMatcher', () => {
  it('needs no client check when the engine match is exact', () => {
    expect(globRowMatcher('shop::checkout')).toBeNull()
    expect(globRowMatcher('shop::*')).toBeNull()
    expect(globRowMatcher('*github*')).toBeNull()
  })

  it('matches every run, in order, with any text between', () => {
    const queZzz = globRowMatcher('que*zzz')
    expect(queZzz?.(['execute queue::on-message'])).toBe(false)
    const shopPublish = globRowMatcher('shop*publish')
    expect(shopPublish?.(['execute shop::checkout'])).toBe(false)
    expect(shopPublish?.(['execute durable::publish'])).toBe(false)
    const webGit = globRowMatcher('web*::git*')
    expect(webGit?.(['execute webhooks::github'])).toBe(true)
    expect(
      globRowMatcher('EXECUTE *github')?.([
        undefined,
        'execute webhooks::github',
      ]),
    ).toBe(true)
  })

  it('treats regex characters literally', () => {
    expect(globRowMatcher('a.b*c')?.(['axb c'])).toBe(false)
    expect(globRowMatcher('a.b*c')?.(['a.b c'])).toBe(true)
  })
})

describe('buildFilterParams durations', () => {
  it('never sends a negative bound', () => {
    const { params, warnings } = buildFilterParams({
      page: 1,
      pageSize: 50,
      minDurationMs: -5,
      maxDurationMs: 10,
    })
    expect(params.min_duration_ms).toBeUndefined()
    expect(params.max_duration_ms).toBe(10)
    expect(warnings.durationSwapped).toBeUndefined()
  })
})

it('keeps listing new traces in a range that ended when it was picked', () => {
  const { params, warnings } = buildFilterParams({
    page: 1,
    pageSize: 50,
    startTime: 1_000,
    endTime: 2_000,
  })
  expect(params).toEqual({ start_time: 1_000 })
  expect(warnings).toEqual({})
})

describe('countActiveFilters', () => {
  it('does not count the sort as a filter', () => {
    expect(
      countActiveFilters({
        page: 1,
        pageSize: 50,
        sortBy: 'duration',
        sortOrder: 'asc',
        status: null,
        minDurationMs: null,
        maxDurationMs: null,
        startTime: null,
        endTime: null,
      }),
    ).toBe(0)
  })
})

describe('rowPatternFilter', () => {
  const row = (rootOperation: string, worker = 'iii-node') => ({
    traceId: rootOperation,
    rootOperation,
    status: 'ok' as const,
    startTime: 1,
    spanCount: 1,
    workers: [worker],
  })

  it('is null when the engine match is exact', () => {
    expect(rowPatternFilter('shop::*', 'iii-*')).toBeNull()
    expect(rowPatternFilter(undefined, undefined)).toBeNull()
  })

  it('checks multi-part operation and worker patterns on the row', () => {
    const keep = rowPatternFilter('que*msg', 'iii*node')
    expect(keep?.(row('execute queue::on-msg'))).toBe(true)
    expect(keep?.(row('execute queue::on-message'))).toBe(false)
    expect(keep?.(row('execute queue::on-msg', 'other'))).toBe(false)
  })
})
