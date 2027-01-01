import { useCallback, useLayoutEffect, useRef } from 'react'

/** A function that stays the same and always runs its newest version. For events and effects only. */
export function useStableCallback<Args extends unknown[], Result>(run: (...args: Args) => Result) {
  const newest = useRef(run)
  useLayoutEffect(() => {
    newest.current = run
  })
  return useCallback((...args: Args) => newest.current(...args), [])
}

export function observeResize(element: Element, changed: () => void): () => void {
  const observer = new ResizeObserver(changed)
  observer.observe(element)
  return () => observer.disconnect()
}
