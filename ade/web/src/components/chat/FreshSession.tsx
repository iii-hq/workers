import { Eraser, X } from '@iii-workers/icons'
import { IconButton } from '@/components/ui/IconButton'
import { TranscriptDivider } from './TranscriptDivider'

/** Above the composer after `/clear`, until the next message or a change of
 *  mind. The words are T3 Code's. `starting`: that message is sent, and waits
 *  for the harness, which can take a moment. */
export function FreshSessionBanner({
  starting,
  onUndo,
}: {
  starting: boolean
  onUndo: () => void
}) {
  return (
    <div
      data-fresh-session=""
      className="flex items-start gap-2 border-b border-border py-1.5 pr-1.5 pl-3 font-inter text-sm text-ink"
    >
      <Eraser aria-hidden className="mt-1 size-4 shrink-0 text-ink-faint" />
      <p className="min-w-0 flex-1 py-0.5 text-pretty">
        {starting
          ? 'Starting a fresh session…'
          : 'Your next message starts a fresh session.'}{' '}
        <span className="text-ink-faint">
          The agent won't see earlier messages in this chat.
        </span>
      </p>
      {starting ? null : (
        <IconButton
          label="Keep the current session"
          tooltip={false}
          size="sm"
          onClick={onUndo}
        >
          <X aria-hidden />
        </IconButton>
      )}
    </div>
  )
}

/** The line in the transcript: the agent sees nothing above it. */
export function FreshSessionDivider() {
  return (
    <TranscriptDivider
      label="New session"
      icon={<Eraser aria-hidden className="size-4 shrink-0" />}
    />
  )
}
