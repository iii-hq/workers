import { useEffect, useRef, useState } from 'react'
import {
  type GhRunner,
  isOver,
  OVER,
  type PullRequestRef,
  type PullRequestRow,
  type PullRequestStanding,
  pullRequestKey,
  readPullRequest,
} from '@/lib/chat-aside'
import { errText } from '@/lib/errors'

const NOT_SAID = 'GitHub did not say how it stands.'

interface OneRead {
  /** The last answer, and which read gave it. */
  standing?: PullRequestStanding
  readAt: number
  /** The newest read, and why it got no answer. */
  triedAt: number
  problem?: string
}

/**
 * How one pull request stands, read when its menu opens. The list's own read
 * leaves out the later ones a chat names, and it can fail. Without this nobody
 * would know what a merge of those is about.
 */
export function useReadOnOpen(withGh: () => Promise<GhRunner | null>) {
  const [reads, setReads] = useState<Record<string, OneRead>>({})
  /** Reads are numbered as they begin, the list's too: that says which of two
   * is about a later moment, however long they took. */
  const count = useRef(0)
  const begin = () => {
    count.current += 1
    return count.current
  }

  const read = async (pr: PullRequestRef) => {
    const key = pullRequestKey(pr)
    const at = begin()
    setReads((all) => ({
      ...all,
      [key]: {
        standing: all[key]?.standing,
        readAt: all[key]?.readAt ?? 0,
        triedAt: at,
      },
    }))
    const now = await withGh()
      .then((gh) =>
        gh ? readPullRequest(gh, pr) : { problem: 'gh could not run.' },
      )
      .catch((err: unknown) => ({ problem: errText(err) }))
    setReads((all) => {
      const one = all[key]
      // Only the newest read counts.
      if (one?.triedAt !== at) return all
      return {
        ...all,
        [key]:
          'problem' in now
            ? { ...one, problem: now.problem }
            : {
                standing: now,
                readAt: at,
                triedAt: at,
                problem: now.merge ? undefined : NOT_SAID,
              },
      }
    })
  }

  return {
    begin,
    read,
    /** The row by the newest answer, and whether a newer read got none. */
    withRead: (row: PullRequestRow): PullRequestRow => {
      const one = reads[pullRequestKey(row)]
      const listTried = Math.max(row.readAt ?? 0, row.failedAt ?? 0)
      // A merge stays, and so does "closed" until it is known since when the
      // engine says so (`useEngineRows`).
      if (row.state === 'merged' || (row.state === 'closed' && !listTried))
        return row
      const answer = one?.standing
      // The news that it is over can be newer than the list's answer.
      const since = isOver(row) ? listTried : (row.readAt ?? 0)
      const shown =
        answer && one.readAt > since
          ? {
              ...row,
              // Also when this answer leaves out how it stands.
              merge: undefined,
              ...answer,
              ...(isOver(answer) ? OVER : {}),
              readAt: one.readAt,
            }
          : row
      const oneTried = one?.triedAt ?? 0
      return {
        ...shown,
        isOld: Math.max(listTried, oneTried) > (shown.readAt ?? 0) || undefined,
        problem:
          oneTried > listTried
            ? one?.problem
            : row.failedAt === listTried
              ? 'GitHub gave no answer.'
              : shown.merge
                ? undefined
                : NOT_SAID,
      }
    },
    isRead: (pr: PullRequestRef) =>
      reads[pullRequestKey(pr)]?.standing !== undefined,
  }
}

/**
 * The rows the engine lists, a closed one with the number of when the engine
 * first said so. Its word is up to two minutes old, so it goes on calling one
 * closed that was reopened since: a read that began later knows more.
 */
export function useEngineRows(
  rows: PullRequestRow[],
  begin: () => number,
): PullRequestRow[] {
  const [closedAt, setClosedAt] = useState<Record<string, number>>({})
  // biome-ignore lint/correctness/useExhaustiveDependencies: begin only counts
  useEffect(() => {
    const at = begin()
    setClosedAt((known) =>
      Object.fromEntries(
        rows
          .filter(({ state }) => state === 'closed')
          .map(pullRequestKey)
          .map((key) => [key, known[key] ?? at]),
      ),
    )
  }, [rows])
  return rows.map((row) =>
    row.state === 'closed'
      ? { ...row, failedAt: closedAt[pullRequestKey(row)] }
      : row,
  )
}
