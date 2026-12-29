/**
 * What the page keeps per pane, so that it comes back as it was left: the list
 * that is open, what is searched for, and the status filter. Written through
 * `usePaneState` and read back here: the browser may hold another version's
 * shape.
 */

import type { Filter } from './status'

export type View = 'saved' | 'tasks' | 'observers'

const VIEWS: readonly unknown[] = ['saved', 'tasks', 'observers'] satisfies View[]
const FILTERS: readonly unknown[] = ['all', 'active', 'ending', 'finished'] satisfies Filter[]

export interface PageView {
  view: View
  query: string
  status: Filter
}

export function parsePageView(kept: unknown): PageView {
  const { view, query, status } = (typeof kept === 'object' && kept !== null ? kept : {}) as Record<string, unknown>
  return {
    view: VIEWS.includes(view) ? (view as View) : 'saved',
    query: typeof query === 'string' ? query : '',
    status: FILTERS.includes(status) ? (status as Filter) : 'all',
  }
}

const NEWEST: unique symbol = Symbol.for('iii.cron.newest-answered')
const shared = globalThis as { [NEWEST]?: number }

/** Whether a request to open something was answered, by whichever pane. The
 * console hands the last one in again whenever the page comes back, or another
 * one opens. Kept outside of this script, which a worker's update replaces;
 * after a reload the console counts anew, and so does this. */
export const isAnswered = (id: number): boolean => id <= (shared[NEWEST] ?? 0)
export const answer = (id: number): void => {
  shared[NEWEST] = Math.max(id, shared[NEWEST] ?? 0)
}
