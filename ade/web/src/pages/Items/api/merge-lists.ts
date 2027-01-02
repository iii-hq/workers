import type { Item, ItemRow, Late, ListAnswer, Problem } from '../types'

/** One worker's part of a page of the list. */
export interface WorkerPage {
  worker: string
  answer?: ListAnswer
  /** Nothing new could be read. `kept` is what it answered before. */
  failed?: Problem[]
  kept?: ListAnswer
}

export interface ListPage {
  parts: WorkerPage[]
}

export interface MergedList {
  rows: ItemRow[]
  problems: (Problem & { worker: string })[]
  late: (Late & { worker: string })[]
  /** The filters a source can't apply; its rows are left out. */
  unsupported: { worker: string; filters: string[] }[]
  /** The oldest reading among them. */
  readAt: string | null
  refreshAfterMs: number
  total: number | null
}

/** Nobody asks more often, whatever a worker says. */
const SOONEST_MS = 15_000
const DEFAULT_MS = 60_000

/** One that was moved has another `id`, but the same `ref` on its host. */
export const rowKey = ({ provider, host, ref, id }: Item): string =>
  ref ? [provider, host, ref].join('\0') : id

/** One trouble, however often it is told: a `source` is one account. */
export const problemKey = ({
  worker,
  code,
  source,
  place,
  account,
}: Problem & { worker: string }) =>
  JSON.stringify([worker, code, source || `account ${account ?? ''}`, place])

/**
 * All pages of all workers as one list. A row two workers or two pages have
 * is there once, as the newest reading has it. A worker that failed keeps the
 * rows it had: an error never looks like an empty list.
 */
export function mergeLists(pages: readonly ListPage[]): MergedList {
  const rows = new Map<string, ItemRow>()
  // Of two workers with the same item, perhaps only one knows its `ref`.
  const keys = new Map<string, string>()
  const problems = new Map<string, Problem & { worker: string }>()
  const late: MergedList['late'] = []
  const unsupported = new Map<string, Set<string>>()
  let readAt: string | null = null
  let refreshAfterMs = Number.POSITIVE_INFINITY
  let total: number | null = null

  const addProblem = (worker: string, problem: Problem) => {
    const key = problemKey({ ...problem, worker })
    if (!problems.has(key)) problems.set(key, { ...problem, worker })
  }

  for (const { parts } of pages) {
    for (const { worker, answer, failed, kept } of parts) {
      for (const problem of failed ?? []) addProblem(worker, problem)
      const shown = answer ?? kept
      if (failed && kept)
        late.push({ worker, since: kept.read_at, problem: failed[0] })
      if (!shown) continue
      for (const problem of shown.problems) addProblem(worker, problem)
      if (shown.late) late.push({ ...shown.late, worker })
      for (const name of shown.unsupported ?? []) {
        const names = unsupported.get(worker) ?? new Set()
        unsupported.set(worker, names.add(name))
      }
      for (const item of shown.items) {
        const key = keys.get(item.id) ?? rowKey(item)
        keys.set(item.id, key)
        const before = rows.get(key)
        if (!before || before.updated_at < item.updated_at)
          rows.set(key, { ...item, worker })
      }
      if (readAt === null || shown.read_at < readAt) readAt = shown.read_at
      refreshAfterMs = Math.min(
        refreshAfterMs,
        shown.refresh_after_ms || DEFAULT_MS,
      )
    }
  }
  for (const { answer } of pages[0]?.parts ?? [])
    if (typeof answer?.total === 'number') total = (total ?? 0) + answer.total

  return {
    rows: [...rows.values()],
    problems: [...problems.values()],
    late,
    unsupported: [...unsupported].map(([worker, filters]) => ({
      worker,
      filters: [...filters],
    })),
    readAt,
    refreshAfterMs: Number.isFinite(refreshAfterMs)
      ? Math.max(refreshAfterMs, SOONEST_MS)
      : DEFAULT_MS,
    total,
  }
}
