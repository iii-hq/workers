import { describe, expect, it } from 'vitest'
import type { StoredSpan } from '../api/traces'
import type { TimelineSpan } from '../components/timeline/layout'
import type { SpanFilterSelection } from '../lib/spanFilters'
import {
  type CompositionReadState,
  countFilterHiddenRows,
  countWaitingRows,
  FETCH_RETRY_MS,
  mergeFetchedVerdicts,
  pendingTraceIds,
  pruneCompositionReads,
  reconcileTraceVisibility,
  rowRootFilterKeys,
  selectCompositionReads,
  showsWithoutProbe,
} from './useSpanFilteredTraceRows'
import type { TraceListItem } from './useTraceData'

function bar(overrides: Partial<TimelineSpan> & { id: string }): TimelineSpan {
  return {
    traceId: 't-1',
    startTime: 0,
    endTime: 1,
    ...overrides,
  }
}

/** A row whose ROOT belongs to `group` — the shape `mapSpanToListItem`
 *  produces for a trace rooted in that function's dispatch span. */
function row(
  traceId: string,
  group = 'fn',
  overrides: Partial<TraceListItem> = {},
): TraceListItem {
  return {
    traceId,
    rootOperation: `enqueue ${group} → q`,
    status: 'ok',
    startTime: 0,
    spanCount: 1,
    workers: ['worker'],
    attributes: { function_id: group },
    ...overrides,
  }
}

function selection(
  overrides: Partial<SpanFilterSelection> = {},
): SpanFilterSelection {
  return {
    hiddenGroups: new Set(),
    hiddenWorkers: new Set(),
    shownInternal: new Set(),
    ...overrides,
  }
}

function stored(
  overrides: Partial<StoredSpan> & { span_id: string },
): StoredSpan {
  return {
    trace_id: 't-1',
    name: 'op',
    start_time_unix_nano: 1_000_000,
    end_time_unix_nano: 2_000_000,
    status: 'OK',
    attributes: [],
    events: [],
    links: [],
    ...overrides,
  }
}

const ids = (rows: readonly TraceListItem[]) => rows.map((r) => r.traceId)

describe('rowRootFilterKeys', () => {
  it('keys the root like the feed would: explicit function id, worker, internal family', () => {
    expect(
      rowRootFilterKeys(
        row('t-1', 'session::update-message', {
          workers: ['session-manager'],
          attributes: {
            function_id: 'session::update-message',
            'iii.tag.hidden': 'session events',
          },
        }),
      ),
    ).toEqual({
      groupKey: 'session::update-message',
      workerKey: 'session-manager',
      internalKey: 'session events',
    })
  })

  it("undoes the list's 'unknown' worker sentinel so the fallback matches the feed's", () => {
    const keys = rowRootFilterKeys(
      row('t-1', 'fn', {
        rootOperation: 'gateway.request',
        workers: ['unknown'],
        attributes: {},
      }),
    )
    expect(keys.workerKey).toBe('gateway')
  })
})

