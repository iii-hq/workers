import { describe, expect, it } from 'vitest'
import { applyViewConfig, captureViewConfig } from './tracesViews'
import { parseTracesViewState, type TracesViewState } from './viewState'

const HOUR = 3_600_000
const state: TracesViewState = {
  list: captureViewConfig({
    workerName: 'browser',
    status: 'error',
    startTime: 1_000,
    endTime: 1_000 + HOUR,
    attributes: [['iii.tag.message', 'hello']],
    groupBy: 'iii.session.id',
    page: 3,
    pageSize: 50,
  }),
  viewId: 'view-1',
  search: 'login',
  detail: 'waterfall',
  trace: 't1',
  allSessionsFor: 'chat-a',
}

describe('how the page stood', () => {
  it('comes back from what was kept', () => {
    const kept = JSON.parse(JSON.stringify(state))
    expect(parseTracesViewState(kept)).toEqual(
      JSON.parse(JSON.stringify(state)),
    )
    const filters = applyViewConfig(
      parseTracesViewState(kept)?.list ?? state.list,
    )
    expect(filters).toMatchObject({
      workerName: 'browser',
      status: 'error',
      groupBy: 'iii.session.id',
      attributes: [['iii.tag.message', 'hello']],
    })
    // The last hour of now, not of when it was kept.
    expect(Number(filters.endTime) - Number(filters.startTime)).toBe(HOUR)
    expect(filters.startTime).toBeGreaterThan(Date.now() - 2 * HOUR)
  })

  it('tells a trace that was closed from one nobody chose', () => {
    expect(parseTracesViewState({ ...state, trace: null })?.trace).toBeNull()
    const { trace: _trace, ...rest } = state
    expect(parseTracesViewState(rest)).not.toHaveProperty('trace')
  })

  it('is nothing when it is not one', () => {
    for (const value of [
      null,
      'x',
      [],
      {},
      { ...state, list: {} },
      { ...state, list: { ...state.list, hiddenFunctions: [1] } },
      { ...state, list: { ...state.list, label: { mode: 'other' } } },
      ...[
        { attributes: 'x' },
        { attributes: [null] },
        { workerName: 5 },
        { timeRangeMs: 'x' },
        { status: 'fine' },
        { sortBy: 'name' },
        { sortOrder: 'up' },
      ].map((filters) => ({ ...state, list: { ...state.list, filters } })),
    ])
      expect(parseTracesViewState(value)).toBeUndefined()
    // No view named: the one the settings name.
    expect(parseTracesViewState({ list: state.list })).toEqual({
      list: state.list,
      search: '',
      detail: 'timeline',
    })
  })
})
