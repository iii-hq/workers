// The commits an environment's branch has that another place doesn't, from iii cloud's `GET /commits` (newest first).

import { clock } from './asked'
import { shortDate } from './model'
import type { CloudCommit, Status } from './types'

export const sameCommit = (a: string, b: string) => !!a && !!b && (a.startsWith(b) || b.startsWith(a))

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
export const stampOf = (iso: string) => `${shortDate(iso)} ${clock(iso)}`

/** GitHub's own comparison of two commits of the repository. */
export const compareUrl = (s: Status, base: string, head: string): string | null =>
  s.project?.repository
    ? `https://github.com/${s.project.repository}/compare/${base.slice(0, 7)}...${head.slice(0, 7)}`
    : null
