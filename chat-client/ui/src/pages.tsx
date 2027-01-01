/** Lists that the worker gives page after page: a first page, and "Show more" while there is more. */

import { Button, EmptyState, Skeleton } from '@iii-dev/console-ui'
import { useCallback, useEffect, useRef, useState } from 'react'
import { ActButton } from './bits'
import { say } from './say'
import { useScreen } from './screen'

export interface Paged<T, A> {
  /** Null until the first page was read. */
  items: readonly T[] | null
  /** The answer with the first page: its counts, and what else it says. */
  first: A | null
  /** What `first` answers, which may be older than what is asked now. */
  asked: Record<string, unknown> | null
  hasMore: boolean
  error: string | null
  /** Reads the ones after the last. */
  more: () => Promise<boolean>
  /** Reads from the beginning, as much as is shown. */
  again: () => Promise<void>
}

const MOST = 100

/**
 * What is shown stays until the next answer is there. `payload` asks for something else when it changes; null asks for
 * nothing.
 */
export function usePages<T, A extends { next: string | number | null }>(
  name: string,
  payload: Record<string, unknown> | null,
  of: (answer: A) => readonly T[],
  size: number,
): Paged<T, A> {
  const { model, act } = useScreen()
  const key = payload && JSON.stringify(payload)
  const [state, setState] = useState<{
    key: string
    first: A | null
    items: readonly T[] | null
    next: A['next']
    error: string | null
  } | null>(null)
  const turn = useRef(0)
  const shown = useRef(state)
  shown.current = state
  const pick = useRef(of)
  pick.current = of
  const read = useCallback(
    async (key: string) => {
      const mine = ++turn.current
      const before = shown.current
      const limit = before?.key === key ? Math.min(MOST, Math.max(size, before.items?.length ?? 0)) : size
      try {
        const first = await model.call<A>(name, { ...JSON.parse(key), limit })
        if (mine === turn.current) setState({ key, first, items: pick.current(first), next: first.next, error: null })
      } catch (error) {
        if (mine !== turn.current) return
        const old = before?.key === key ? before : null
        setState({ key, first: null, items: null, next: null, ...old, error: say(error) })
      }
    },
    [model, name, size],
  )
  useEffect(() => {
    if (key) void read(key)
    return () => {
      turn.current += 1
    }
  }, [key, read])
  const more = () =>
    act(async () => {
      const from = shown.current
      if (!from || from.next === null) return
      const mine = turn.current
      const page = await model.call<A>(name, { ...JSON.parse(from.key), limit: size, before: from.next })
      if (mine !== turn.current) return
      setState({ ...from, items: [...(from.items ?? []), ...pick.current(page)], next: page.next })
    })
  return {
    items: state?.items ?? null,
    first: state?.first ?? null,
    asked: state && JSON.parse(state.key),
    hasMore: state !== null && state.next !== null,
    error: state?.error ?? null,
    more,
    again: async () => {
      if (key) await read(key)
    },
  }
}

export const ShowMore = ({ of }: { of: Pick<Paged<unknown, unknown>, 'hasMore' | 'more'> }) =>
  of.hasMore ? (
    <ActButton className="w-full" data-hit="" onAct={of.more} size="sm" type="button" variant="quiet">
      Show more
    </ActButton>
  ) : null

/** Said only when it takes longer than reading does. */
export function Loading({ rows = 4 }: { rows?: number }) {
  const [late, setLate] = useState(false)
  useEffect(() => {
    const timer = setTimeout(() => setLate(true), 300)
    return () => clearTimeout(timer)
  }, [])
  return late ? (
    <div aria-hidden className="tc-waits">
      {[72, 54, 63, 46].slice(0, rows).map((width) => (
        <div className="tc-loading__row" key={width}>
          <Skeleton className="tc-loading__avatar" />
          <div>
            <Skeleton className="tc-loading__name" />
            <Skeleton className="tc-loading__text" style={{ width: `${width}%` }} />
          </div>
        </div>
      ))}
    </div>
  ) : null
}

export const NotRead = ({ title, error, onAgain }: { title: string; error: string; onAgain: () => void }) => (
  <EmptyState action={{ label: 'Try again', onClick: onAgain }} compact description={error} title={title} />
)

/** The same over rows that are shown already: they may be older. */
export const NotReadAgain = ({ error, onAgain }: { error: string; onAgain: () => void }) => (
  <p className="tc-panel__faint" role="alert">
    {error}{' '}
    <Button onClick={onAgain} size="sm" type="button" variant="ghost">
      Try again
    </Button>
  </p>
)
