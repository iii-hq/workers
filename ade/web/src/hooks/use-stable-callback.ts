import { useInsertionEffect, useRef, useState } from 'react'

/**
 * One function for as long as the component is there, which calls the `fn` of
 * its last finished draw. A child that is given it needn't draw again because
 * its parent did.
 *
 * Only for handlers and effects: called while drawing, it still answers for the
 * draw before. After an `await`, and in the `useEffect` cleanup of a child that
 * leaves, it answers for the newest one. So a component whose handlers act on
 * one chat has to be keyed by that chat.
 */
export function useStableCallback<Args extends unknown[], Result>(
  fn: (...args: Args) => Result,
): (...args: Args) => Result {
  const latest = useRef(fn)
  // Before any layout effect of the same update, a child's too.
  useInsertionEffect(() => {
    latest.current = fn
  })
  const [stable] = useState(
    () =>
      (...args: Args) =>
        latest.current(...args),
  )
  return stable
}