describe('reconcileTraceVisibility', () => {
  it('hides a row once every bar of its trace is hidden', () => {
    const sel = selection({
      hiddenGroups: new Set(['session::update-message']),
    })
    const bars = [
      bar({ id: 's1', groupKey: 'session::update-message' }),
      bar({ id: 's2', groupKey: 'session::update-message' }),
    ]
    const kept = reconcileTraceVisibility(
      new Map(),
      bars,
      [
        row('t-1', 'session::update-message'),
        row('t-2', 'session::update-message'),
      ],
      sel,
    )
    // t-2 has no coverage yet (hidden root, feed silent) → hidden until a
    // composition read or the feed proves visible work, so a bookkeeping
    // trace never flashes into the list and vanishes.
    expect(ids(kept)).toEqual([])
  })

  it('keeps a still-running row visible while its composition is unknown', () => {
    // A live turn under a hidden dispatch root: nothing in the feed yet,
    // no read yet — the row's own pending status is the evidence.
    const kept = reconcileTraceVisibility(
      new Map(),
      [],
      [
        row('t-live', 'harness::turn', { status: 'pending' }),
        row('t-done', 'harness::turn', { status: 'ok' }),
      ],
      selection({ hiddenGroups: new Set(['harness::turn']) }),
    )
    expect(ids(kept)).toEqual(['t-live'])
  })

  it('keeps the row while any bar of its trace survives — a hidden root is not enough', () => {
    // The turn-trace shape: dispatch root in a producer-default-hidden
    // group, real work below it.
    const bars = [
      bar({ id: 'root', groupKey: 'harness::turn' }),
      bar({ id: 'step', groupKey: 'harness::turn step' }),
    ]
    const kept = reconcileTraceVisibility(
      new Map(),
      bars,
      [row('t-1', 'harness::turn')],
      selection({ hiddenGroups: new Set(['harness::turn']) }),
    )
    expect(ids(kept)).toEqual(['t-1'])
  })

  it('keeps a row whose visible ROOT outlived the feed (partial tail all hidden)', () => {
    const bars = [bar({ id: 'tail', groupKey: 'session::update-message' })]
    const kept = reconcileTraceVisibility(
      new Map(),
      bars,
      [row('t-1', 'chat.respond')],
      selection({ hiddenGroups: new Set(['session::update-message']) }),
    )
    expect(ids(kept)).toEqual(['t-1'])
  })

  it('hides worker-hidden traces', () => {
    const bars = [bar({ id: 's1', groupKey: 'fn', workerKey: 'noisy' })]
    const kept = reconcileTraceVisibility(
      new Map(),
      bars,
      [row('t-1', 'fn', { workers: ['noisy'] })],
      selection({ hiddenWorkers: new Set(['noisy']) }),
    )
    expect(kept).toEqual([])
  })

  it('keeps failed traces visible even when every span is hidden', () => {
    const bars = [
      bar({ id: 's1', groupKey: 'harness::send', workerKey: 'harness' }),
    ]
    const kept = reconcileTraceVisibility(
      new Map(),
      bars,
      [
        row('t-error', 'harness::send', {
          status: 'error',
          workers: ['harness'],
        }),
      ],
      selection({ hiddenGroups: new Set(['harness::send']) }),
    )

    expect(ids(kept)).toEqual(['t-error'])
  })

  it('hides default-hidden internal fan-outs, shows them once the family is revealed', () => {
    const bars = [bar({ id: 's1', internalKey: 'session events' })]
    const rows = [
      row('t-1', 'fn', {
        attributes: { function_id: 'fn', 'iii.tag.hidden': 'session events' },
      }),
    ]
    expect(
      ids(reconcileTraceVisibility(new Map(), bars, rows, selection())),
    ).toEqual([])
    expect(
      ids(
        reconcileTraceVisibility(
          new Map(),
          bars,
          rows,
          selection({ shownInternal: new Set(['session events']) }),
        ),
      ),
    ).toEqual(['t-1'])
  })

  it('remembers a verdict after the trace prunes out of the feed', () => {
    const verdicts = new Map<string, boolean>()
    const sel = selection({ hiddenGroups: new Set(['fn']) })
    const rows = [row('t-1', 'fn')]
    reconcileTraceVisibility(
      verdicts,
      [bar({ id: 's1', groupKey: 'fn' })],
      rows,
      sel,
    )
    // Feed pruned the trace's spans; the listed row must stay hidden.
    expect(ids(reconcileTraceVisibility(verdicts, [], rows, sel))).toEqual([])
  })

  it('flips a live trace visible when a surviving span arrives', () => {
    const verdicts = new Map<string, boolean>()
    const sel = selection({ hiddenGroups: new Set(['harness::turn']) })
    const rows = [row('t-1', 'harness::turn')]
    const dispatch = bar({ id: 'root', groupKey: 'harness::turn' })
    expect(
      ids(reconcileTraceVisibility(verdicts, [dispatch], rows, sel)),
    ).toEqual([])
    const step = bar({ id: 'step', groupKey: 'harness::turn step' })
    expect(
      ids(reconcileTraceVisibility(verdicts, [dispatch, step], rows, sel)),
    ).toEqual(['t-1'])
  })

  it('keeps a visible verdict when the visible bars prune out but hidden ones linger', () => {
    // The mid-run vanish: the feed retains ~2min, so during a long quiet
    // stretch a turn's visible bars prune away while its hidden
    // bookkeeping keeps the trace in the feed. Visibility is monotone —
    // the row must not flip back to hidden.
    const verdicts = new Map<string, boolean>()
    const sel = selection({ hiddenGroups: new Set(['harness::turn']) })
    const rows = [row('t-1', 'harness::turn')]
    const dispatch = bar({ id: 'root', groupKey: 'harness::turn' })
    const step = bar({ id: 'step', groupKey: 'harness::turn step' })
    expect(
      ids(reconcileTraceVisibility(verdicts, [dispatch, step], rows, sel)),
    ).toEqual(['t-1'])
    // `step` pruned from the feed; only the hidden dispatch bar remains.
    expect(
      ids(reconcileTraceVisibility(verdicts, [dispatch], rows, sel)),
    ).toEqual(['t-1'])
  })

  it('keeps a live trace visible even while every bar in the feed is hidden', () => {
    // A running turn: worker spans only reach the feed when they CLOSE, so
    // early on the feed holds nothing but hidden dispatch plumbing. The
    // row must not hide while the trace is live.
    const verdicts = new Map<string, boolean>()
    const sel = selection({ hiddenGroups: new Set(['harness::turn']) })
    const rows = [row('t-1', 'harness::turn')]
    const dispatch = bar({ id: 'root', groupKey: 'harness::turn' })
    expect(
      ids(
        reconcileTraceVisibility(
          verdicts,
          [dispatch],
          rows,
          sel,
          new Set(['t-1']),
        ),
      ),
    ).toEqual(['t-1'])
    // Settled (no longer live) with a still-hidden composition → hides.
    expect(
      ids(reconcileTraceVisibility(verdicts, [dispatch], rows, sel)),
    ).toEqual([])
  })

  it('drops cached verdicts once the trace leaves the list too', () => {
    const verdicts = new Map<string, boolean>()
    const sel = selection({ hiddenGroups: new Set(['fn']) })
    reconcileTraceVisibility(
      verdicts,
      [bar({ id: 's1', groupKey: 'fn' })],
      [row('t-1', 'fn')],
      sel,
    )
    expect(verdicts.has('t-1')).toBe(true)
    reconcileTraceVisibility(verdicts, [], [row('t-2', 'fn')], sel)
    expect(verdicts.has('t-1')).toBe(false)
  })

  it('returns the rows array unchanged when nothing hides', () => {
    const rows = [row('t-1'), row('t-2')]
    const kept = reconcileTraceVisibility(
      new Map(),
      [bar({ id: 's1', groupKey: 'fn' })],
      rows,
      selection(),
    )
    expect(kept).toBe(rows)
  })
})

