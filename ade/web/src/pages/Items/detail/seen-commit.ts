import { useState } from 'react'
import type { ItemAnswer } from '../types'

/** What a push, or another base, does to what the person has read. */
export function movedTo(
  seen: ItemAnswer,
  latest: ItemAnswer,
): 'head' | 'base' | null {
  const before = seen.item.branch
  const now = latest.item.branch
  if (!before || !now) return null
  if (before.head_sha !== now.head_sha) return 'head'
  return before.base === now.base ? null : 'base'
}

/**
 * The newest answer with the commit the person has seen: the code and its
 * checks stay, what people wrote goes on.
 */
export function keepSeen(seen: ItemAnswer, latest: ItemAnswer): ItemAnswer {
  return {
    ...latest,
    item: {
      ...latest.item,
      branch: seen.item.branch,
      checks: seen.item.checks,
      size: seen.item.size,
      // A push turns auto-merge off, or takes it out of a queue: that is now.
      merge:
        seen.item.merge && latest.item.merge
          ? { ...latest.item.merge, state: seen.item.merge.state }
          : seen.item.merge,
    },
    checks: seen.checks,
  }
}

export interface Seen {
  answer: ItemAnswer | undefined
  /** Something newer waits until the person loads it. */
  moved: 'head' | 'base' | null
  load: () => void
}

/** Holds the commit on the screen until the person loads the newer one. */
export function useSeenCommit(latest: ItemAnswer | undefined): Seen {
  const [seen, setSeen] = useState(latest)
  const moved = seen && latest ? movedTo(seen, latest) : null
  if (latest && !moved && seen !== latest) setSeen(latest)
  return {
    answer: seen && latest && moved ? keepSeen(seen, latest) : latest,
    moved,
    load: () => setSeen(latest),
  }
}
