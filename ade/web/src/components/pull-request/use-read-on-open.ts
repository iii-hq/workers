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

/**
 * How one pull request stands, read when its menu opens. The list's own read
 * leaves out the later ones a chat names, and without this nobody would know
 * what a merge of those is about.
 */
export function useReadOnOpen(withGh: () => Promise<GhRunner | null>) {
  const [reads, setReads] = useState<
    Record<string, { standing?: PullRequestStanding; problem?: string }>
  >({})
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
          ? { ...all[key], problem: now.problem }
          : {
              standing: now,
              problem: now.merge
                ? undefined
                : 'GitHub did not say how it stands.',
            },
    }))
  }

  return {
    read,
    /** The row with what was read. That it is over is always the newer news:
     * the engine goes on looking, and this read was a single one. */
    withRead: (row: PullRequestRow): PullRequestRow =>
      row.state === 'merged' || row.state === 'closed'
        ? row
        : { ...row, ...reads[pullRequestKey(row)]?.standing },
    isRead: (pr: PullRequestRef) =>
      reads[pullRequestKey(pr)]?.standing !== undefined,
    /** Why nobody can say how it stands; undefined while it is being read. */
    problemOf: (pr: PullRequestRef) => reads[pullRequestKey(pr)]?.problem,
  }
}