describe('mergeFetchedVerdicts', () => {
  const sel = selection({ hiddenGroups: new Set(['fn']) })

  it('judges each requested trace by its fetched spans', () => {
    const verdicts = new Map<string, boolean>()
    mergeFetchedVerdicts(
      verdicts,
      ['t-hidden', 't-mixed', 't-gone'],
      [
        stored({
          span_id: 'h1',
          trace_id: 't-hidden',
          attributes: [['function_id', 'fn']],
        }),
        stored({
          span_id: 'm1',
          trace_id: 't-mixed',
          attributes: [['function_id', 'fn']],
        }),
        stored({
          span_id: 'm2',
          trace_id: 't-mixed',
          name: 'llm.completion',
        }),
      ],
      sel,
    )
    expect(verdicts.get('t-hidden')).toBe(false)
    expect(verdicts.get('t-mixed')).toBe(true)
    // No stored spans left → the detail would be empty → hidden.
    expect(verdicts.get('t-gone')).toBe(false)
  })

  it('does not let engine builtins keep a row alive — the detail view never shows them', () => {
    const verdicts = new Map<string, boolean>()
    mergeFetchedVerdicts(
      verdicts,
      ['t-1'],
      [
        stored({
          span_id: 'h1',
          attributes: [['function_id', 'fn']],
        }),
        stored({
          span_id: 'b1',
          name: 'call state::get',
          parent_span_id: 'h1',
          attributes: [
            ['function_id', 'state::get'],
            ['iii.function.kind', 'internal'],
          ],
        }),
      ],
      sel,
    )
    expect(verdicts.get('t-1')).toBe(false)
  })

  it('only trusts positive verdicts from a truncated response', () => {
    const verdicts = new Map<string, boolean>()
    const spans = [
      stored({
        span_id: 'h1',
        trace_id: 't-hidden',
        attributes: [['function_id', 'fn']],
      }),
      stored({ span_id: 'v1', trace_id: 't-visible', name: 'llm.completion' }),
    ]
    mergeFetchedVerdicts(verdicts, ['t-hidden', 't-visible'], spans, sel, 2)
    expect(verdicts.get('t-visible')).toBe(true)
    expect(verdicts.has('t-hidden')).toBe(false)
  })

  it('records no verdict for a trace still running, and reports it for a later read', () => {
    const verdicts = new Map<string, boolean>()
    const undecided = mergeFetchedVerdicts(
      verdicts,
      ['t-running', 't-settled'],
      [
        stored({
          span_id: 'r1',
          trace_id: 't-running',
          attributes: [['function_id', 'fn']],
        }),
        stored({
          span_id: 'r2',
          trace_id: 't-running',
          name: 'call router::generate',
          parent_span_id: 'r1',
          pending: true,
          end_time_unix_nano: 0,
          attributes: [['function_id', 'fn']],
        }),
        stored({
          span_id: 's1',
          trace_id: 't-settled',
          attributes: [['function_id', 'fn']],
        }),
      ],
      sel,
    )
    expect(verdicts.has('t-running')).toBe(false)
    expect(verdicts.get('t-settled')).toBe(false)
    expect([...undecided]).toEqual([['t-running', 'running']])
  })

  it('reports a truncated probe with no visible span as inconclusive', () => {
    const verdicts = new Map<string, boolean>()
    const undecided = mergeFetchedVerdicts(
      verdicts,
      ['t-fat'],
      [
        stored({
          span_id: 'h1',
          trace_id: 't-fat',
          attributes: [['function_id', 'fn']],
        }),
        stored({
          span_id: 'h2',
          trace_id: 't-fat',
          attributes: [['function_id', 'fn']],
        }),
      ],
      sel,
      2,
    )
    expect(verdicts.has('t-fat')).toBe(false)
    expect(undecided.get('t-fat')).toBe('truncated')
  })

  it('never downgrades a visible verdict — the read raced a newer feed frame', () => {
    const verdicts = new Map<string, boolean>([['t-1', true]])
    mergeFetchedVerdicts(
      verdicts,
      ['t-1'],
      [
        stored({
          span_id: 'h1',
          attributes: [['function_id', 'fn']],
        }),
      ],
      sel,
    )
    expect(verdicts.get('t-1')).toBe(true)
  })
})

