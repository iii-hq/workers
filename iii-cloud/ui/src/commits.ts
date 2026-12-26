// The commits an environment's branch has that another place doesn't, from iii cloud's `GET /commits` (newest first).

import { hhmm, shortDate } from './asked'
import { envHead } from './model'
import type { Check, CloudCommit, CommitLine, Status } from './types'

export const sameCommit = (a: string, b: string) => !!a && !!b && (a.startsWith(b) || b.startsWith(a))

/** A check lists this many commits at most: with a full list, what is not in it is not known. */
const LISTED = 50

/** The person's commits that only their folder has and that `c` doesn't: they stay behind when it goes. */
export function leftOut(s: Status, c: Check | null): CommitLine[] {
  const has = c?.commits
  if (!c || !has || has.length >= LISTED || c.went_up || c.environment_id !== s.project?.environment?.id) return []
  // One that the agent brought has another identifier in `commits`, and its own in `unsent` (D-244).
  const goes = [...has, ...(c.unsent ?? [])]
  return (s.project.checkout.unsent ?? []).filter((x) => !goes.some((y) => sameCommit(x.sha, y.sha)))
}

/**
 * The folder's newest commit is not the head of the environment's branch: only a pull request takes it to production.
 * With the head unknown, the commits that never left the folder say it.
 */
export function aheadOf(s: Status, envId: string): boolean {
  const { not_served, unsent } = s.project?.checkout ?? {}
  const head = envHead(s, envId)
  return !!not_served?.length && (head ? !sameCommit(head, not_served[0].sha) : !!unsent?.length)
}

/** "your commit Explain the swaps, not on GitHub yet", after "Includes" or "Leaves out". Null: none. */
export function yours(all: readonly CommitLine[]): string | null {
  if (all.length < 2) return all.length ? `your commit ${all[0].message}, not on GitHub yet` : null
  const more = all.length > 3 ? ` and ${all.length - 3} more` : ''
  const names = all.slice(0, 3).map((x) => x.message)
  return `your ${all.length} commits, not on GitHub yet: ${names.join(', ')}${more}`
}

/** What a deploy of `c` leaves behind, as a sentence. */
export const leavesOut = (s: Status, c: Check | null): string | null => {
  const left = yours(leftOut(s, c))
  return left && `Leaves out ${left}`
}

/**
 * The commits from `top` down to, not including, `bottom`: what a deployment of `top` has over one of `bottom`.
 * null when the list doesn't reach one of them (it holds the latest commits only): the page then counts nothing.
 */
export function between(list: CloudCommit[], top: string, bottom: string): CloudCommit[] | null {
  const a = list.findIndex((c) => sameCommit(c.sha, top))
  const b = list.findIndex((c) => sameCommit(c.sha, bottom))
  return a < 0 || b < 0 || b < a ? null : list.slice(a, b)
}

/** "You" for the person; a name as iii cloud gives it; never an address. */
export function authorOf(c: CloudCommit, s: Status): string {
  const a = c.author?.trim()
  if (!a) return ''
  const me = s.connection.user?.name
  if (me && a.toLowerCase() === me.toLowerCase()) return 'You'
  return a.includes('@') ? 'a teammate' : a
}

/** `28 Nov 17:58`. */
export const stampOf = (iso: string) => `${shortDate(iso)} ${hhmm(iso)}`

/** GitHub's own comparison of two commits of the repository. */
export const compareUrl = (s: Status, base: string, head: string): string | null =>
  s.project?.repository
    ? `https://github.com/${s.project.repository}/compare/${base.slice(0, 7)}...${head.slice(0, 7)}`
    : null
