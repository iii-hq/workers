// Adapted from T3 Code (apps/web/src/components/chat/ThreadDetailsPrRow.tsx).
// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
import { Eye } from '@iii-workers/icons'
import { useState } from 'react'
import { IconButton } from '@/components/ui/IconButton'
import type { ChatWatch } from '@/hooks/use-watches'
import { type PullRequestRef, pullRequestKey } from '@/lib/chat-aside'

/**
 * The watch this chat keeps on `pr`, while it runs and one of its observers is
 * among the `live` ones: without that the chat is told nothing.
 */
export function watchOf(
  pr: PullRequestRef,
  watches: Iterable<ChatWatch>,
  live: ReadonlySet<string>,
): ChatWatch | undefined {
  const key = pullRequestKey(pr).toLowerCase()
  return [...watches].find(
    ({ prefix, state, observers }) =>
      state.live &&
      observers.some(({ id }) => live.has(id)) &&
      prefix === 'github::pr' &&
      state.thing?.toLowerCase() === key,
  )
}

/** This chat watches the pull request; a click ends that, with no question. */
export function PullRequestEye({
  number,
  onStop,
}: {
  number: number
  onStop: () => Promise<void>
}) {
  const [stopping, setStopping] = useState(false)
  return (
    <IconButton
      size="xs"
      className="ml-1"
      label={`Stop watching #${number}`}
      tooltip="Watching: this chat is told about checks, comments and conflicts. Click to stop."
      // Not `disabled`: it keeps the focus and its tooltip.
      aria-disabled={stopping || undefined}
      aria-busy={stopping || undefined}
      onClick={() => {
        if (stopping) return
        setStopping(true)
        void onStop().finally(() => setStopping(false))
      }}
    >
      <Eye aria-hidden />
    </IconButton>
  )
}
