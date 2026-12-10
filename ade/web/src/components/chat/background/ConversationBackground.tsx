import { BackgroundItemView } from './BackgroundItemView'
import { BackgroundTray } from './BackgroundTray'
import type { BackgroundCalls } from './background-context'
import { isLive, TRAY_LINGER_MS, trayItems } from './background-items'
import type { BackgroundTray as BackgroundTrayController } from './use-background-tray'
import { useClock } from './use-clock'

/** What the transcript's call rows read of the controller (`BackgroundCallsContext`). */
export function backgroundCallsOf(
  tray: BackgroundTrayController,
): BackgroundCalls | null {
  if (!tray.available) return null
  return {
    byToolCallId: tray.byToolCallId,
    events: tray.events,
    stopError: tray.stopError,
    open: tray.openView,
    stop: tray.stop,
  }
}

/**
 * The composer's background tray and the view it, a chip or a monitor card
 * opens: one per conversation acp-client follows, nothing elsewhere.
 */
export function ConversationBackground({
  tray,
  onShowInTranscript,
}: {
  tray: BackgroundTrayController
  onShowInTranscript?: (toolCallId: string) => void
}) {
  // The clock ticks here, not in the conversation: while something runs or
  // an ended item still shows, its elapsed time moves and the minute counts.
  const showing =
    tray.available &&
    tray.items.some(
      (item) =>
        isLive(item) ||
        (item.endedAtMs !== undefined &&
          Date.now() - item.endedAtMs < TRAY_LINGER_MS),
    )
  const now = useClock(showing || tray.viewing !== null)
  if (!tray.available) return null
  const viewing = tray.viewing
    ? (tray.items.find((item) => item.id === tray.viewing) ?? null)
    : null
  const stop = (id: string) => void tray.stop(id)
  return (
    <>
      <BackgroundTray
        items={trayItems(tray.items, now)}
        now={now}
        onOpen={tray.openView}
        onStop={stop}
        stopError={tray.stopError}
      />
      <BackgroundItemView
        item={viewing}
        now={now}
        events={viewing ? tray.events(viewing.id) : []}
        stopError={viewing ? tray.stopError(viewing.id) : undefined}
        onStop={stop}
        onClose={tray.closeView}
        onShowInTranscript={onShowInTranscript}
        readShell={tray.readShell}
      />
    </>
  )
}
