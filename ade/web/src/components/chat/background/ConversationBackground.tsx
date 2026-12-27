import { BackgroundItemView, type ShowInTranscript } from './BackgroundItemView'
import { BackgroundTray } from './BackgroundTray'
import { isLive, TRAY_LINGER_MS, trayItems } from './background-items'
import { type BackgroundStore, useBackgroundSnapshot } from './background-store'
import { useClock } from './use-clock'

/**
 * The composer's background tray and the view it, a chip or a monitor card
 * opens: one per conversation whose harness follows its background work
 * (H26), nothing elsewhere. It
 * reads the whole store; the conversation around it does not redraw on a
 * notice.
 */
export function ConversationBackground({
  store,
  tray = true,
  onShowInTranscript,
}: {
  store: BackgroundStore | null
  /** Without it only the view: the row at the end of the chat lists the items. */
  tray?: boolean
  onShowInTranscript?: ShowInTranscript
}) {
  const snapshot = useBackgroundSnapshot(store)
  // The clock ticks here, not in the conversation: while something runs or
  // an ended item still shows, its elapsed time moves and the minute counts,
  // both on the worker's clock.
  const serverNow = Date.now() + snapshot.skewMs
  const showing =
    snapshot.available &&
    snapshot.items.some(
      (item) =>
        isLive(item) ||
        (item.endedAtMs !== undefined &&
          serverNow - item.endedAtMs < TRAY_LINGER_MS),
    )
  const now = useClock(
    (tray && showing) || snapshot.viewing !== null,
    snapshot.skewMs,
  )
  if (!store || !snapshot.available) return null
  const viewing = snapshot.viewing
    ? (snapshot.items.find((item) => item.id === snapshot.viewing) ?? null)
    : null
  const stop = (id: string) => void store.stop(id)
  const stopError = (id: string) => snapshot.stopErrors[id]
  return (
    <>
      {tray ? (
        <BackgroundTray
          items={trayItems(snapshot.items, now)}
          now={now}
          onOpen={store.openView}
          onStop={stop}
          stopError={stopError}
        />
      ) : null}
      <BackgroundItemView
        item={viewing}
        now={now}
        epoch={snapshot.epoch}
        events={viewing ? (snapshot.events[viewing.id] ?? []) : []}
        stopError={viewing ? snapshot.stopErrors[viewing.id] : undefined}
        onStop={stop}
        onClose={store.closeView}
        onShowInTranscript={onShowInTranscript}
        readShell={store.readShell}
      />
    </>
  )
}
