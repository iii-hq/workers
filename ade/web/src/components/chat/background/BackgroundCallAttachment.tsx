import { BackgroundCallChip } from './BackgroundCallChip'
import type { BackgroundItem } from './background-items'
import {
  type BackgroundStore,
  useBackgroundItemOfCall,
  useBackgroundSkew,
  useBackgroundStoreContext,
  useMonitorEvents,
  useStopError,
} from './background-store'
import { MonitorCard } from './MonitorCard'
import './background.css'

/**
 * What a call row carries when its call started background work, found by
 * the call's id (the wire's `tool_call_id`): a shell's chip, or a
 * monitor's live card. Nothing for any other call, or outside a
 * conversation whose harness follows its background work. Each reads its own item from the store,
 * so a notice redraws the row it is about and no other.
 */
export function BackgroundCallAttachment({
  functionCallId,
}: {
  functionCallId: string | undefined
}) {
  const store = useBackgroundStoreContext()
  const item = useBackgroundItemOfCall(functionCallId)
  if (!store || !item) return null
  return (
    <div className="background-attachment" data-background-attachment="">
      {item.kind === 'monitor' ? (
        <MonitorAttachment store={store} item={item} />
      ) : (
        <BackgroundCallChip item={item} onOpen={store.openView} />
      )}
    </div>
  )
}

function MonitorAttachment({
  store,
  item,
}: {
  store: BackgroundStore
  item: BackgroundItem
}) {
  const events = useMonitorEvents(store, item.id)
  const stopError = useStopError(store, item.id)
  const skewMs = useBackgroundSkew(store)
  return (
    <MonitorCard
      item={item}
      events={events}
      skewMs={skewMs}
      stopError={stopError}
      onOpen={store.openView}
      onStop={(id) => void store.stop(id)}
    />
  )
}
