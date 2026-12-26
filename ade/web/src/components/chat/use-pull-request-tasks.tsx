/**
 * "Fix", "Resolve" and "Watch for changes": the task goes into this chat's
 * composer, for the person to read and to send.
 */
import { type ReactNode, useState } from 'react'
import type { GhRunner, PullRequestRow } from '@/lib/chat-aside'
import { useKnownChatCapabilities } from '@/lib/chat-capabilities'
import {
  fixChecksTask,
  readFailedChecks,
  resolveConflictsTask,
  watchTask,
} from '@/lib/pull-request-task'
import { SideChatToast } from './side-chats'

export type PullRequestTask = 'fix' | 'resolve' | 'watch'

export function usePullRequestTasks({
  withGh,
  onAskAgent,
}: {
  withGh: () => Promise<GhRunner | null>
  onAskAgent?: (text: string, send: boolean) => void
}): {
  write: (pr: PullRequestRow, kind: PullRequestTask) => Promise<void>
  notice: ReactNode
} {
  const { failedLog } = useKnownChatCapabilities()
  const [said, setSaid] = useState(0)

  const write = async (pr: PullRequestRow, kind: PullRequestTask) => {
    let task: string
    if (kind === 'watch') task = watchTask(pr)
    else if (kind === 'resolve') task = resolveConflictsTask(pr)
    else {
      const gh = await withGh()
      const checks = gh && (await readFailedChecks(gh, pr, failedLog))
      task = fixChecksTask(pr, checks)
    }
    onAskAgent?.(task, false)
    setSaid((seq) => seq + 1)
  }

  return {
    write,
    notice: (
      <SideChatToast
        toast={
          said > 0
            ? { seq: said, text: "It's in the composer. Read it, then send." }
            : null
        }
        onDismiss={() => setSaid(0)}
      />
    ),
  }
}
