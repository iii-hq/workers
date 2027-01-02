import { useLayoutEffect, useRef, useState } from 'react'

/**
 * One object for as long as the component lives, whose functions run the
 * newest `actions`. For rows that would draw again only because a handler is
 * new. Call them from events: while drawing they may still be the last ones.
 */
export function useStableActions<
  // biome-ignore lint/suspicious/noExplicitAny: any function; its own type is kept.
  T extends Record<string, (...args: any[]) => unknown>,
>(actions: T): T {
  const latest = useRef(actions)
  useLayoutEffect(() => {
    latest.current = actions
  })
  const [stable] = useState(
    () =>
      Object.fromEntries(
        Object.keys(actions).map((name) => [
          name,
          (...args: unknown[]) => latest.current[name](...args),
        ]),
      ) as T,
  )
  return stable
}
