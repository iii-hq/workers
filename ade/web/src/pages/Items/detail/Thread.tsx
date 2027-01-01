// From T3 Code (MIT), see ade/NOTICE.
import type { Talk } from '../types'
import { SaidBody, SaidHead } from './Said'
import { ServiceLink } from './ServiceLink'

/** The answers under the first comment of a thread. */
export function Answers({ thread }: { thread: Talk }) {
  const { more } = thread
  return (
    <div className="space-y-3">
      {thread.replies?.length ? (
        <ol className="ml-2 space-y-3 border-l border-border pl-3">
          {thread.replies.map((reply) => (
            <li key={reply.id} className="min-w-0">
              <SaidHead entry={reply}>
                {reply.hidden ? <span>Hidden as {reply.hidden}</span> : null}
              </SaidHead>
              {reply.hidden ? (
                <details className="mt-1 text-xs text-ink-faint">
                  <summary>Show it</summary>
                  <SaidBody entry={reply} className="mt-1" />
                </details>
              ) : (
                <SaidBody entry={reply} className="mt-1.5" />
              )}
            </li>
          ))}
        </ol>
      ) : null}
      {more ? (
        <p className="flex flex-wrap items-center gap-x-2 text-xs text-ink-faint">
          {more === 1 ? '1 more answer isn’t' : `${more} more answers aren’t`}{' '}
          loaded.
          <ServiceLink size="xs" variant="link">
            Read them there
          </ServiceLink>
        </p>
      ) : null}
    </div>
  )
}
