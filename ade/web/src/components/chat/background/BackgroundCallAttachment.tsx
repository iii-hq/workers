import { BackgroundCallChip } from './BackgroundCallChip'
import { useBackgroundCalls } from './background-context'
import { MonitorCard } from './MonitorCard'
import './background.css'

/**
 * What a call row carries when its call started background work, found by
 * the call's id (acp-client's `tool_call_id`): a shell's chip, or a
 * monitor's live card. Nothing for any other call, or outside a
 * conversation acp-client follows.
 */
export function BackgroundCallAttachment({
  functionCallId,
}: {
  functionCallId: string | undefined
}) {
  const calls = useBackgroundCalls()
  const item = functionCallId ? calls?.byToolCallId.get(functionCallId) : null
  if (!calls || !item) return null
  return (
    <div className="background-attachment" data-background-attachment="">
      {item.kind === 'monitor' ? (
        <MonitorCard
          item={item}
          events={calls.events(item.id)}
          stopError={calls.stopError(item.id)}
          onOpen={calls.open}
          onStop={(id) => void calls.stop(id)}
        />
      ) : (
        <BackgroundCallChip item={item} onOpen={calls.open} />
      )}
    </div>
  )
}
