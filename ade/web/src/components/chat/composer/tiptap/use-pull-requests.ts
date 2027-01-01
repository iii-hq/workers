import { useEffect, useMemo, useState } from 'react'
import {
  isPullRequestNumber,
  type PullRequestHit,
  type PullRequestSearch,
} from '@/lib/pull-request-search'

/** A number is looked up once it stands this long: 1234 is not 1, 12 and 123. */
const LOOKUP_DELAY_MS = 300

/**
 * The pull requests a `#` menu can offer: the open ones, asked for once when
 * the menu opens, and the one whose whole number was typed when it is not
 * among them. Until an answer is there, and without one, there are none.
 */
export function usePullRequests(
  search: PullRequestSearch | undefined,
  query: string | null,
): PullRequestHit[] {
  const [listed, setListed] = useState<PullRequestHit[] | null>(null)
  const [found, setFound] = useState<PullRequestHit | null>(null)
  const open = query !== null

  useEffect(() => {
    setListed(null)
    if (!search || !open) return
    let live = true
    void search.list().then((pulls) => {
      if (live) setListed(pulls)
    })
    return () => {
      live = false
    }
  }, [search, open])

  const number = query && isPullRequestNumber(query) ? Number(query) : null
  const missing =
    listed && !listed.some((pull) => pull.number === number) ? number : null

  useEffect(() => {
    setFound(null)
    if (!search || missing === null) return
    let live = true
    const timer = window.setTimeout(() => {
      void search.find(missing).then((pull) => {
        if (live) setFound(pull)
      })
    }, LOOKUP_DELAY_MS)
    return () => {
      live = false
      window.clearTimeout(timer)
    }
  }, [search, missing])

  return useMemo(
    () => [...(found ? [found] : []), ...(listed ?? [])],
    [found, listed],
  )
}
