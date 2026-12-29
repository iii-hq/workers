import { resolveConfigurationId } from '@iii-dev/console-ui/configuration'
import { getIiiClient } from '@/lib/iii-client'
import { subscribeObserved } from '@/lib/observe-events'

/**
 * Runs `onChange` whenever the gate's entry was written, by this page, by
 * somebody else, or by a save whose answer got lost. Also once it listens, and
 * after each reconnect: what happened before is not told again. Without an
 * engine that can be observed, a page has only its own reads.
 */
export function watchApprovalGateEntry(onChange: () => void): () => void {
  let stopped = false
  const cleanups: (() => void)[] = []
  const stop = () => {
    stopped = true
    for (const cleanup of cleanups.splice(0)) cleanup()
  }
  const changed = () => {
    if (!stopped) onChange()
  }
  const start = async () => {
    const client = await getIiiClient()
    let gate: string | undefined
    // Asked on the first write, not before it listens: that question can fail.
    // Until it is answered, any write may be the gate's.
    const written = async (id: string | undefined) => {
      gate ??= await resolveConfigurationId(client, 'approval-gate').catch(
        () => undefined,
      )
      if (!gate || id === gate) changed()
    }
    cleanups.push(
      // The filters don't name the entry: an observer of one entry keeps it
      // from expiring, and would start its countdown on leaving.
      await subscribeObserved<{ id?: string } | null>(
        'configuration::on-updated',
        {
          filters: {
            'input.event_type': {
              $in: ['configuration:registered', 'configuration:updated'],
            },
          },
        },
        (event) => void written(event?.id),
        { handler: 'iii::console::approval-gate-entry' },
      ),
    )
    let connected = true
    cleanups.push(
      client.addConnectionStateListener((state) => {
        const before = connected
        connected = state === 'connected'
        if (connected && !before) changed()
      }),
    )
    if (stopped) stop()
    else changed()
  }
  void start().catch(() => undefined)
  return stop
}