describe('pendingTraceIds', () => {
  it('counts a pending snapshot as running', () => {
    const live = pendingTraceIds([
      stored({ span_id: 's1', trace_id: 't-1', pending: true }),
    ])
    expect([...live]).toEqual(['t-1'])
  })

  it('never counts a closed span as running, however recent', () => {
    // A "just ended" window used to keep hidden bookkeeping traces visible
    // for its whole length and then hide them — the flicker itself.
    const live = pendingTraceIds([
      stored({
        span_id: 's1',
        trace_id: 't-1',
        end_time_unix_nano: Date.now() * 1_000_000,
      }),
    ])
    expect(live.size).toBe(0)
  })
})

describe('selectCompositionReads', () => {
  const now = 1_000_000
  const reads = (entries: [string, CompositionReadState][]) =>
    new Map<string, CompositionReadState>(entries)

  it('reads unverdicted rows that have no read state, and nothing else', () => {
    const picked = selectCompositionReads(
      [row('t-new'), row('t-known'), row('t-inflight')],
      new Map([['t-known', false]]),
      reads([['t-inflight', { kind: 'inflight' }]]),
      now,
    )
    expect(picked).toEqual(['t-new'])
  })

  it('re-reads a trace found running only once its row settles', () => {
    const state = reads([['t-1', { kind: 'running' }]])
    expect(
      selectCompositionReads(
        [row('t-1', 'fn', { status: 'pending' })],
        new Map(),
        state,
        now,
      ),
    ).toEqual([])
    expect(selectCompositionReads([row('t-1')], new Map(), state, now)).toEqual(
      ['t-1'],
    )
  })

  it('retries a failed or inconclusive probe only after the backoff', () => {
    const state = reads([['t-1', { kind: 'retry', at: now }]])
    expect(
      selectCompositionReads([row('t-1')], new Map(), state, now + 1_000),
    ).toEqual([])
    expect(
      selectCompositionReads(
        [row('t-1')],
        new Map(),
        state,
        now + FETCH_RETRY_MS,
      ),
    ).toEqual(['t-1'])
  })
})

