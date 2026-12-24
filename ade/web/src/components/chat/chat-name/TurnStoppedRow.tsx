/*
 * The row of an interrupted run, from T3 Code
 * (apps/web/src/components/chat/V2LifecycleRow.tsx and WorkLog.tsx), adapted.
 * Copyright (c) 2026 T3 Tools Inc. MIT License, see `ade/NOTICE`.
 */
import { CircleStop } from '@iii-workers/icons'
import type { ChatSender } from '@/lib/sessions/sender'
import { ChatName } from './ChatName'

/** One quiet line where another chat stopped the run: which one, to click. */
export function TurnStoppedRow({
  by,
  sessionId,
}: {
  by: ChatSender
  /** The chat this is shown in: one that stopped itself says so. */
  sessionId?: string
}) {
  return (
    <article
      data-message-role="turn-stopped"
      className="relative w-full min-w-0 px-0.5 py-0.5 text-left"
    >
      <div className="flex min-h-6 min-w-0 items-start gap-1.5 text-sm leading-relaxed">
        <span className="flex h-6 min-w-6 shrink-0 items-center justify-center text-muted-foreground">
          <CircleStop aria-hidden className="block size-4 shrink-0 stroke-2" />
        </span>
        {/* A long name without spaces still has to break, or the lane clips it. */}
        <div className="min-w-0 flex-1 wrap-anywhere text-muted-foreground">
          {by.sessionId === sessionId ? (
            'This chat stopped itself'
          ) : (
            <>
              Stopped by{' '}
              <ChatName sessionId={by.sessionId} fallbackTitle={by.title} />
            </>
          )}
        </div>
      </div>
    </article>
  )
}
