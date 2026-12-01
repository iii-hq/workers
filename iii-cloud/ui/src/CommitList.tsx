// The Next card's list of commits (canvas Env7, Env9): up to five lines, how many more, and GitHub's comparison.

import { authorOf, stampOf } from './commits'
import { plural } from './model'
import { Mono, NewTabHint } from './parts'
import type { CloudCommit, Status } from './types'

export const COMMITS_SHOWN = 5

/** `commits` null: the list did not reach the commit it is cut at, so there are no lines, and no count in the heading. */
export function CommitList({
  status,
  heading,
  commits,
  compare,
}: {
  status: Status
  heading: string
  commits: CloudCommit[] | null
  compare: string | null
}) {
  const shown = commits?.slice(0, COMMITS_SHOWN) ?? []
  const rest = commits ? commits.length - shown.length : 0
  const oldest = commits?.[commits.length - 1]
  return (
    <section className="iii-cloud-commits" aria-label="Commits">
      <span className="iii-cloud-commits-head">{heading}</span>
      <ul>
        {shown.map((c) => {
          const who = authorOf(c, status)
          return (
            <li key={c.sha} className="iii-cloud-commit">
              <Mono>{c.sha.slice(0, 7)}</Mono>
              <span className="iii-cloud-commit-msg">{c.message.split('\n')[0]}</span>
              <span className="iii-cloud-desc iii-cloud-commit-by">{`${who ? `${who} · ` : ''}${stampOf(c.committed_at)}`}</span>
            </li>
          )
        })}
      </ul>
      {rest > 0 || compare ? (
        <div className="iii-cloud-commits-foot">
          <span className="iii-cloud-desc iii-cloud-grow">
            {rest > 0 && oldest ? `${plural(rest, 'more', 'more')}, since ${stampOf(oldest.committed_at)}` : ''}
          </span>
          {compare ? (
            <a className="iii-cloud-link" href={compare} target="_blank" rel="noreferrer">
              Compare in GitHub
              <NewTabHint />
            </a>
          ) : null}
        </div>
      ) : null}
    </section>
  )
}
