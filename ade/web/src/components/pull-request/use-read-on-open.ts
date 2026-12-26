import { useRef, useState } from 'react'
import {
  type GhRunner,
  type PullRequestRef,
  type PullRequestRow,
  type PullRequestStanding,
  pullRequestKey,
  readPullRequest,
} from '@/lib/chat-aside'
import { errText } from '@/lib/errors'

/** The list's own read says how it stands for a merge. */
export const isFresh = (row: PullRequestRow) =>
  row.merge !== undefined && !row.isOld

interface OneRead {
  /** The last answer. */
  standing?: PullRequestStanding
  /** Why the newest read got none. */
  problem?: string
  /** The newest read was answered, by `standing`. */
  isAnswered?: true
}

/**
 * How one pull request stands, read when its menu opens. The list's own read
 * leaves out the later ones a chat names, and it can fail. Without this nobody
 * would know what a merge of those is about.
 */
export function useReadOnOpen(withGh: () => Promise<GhRunner | null>) {
  const [reads, setReads] = useState<Record<string, OneRead>>({})
  /** Per pull request: only the newest read counts. */
  const newest = useRef(new Map<string, symbol>())

  const read = async (pr: PullRequestRef) => {
    const key = pullRequestKey(pr)
    const mine = Symbol(key)
    newest.current.set(key, mine)
    setReads((all) => ({ ...all, [key]: { standing: all[key]?.standing } }))
    const now = await withGh()
      .then((gh) =>
        gh ? readPullRequest(gh, pr) : { problem: 'gh could not run.' },
      )
      .catch((err: unknown) => ({ problem: errText(err) }))
    if (newest.current.get(key) !== mine) return
    setReads((all) => ({
      ...all,
      [key]:
        'problem' in now
          ? { standing: all[key]?.standing, problem: now.problem }
          : {
              standing: now,
              isAnswered: true,
              problem: now.merge
                ? undefined
                : 'GitHub did not say how it stands.',
            },
    }))
  }

  return {
    read,
    /** The list has a newer answer for these. */
    forget: (keys: readonly string[]) => {
      for (const key of keys) newest.current.delete(key)
      setReads((all) =>
        keys.some((key) => key in all)
          ? Object.fromEntries(
              Object.entries(all).filter(([key]) => !keys.includes(key)),
            )
          : all,
      )
    },
    /** The row with what was read. That it is over is always the newer news:
     * the engine goes on looking, and this read was a single one. */
    withRead: (row: PullRequestRow): PullRequestRow => {
      const one = reads[pullRequestKey(row)]
      if (row.state === 'merged' || row.state === 'closed' || isFresh(row))
        return row
      if (!one?.standing) return row
      return {
        ...row,
        ...one.standing,
        isOld: one.isAnswered ? undefined : true,
      }
    },
    isRead: (pr: PullRequestRef) =>
      reads[pullRequestKey(pr)]?.standing !== undefined,
    /** Why nobody can say how it stands; undefined while it is being read. */
    problemOf: (row: PullRequestRow) => {
      const one = reads[pullRequestKey(row)]
      return one ? one.problem : row.isOld && 'GitHub gave no answer.'
    },
  }
}