describe('pruneCompositionReads', () => {
  it('forgets states of traces that left the list, keeping reads in flight', () => {
    // The page-2-and-back case: verdicts are pruned when a trace leaves the
    // list, so its read state must go too or it stays hidden on return.
    const state = new Map<string, CompositionReadState>([
      ['gone-settled', { kind: 'running' }],
      ['gone-retry', { kind: 'retry', at: 1 }],
      ['gone-inflight', { kind: 'inflight' }],
      ['listed', { kind: 'running' }],
    ])
    pruneCompositionReads(state, new Set(['listed']))
    expect([...state.keys()].sort()).toEqual(['gone-inflight', 'listed'])
  })
})

describe('showsWithoutProbe', () => {
  const sel = selection({ hiddenGroups: new Set(['harness::turn']) })

  it('shows visible-rooted, running and failed rows right away', () => {
    expect(showsWithoutProbe(row('t-1', 'harness::send'), sel)).toBe(true)
    expect(
      showsWithoutProbe(
        row('t-2', 'harness::turn', { status: 'pending' }),
        sel,
      ),
    ).toBe(true)
    expect(
      showsWithoutProbe(row('t-3', 'harness::turn', { status: 'error' }), sel),
    ).toBe(true)
  })

  it('does not promise a hidden-rooted settled row', () => {
    expect(showsWithoutProbe(row('t-4', 'harness::turn'), sel)).toBe(false)
  })
})

describe('countFilterHiddenRows', () => {
  // The user hid `fn`; the producer hides `noise` by default, and internal
  // families hide by default.
  const defaults = selection({ hiddenGroups: new Set(['noise']) })
  const internal = { 'iii.tag.hidden': 'harness state' }
  const rows = [
    row('shown'),
    row('user-hidden'),
    row('probing'),
    row('undecided'),
    row('internal', 'fn', { attributes: { function_id: 'fn', ...internal } }),
    row('internal-with-work', 'fn', {
      attributes: { function_id: 'fn', ...internal },
    }),
    row('producer-hidden', 'noise'),
  ]
  const visible = [rows[0] as TraceListItem]
  const verdicts = new Map<string, boolean>([
    ['shown', true],
    ['user-hidden', false],
    ['probing', false],
    ['internal', false],
    ['internal-with-work', false],
    ['producer-hidden', false],
  ])
  const reads = new Map<string, CompositionReadState>([
    ['probing', { kind: 'inflight' }],
  ])
  const bars = [
    bar({ id: 'b1', traceId: 'internal-with-work', groupKey: 'other' }),
  ]

  it('counts only decided rows the defaults would show', () => {
    expect(
      countFilterHiddenRows(rows, visible, verdicts, reads, bars, defaults),
    ).toBe(2)
  })

  it('is 0 when nothing is hidden', () => {
    expect(
      countFilterHiddenRows(visible, visible, verdicts, reads, bars, defaults),
    ).toBe(0)
  })

  it('counts every decided row without defaults', () => {
    expect(
      countFilterHiddenRows(rows, visible, verdicts, reads, bars, undefined),
    ).toBe(4)
  })
})

describe('countWaitingRows', () => {
  it('counts hidden rows with no verdict or a read in flight', () => {
    const rows = [row('shown'), row('new'), row('reading'), row('decided')]
    const verdicts = new Map<string, boolean>([
      ['shown', true],
      ['reading', false],
      ['decided', false],
    ])
    const reads = new Map<string, CompositionReadState>([
      ['reading', { kind: 'inflight' }],
    ])
    expect(
      countWaitingRows(rows, [rows[0] as TraceListItem], verdicts, reads),
    ).toBe(2)
    expect(countWaitingRows(rows, rows, verdicts, reads)).toBe(0)
  })
})
