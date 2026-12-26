// Adapted from T3 Code (apps/web/src/components/chat/ThreadDetailsPrRow.tsx).
// Copyright (c) 2026 T3 Tools Inc. MIT License, see ade/NOTICE.
import { Eye } from '@iii-workers/icons'
import { useState } from 'react'
import type { ChatWatch } from '@/hooks/use-watches'
import { type PullRequestRef, pullRequestKey } from '@/lib/chat-aside'
import { RowAction } from './RowAction'

/** The watch this chat keeps on `pr`, while it runs. */
export function watchOf(
  pr: PullRequestRef,
  watches: Iterable<ChatWatch>,
): ChatWatch | undefined {
  const key = pullRequestKey(pr).toLowerCase()
  return [...watches].find(
    ({ prefix, state }) =>
      state.live &&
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
    <RowAction
      label={`Stop watching #${number}`}
      tooltip="Watching: this chat is told about checks, comments and conflicts. Click to stop."
      disabled={stopping}
      busy={stopping}
      onClick={() => {
        setStopping(true)
        void onStop().finally(() => setStopping(false))
      }}
    >
      <Eye aria-hidden />
    </RowAction>
  )
}
