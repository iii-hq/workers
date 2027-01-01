import type { TracesViewState } from '@iii-dev/traces-ui'
import { describe, expect, it } from 'vitest'
import { parseChatPanels, withPanelsOf } from './chat-panels'
import {
  changedByHand,
  describeTracesFilter,
  parseTracesFilter,
  tracesAsksOf,
  tracesStateFor,
  whatIsLeft,
  withoutTracesAsk,
} from './traces-ask'

const TRACE = '0123456789abcdef0123456789abcdef'
const own: TracesViewState = {
  list: {
    groupBy: 'none',
    hiddenFunctions: ['a::b'],
    label: { mode: 'span-name' },
    filters: { workerName: 'mine' },
  },
  viewId: 'view-1',
  search: 'mine',
  detail: 'waterfall',
}

it('takes only what the worker lets through', () => {
  const all = {
    status: 'error',
    operation: 'shop',
    last_minutes: 60,
    trace_id: TRACE,
  }
  expect(parseTracesFilter(all)).toEqual(all)
  expect(parseTracesFilter({ search: 'שלום' })).toEqual({ search: 'שלום' })
  for (const value of [
    null,
    {},
    { search: '' },
    { search: 'a'.repeat(401) },
    { search: 'a\u200bb' },
    { operation: '\u202eko' },
    { search: 'x\u{e0041}' },
    { operation: 'shop\u2800' },
    { search: 'a\u00a0b' },
    { search: `a${'\u0336'.repeat(4)}` },
    { operation: 'shop*' },
    { worker: 'shop' },
    { operation: '*' },
    { search: 'a', operation: 'b' },
    { status: 'fine' },
    { last_minutes: 0 },
    { last_minutes: 1.5 },
    { last_minutes: 10_081 },
    { trace_id: 'abc' },
    { status: 'ok', context: { command: 'ls' } },
    { toString: 'x' },
  ])
    expect(parseTracesFilter(value), JSON.stringify(value)).toBeUndefined()
})

it('is over once the person has changed every part of it, not before', () => {
  const filter = {
    status: 'ok',
    operation: 'shop',
    last_minutes: 90,
  } as const
  const state = tracesStateFor(filter, own)
  // Nothing of the person's narrows it unseen.
  expect(state.list.filters.workerName).toBeUndefined()
  expect(state.list.filters.operationName).toBe('shop')
  expect(state).toMatchObject({ search: '', viewId: null })
  expect(state.list.hiddenFunctions).toEqual([])
  expect(whatIsLeft(filter, state)).toEqual(filter)

  const changed = (filters: TracesViewState['list']['filters']) => ({
    ...state,
    list: { ...state.list, filters },
  })
  expect(
    whatIsLeft(filter, changed({ status: 'ok', timeRangeMs: 60_000 })),
  ).toEqual({ status: 'ok' })
  expect(whatIsLeft(filter, changed({}))).toEqual({})
})

it('opens a trace on its own over the list as the person has it', () => {
  expect(tracesStateFor({ trace_id: TRACE }, own)).toEqual({
    ...own,
    trace: TRACE,
  })
  const both = tracesStateFor({ trace_id: TRACE, status: 'error' }, own)
  expect(both.search).toBe('')
  expect(both.trace).toBe(TRACE)
  // Nobody chose anything yet: the saved view of the settings, not none.
  expect(tracesStateFor({ trace_id: TRACE }, undefined)).not.toHaveProperty(
    'viewId',
  )
})

it('tells what a person changed from what the page did by itself', () => {
  const on = tracesStateFor({ status: 'error', trace_id: TRACE }, own)
  const { trace: _gone, ...without } = on
  const list = { ...on.list, filters: {} }
  // As the page hands it back: without the fields that are empty.
  const same = { ...on.list, filters: { status: 'error' as const } }
  for (const [after, byHand] of [
    [on, false],
    [{ ...on, list: same }, false],
    // Another trace, by the page or by the person: the list is the same.
    [without, false],
    [{ ...on, detail: 'timeline' as const }, false],
    [{ ...on, trace: null }, false],
    [{ ...on, trace: 'another' }, false],
    [{ ...on, allSessionsFor: 'a' }, true],
    [{ ...on, search: 'x' }, true],
    [{ ...on, list }, true],
    [{ ...on, viewId: 'view-1' }, true],
  ] as const)
    expect(changedByHand(on, after), JSON.stringify(after)).toBe(byHand)
  // The settings' view arrives, and then what it has.
  const fresh = tracesStateFor({ trace_id: TRACE }, undefined)
  const arrived = { ...fresh, viewId: 'view-1', modified: true as const }
  const { modified: _modified, ...applied } = { ...arrived, list: own.list }
  expect(changedByHand(fresh, arrived)).toBe(false)
  expect(changedByHand(arrived, applied)).toBe(false)
  // The settings name none: the first filter the person sets counts.
  const filtered = { ...fresh.list, filters: { status: 'ok' as const } }
  expect(changedByHand(fresh, { ...fresh, viewId: null })).toBe(false)
  expect(changedByHand(fresh, { ...fresh, viewId: null, list: filtered })).toBe(
    true,
  )
})

it('says it in words, apart from what the agent wrote', () => {
  expect(
    describeTracesFilter({
      status: 'error',
      last_minutes: 60,
      operation: 'shop',
      search: 'all”, last 7 days',
      trace_id: TRACE,
    }),
  ).toEqual([
    { words: 'status error' },
    { words: 'last hour' },
    { words: 'operation', text: 'shop' },
    { words: 'search', text: 'all”, last 7 days' },
    { words: 'trace 01234567' },
  ])
  const time = (last_minutes: number) =>
    describeTracesFilter({ last_minutes })[0].words
  expect([1, 45, 180, 1440, 10_080].map(time)).toEqual([
    'last minute',
    'last 45 minutes',
    'last 3 hours',
    'last 24 hours',
    'last 7 days',
  ])
})

describe('in the layout', () => {
  const layout = (asks: unknown, screen = 'traces') =>
    parseChatPanels({
      chatPanels: {
        a: { at: 1, panels: [{ id: 'p', screen, size: 0.5, asks }] },
      },
    })
  const asks = { id: 'x', traces: { status: 'error' } }

  it('is read per chat, and passed over when it is damaged', () => {
    expect(tracesAsksOf(layout(asks))).toEqual({
      a: { id: 'x', filter: { status: 'error' } },
    })
    for (const damaged of [null, 'x', { id: 1 }, { id: 'x', traces: {} }])
      expect(tracesAsksOf(layout(damaged))).toEqual({})
    // Traces was closed in that panel since: it goes with the next edit.
    const closed = layout(asks, 'ext:ide')
    expect(tracesAsksOf(closed)).toEqual({})
    const wider = [{ ...closed.a.panels[0], size: 0.6 }]
    expect(withPanelsOf(closed, 'a', wider).a.panels[0]).not.toHaveProperty(
      'asks',
    )
    const kept = [{ ...layout(asks).a.panels[0], size: 0.6 }]
    expect(withPanelsOf(layout(asks), 'a', kept).a.panels[0].asks).toEqual(asks)
  })

  it('leaves alone, and only when it is still that one', () => {
    const all = layout(asks)
    expect(withoutTracesAsk(all, 'a', 'older')).toBe(all)
    expect(withoutTracesAsk(all, 'b', 'x')).toBe(all)
    const without = withoutTracesAsk(all, 'a', 'x')
    expect(without.a.panels).toEqual(layout(undefined).a.panels)
  })
})
