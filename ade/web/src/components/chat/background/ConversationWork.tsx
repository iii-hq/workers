import { type ReactNode, useMemo, useState } from 'react'
import type { SessionObserverInfo } from '@/lib/backend/observers'
import type { IIIConnectionState } from '@/lib/iii-client'
import { timestampMilliseconds } from '@/lib/relative-time'
import type { Conversation, SystemMessage } from '@/types/chat'
import { buildActiveSubagentChipModel } from '../active-subagents'
import { ObserverDetailDialog } from '../ObserverDetailDialog'
import { BackgroundItemView, type ShowInTranscript } from './BackgroundItemView'
import { isLive, TRAY_LINGER_MS, trayItems } from './background-items'
import { type BackgroundStore, useBackgroundSnapshot } from './background-store'
import { RunningNow, somethingRuns } from './RunningNow'
import { useClock } from './use-clock'
import { WorkTray } from './WorkTray'

export interface ConversationWorkProps {
  /** Null where the harness does not follow its background work (H26). */
  store: BackgroundStore | null
  onShowInTranscript?: ShowInTranscript
  agents?: {
    conversations: readonly Conversation[]
    rootSessionId: string
    connectionState: IIIConnectionState
    /** Opens a sub-agent's conversation, with the way back. */
    onOpen: (sessionId: string) => void
  }
  observers?: {
    list: readonly SessionObserverInfo[]
    /** What they did in this chat, oldest first. */
    events: readonly SystemMessage[]
    onDispose: (id: string) => Promise<void> | void
  }
  /** The checklist's row, over what runs. */
  checklist?: ReactNode
}

const NO_OBSERVERS: NonNullable<ConversationWorkProps['observers']>['list'] = []
const NO_EVENTS: readonly SystemMessage[] = []

/**
 * What goes on in a conversation, tucked behind its composer: the checklist,
 * then its sub-agents, background work and observers in one row, and the
 * views they open. It reads the whole background store and keeps the clock;
 * the conversation around it does not redraw on a notice.
 */
export function ConversationWork({
  store,
  onShowInTranscript,
  agents,
  observers,
  checklist,
}: ConversationWorkProps) {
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
  const now = useClock(showing || snapshot.viewing !== null, snapshot.skewMs)
  // The list stays while it is open, so an item that ends under the pointer
  // does not take it away.
  const [listOpen, setListOpen] = useState(false)

  const conversations = agents?.conversations
  const rootSessionId = agents?.rootSessionId
  const connectionState = agents?.connectionState
  const agentModel = useMemo(
    () =>
      conversations && rootSessionId && connectionState
        ? buildActiveSubagentChipModel(
            conversations,
            rootSessionId,
            connectionState,
          )
        : undefined,
    [conversations, rootSessionId, connectionState],
  )

  const observerList = observers?.list ?? NO_OBSERVERS
  const events = observers?.events ?? NO_EVENTS
  const watching = useMemo(() => {
    const last = new Map<string, number>()
    for (const event of events) {
      const at = event.observer?.fired_at
      if (event.observer && at !== undefined)
        last.set(event.observer.observer_id, timestampMilliseconds(at))
    }
    return observerList
      .filter((observer) => !observer.fired)
      .map((observer) => ({
        observer,
        lastEventAt: last.get(observer.id),
      }))
  }, [observerList, events])
  const [openObserverId, setOpenObserverId] = useState<string | null>(null)
  const [removing, setRemoving] = useState(false)
  const openObserver =
    observerList.find((observer) => observer.id === openObserverId) ?? null

  const items = useMemo(
    () => (snapshot.available ? trayItems(snapshot.items, now) : []),
    [snapshot.available, snapshot.items, now],
  )
  const viewing =
    snapshot.available && snapshot.viewing
      ? (snapshot.items.find((item) => item.id === snapshot.viewing) ?? null)
      : null
  const stop = (id: string) => void store?.stop(id)
  const running =
    listOpen ||
    somethingRuns({ agents: agentModel, items, observers: watching })

  return (
    <>
      {checklist || running ? (
        <WorkTray>
          {checklist}
          {running ? (
            <RunningNow
              agents={agentModel}
              items={items}
              observers={watching}
              now={now}
              onOpenAgent={agents?.onOpen}
              onOpen={(id) => store?.openView(id)}
              onStop={stop}
              stopError={(id) => snapshot.stopErrors[id]}
              onOpenObserver={setOpenObserverId}
              onOpenChange={setListOpen}
            />
          ) : null}
        </WorkTray>
      ) : null}
      {store && snapshot.available ? (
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
      ) : null}
      {observers ? (
        <ObserverDetailDialog
          observer={openObserver}
          events={events.filter(
            (event) => event.observer?.observer_id === openObserverId,
          )}
          busy={removing}
          onOpenChange={(open) => {
            if (!open) setOpenObserverId(null)
          }}
          onDispose={(id) => {
            setRemoving(true)
            void Promise.resolve(observers.onDispose(id)).finally(() => {
              setRemoving(false)
              setOpenObserverId(null)
            })
          }}
        />
      ) : null}
    </>
  )
}
