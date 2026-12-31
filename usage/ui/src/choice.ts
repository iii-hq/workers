/** What was chosen on the page: the only thing it keeps in the browser. */

import type { View } from './usage'

/** The last one is 12 months in whole weeks. */
export const DAYS = [7, 30, 90, 364] as const
export type Days = (typeof DAYS)[number]
export type Place = 'iii' | 'everywhere'

export interface Choice {
  view: View
  days: Days
  where: Place
  /** The worker that knows what was used outside iii, when there are several. */
  source?: string
}

const KEY = 'iii-usage-page'
const VIEWS: readonly View[] = ['cost', 'tokens', 'calls']
const FIRST: Choice = { view: 'cost', days: 30, where: 'iii' }

export function readChoice(): Choice {
  try {
    const kept = JSON.parse(window.localStorage.getItem(KEY) ?? '{}') as Partial<Choice>
    return {
      view: VIEWS.find((view) => view === kept.view) ?? FIRST.view,
      days: DAYS.find((days) => days === kept.days) ?? FIRST.days,
      where: kept.where === 'everywhere' ? 'everywhere' : FIRST.where,
      source: typeof kept.source === 'string' ? kept.source : undefined,
    }
  } catch {
    return FIRST
  }
}

export function saveChoice({ view, days, where, source }: Choice): void {
  try {
    window.localStorage.setItem(KEY, JSON.stringify({ view, days, where, source }))
  } catch {
    // The page works without it.
  }
}
