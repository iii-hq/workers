/**
 * The filter an agent opened its conversation's own Traces with
 * (`ade::workspace::open`, `traces`). The worker checks it and leaves it with
 * the chat's panel in the layout document (`ChatPanel.asks`); any browser may
 * write that document, so it is checked again here.
 *
 * An agent may have it from a text it has read, and a filter can hide things
 * as well as find them. So whatever is left of it is always said on the page
 * (`pages/TracesV2/AgentFilterLine.tsx`), in the page's words.
 */

import { type TracesViewState, viewConfigEquals } from '@iii-dev/traces-ui'
import { createContext } from 'react'
import { type ChatPanels, holdsTraces } from '@/lib/chat-panels'

export interface TracesFilter {
  search?: string
  status?: 'ok' | 'error' | 'unset'
  worker?: string
  operation?: string
  last_minutes?: number
  trace_id?: string
}

export interface TracesAsk {
  /** Another one each time an agent asks. */
  id: string
  filter: TracesFilter
}

export interface TracesAsks {
  /** The newest filter an agent has for a chat, by chat id. */
  byChat: Readonly<Record<string, TracesAsk>>
  /** A person turned it down: it leaves the layout. */
  drop: (chatId: string, id: string) => void
}

export const TracesAsksContext = createContext<TracesAsks>({
  byChat: {},
  drop: () => {},
})

const MAX_TEXT = 200
const MAX_MINUTES = 7 * 24 * 60
/** What nobody sees in a field, what turns the text around it, and marks piled
    on one letter, which cover it. */
const UNSEEN =
  /[\p{Cc}\p{Default_Ignorable_Code_Point}\p{Bidi_Control}\u2800\ufff9-\ufffb]|[^\S ]|\p{Script=Inherited}{4}/u

const isText = (value: unknown): value is string =>
  typeof value === 'string' &&
  value !== '' &&
  value.length <= MAX_TEXT * 2 &&
  !UNSEEN.test(value)
/** The page reads a `*` in these two as "anything". */
const isName = (value: unknown) => isText(value) && !value.includes('*')

const FIELDS: Record<keyof TracesFilter, (value: unknown) => boolean> = {
  search: isText,
  status: (value) => value === 'ok' || value === 'error' || value === 'unset',
  worker: isName,
  operation: isName,
  last_minutes: (value) =>
    Number.isInteger(value) &&
    Number(value) >= 1 &&
    Number(value) <= MAX_MINUTES,
  trace_id: (value) =>
    typeof value === 'string' && /^[0-9a-f]{32}$/.test(value),
}

/** The filter, or undefined when any of it is not one the worker lets through. */
export function parseTracesFilter(value: unknown): TracesFilter | undefined {
  if (!value || typeof value !== 'object') return undefined
  const fields = Object.entries(value)
  const known = fields.every(
    ([name, field]) =>
      Object.hasOwn(FIELDS, name) && FIELDS[name as keyof TracesFilter](field),
  )
  if (!known || fields.length === 0) return undefined
  const filter = value as TracesFilter
  // The page has one text at a time, the operation before the search.
  return filter.search && filter.operation ? undefined : filter
}

export function tracesAsksOf(all: ChatPanels): Record<string, TracesAsk> {
  const asks: Record<string, TracesAsk> = {}
  for (const [chatId, { panels }] of Object.entries(all))
    for (const panel of panels) {
      if (!holdsTraces(panel)) continue
      if (!panel.asks || typeof panel.asks !== 'object') continue
      const { id, traces } = panel.asks as Record<string, unknown>
      const filter = parseTracesFilter(traces)
      if (typeof id === 'string' && filter) asks[chatId] = { id, filter }
    }
  return asks
}

/** `all` without the filter `id` an agent left for a chat. */
export function withoutTracesAsk(
  all: ChatPanels,
  chatId: string,
  id: string,
): ChatPanels {
  const set = all[chatId]
  const isIt = (asks: unknown) => (asks as TracesAsk | undefined)?.id === id
  if (!set?.panels.some((panel) => isIt(panel.asks))) return all
  const panels = set.panels.map((panel) => {
    if (!isIt(panel.asks)) return panel
    const { asks: _asks, ...rest } = panel
    return rest
  })
  return { ...all, [chatId]: { ...set, panels } }
}

const MINUTE = 60_000

/** Whether it only opens a trace, over the list as the person has it. */
export const opensOnly = (filter: TracesFilter): boolean =>
  Object.keys(filter).every((name) => name === 'trace_id')

/** Traces as `filter` wants it, over the person's `own` (undefined: as Traces
    opens by itself). A trace alone hides nothing: the list stays theirs. */
export function tracesStateFor(
  filter: TracesFilter,
  own: TracesViewState | undefined,
): TracesViewState {
  const { trace_id: trace } = filter
  const nothingHidden = opensOnly(filter)
  if (nothingHidden && own) return { ...own, trace }
  return {
    list: {
      groupBy: 'none',
      hiddenFunctions: [],
      label: { mode: 'function' },
      filters: {
        status: filter.status ?? null,
        workerName: filter.worker,
        operationName: filter.operation,
        timeRangeMs: filter.last_minutes ? filter.last_minutes * MINUTE : null,
      },
    },
    ...(nothingHidden ? {} : { viewId: null }),
    search: filter.search ?? '',
    detail: own?.detail ?? 'timeline',
    ...(trace ? { trace } : {}),
  }
}

/** The part of `filter` that `state` still has. */
export function whatIsLeft(
  filter: TracesFilter,
  { list: { filters }, search, trace }: TracesViewState,
): TracesFilter {
  const now: TracesFilter = {
    search,
    status: filters.status ?? undefined,
    worker: filters.workerName,
    operation: filters.operationName,
    last_minutes: (filters.timeRangeMs ?? 0) / MINUTE,
    trace_id: trace ?? undefined,
  }
  return Object.fromEntries(
    Object.entries(filter).filter(
      ([name, value]) => now[name as keyof TracesFilter] === value,
    ),
  )
}

function lastMinutes(minutes: number): string {
  const [count, unit] =
    minutes >= 2880 && minutes % 1440 === 0
      ? [minutes / 1440, 'day']
      : minutes % 60 === 0
        ? [minutes / 60, 'hour']
        : [minutes, 'minute']
  return count === 1 ? `last ${unit}` : `last ${count} ${unit}s`
}

/** What a filter shows, in the page's words. What the agent wrote stands by
    itself, so that it can't pass for more of them. */
export function describeTracesFilter(
  filter: TracesFilter,
): { words: string; text?: string }[] {
  const { status, last_minutes, worker, operation, search, trace_id } = filter
  return [
    status && { words: `status ${status}` },
    last_minutes && { words: lastMinutes(last_minutes) },
    worker && { words: 'worker', text: worker },
    operation && { words: 'operation', text: operation },
    search && { words: 'search', text: search },
    trace_id && { words: `trace ${trace_id.slice(0, 8)}` },
  ].filter((part) => typeof part === 'object')
}

/** Whether a person changed what the list shows, from one state to the next.
    The page itself puts a saved view on. Opening a trace is no change: finding
    one is what the list is for. */
export function changedByHand(
  before: TracesViewState,
  after: TracesViewState,
): boolean {
  if (after.allSessionsFor !== before.allSessionsFor) return true
  if (after.search !== before.search) return true
  if (before.viewId !== undefined && after.viewId !== before.viewId) return true
  return (
    (after.viewId === null || after.modified === true) &&
    !viewConfigEquals(after.list, before.list)
  )
}
