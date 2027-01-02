import type { Finding } from './lint-worker-ui.mjs'

export interface AddedFindings {
  rule: string
  before: number
  after: number
  /** All of the rule in every file that got more: which one is new can't be told. */
  findings: Finding[]
}

/** The rules a page has more findings of than before. */
export function added(before: readonly Finding[], after: readonly Finding[]): AddedFindings[]

/** The same for the `new` rules in every worker page changed since the revision `base`; `isNew`: the base has no such page. Changes to the repo root. */
export function newFindings(base: string): (AddedFindings & { worker: string; isNew: boolean })[]
