import { Button } from '@/components/ui/Button'
import { StatusPanel } from '@/components/ui/StatusPanel'
import type { ChatExport, ChatExportJob } from '@/hooks/use-chat-export'

/** Names listed before the rest is only counted. */
const NAMED = 3

function missingText(missing: readonly string[]): string {
  const named = missing.slice(0, NAMED).join(', ')
  const rest = missing.length - NAMED
  return rest > 0 ? `${named} and ${rest} more` : named
}

function failedHeadline(job: ChatExportJob): string {
  if (job.kind === 'all') return 'Could not export your chats.'
  return job.kind === 'copy'
    ? 'Could not copy this chat.'
    : 'Could not export this chat.'
}

/** What an export is doing, and what went wrong with it. */
export function ChatExportStatus({ chatExport }: { chatExport: ChatExport }) {
  const { status, start, cancel, dismiss } = chatExport
  switch (status.state) {
    case 'idle':
      return null
    case 'copied':
      return <StatusPanel role="status" headline="Chat copied" />
    case 'running': {
      const { job, progress } = status
      const all = job.kind === 'all'
      return (
        <StatusPanel
          role="status"
          headline={all ? 'Exporting chats…' : 'Exporting chat…'}
          detail={
            // Hidden: a screen reader would read out every step.
            progress ? (
              <span aria-hidden className="tabular-nums">
                {progress.done} of {progress.total}
              </span>
            ) : undefined
          }
          action={
            all ? (
              <Button variant="secondary" size="sm" onClick={cancel}>
                Cancel
              </Button>
            ) : undefined
          }
        />
      )
    }
    case 'incomplete':
    case 'failed': {
      const failed = status.state === 'failed'
      return (
        <StatusPanel
          variant={failed ? 'alert' : 'warn'}
          role="alert"
          headline={
            failed
              ? failedHeadline(status.job)
              : 'Exported, but some items could not be read.'
          }
          detail={failed ? status.message : missingText(status.missing)}
          action={
            <>
              <Button variant="quiet" size="sm" onClick={dismiss}>
                Dismiss
              </Button>
              <Button
                variant="secondary"
                size="sm"
                onClick={() => start(status.job)}
              >
                Try again
              </Button>
            </>
          }
        />
      )
    }
  }
}
