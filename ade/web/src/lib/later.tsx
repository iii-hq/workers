import { type ComponentType, useEffect, useReducer } from 'react'

const waiting = new Set<() => Promise<unknown>>()

/**
 * A component whose code stays out of the script the page starts with. It is
 * read once the page stands (`readLater`) or as soon as it is rendered,
 * whichever comes first; once read it renders at once, with no placeholder.
 * A read that fails is tried again by the next render.
 */
export function later<P extends object>(
  load: () => Promise<ComponentType<P>>,
): ComponentType<P> {
  let View: ComponentType<P> | null = null
  let reading: Promise<unknown> | null = null
  const read = () => {
    reading ??= load().then(
      (component) => {
        View = component
        waiting.delete(read)
      },
      (error) => {
        reading = null
        throw error
      },
    )
    return reading
  }
  waiting.add(read)
  return function Later(props: P) {
    const [, arrived] = useReducer((n: number) => n + 1, 0)
    useEffect(() => {
      if (!View)
        read().then(arrived, (error) =>
          console.error('[ade] a page could not be read', error),
        )
    }, [])
    return View ? <View {...props} /> : null
  }
}

/** Read what `later` left out, one at a time, while the page is idle. */
export function readLater(): void {
  const idle = window.requestIdleCallback ?? ((run) => setTimeout(run, 200))
  const next = () => {
    const [read] = waiting
    if (!read) return
    // A failed one stays for the render that needs it.
    waiting.delete(read)
    read()
      .catch(() => undefined)
      .then(() => idle(next))
  }
  idle(next)
}
