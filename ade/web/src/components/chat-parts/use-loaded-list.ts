import {
  type ComponentType,
  memo,
  useCallback,
  useEffect,
  useRef,
  useState,
} from 'react'
import {
  clearPartMarks,
  markPartStarting,
  partHung,
  type RegisteredChatList,
} from '@/lib/chat-parts'
import type { ChatListProps } from '@/types/injectable-ui'

/** How long the place stays quiet for a chosen list before the ADE's own
 *  takes it. */
export const PATIENCE_MS = 1_500

export type LoadedList =
  | { is: 'waiting' }
  /** Not there after its time. */
  | { is: 'late' }
  | { is: 'failed' }
  /** This very code never came back from its first draw on an earlier visit. */
  | { is: 'hung' }
  | { is: 'ready'; Body: ComponentType<ChatListProps>; version: number }

let versions = 0

/**
 * The code of the chosen list. A hot reload keeps the last version until the
 * new one is there; a worker that leaves takes its code along, so that it
 * comes back with what it has by then.
 */
export function useLoadedList(
  chosen: string,
  part: RegisteredChatList | undefined,
): { state: LoadedList; retry: () => void } {
  const [state, setState] = useState<LoadedList>({ is: 'waiting' })
  const [attempt, setAttempt] = useState(0)

  useEffect(() => {
    if (!part) {
      setState((now) => (now.is === 'late' ? now : { is: 'waiting' }))
      return
    }
    if (partHung(chosen, part.revision)) {
      setState({ is: 'hung' })
      return
    }
    let live = true
    // A download may take its time: the mark stays fresh while this page
    // lives, which one that hangs can't do.
    const mark = markPartStarting(chosen, part.revision)
    const alive = setInterval(mark.renew, 1_000)
    const settle = (next: LoadedList) => {
      clearInterval(alive)
      mark.end()
      if (live) setState(next)
    }
    Promise.resolve()
      // An effect undone in the meantime asks for nothing.
      .then(() => (live ? part.load() : undefined))
      .then(
        (module) => {
          const Body = module?.default
          settle(
            Body
              ? { is: 'ready', Body: memo(Body), version: ++versions }
              : { is: 'failed' },
          )
        },
        (error) => {
          console.error(`[iii-ui] chat list ${part.key} didn't load`, error)
          settle({ is: 'failed' })
        },
      )
    return () => {
      live = false
      clearInterval(alive)
      mark.end()
    }
    // `attempt`: the person tries it again.
    // biome-ignore lint/correctness/useExhaustiveDependencies: see above.
  }, [chosen, part, attempt])

  const waits = state.is === 'waiting'
  useEffect(() => {
    if (!waits) return
    const timer = setTimeout(
      () => setState((now) => (now.is === 'waiting' ? { is: 'late' } : now)),
      PATIENCE_MS,
    )
    return () => clearTimeout(timer)
  }, [waits])

  const retry = useCallback(() => {
    clearPartMarks(chosen)
    setState({ is: 'waiting' })
    setAttempt((n) => n + 1)
  }, [chosen])
  return { state, retry }
}

/** Runs `then` once, unless what waits has gone by that time. */
export function useAfter(ms: number, then: () => void): void {
  const latest = useRef(then)
  useEffect(() => {
    latest.current = then
  })
  useEffect(() => {
    const timer = setTimeout(() => latest.current(), ms)
    return () => clearTimeout(timer)
  }, [ms])
}
