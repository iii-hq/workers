import { type RefObject, useEffect, useMemo, useState } from 'react'
import { FOLLOWED_AT_MOST, useFollowChecks } from '@/hooks/use-checks'
import { useGhRunner } from '@/hooks/use-gh-runner'
import {
  isFinished,
  type LinkedItem,
  linkedPullRequests,
} from '@/lib/linked-items'

/**
 * Keeps the checks of the chat's linked pull requests read, for the links in
 * its messages. It draws nothing, and is a component of its own so that a
 * reading doesn't draw the chat again.
 */
export function FollowLinkedChecks({
  linked,
  status,
  chatRef,
  ...reach
}: {
  linked: readonly LinkedItem[]
  /** The chat's: when a turn ends there may be a new push. */
  status: string | undefined
  chatRef: RefObject<HTMLElement | null>
  githubAvailable: boolean
  shellAvailable: boolean
  workingDir: string | null
}) {
  const [focusTick, setFocusTick] = useState(0)
  useEffect(() => {
    const onFocus = () => setFocusTick((tick) => tick + 1)
    window.addEventListener('focus', onFocus)
    return () => window.removeEventListener('focus', onFocus)
  }, [])
  const open = useMemo(
    () =>
      linkedPullRequests(linked.filter((item) => !isFinished(item)))
        .slice(0, FOLLOWED_AT_MOST)
        .reverse(),
    [linked],
  )
  useFollowChecks({
    open,
    gh: useGhRunner(reach),
    since: `${status} ${focusTick}`,
    shown: () => chatRef.current,
  })
  return null
}
