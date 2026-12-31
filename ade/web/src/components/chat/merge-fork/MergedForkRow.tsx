import { GitMerge } from '@iii-workers/icons'
import { useId, useState } from 'react'
import { Button } from '@/components/shadcn/button'
import { CardHighlight } from '@/components/ui/Surface'
import { useMentionView } from '@/lib/mentions/views'
import type { MergedForkNote, SystemMessage } from '@/types/chat'
import { WorkerMentionPill } from '../mentions/WorkerMentionPill'

/**
 * Where a fork was merged into this chat: its name, which opens it, and
 * behind the button exactly what the agent reads.
 */
export function MergedForkRow({
  message,
  fork,
  text,
}: {
  message: SystemMessage
  fork: MergedForkNote
  text: string
}) {
  const [open, setOpen] = useState(false)
  const textId = useId()
  // A fork that is gone keeps the title it had when it was merged.
  const gone = useMentionView('session', fork.sessionId).status !== 'ready'
  return (
    <article
      className="my-2 flex w-full flex-col gap-3"
      data-message-role="merged-fork"
      data-message-id={message.id}
    >
      <div className="flex min-w-0 items-center gap-3">
        <span className="h-px min-w-4 flex-1 bg-edge" aria-hidden="true" />
        <div className="flex min-w-0 flex-wrap items-center justify-center gap-x-1.5 gap-y-1 font-sans text-xs text-ink-faint">
          <GitMerge aria-hidden className="size-4 shrink-0" />
          <span className="shrink-0">Merged from</span>
          {gone ? (
            <span className="min-w-0 truncate font-medium text-ink">
              {fork.title || 'Deleted chat'}
            </span>
          ) : (
            <WorkerMentionPill name="session" id={fork.sessionId} openOnClick />
          )}
          {fork.messages > 0 ? (
            <span className="shrink-0 tabular-nums">
              · {fork.messages} {fork.messages === 1 ? 'message' : 'messages'}
            </span>
          ) : null}
          {fork.omitted > 0 ? (
            <span className="shrink-0 tabular-nums">
              · {fork.omitted} {fork.omitted === 1 ? 'item' : 'items'} left out
              or cut
            </span>
          ) : null}
          <Button
            variant="ghost"
            size="xs"
            aria-expanded={open}
            aria-controls={open ? textId : undefined}
            onClick={() => setOpen((shown) => !shown)}
          >
            {open ? 'Hide text' : 'Show text'}
          </Button>
        </div>
        <span className="h-px min-w-4 flex-1 bg-edge" aria-hidden="true" />
      </div>
      {open ? (
        <CardHighlight id={textId}>
          <pre className="max-h-80 overflow-auto p-3 whitespace-pre-wrap break-words font-mono text-xs leading-5 text-ink-faint">
            {text.trim()}
          </pre>
        </CardHighlight>
      ) : null}
    </article>
  )
}
