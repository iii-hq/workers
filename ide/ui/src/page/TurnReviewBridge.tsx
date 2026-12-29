/* The chat footer's review of the newest turn. Its rows fill in one file at
   a time; kept in their own component, each fill re-renders this, not the
   whole page. */

import type { Host } from '@iii-dev/console-ui'
import { useShellReviewSummaryBridge } from './review-summary-store'
import type { SessionTurn, SessionTurnSummary } from './turns'
import { useTurnSummary } from './use-turn-summary'

export function TurnReviewBridge({
  host,
  root,
  turn,
  turnCache,
  isProtected,
  epoch,
  written,
  sessionId,
  sourceId,
  onSelectFile,
}: {
  host: Host
  root: string | null
  turn: SessionTurnSummary | null
  turnCache: { get(turnId: string): Promise<SessionTurn | null>; forget(turnId: string): void }
  /** The worker's protected paths, whose reads fail like a missing file's. */
  isProtected(path: string): boolean
  /** Bumps when the disk changed; the totals follow. */
  epoch: number
  /** The absolute paths written since the summary last looked. */
  written: Set<string>
  sessionId: string | null | undefined
  sourceId: string
  onSelectFile(path: string): void
}) {
  const files = useTurnSummary(host, root, turn, turnCache, epoch, written, isProtected)
  useShellReviewSummaryBridge({
    sessionId,
    sourceId,
    turnId: turn?.turn_id ?? null,
    files,
    hasMore: !!turn?.unlisted,
    onSelectFile,
  })
  return null
}
