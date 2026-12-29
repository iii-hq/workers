/** The chosen switch and period: the only thing the page keeps in the browser. */

import type { View } from './usage'

export const DAYS = [7, 30, 90] as const
export type Days = (typeof DAYS)[number]

export interface Choice {
  view: View
  days: Days
}

const KEY = 'iii-usage-page'
const VIEWS: readonly View[] = ['cost', 'tokens', 'calls']
const FIRST: Choice = { view: 'cost', days: 30 }

export function readChoice(): Choice {
  try {
    const kept = JSON.parse(window.localStorage.getItem(KEY) ?? '{}') as Partial<Choice>
    return {
      view: VIEWS.find((view) => view === kept.view) ?? FIRST.view,
      days: DAYS.find((days) => days === kept.days) ?? FIRST.days,
    }
  } catch {
    return FIRST
  }
}

export function saveChoice({ view, days }: Choice): void {
  try {
    window.localStorage.setItem(KEY, JSON.stringify({ view, days }))
  } catch {
    // The page works without it.
  }
}
